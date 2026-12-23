#![cfg(feature = "hardware")]

use super::mixed::review::{complete_device, remember, with_wallet};
use super::*;
use crate::root::public_action::{
    NativeShieldKey, PublicActionFeeDisplay, PublicShieldDraft, bind_native_shield_operation,
};
use wallet_ops::gateway::{
    GatewayDraftCommand, GatewayDraftExecution, GatewayDraftStatus, GatewayPrivateDraftResult,
};
use wallet_ops::{
    OperationHttpClientSlot, PublicActionGasFeeMode, PublicActionGasFeeSelection, PublicAssetId,
    PublicShieldApprovalMode, PublicShieldTransactionProfile,
};

/// An admitted native Shield up to, but excluding, submission of its prepared transaction.
fn gateway_native_shield(
    root: &mut WalletRoot,
    execution: &GatewayDraftExecution,
) -> SpendAuthorizationIntent {
    let account = &root.public_accounts[1];
    let account_id = Arc::<str>::from(account.public_account_uuid.as_str());
    root.public_form.selected_account_uuid = Some(account_id.clone());
    root.register_test_gateway_execution(execution);
    let profile = PublicShieldTransactionProfile::Railoxide;
    let amount = U256::from(1_000_000_000_000_000_000_u64);
    let operation = bind_native_shield_operation(
        &mut root.public_form.native_shield_operation,
        NativeShieldKey {
            wallet_id: root.selected_wallet_id.clone(),
            chain_id: 1,
            public_account_uuid: account_id.clone(),
            profile,
            amount,
        },
    )
    .unwrap();
    let gas_fee = PublicActionGasFeeSelection::Custom {
        max_fee_per_gas: 100,
        max_priority_fee_per_gas: 2,
    };
    SpendAuthorizationIntent::PublicShield(Box::new(PublicShieldDraft {
        gateway_execution: Some(execution.clone()),
        chain_id: 1,
        asset: PublicAssetId::Native,
        asset_label: "ETH".into(),
        asset_icon_path: None,
        asset_decimals: Some(18),
        public_account_uuid: account_id,
        public_account_address: account.address,
        public_account_label: account.label.clone().unwrap(),
        public_account_source: account.source,
        view_session: root.view_session.clone().unwrap(),
        vault_store: root.vault_store.clone().unwrap(),
        amount,
        profile,
        approval_mode: PublicShieldApprovalMode::Exact,
        native_preparation: None,
        native_operation: Some(operation),
        reviewed_gas_limits: None,
        gas_fee,
        gas_fee_mode: PublicActionGasFeeMode::Auto,
        authorized_fee_ceiling: gas_fee,
        fee_display: PublicActionFeeDisplay::from_estimate(
            None,
            None,
            None,
            None,
            &root.effective_token_registry,
            &root.public_broadcaster_anchor_cache,
        ),
        operation: OperationHttpClientSlot::new(root.http.clone()),
    }))
}

fn approve_password(
    dialog: &Entity<SpendAuthorizationDialogContent>,
    execution: &GatewayDraftExecution,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    dialog.update(cx, |dialog, cx| {
        assert!(
            !dialog.device_step,
            "the browser draft needs fresh vault approval"
        );
        dialog.accept_password(
            Zeroizing::new("public list test password".into()),
            SpendAuthorizationLifetime::FifteenMinutes,
            crate::root::auto_lock::AutoLockTimestamp::now(),
            window,
            cx,
        );
        assert!(dialog.device_step);
        assert!(!dialog.pending);
    });
    assert!(execution.has_review_approval());
}

#[gpui::test]
fn refused_extension_shield_notifies_the_desktop_and_retires_the_draft(
    cx: &mut gpui::TestAppContext,
) {
    with_wallet(cx, false, |root, cx, _| {
        let execution = GatewayDraftExecution::default();
        root.update_in(cx, |root, window, cx| {
            let intent = gateway_native_shield(root, &execution);
            root.public_accounts[1].status = wallet_ops::vault::PublicAccountStatus::Inactive;
            let before = window.notifications(cx).len();
            root.request_spend_authorization(
                intent,
                SpendAuthorizationSummary::new("Shield", "", vec![]),
                window,
                cx,
            );
            assert_eq!(window.notifications(cx).len(), before + 1);
            assert!(!window.has_active_dialog(cx));
            assert!(root.public_form.shield_error.is_none());
            assert_eq!(execution.snapshot().status, GatewayDraftStatus::Failed);
            assert!(!execution.start());
        });
    });
}

#[gpui::test]
fn changed_native_shield_account_revokes_approval_before_device_work(
    cx: &mut gpui::TestAppContext,
) {
    with_wallet(cx, false, |root, cx, _| {
        let execution = GatewayDraftExecution::default();
        cx.update(|window, cx| {
            let dialog = root.update(cx, |root, cx| {
                let intent = gateway_native_shield(root, &execution);
                root.request_spend_authorization_with_dialog(
                    intent,
                    SpendAuthorizationSummary::new("Shield", "", vec![]),
                    window,
                    cx,
                )
                .unwrap()
            });
            approve_password(&dialog, &execution, window, cx);
            root.update(cx, |root, _| {
                root.public_form.selected_account_uuid = Some("account-2".into());
            });
            dialog.update(cx, |dialog, cx| {
                dialog.submit(window, cx);
                assert!(dialog.invalid);
                assert!(!dialog.pending);
                assert!(dialog.error.is_some());
            });
            assert!(window.has_active_dialog(cx));
            assert_eq!(execution.snapshot().status, GatewayDraftStatus::Failed);
            assert!(!execution.has_review_approval());
            assert!(!execution.start());
            window.close_all_dialogs(cx);
        });
    });
}

