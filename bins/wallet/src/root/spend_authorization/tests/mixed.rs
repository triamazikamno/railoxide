use std::sync::Arc;

use wallet_ops::hardware::{
    HardwareDerivationDescriptor, HardwareViewAccessKey, HardwareWalletSyncIntent, parse_bip32_path,
};
use wallet_ops::vault::{PublicAccountScope, PublicAccountSource};

use crate::root::WalletRoot;
use crate::root::vault::WalletOption;

const PASSWORD: &str = "public list test password";

/// Give the offline Public account fixture a matching device profile, view and signer.
pub(in crate::root) fn hardware_wallet(
    root: &mut WalletRoot,
) -> (HardwareDerivationDescriptor, [u8; 32]) {
    let descriptor = HardwareDerivationDescriptor::ledger_eip1024_v1(
        parse_bip32_path("m/44'/60'/0'/0/0").unwrap(),
        0,
        "ledger:evm:0x1111111111111111111111111111111111111111".into(),
        HardwareWalletSyncIntent::CreateNew,
    );
    install_profile(root, descriptor)
}

fn install_profile(
    root: &mut WalletRoot,
    descriptor: HardwareDerivationDescriptor,
) -> (HardwareDerivationDescriptor, [u8; 32]) {
    let store = root.vault_store.as_ref().unwrap();
    let metadata = store
        .new_hardware_wallet_metadata(PASSWORD, "hw", "Device", descriptor.clone())
        .unwrap();
    let entropy = [42; 32];
    let access = HardwareViewAccessKey::new([9; 32]);
    store
        .store_hardware_derived_wallet_from_entropy_with_metadata(
            PASSWORD, "hw", 0, &entropy, &metadata, &access,
        )
        .unwrap();
    let session = store
        .hardware_profile_session_for_fingerprint(
            PASSWORD,
            descriptor.device_kind,
            &descriptor.profile_fingerprint,
            None,
        )
        .unwrap();
    root.view_session = Some(Arc::new(
        store
            .load_hardware_view_session(PASSWORD, &session, "hw", &access)
            .unwrap(),
    ));
    root.selected_wallet_id = Some(Arc::from("hw"));
    root.wallet_options = vec![WalletOption {
        wallet_id: Arc::from("hw"),
        source: metadata.source,
    }];
    root.wallet_metadata = vec![store.load_wallet_metadata(PASSWORD, "hw").unwrap()];
    for account in &mut root.public_accounts {
        account.source = PublicAccountSource::Imported;
        account.scope = PublicAccountScope::Global;
        account.derivation_index = None;
    }
    (descriptor, entropy)
}

#[cfg(feature = "hardware")]
pub(in crate::root) mod review {
    use std::time::{Duration, Instant};

    use alloy::primitives::{Address, B256, U256};
    use gpui::{Entity, TestAppContext, VisualTestContext, Window, px};
    use gpui_component::WindowExt as _;
    use gpui_kit::test::TestWindowExt;
    use ui::dialog::WalletDialogExt as _;
    use wallet_ops::vault::TrezorPassphraseMode;
    use wallet_ops::{
        BlockedShieldRescueUtxoId, DesktopPrivateSpendAuthorization, SponsoredActionKind,
        SponsoredIncentive, SponsoredRoute,
    };
    use zeroize::Zeroizing;

    use super::{
        Arc, HardwareDerivationDescriptor, HardwareWalletSyncIntent, PASSWORD, PublicAccountSource,
        WalletRoot, hardware_wallet, install_profile, parse_bip32_path,
    };
    use crate::root::private_action::{
        SelfBroadcastFundingMode, SponsoredApproval, sponsored_estimate_from_authorization_limit,
    };
    use crate::root::spend_authorization::{
        AutoLockTimestamp, SpendAuthorizationCache, SpendAuthorizationDialogContent,
        SpendAuthorizationIntent, SpendAuthorizationLifetime as Lifetime,
        SpendAuthorizationSummary,
    };
    use crate::root::tests::{start_ready_session, wallet_view_root};
    use crate::root::{DeliveryMode, UnshieldAssetKey};

