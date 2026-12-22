use super::*;
use crate::root::tests::{public_accounts::add_payer_wallet, wallet_view_root};

fn payer_test_asset() -> UnshieldAsset {
    UnshieldAsset {
        chain_id: 1,
        token: Address::repeat_byte(0x55),
        label: "TEST".into(),
        decimals: Some(18),
        total: U256::from(1_000),
        poi_verified_total: U256::from(1_000),
        max_batched: U256::from(1_000),
        icon_path: None,
    }
}

#[gpui::test]
fn sole_external_signer_defaults_per_form_and_narrowing_invalidates_credit(
    cx: &mut gpui::TestAppContext,
) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    root.update_in(cx, |root, window, cx| {
        let (_, external) = add_payer_wallet(root);
        crate::root::tests::public_accounts::use_offline_payer_chain(root);
        let mut local = std::mem::take(&mut root.public_accounts);
        let asset = payer_test_asset();
        let key = UnshieldAssetKey::from_asset(&asset);
        root.open_unshield_form(asset.clone(), window, cx);
        let kind = DeliveryFormKind::Unshield;
        // Keep the test focused on the payer read, without a separate gas quote request.
        root.unshield_forms
            .get_mut(&key)
            .unwrap()
            .self_broadcast_gas_fee
            .refreshing = true;
        root.set_unshield_delivery_mode(key, DeliveryMode::SelfBroadcast, window, cx);
        assert_eq!(
            root.unshield_forms[&key].delivery_mode,
            DeliveryMode::SelfBroadcast
        );
        assert!(root.form_gas_payer_account(kind, key).is_none());
        root.set_payer_scope(kind, key, true, cx);
        assert_eq!(root.form_gas_payer_account(kind, key), Some(&external));
        root.set_payer_scope(kind, key, false, cx);
        assert!(
            root.unshield_forms[&key]
                .self_broadcast_gas_payer_uuid
                .is_none()
        );
        root.set_payer_scope(kind, key, true, cx);
        local.truncate(2);
        root.public_accounts = local;
        root.sync_self_broadcast_gas_payer_selects(cx);
        assert_eq!(root.form_gas_payer_account(kind, key), Some(&external));
        narrow_to_multiple_locals(root, key, cx);
        narrow_to_sole_local(root, key, &external.public_account_uuid, window, cx);
        root.set_payer_scope(kind, key, true, cx);
        assert!(
            !root
                .payer_balance_refresh(1, &external.public_account_uuid)
                .refreshing
        );
        root.public_accounts.clear();
        root.sync_self_broadcast_gas_payer_selects(cx);
        assert_eq!(root.form_gas_payer_account(kind, key), Some(&external));
        assert!(
            root.payer_balance_refresh(1, &external.public_account_uuid)
                .refreshing
        );
        root.initialize_send_form(asset, window, cx);
        assert!(!root.send_forms[&key].include_other_wallets);
        assert!(
            root.send_forms[&key]
                .self_broadcast_gas_payer_uuid
                .is_none()
        );
    });
    crate::root::tests::public_accounts::drain_payer_estimates(&runtime, cx);
}

fn narrow_to_multiple_locals(
    root: &mut WalletRoot,
    key: UnshieldAssetKey,
    cx: &mut Context<'_, WalletRoot>,
) {
    let kind = DeliveryFormKind::Unshield;
    let form = root.unshield_forms.get_mut(&key).unwrap();
    form.sponsored_funding_estimate = Some(SponsoredFundingEstimateState::PublicBalanceUnavailable);
    let estimate = form.sponsored_estimate_id;
    root.set_payer_scope(kind, key, false, cx);
    let form = &root.unshield_forms[&key];
    assert!(form.self_broadcast_gas_payer_uuid.is_none());
    assert!(form.sponsored_funding_estimate.is_none());
    assert_ne!(form.sponsored_estimate_id, estimate);
}

fn narrow_to_sole_local(
    root: &mut WalletRoot,
    key: UnshieldAssetKey,
    external_id: &str,
    window: &Window,
    cx: &mut Context<'_, WalletRoot>,
) {
    let kind = DeliveryFormKind::Unshield;
    root.public_accounts.truncate(1);
    root.sync_self_broadcast_gas_payer_selects(cx);
    root.unshield_forms.get_mut(&key).unwrap().error = Some("Local payer failed".into());
    root.set_payer_scope(kind, key, true, cx);
    assert_eq!(
        root.form_gas_payer_account(kind, key),
        root.public_accounts.first()
    );
    assert!(root.unshield_forms[&key].error.is_some());
    root.set_self_broadcast_gas_payer(kind, key, Some(Arc::from(external_id)), window, cx);
    root.unshield_forms.get_mut(&key).unwrap().error = Some("External payer failed".into());
    root.set_payer_scope(kind, key, false, cx);
    assert!(root.unshield_forms[&key].error.is_none());
    assert_eq!(
        root.form_gas_payer_account(kind, key),
        root.public_accounts.first()
    );
}

