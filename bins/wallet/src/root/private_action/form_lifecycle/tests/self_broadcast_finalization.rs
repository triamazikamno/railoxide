use super::*;

/// The progress dialog follows the executor owner only while it is open: a reopen after the
/// payload resolved shows it confirmed at once, an open dialog changes from finalizing to
/// confirmed, and closing a finished result clears the progress with its watch.
#[gpui::test]
fn open_self_broadcast_progress_follows_its_payload_finalization(cx: &mut gpui::TestAppContext) {
    let path = std::env::temp_dir().join(format!(
        "self-broadcast-finalization-{:032x}",
        rand::random::<u128>()
    ));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut root = None;
    let (host, cx) = cx.add_window_view(|window, cx| {
        let wallet = crate::root::tests::public_accounts::fixture_root(&path, &runtime, window, cx);
        root = Some(wallet.clone());
        gpui_component::Root::new(wallet, window, cx)
    });
    let root = root.unwrap();
    let (session, sessions) = start_ready_chain(&root, &runtime, cx);
    let owner = session
        .executor_owner()
        .expect("a ready chain has an executor owner");

    // Hidden while the receipt arrives, the progress follows nothing. View status after the
    // payload resolved shows it confirmed with no further owner change.
    let identity = finish_executor_self_broadcast(&root, &owner, 1, false, cx);
    assert!(!watching(&root, cx));
    owner.resolve_payload_for_tests(identity).unwrap();
    cx.run_until_parked();
    assert_eq!(execution(&root, cx), "finalizing");
    root.update_in(cx, |root, window, cx| {
        root.show_private_broadcaster_progress_dialog(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(execution(&root, cx), "confirmed");
    close(&root, cx);

    // A receipt that arrives with the dialog open is followed until the owner resolves it.
    let identity = finish_executor_self_broadcast(&root, &owner, 2, true, cx);
    assert_eq!(execution(&root, cx), "finalizing");
    owner.resolve_payload_for_tests(identity).unwrap();
    cx.run_until_parked();
    assert_eq!(execution(&root, cx), "confirmed");
    close(&root, cx);

    // Closing a finished result while it is finalizing clears the progress and its watch.
    finish_executor_self_broadcast(&root, &owner, 3, true, cx);
    assert!(watching(&root, cx));
    close(&root, cx);
    root.read_with(cx, |root, _| {
        assert!(root.private_broadcaster_progress.is_none());
    });

    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        session.stop().await.unwrap();
        sessions.shutdown().await;
    });
    drop((host, root, session, sessions, owner));
    cx.run_until_parked();
    drop(entered);
    drop(runtime);
    std::fs::remove_dir_all(path).unwrap();
}

/// Starts generation `generation`'s plain self-broadcast Send on chain 1, opens its dialog when
/// `open`, and finishes it on a successful receipt of a new pending payload of `owner`, whose
/// identity it returns.
fn finish_executor_self_broadcast(
    root: &Entity<WalletRoot>,
    owner: &wallet_ops::ExecutorOwner,
    generation: u64,
    open: bool,
    cx: &mut gpui::VisualTestContext,
) -> wallet_ops::ExecutorTransactionIdentity {
    let identity = owner.issue_payload_for_tests().unwrap();
    let key = UnshieldAssetKey::new(1, Address::repeat_byte(0x55));
    let result = wallet_ops::DesktopSelfBroadcastResult {
        chain_id: 1,
        public_account_uuid: "public-account".to_owned(),
        gas_payer: Address::repeat_byte(0x22),
        gas_limit: 21_000,
        rpc_gas_price: 1,
        max_fee_per_gas: 2,
        max_priority_fee_per_gas: 1,
        estimated_native_gas_cost: U256::from(21_000),
        live_native_balance: U256::from(42_000),
        tx: wallet_ops::SelfBroadcastTxOutcome::Receipt(wallet_ops::SelfBroadcastReceipt {
            receipt: wallet_ops::TxReceiptOutput {
                tx_hash: "0xabc".to_owned(),
                status: true,
                block_number: 10,
                gas_used: 21_000,
                contract_address: None,
            },
            executor: Some(wallet_ops::SelfBroadcastExecution {
                identity,
                state: wallet_ops::vault::ExecutorPayloadState::Pending,
            }),
        }),
        attempts: Vec::new(),
        native_top_up: None,
    };
    root.update_in(cx, |root, window, cx| {
        root.start_private_self_broadcast_progress(
            DeliveryFormKind::Send,
            key,
            generation,
            "WETH".to_owned(),
            None,
            "0zk".to_owned(),
            None,
            "Public account".to_owned(),
            false,
            None,
            None,
        );
        if open {
            root.show_private_broadcaster_progress_dialog(window, cx);
        }
        root.finish_private_self_broadcast_progress(
            DeliveryFormKind::Send,
            key,
            generation,
            wallet_ops::TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
            result,
            cx,
        );
    });
    cx.run_until_parked();
    identity
}

/// The progress's Execution row.
fn execution(root: &Entity<WalletRoot>, cx: &gpui::VisualTestContext) -> String {
    root.read_with(cx, |root, _| {
        crate::root::private_broadcaster::self_broadcast_progress_context_rows(
            root.private_broadcaster_progress
                .as_ref()
                .expect("progress"),
        )
        .into_iter()
        .find(|row| row.label == "Execution")
        .expect("Execution row")
        .value
    })
}

/// Whether the progress holds a finalization watch.
fn watching(root: &Entity<WalletRoot>, cx: &gpui::VisualTestContext) -> bool {
    root.read_with(cx, |root, _| {
        root.private_broadcaster_progress
            .as_ref()
            .expect("progress")
            .finalization_watch
            .is_some()
    })
}

/// Closes the progress dialog as its Close button does.
fn close(root: &Entity<WalletRoot>, cx: &mut gpui::VisualTestContext) {
    root.update_in(cx, |root, window, cx| {
        root.close_private_broadcaster_progress_dialog(window, cx);
    });
}

fn queue_unshield_payer_refresh(
    root: &mut WalletRoot,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) -> UnshieldAssetKey {
    use crate::root::tests::public_accounts;

    let (_, payer) = public_accounts::add_payer_wallet(root);
    public_accounts::use_offline_payer_chain(root);
    root.publish_gateway_desktop_state();
    let asset = UnshieldAsset {
        chain_id: 1,
        token: Address::repeat_byte(0x55),
        label: "WETH".into(),
        decimals: Some(18),
        total: U256::from(1_000),
        poi_verified_total: U256::from(1_000),
        max_batched: U256::from(1_000),
        icon_path: None,
    };
    let key = UnshieldAssetKey::from_asset(&asset);
    root.open_unshield_form(asset, window, cx);
    let form = root.unshield_forms.get_mut(&key).unwrap();
    form.delivery_mode = DeliveryMode::SelfBroadcast;
    form.gas_payer.include_other_wallets = true;
    form.unwrap = true;
    form.gas_payer.selected_uuid = Some(Arc::from(payer.public_account_uuid.as_str()));
    root.sync_payer_choices(DeliveryFormKind::Unshield, key, cx);
    let (scope, cache) = root.activate_payer_balance(1, &payer).unwrap();
    cache.invalidate_account(&scope, &payer, false, Some(12));
    key
}

#[gpui::test]
fn viewing_stealth_account_after_revert_retires_payer_reads(cx: &mut gpui::TestAppContext) {
    use crate::root::tests::{test_self_broadcast_result, wallet_view_root};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    let (session, sessions) = start_ready_chain(&root, &runtime, cx);
    let kind = DeliveryFormKind::Unshield;
    let key = root.update_in(cx, |root, window, cx| {
        let key = queue_unshield_payer_refresh(root, window, cx);
        root.start_private_self_broadcast_progress(
            kind,
            key,
            1,
            "WETH".into(),
            None,
            "0xabc".into(),
            None,
            "Payer".into(),
            false,
            None,
            None,
        );
        let operation = wallet_ops::vault::ExecutorOperationId::random().unwrap();
        let target = crate::root::stealth_accounts::StealthAccountTarget::new(&session, operation);
        root.private_broadcaster_progress
            .as_mut()
            .unwrap()
            .stealth_account = Some(target);
        root.finish_private_self_broadcast_progress(
            kind,
            key,
            1,
            wallet_ops::TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
            test_self_broadcast_result(false),
            cx,
        );
        root.show_private_broadcaster_progress_dialog(window, cx);
        key
    });
    cx.run_until_parked();
    let position = cx.update(|window, cx| {
        window.render_frame(cx);
        window
            .find_by_label("View stealth account")
            .bounds()
            .center()
    });
    cx.simulate_click(position, gpui::Modifiers::none());
    cx.run_until_parked();
    root.read_with(cx, |root, _| {
        assert!(!root.unshield_forms.contains_key(&key));
        assert!(root.balance_reads.payers.borrow().is_empty());
        assert!(root.queued_payer_refreshes().is_empty());
    });
    runtime.block_on(async {
        session.stop().await.unwrap();
        sessions.shutdown().await;
    });
    crate::root::tests::public_accounts::drain_payer_estimates(&runtime, cx);
}
