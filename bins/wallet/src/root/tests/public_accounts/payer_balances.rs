use super::balances_and_shortcuts::finish_offline_reads;
use super::*;

fn open_payer_send(
    root: &mut WalletRoot,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) -> UnshieldAssetKey {
    let asset = UnshieldAsset {
        chain_id: 1,
        token: Address::repeat_byte(0x55),
        label: "TEST".into(),
        decimals: Some(18),
        total: U256::from(1_000),
        poi_verified_total: U256::from(1_000),
        max_batched: U256::from(1_000),
        icon_path: None,
    };
    let key = UnshieldAssetKey::from_asset(&asset);
    root.open_send_form(asset, window, cx);
    root.send_forms.get_mut(&key).unwrap().delivery_mode = DeliveryMode::SelfBroadcast;
    key
}

fn open_cross_wallet_payer(
    root: &mut WalletRoot,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) -> (UnshieldAssetKey, DesktopViewSession, PublicAccountMetadata) {
    let (view, payer) = add_payer_wallet(root);
    crate::root::tests::public_accounts::use_offline_payer_chain(root);
    root.publish_gateway_desktop_state();
    let key = open_payer_send(root, window, cx);
    assert!(root.self_broadcast_tracking_context(1, &payer).is_err());
    let form = root.send_forms.get_mut(&key).unwrap();
    form.gas_payer.include_other_wallets = true;
    form.self_broadcast_funding =
        crate::root::private_action::SelfBroadcastFundingMode::PrivateSponsorship;
    root.sync_self_broadcast_gas_payer_selects(cx);
    root.send_forms
        .get_mut(&key)
        .unwrap()
        .gas_payer
        .selected_uuid = Some(Arc::from(payer.public_account_uuid.as_str()));
    (key, view, payer)
}

fn check_payer_refresh(
    root: &mut WalletRoot,
    key: UnshieldAssetKey,
    payer: &PublicAccountMetadata,
    cx: &mut Context<'_, WalletRoot>,
) -> PublicBalanceSnapshot {
    let id = payer.public_account_uuid.as_str();
    let local = root.current_public_balance_scope(1).unwrap();
    let local_snapshot = root.public_balance_snapshot.clone().unwrap();
    let (scope, cache) = root.activate_payer_balance(1, payer).unwrap();
    let ticket = cache.begin_refresh(&scope, [id]).unwrap();
    assert!(root.payer_balance_refresh(1, id).refreshing);
    assert!(root.public_refreshing_accounts().is_empty());
    assert!(!root.payer_balance_zero(1, id));
    assert_eq!(
        root.sponsored_signer_credit(DeliveryFormKind::Send, key),
        Some((payer.address, U256::ZERO))
    );
    let estimate = root.send_forms[&key].sponsored_estimate_id;
    let credit = U256::from(42);
    let mut row = observed_native_balance(payer);
    row.balances[0].amount = PublicBalanceAmount::Available(credit);
    let mut snapshot = PublicBalanceSnapshot {
        chain_id: 1,
        refreshed_at: SystemTime::now(),
        accounts: vec![row],
    };
    root.apply_public_balance_refresh_result(ticket, Ok(Ok(snapshot.clone())), None, cx);
    assert_ne!(root.send_forms[&key].sponsored_estimate_id, estimate);
    assert_eq!(
        root.payer_balance_refresh(1, id).row.unwrap().account,
        *payer
    );
    assert_eq!(
        root.payer_balance_snapshot(1, id).unwrap().accounts.len(),
        1
    );
    assert_eq!(
        root.sponsored_signer_credit(DeliveryFormKind::Send, key),
        Some((payer.address, credit))
    );
    let ticket = cache.begin_refresh(&scope, [id]).unwrap();
    snapshot.accounts[0].balances[0].amount = PublicBalanceAmount::Available(U256::ZERO);
    root.apply_public_balance_refresh_result(ticket, Ok(Ok(snapshot.clone())), None, cx);
    assert!(root.payer_balance_zero(1, id));
    assert!(root.public_balance_cache.is_current_scope(&local));
    assert!(Arc::ptr_eq(
        &local_snapshot,
        root.public_balance_snapshot.as_ref().unwrap()
    ));
    assert!(
        root.gateway_public_view()
            .balances
            .iter()
            .all(|row| row.account_uuid != id)
    );

    snapshot
}