fn grant_time(root: &WalletRoot) -> Option<AutoLockTimestamp> {
    root.spend_authorization_cache
        .as_ref()
        .map(|grant| grant.granted_at)
}

fn open_gateway_send(
    root: &Entity<WalletRoot>,
    execution: &GatewayDraftExecution,
    cx: &mut gpui::VisualTestContext,
) -> (
    Entity<SpendAuthorizationDialogContent>,
    crate::root::UnshieldAssetKey,
    String,
) {
    root.update_in(cx, |root, window, cx| {
        let key = root.install_gateway_test_send(execution, "account-1", window, cx);
        let draft_id = root.gateway.drafts.borrow().views(root)[0].draft_id.clone();
        let intent = SpendAuthorizationIntent::PrivateSend(
            key,
            None,
            Some(execution.clone()),
            None,
            None,
            None,
        );
        let dialog = root
            .request_spend_authorization_with_dialog(
                intent,
                SpendAuthorizationSummary::new("Send", "", vec![]),
                window,
                cx,
            )
            .unwrap();
        (dialog, key, draft_id)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interruption {
    Cancel,
    ChangePayer,
    SwitchNetwork,
}

fn interrupt_gateway_send(
    event: Interruption,
    root: &Entity<WalletRoot>,
    dialog: &Entity<SpendAuthorizationDialogContent>,
    key: crate::root::UnshieldAssetKey,
    draft_id: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    match event {
        Interruption::SwitchNetwork => root.update(cx, |root, cx| {
            let mut other = root.effective_chain_configs.get(1).unwrap().clone();
            other.chain_id = 10;
            other.railgun = None;
            other.rpc_route = wallet_ops::RpcChainRoute::new(10, Vec::<reqwest::Url>::new());
            root.effective_chain_configs = root
                .effective_chain_configs
                .values()
                .cloned()
                .chain([other])
                .collect();
            root.select_chain(10, window, cx);
            assert_eq!(root.last_evm_chain, 10);
        }),
        Interruption::Cancel => {
            dialog.update(cx, |dialog, _| dialog.pending = true);
            // Cancel must not close another dialog stacked above this review.
            let overlay = window.open_wallet_dialog(cx, |dialog, _, _| dialog);
            root.update(cx, |root, cx| {
                root.apply_gateway_draft_command(
                    "peer",
                    GatewayDraftCommand::Cancel {
                        draft_id: draft_id.into(),
                    },
                    window,
                    cx,
                );
            });
            assert!(window.has_active_dialog(cx));
            window.close_dialog_by_id(overlay, cx);
            assert!(!window.has_active_dialog(cx));
        }
        Interruption::ChangePayer => {
            dialog.update(cx, |dialog, _| dialog.pending = true);
            root.update(cx, |root, _| {
                root.send_forms
                    .get_mut(&key)
                    .unwrap()
                    .gas_payer
                    .selected_uuid = Some("account-2".into());
            });
            dialog.update(cx, |dialog, cx| {
                dialog.hardware_failed("Device disconnected".into(), window, cx);
                assert!(dialog.invalid);
            });
            assert!(window.has_active_dialog(cx));
        }
    }
}

#[gpui::test]
fn extension_send_releases_only_the_unstarted_review_between_credentials(
    cx: &mut gpui::TestAppContext,
) {
    with_wallet(cx, false, |root, cx, _| {
        // Each iteration must be able to create a fresh draft after dismissing the last.
        for event in [
            Interruption::Cancel,
            Interruption::ChangePayer,
            Interruption::SwitchNetwork,
        ] {
            let execution = GatewayDraftExecution::private("send".into());
            let prior_grant =
                (event == Interruption::Cancel).then(|| root.update(cx, |root, _| remember(root)));
            let (dialog, key, draft_id) = open_gateway_send(root, &execution, cx);
            cx.update(|window, cx| {
                approve_password(&dialog, &execution, window, cx);
                assert_eq!(grant_time(root.read(cx)), prior_grant);
                interrupt_gateway_send(event, root, &dialog, key, &draft_id, window, cx);
            });
            cx.run_until_parked();
            if event == Interruption::SwitchNetwork {
                assert!(!cx.update(WindowExt::has_active_dialog));
            }
            let progress = execution.snapshot();
            assert_eq!(progress.status, GatewayDraftStatus::Failed);
            let result = if event == Interruption::ChangePayer {
                GatewayPrivateDraftResult::Failed
            } else {
                GatewayPrivateDraftResult::Cancelled
            };
            assert_eq!(progress.private.unwrap().result, Some(result));
            assert!(!execution.has_review_approval());
            assert!(!execution.approve_review());
            assert!(!execution.start());
            cx.update(|window, cx| {
                if event != Interruption::SwitchNetwork {
                    complete_device(root, &dialog, window, cx);
                }
                root.update(cx, |root, cx| {
                    assert!(!root.send_forms.contains_key(&key));
                    assert_eq!(grant_time(root), prior_grant);
                    if prior_grant.is_some() {
                        assert!(root.valid_spend_authorization_password(cx).is_some());
                        root.clear_spend_authorization(cx);
                    }
                    root.apply_gateway_draft_command(
                        "peer",
                        GatewayDraftCommand::Dismiss { draft_id },
                        window,
                        cx,
                    );
                    assert!(root.gateway.drafts.borrow().views(root).is_empty());
                });
                window.close_all_dialogs(cx);
            });
        }
    });
}