fn signer(owner: Option<&str>, id: &str, address: u8) -> PublicAccountMetadata {
    PublicAccountMetadata {
        public_account_uuid: id.to_owned(),
        address: Address::repeat_byte(address),
        label: Some(id.to_owned()),
        source: PublicAccountSource::Imported,
        scope: owner.map_or(PublicAccountScope::Global, |owner| {
            PublicAccountScope::PrivateWallet {
                wallet_uuid: owner.to_owned(),
            }
        }),
        derivation_index: None,
        hardware_descriptor: None,
        status: PublicAccountStatus::Active,
        display_order: 0,
    }
}

#[test]
fn device_only_wallet_can_open_self_broadcast_but_cannot_pay_for_unwrap() {
    let mut device = signer(Some("A"), "ledger", 1);
    device.source = PublicAccountSource::HardwareDerived;
    let local = [device];
    let (_, selected) = PayerChoices::build(&local, &[], 1, false, None, false, None);
    assert!(selected.is_some());
    let (choices, selected) = PayerChoices::build(
        &local,
        &[],
        1,
        false,
        Some(WalletSource::LedgerDerived),
        false,
        selected.as_ref(),
    );
    assert!(choices.available());
    assert!(choices.signer_note().is_some());
    assert!(!choices.has_eligible_payer());
    assert!(selected.is_none());
}

#[test]
fn random_uses_the_full_distinct_population_before_search_and_funding_exclusions() {
    let local = [signer(Some("A"), "selected", 1), signer(None, "global", 2)];
    let other = [
        signer(Some("B"), "duplicate", 1),
        signer(Some("B"), "empty", 3),
        signer(Some("B"), "unknown", 4),
        signer(Some("C"), "third", 5),
    ];
    let (duplicate_only, _) = PayerChoices::build(&local, &other[..1], 1, false, None, false, None);
    assert!(!duplicate_only.can_expand);
    let (expanded, selected) = PayerChoices::build(&local, &other, 1, false, None, true, None);
    assert!(selected.is_none());
    let candidates = |sponsored| {
        expanded
            .accounts
            .iter()
            .filter(|account| {
                is_random_payer_candidate(account, Some("selected"), sponsored, |id| id == "empty")
            })
            .map(|account| account.public_account_uuid.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(candidates(false), ["global", "unknown", "third"]);
    assert_eq!(candidates(true), ["global", "empty", "unknown", "third"]);
}

#[gpui::test]
fn narrowing_scope_clears_the_previous_signers_submission(cx: &mut gpui::TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    root.update_in(cx, |root, window, cx| {
        let (_, external) = add_payer_wallet(root);
        crate::root::tests::public_accounts::use_offline_payer_chain(root);
        root.public_accounts.truncate(1);
        let asset = payer_test_asset();
        let key = UnshieldAssetKey::from_asset(&asset);
        let select_external =
            |root: &mut WalletRoot, kind, window: &Window, cx: &mut Context<'_, WalletRoot>| {
                root.set_payer_scope(kind, key, true, cx);
                root.set_self_broadcast_gas_payer(
                    kind,
                    key,
                    Some(Arc::from(external.public_account_uuid.as_str())),
                    window,
                    cx,
                );
                assert_eq!(root.form_gas_payer_account(kind, key), Some(&external));
            };
        let mut result = crate::root::tests::test_self_broadcast_result(false);
        result
            .public_account_uuid
            .clone_from(&external.public_account_uuid);
        result.gas_payer = external.address;

        let kind = DeliveryFormKind::Send;
        root.initialize_send_form(asset.clone(), window, cx);
        root.send_forms.get_mut(&key).unwrap().delivery_mode = DeliveryMode::SelfBroadcast;
        select_external(root, kind, window, cx);
        root.send_forms.get_mut(&key).unwrap().result =
            Some(SendResult::SelfBroadcast(Box::new(result.clone())));
        root.sync_self_broadcast_gas_payer_selects(cx);
        assert!(send_form_submitted(&root.send_forms[&key]));
        root.set_payer_scope(kind, key, false, cx);
        assert_eq!(
            root.form_gas_payer_account(kind, key),
            root.public_accounts.first()
        );
        assert!(root.send_forms[&key].result.is_none());

        let kind = DeliveryFormKind::Unshield;
        root.initialize_unshield_form(asset, window, cx);
        root.unshield_forms.get_mut(&key).unwrap().delivery_mode = DeliveryMode::SelfBroadcast;
        select_external(root, kind, window, cx);
        root.unshield_forms.get_mut(&key).unwrap().result =
            Some(UnshieldResult::SelfBroadcast(Box::new(result)));
        assert!(unshield_form_submitted(&root.unshield_forms[&key]));
        root.set_payer_scope(kind, key, false, cx);
        assert_eq!(
            root.form_gas_payer_account(kind, key),
            root.public_accounts.first()
        );
        assert!(root.unshield_forms[&key].result.is_none());
    });
    crate::root::tests::public_accounts::drain_payer_estimates(&runtime, cx);
}