    pub(in crate::root::spend_authorization) fn with_wallet(
        cx: &mut TestAppContext,
        trezor: bool,
        test: impl FnOnce(&Entity<WalletRoot>, &mut VisualTestContext, &tokio::runtime::Runtime),
    ) {
        let directory = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        cx.executor().allow_parking();
        let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
        cx.simulate_resize(gpui::size(px(1120.), px(900.)));
        root.update(cx, |root, _| {
            if trezor {
                let descriptor = HardwareDerivationDescriptor::trezor_cipher_key_value_v1(
                    parse_bip32_path("m/44'/60'/0'/0/0").unwrap(),
                    0,
                    "trezor:evm:0x1111111111111111111111111111111111111111".into(),
                    HardwareWalletSyncIntent::CreateNew,
                );
                install_profile(root, descriptor);
                let view = root.view_session.as_ref().unwrap();
                let mut session = view.hardware_profile_session().unwrap().clone();
                session.set_trezor_passphrase_mode(TrezorPassphraseMode::EnterInApp);
                root.view_session =
                    Some(Arc::new(view.clone_with_hardware_profile_session(session)));
            } else {
                hardware_wallet(root);
            }
            // The stub accounts have no signing keys. An unreachable route supplies
            // the balance scope needed to observe the handoff to submission.
            let mut chain = root.effective_chain_configs.get(1).unwrap().clone();
            chain.rpc_route = wallet_ops::RpcChainRoute::new(
                1,
                vec![reqwest::Url::parse("http://127.0.0.1:1").unwrap()],
            );
            root.effective_chain_configs = std::iter::once(chain).collect();
            root.spend_authorization_lifetime = Lifetime::FiveMinutes;
        });
        let (store, session) = start_ready_session(&root, directory.path(), &runtime, cx);
        test(&root, cx, &runtime);
        cx.update(|window, _| window.remove_window());
        drop(root);
        cx.run_until_parked();
        runtime.block_on(async {
            session.stop().await.unwrap();
            store.shutdown().await;
        });
    }

    pub(in crate::root::spend_authorization::tests) fn remember(
        root: &mut WalletRoot,
    ) -> AutoLockTimestamp {
        let now = AutoLockTimestamp::now();
        root.spend_authorization_cache = SpendAuthorizationCache::new(
            Zeroizing::new(PASSWORD.into()),
            Lifetime::FiveMinutes,
            root.current_spend_authorization_scope(),
            now,
        );
        now
    }