#[gpui::test]
fn cross_wallet_payer_refresh_is_isolated_and_fenced_by_form_and_owner(cx: &mut TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut wallet = None;
    let (_host, cx) = cx.add_window_view(|window, cx| {
        let root = fixture_root(path.path(), &runtime, window, cx);
        wallet = Some(root.clone());
        Root::new(root, window, cx)
    });
    let root = wallet.unwrap();
    root.update_in(cx, |root, window, cx| {
        let (key, view, payer) = open_cross_wallet_payer(root, window, cx);
        let snapshot = check_payer_refresh(root, key, &payer, cx);
        let id = payer.public_account_uuid.as_str();
        let (scope, cache) = root.activate_payer_balance(1, &payer).unwrap();
        // A route change fences both delayed follow-ups and results already in flight.
        let old = cache.begin_refresh(&scope, [id]).unwrap();
        root.http = wallet_ops::build_http_client(None).unwrap();
        root.publish_gateway_desktop_state();
        assert!(!cache.is_current_refresh(&old));
        let (scope, cache) = root.activate_payer_balance(1, &payer).unwrap();
        root.apply_public_balance_refresh_result(old, Ok(Ok(snapshot.clone())), None, cx);
        assert!(root.payer_balance_snapshot(1, id).is_none());
        let late = cache.begin_refresh(&scope, [id]).unwrap();
        cache.invalidate_account(&scope, &payer, true, None);
        let asset = root.send_forms[&key].asset.clone();
        root.close_send_form(key, cx);
        assert!(!cache.is_current_scope(&scope));
        assert!(!cache.finish_refresh(late, Some(snapshot.clone())).accepted);
        assert!(root.queued_payer_refreshes().is_empty());

        root.open_send_form(asset, window, cx);
        root.send_forms
            .get_mut(&key)
            .unwrap()
            .gas_payer
            .include_other_wallets = true;
        root.sync_self_broadcast_gas_payer_selects(cx);
        let (scope, cache) = root.activate_payer_balance(1, &payer).unwrap();
        let late = cache.begin_refresh(&scope, [id]).unwrap();
        cache.invalidate_account(&scope, &payer, false, Some(12));
        root.vault_store
            .as_ref()
            .unwrap()
            .deactivate_derived_public_account(&view, id)
            .unwrap();
        root.sync_self_broadcast_gas_payer_selects(cx);
        assert!(!cache.is_current_scope(&scope));
        assert!(root.self_broadcast_tracking_context(1, &payer).is_err());
        assert!(!cache.finish_refresh(late, Some(snapshot)).accepted);
        assert!(root.queued_payer_refreshes().is_empty());
    });
    crate::root::tests::public_accounts::drain_payer_estimates(&runtime, cx);
}

// Inclusion can queue both caches in one transaction tracker wakeup.
fn queue_both_balances(
    root: &WalletRoot,
    payer: &PublicAccountMetadata,
    cx: &Context<'_, WalletRoot>,
) {
    let local = root.current_public_balance_scope(1).unwrap();
    root.public_balance_cache
        .invalidate_account(&local, &root.public_accounts[0], false, Some(12));
    let (scope, cache) = root.activate_payer_balance(1, payer).unwrap();
    cache.invalidate_account(&scope, payer, false, Some(12));
    root.run_queued_public_balance_refreshes(cx);
}