    pub(in crate::root::spend_authorization) fn review(
        root: &Entity<WalletRoot>,
        cx: &mut VisualTestContext,
        intent: SpendAuthorizationIntent,
    ) -> Entity<SpendAuthorizationDialogContent> {
        let dialog = root.update_in(cx, |root, window, cx| {
            root.request_spend_authorization_with_dialog(
                intent,
                SpendAuthorizationSummary::new("Review", "", vec![]),
                window,
                cx,
            )
            .expect("review admitted")
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        dialog
    }

    fn send(key: UnshieldAssetKey) -> SpendAuthorizationIntent {
        SpendAuthorizationIntent::PrivateSend(key, None, None, None, None, None)
    }

    pub(in crate::root::spend_authorization::tests) fn complete_device(
        root: &Entity<WalletRoot>,
        dialog: &Entity<SpendAuthorizationDialogContent>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let root = root.read(cx);
        let view = root.view_session.as_ref().unwrap();
        let signer = root
            .vault_store
            .as_ref()
            .unwrap()
            .hardware_railgun_spend_signer_from_entropy(
                view,
                &root.selected_hardware_descriptor().unwrap(),
                &[42; 32],
            )
            .unwrap();
        let session = view.hardware_profile_session().unwrap().clone();
        dialog.update(cx, |dialog, cx| {
            dialog.accept_hardware(
                DesktopPrivateSpendAuthorization::PreauthorizedSigner(signer),
                None,
                session,
                window,
                cx,
            );
        });
    }

    pub(in crate::root) fn assert_refund_credential_steps(
        root: &Entity<WalletRoot>,
        cx: &mut VisualTestContext,
        device_only: [BlockedShieldRescueUtxoId; 2],
        software_origin: BlockedShieldRescueUtxoId,
    ) {
        for id in device_only {
            let dialog = review(root, cx, SpendAuthorizationIntent::BlockedShieldRefund(id));
            cx.update(|window, cx| {
                let review = dialog.read(cx);
                assert!(review.device_step);
                assert!(
                    window
                        .try_find(("input", review.password_input.entity_id()))
                        .is_none()
                );
                window.close_all_dialogs(cx);
            });
        }

        let dialog = review(
            root,
            cx,
            SpendAuthorizationIntent::BlockedShieldRefund(software_origin),
        );
        cx.update(|window, cx| {
            let review = dialog.read(cx);
            assert!(!review.device_step);
            let password_id = review.password_input.entity_id();
            assert!(window.try_find(("input", password_id)).is_some());
            dialog.update(cx, |dialog, cx| {
                dialog.accept_password(
                    Zeroizing::new(PASSWORD.into()),
                    Lifetime::Once,
                    AutoLockTimestamp::now(),
                    window,
                    cx,
                );
                assert!(dialog.device_step);
                dialog.pending = true;
            });
            window.render_frame(cx);
            assert!(window.try_find(("input", password_id)).is_none());
            complete_device(root, &dialog, window, cx);
            // Dispatch only starts the refund after the request accepts the payer password.
            assert!(
                root.read(cx)
                    .blocked_shield_refunds_in_flight
                    .contains(&software_origin)
            );
        });
    }

    fn wait_for_password(
        dialog: &Entity<SpendAuthorizationDialogContent>,
        cx: &VisualTestContext,
        runtime: &tokio::runtime::Runtime,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while dialog.read_with(cx, |dialog, _| dialog.pending) {
            assert!(
                Instant::now() < deadline,
                "password validation did not finish"
            );
            runtime.block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
            cx.run_until_parked();
        }
    }

    fn retry_password_with_enter(
        dialog: &Entity<SpendAuthorizationDialogContent>,
        cx: &mut VisualTestContext,
        runtime: &tokio::runtime::Runtime,
    ) {
        for password in ["wrong password", PASSWORD] {
            cx.simulate_input(password);
            cx.update(|window, cx| window.press("enter", cx));
            dialog.update_in(cx, |dialog, window, cx| {
                assert!(dialog.pending);
                dialog.submit(window, cx);
                assert!(dialog.pending && dialog.error.is_none());
            });
            wait_for_password(dialog, cx, runtime);
            dialog.read_with(cx, |dialog, cx| {
                assert!(dialog.password_input.read(cx).value().is_empty());
                assert!(!dialog.invalid);
                assert_eq!(dialog.device_step, password == PASSWORD);
                assert_eq!(dialog.error.is_some(), password != PASSWORD);
                assert_eq!(dialog.lifetime, Lifetime::FiveMinutes);
            });
        }
    }

    #[gpui::test]
    fn device_approval_needs_a_fresh_enter_after_unlocking_the_payer(cx: &mut TestAppContext) {
        with_wallet(cx, false, |root, cx, runtime| {
            let enter = |is_held| gpui::KeyDownEvent {
                keystroke: gpui::Keystroke::parse("enter").unwrap(),
                is_held,
                prefer_character_input: false,
            };
            let release = || gpui::KeyUpEvent {
                keystroke: enter(false).keystroke,
            };
            for hold_through_unlock in [false, true] {
                let key = root.update_in(cx, |root, window, cx| {
                    root.install_test_send("account-1", window, cx)
                });
                let dialog = review(root, cx, send(key));
                cx.simulate_input(PASSWORD);
                cx.simulate_event(enter(false));
                if !hold_through_unlock {
                    cx.simulate_event(release());
                }
                wait_for_password(&dialog, cx, runtime);
                cx.update(TestWindowExt::render_frame);
                assert!(dialog.read_with(cx, |dialog, _| dialog.device_step && !dialog.pending));

                // A changed payer makes activation observable without contacting a device.
                root.update(cx, |root, _| {
                    root.send_forms
                        .get_mut(&key)
                        .unwrap()
                        .gas_payer
                        .selected_uuid = Some("account-2".into());
                });
                if hold_through_unlock {
                    // X11 sends repeated key-downs without the held flag.
                    cx.simulate_event(enter(true));
                    cx.simulate_event(enter(false));
                    cx.simulate_event(release());
                    cx.update(TestWindowExt::render_frame);
                }
                assert!(!dialog.read_with(cx, |dialog, _| dialog.invalid));
                cx.update(|window, cx| window.press("enter", cx));
                assert!(dialog.read_with(cx, |dialog, _| dialog.invalid));
                cx.update(|window, cx| window.click("wallet-spend-auth-close", cx));
            }
        });
    }

    fn assert_payer_change_prevents_device_retry(
        root: &Entity<WalletRoot>,
        replacement: &Entity<SpendAuthorizationDialogContent>,
        key: UnshieldAssetKey,
        cx: &mut VisualTestContext,
    ) {
        // A device failure is retryable only if the original payer still matches.
        replacement.update_in(cx, |dialog, window, cx| {
            dialog.accept_password(
                Zeroizing::new(PASSWORD.into()),
                Lifetime::FiveMinutes,
                AutoLockTimestamp::now(),
                window,
                cx,
            );
            dialog.pending = true;
            root.update(cx, |root, _| {
                root.send_forms
                    .get_mut(&key)
                    .unwrap()
                    .gas_payer
                    .selected_uuid = Some("account-2".into());
            });
            dialog.hardware_failed("Device disconnected".into(), window, cx);
            assert!(dialog.invalid && dialog.grant.is_none());
            assert!(
                dialog
                    .error
                    .as_deref()
                    .is_some_and(|reason| reason.contains("payer"))
            );
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .try_find("wallet-hardware-spend-auth-submit")
                    .is_none()
            );
            window.click("wallet-spend-auth-close", cx);
            assert!(!window.has_active_dialog(cx));
        });
    }

    #[gpui::test]
    fn password_enter_advances_once_and_a_cancelled_device_cannot_complete_a_replacement(
        cx: &mut TestAppContext,
    ) {
        with_wallet(cx, true, |root, cx, runtime| {
            let key = root.update_in(cx, |root, window, cx| {
                root.install_test_send("account-1", window, cx)
            });
            let dialog = review(root, cx, send(key));
            assert!(cx.debug_bounds("wallet-spend-auth-credentials").is_some());
            assert!(
                cx.debug_bounds("wallet-spend-auth-lifetime-select")
                    .is_some()
            );
            retry_password_with_enter(&dialog, cx, runtime);
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(
                cx.debug_bounds("wallet-spend-auth-lifetime-select")
                    .is_none()
            );
            assert!(cx.debug_bounds("wallet-spend-auth-credentials").is_some());
            cx.simulate_input("passphrase");
            root.read_with(cx, |root, cx| {
                assert_eq!(
                    root.hardware_profile
                        .trezor_app_passphrase_input
                        .read(cx)
                        .value(),
                    "passphrase"
                );
                assert!(root.spend_authorization_cache.is_none());
            });
            cx.update(|window, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog.pending = true;
                    dialog.hardware_failed("Device disconnected".into(), window, cx);
                    assert!(!dialog.invalid && !dialog.pending && dialog.error.is_some());
                    dialog.pending = true;
                });
                window.click("wallet-hardware-spend-auth-cancel", cx);
                assert!(!window.has_active_dialog(cx));
            });
            let replacement = review(root, cx, send(key));
            let view = root.read_with(cx, |root, _| root.view_session.clone().unwrap());
            cx.update(|window, cx| {
                complete_device(root, &dialog, window, cx);
                assert!(window.has_active_dialog(cx));
                assert!(!replacement.read(cx).device_step);
                let root = root.read(cx);
                assert!(Arc::ptr_eq(&view, root.view_session.as_ref().unwrap()));
                assert!(root.spend_authorization_cache.is_none());
                assert!(!root.send_forms[&key].generating);
            });

            assert_payer_change_prevents_device_retry(root, &replacement, key, cx);
        });
    }

    fn sponsor(
        root: &mut WalletRoot,
        key: UnshieldAssetKey,
        route: SponsoredRoute,
    ) -> SpendAuthorizationIntent {
        let limit = wallet_ops::sponsored_authorization_limit(
            B256::repeat_byte(3),
            1_000_000,
            SponsoredActionKind::Send,
            Address::repeat_byte(4),
            Address::repeat_byte(5),
            route,
            1_250_000_000,
            100_000_000,
            U256::ZERO,
            SponsoredIncentive::Standard,
            root.public_accounts[1].address,
            U256::ZERO,
        )
        .unwrap();
        let form = root.send_forms.get_mut(&key).unwrap();
        form.self_broadcast_funding = SelfBroadcastFundingMode::PrivateSponsorship;
        form.sponsored_funding_estimate = Some(sponsored_estimate_from_authorization_limit(
            1,
            limit,
            1_000_000_000,
            None,
        ));
        SpendAuthorizationIntent::PrivateSend(
            key,
            Some(SponsoredApproval::new(limit).unwrap()),
            None,
            None,
            None,
            None,
        )
    }

    fn review_direct_sponsorship_with_lower_estimate(
        root: &Entity<WalletRoot>,
        key: UnshieldAssetKey,
        cx: &mut VisualTestContext,
    ) {
        let intent = root.update(cx, |root, _| sponsor(root, key, SponsoredRoute::Direct));
        let dialog = review(root, cx, intent);
        assert!(!dialog.read_with(cx, |dialog, _| dialog.device_step));
        // An updated estimate under the reviewed cap does not require another approval.
        root.update(cx, |root, _| {
            let estimate = &mut root
                .send_forms
                .get_mut(&key)
                .unwrap()
                .sponsored_funding_estimate;
            let mut limit = estimate.as_ref().unwrap().ready_limit().unwrap();
            limit.expected_transaction_gas_limit -= 100;
            limit.max_fee_per_gas -= 1;
            *estimate = Some(sponsored_estimate_from_authorization_limit(
                1,
                limit,
                1_000_000_000,
                None,
            ));
        });
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.accept_password(
                Zeroizing::new(PASSWORD.into()),
                Lifetime::Once,
                AutoLockTimestamp::now(),
                window,
                cx,
            );
            assert!(dialog.device_step);
        });
        cx.update(gpui_component::WindowExt::close_all_dialogs);
    }

    fn assert_payer_required_only_for_self_broadcast(
        root: &Entity<WalletRoot>,
        key: UnshieldAssetKey,
        cx: &mut VisualTestContext,
    ) {
        root.update_in(cx, |root, window, cx| {
            root.public_accounts[1].source = PublicAccountSource::HardwareDerived;
            let intent = sponsor(
                root,
                key,
                SponsoredRoute::Executor {
                    delegate: Address::repeat_byte(42),
                },
            );
            root.request_spend_authorization(
                intent,
                SpendAuthorizationSummary::new("Send", "", vec![]),
                window,
                cx,
            );
            assert!(!window.has_active_dialog(cx));
            let form = root.send_forms.get_mut(&key).unwrap();
            form.self_broadcast_funding = SelfBroadcastFundingMode::PublicBalance;
            form.gas_payer.selected_uuid = None;
            root.request_spend_authorization(
                send(key),
                SpendAuthorizationSummary::new("Send", "", vec![]),
                window,
                cx,
            );
            assert!(!window.has_active_dialog(cx));
            assert!(!root.send_forms[&key].generating);
            root.send_forms.get_mut(&key).unwrap().delivery_mode = DeliveryMode::ManualCalldata;
            remember(root);
        });
        let dialog = review(root, cx, send(key));
        assert!(dialog.read_with(cx, |dialog, _| dialog.device_step));
        assert!(root.read_with(cx, |root, _| root.spend_authorization_cache.is_none()));
    }

    #[gpui::test]
    fn only_ordinary_software_payers_can_skip_the_password(cx: &mut TestAppContext) {
        with_wallet(cx, false, |root, cx, _| {
            let (key, granted) = root.update_in(cx, |root, window, cx| {
                let key = root.install_test_send("account-1", window, cx);
                // A missing picker entry must not let the payer grant bypass the device.
                root.wallet_options.clear();
                (key, remember(root))
            });
            let dialog = review(root, cx, send(key));
            assert!(dialog.read_with(cx, |dialog, _| dialog.device_step));
            assert!(cx.debug_bounds("wallet-spend-auth-credentials").is_none());
            cx.update(gpui_component::WindowExt::close_all_dialogs);

            review_direct_sponsorship_with_lower_estimate(root, key, cx);
            assert_eq!(
                root.read_with(cx, |root, _| root
                    .spend_authorization_cache
                    .as_ref()
                    .unwrap()
                    .granted_at),
                granted
            );

            let intent = root.update(cx, |root, _| {
                sponsor(
                    root,
                    key,
                    SponsoredRoute::Executor {
                        delegate: Address::repeat_byte(42),
                    },
                )
            });
            let dialog = review(root, cx, intent);
            assert!(cx.debug_bounds("wallet-spend-auth-credentials").is_some());
            assert!(
                cx.debug_bounds("wallet-spend-auth-lifetime-select")
                    .is_none()
            );
            assert!(root.read_with(cx, |root, _| root.spend_authorization_cache.is_none()));
            dialog.update_in(cx, |dialog, window, cx| {
                assert!(!dialog.device_step);
                dialog.accept_password(
                    Zeroizing::new(PASSWORD.into()),
                    Lifetime::FiveMinutes,
                    AutoLockTimestamp::now(),
                    window,
                    cx,
                );
                assert!(dialog.device_step && dialog.grant.is_none());
            });
            cx.update(gpui_component::WindowExt::close_all_dialogs);
            assert_eq!(
                root.read_with(cx, |root, _| root.spend_authorization_lifetime),
                Lifetime::FiveMinutes
            );

            assert_payer_required_only_for_self_broadcast(root, key, cx);
        });
    }

    #[gpui::test]
    fn payer_grants_take_effect_only_at_handoff_and_age_from_validation(cx: &mut TestAppContext) {
        with_wallet(cx, false, |root, cx, _| {
            for (lifetime, expired) in [
                (Lifetime::Once, false),
                (Lifetime::FiveMinutes, true),
                (Lifetime::FiveMinutes, false),
            ] {
                let (key, intent) = root.update_in(cx, |root, window, cx| {
                    let key = root.install_test_send("account-1", window, cx);
                    if lifetime == Lifetime::Once {
                        remember(root);
                    }
                    (key, sponsor(root, key, SponsoredRoute::Direct))
                });
                let dialog = review(root, cx, intent);
                let validated_at = AutoLockTimestamp::now();
                dialog.update_in(cx, |dialog, window, cx| {
                    dialog.accept_password(
                        Zeroizing::new(PASSWORD.into()),
                        lifetime,
                        validated_at,
                        window,
                        cx,
                    );
                    assert!(dialog.device_step);
                    dialog.pending = true;
                    assert_eq!(dialog.grant.is_some(), lifetime != Lifetime::Once);
                    if expired {
                        dialog.grant.as_mut().unwrap().lifetime = Some(Duration::ZERO);
                    }
                });
                cx.update(|window, cx| {
                    assert_eq!(
                        root.read(cx).spend_authorization_cache.is_some(),
                        lifetime == Lifetime::Once
                    );
                    let previous = root.read(cx).send_generation_seq;
                    let overlay = window.open_wallet_dialog(cx, |dialog, _, _| dialog);
                    complete_device(root, &dialog, window, cx);
                    complete_device(root, &dialog, window, cx);
                    assert!(window.has_active_dialog(cx));
                    window.close_dialog_by_id(overlay, cx);
                    assert!(!window.has_active_dialog(cx));
                    let root = root.read(cx);
                    assert!(root.send_forms[&key].generating);
                    assert_eq!(root.send_generation_seq, previous + 1);
                    assert_eq!(
                        root.spend_authorization_cache
                            .as_ref()
                            .map(|grant| grant.granted_at),
                        (lifetime != Lifetime::Once && !expired).then_some(validated_at)
                    );
                });
                // Stop at handoff, before the offline worker can trigger another fee estimate.
                root.update(cx, |root, cx| root.close_send_form(key, cx));
            }
        });
    }

    #[gpui::test]
    fn imported_public_send_in_a_device_wallet_reuses_the_grant_without_renewal(
        cx: &mut TestAppContext,
    ) {
        with_wallet(cx, false, |root, cx, _| {
            root.update_in(cx, |root, window, cx| {
                let granted = remember(root);
                let form = &mut root.public_form;
                form.selected_account_uuid = Some("account-1".into());
                form.selected_asset = Some(wallet_ops::PublicAssetId::Native);
                form.action_mode = crate::root::PublicActionMode::Send;
                form.send_amount_input
                    .update(cx, |input, cx| input.set_value("0.1", window, cx));
                form.send_recipient_input.update(cx, |input, cx| {
                    input.set_value("0x1111111111111111111111111111111111111111", window, cx);
                });
                form.send_gas_fee.quote =
                    Some(wallet_ops::PublicActionGasFeeQuote::from_rpc_gas_price(100));
                root.submit_public_send_from_form(window, cx);
                assert!(root.public_form.sending);
                assert!(!window.has_active_dialog(cx));
                assert_eq!(
                    root.spend_authorization_cache.as_ref().unwrap().granted_at,
                    granted
                );
            });
        });
    }
}