#[gpui::test]
fn same_chain_balance_reads_wait_across_wallets(cx: &mut TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    let (_, _, payer) = root.update_in(cx, open_cross_wallet_payer);
    let id = payer.public_account_uuid.as_str();
    let schedule = |is_payer: bool, cx: &mut gpui::VisualTestContext| {
        root.update(cx, |root, cx| {
            if is_payer {
                root.schedule_payer_balance_refresh(1, id, None, cx);
            } else {
                root.schedule_account_public_balance_refresh(1, ["account-0"], None, cx);
            }
        });
        cx.run_until_parked();
    };
    for payer_first in [Some(false), Some(true), None] {
        if let Some(first) = payer_first {
            schedule(first, cx);
            schedule(!first, cx);
        } else {
            root.update(cx, |root, cx| queue_both_balances(root, &payer, cx));
            cx.run_until_parked();
        }
        // Tokio hasn't run the first read yet, whatever time GPUI has allowed.
        cx.executor().advance_clock(Duration::from_secs(4));
        cx.run_until_parked();
        let refreshing = || {
            root.read_with(cx, |root, _| {
                (
                    root.payer_balance_refresh(1, id).refreshing,
                    root.public_refreshing_accounts().contains("account-0"),
                )
            })
        };
        assert_eq!(refreshing(), (true, true));
        finish_offline_reads(&runtime, cx);
        cx.executor().advance_clock(Duration::from_millis(499));
        cx.run_until_parked();
        finish_offline_reads(&runtime, cx);
        let (payer_waiting, local_waiting) = refreshing();
        assert_ne!(
            payer_waiting, local_waiting,
            "only one read should finish for {payer_first:?}"
        );
        if let Some(first) = payer_first {
            assert_eq!(local_waiting, first);
        }
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        finish_offline_reads(&runtime, cx);
        assert_eq!(refreshing(), (false, false));
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn settings_shortcut_retires_the_covered_forms_payer_reads(cx: &mut TestAppContext) {
    use ui::dialog::WalletDialogExt as _;

    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    let (scope, cache, payer) = root.update_in(cx, |root, window, cx| {
        let (_, _, payer) = open_cross_wallet_payer(root, window, cx);
        let (scope, cache) = root.activate_payer_balance(1, &payer).unwrap();
        cache.invalidate_account(&scope, &payer, false, Some(12));
        window.open_wallet_dialog(cx, |dialog, _, _| dialog.title("Review"));
        (scope, cache, payer)
    });
    cx.run_until_parked();
    root.update_in(cx, |root, window, cx| {
        root.reconcile_payer_balances();
        assert!(cache.is_current_scope(&scope));
        root.open_settings_from_shortcut(window, cx);
    });
    cx.run_until_parked();
    assert!(!cache.is_current_scope(&scope));
    root.read_with(cx, |root, _| {
        assert!(root.queued_payer_refreshes().is_empty());
        assert!(root.activate_payer_balance(1, &payer).is_none());
    });
    crate::root::tests::public_accounts::drain_payer_estimates(&runtime, cx);
}

#[gpui::test]
fn deleting_an_account_after_settings_dismisses_send_does_not_refresh_its_neighbour(
    cx: &mut TestAppContext,
) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    let imported = root.update_in(cx, |root, window, cx| {
        use_offline_payer_chain(root);
        root.ui_state.public_auto_refresh = false;
        let imported = root
            .vault_store
            .as_ref()
            .unwrap()
            .import_public_account(
                TRON_TEST_PASSWORD,
                root.view_session.as_ref().unwrap(),
                TRON_TEST_KEY,
                None,
                false,
            )
            .unwrap();
        root.reload_public_accounts(window, cx);
        let key = open_payer_send(root, window, cx);
        let form = &root.send_forms[&key];
        assert_eq!(form.gas_payer.choices.accounts.len(), 2);
        assert!(form.gas_payer.selected_uuid.is_none());
        imported
    });
    cx.run_until_parked();
    root.update_in(cx, |root, window, cx| {
        root.open_settings_from_shortcut(window, cx);
    });
    cx.run_until_parked();
    root.update_in(cx, |root, window, cx| {
        root.open_wallets_activity(cx);
        root.select_wallet_tab(WalletTab::Public, cx);
        assert!(root.public_refreshing_accounts().is_empty());
        root.delete_public_account(&imported.public_account_uuid, window, cx);
    });
    public_list::confirm_scoped_deletion(cx, &format!("{:#x}", imported.address));
    root.read_with(cx, |root, _| {
        assert_eq!(root.public_accounts.len(), 1);
        assert!(root.public_refreshing_accounts().is_empty());
    });
    drain_payer_estimates(&runtime, cx);
}
