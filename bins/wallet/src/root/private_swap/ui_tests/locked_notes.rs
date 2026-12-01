use super::*;

fn draw(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    draw(cx);
}

/// A stealth-account operation on Polygon whose issued payload reserves the wallet's one USDT
/// note puts the locked-notes line on an Unshield of USDT. Releasing the lock from its Review
/// removes the line and re-checks the form's estimates without touching the amount, and
/// closing the dialog moves focus from Review to the amount input.
#[gpui::test]
fn releasing_a_lock_from_unshield_review_clears_the_line(cx: &mut TestAppContext) {
    let stubs = SwapStubs::start();
    with_swap_view_and_store(
        cx,
        Some(stubs.rpc()),
        |root, _, _, _, runtime, store, cx| {
            root.update(cx, |root, _| enable_stub_chain(root, &stubs, 137));
            let session = start_polygon_session(root, &stubs, runtime, store, cx);
            let held = [(
                STUB_POLYGON_USDT,
                U256::from(5_000_000),
                B256::repeat_byte(6),
                wallet_ops::UtxoPpoiState::Valid,
            )];
            session
                .executor_owner()
                .unwrap()
                .swap_notes_for_tests(&held);
            let (db, view, delegate) = root.read_with(cx, |root, _| {
                (
                    root.vault_store.as_ref().unwrap().db(),
                    root.view_session.clone().unwrap(),
                    root.effective_chain_configs
                        .get(137)
                        .unwrap()
                        .accepted_executor_profile()
                        .unwrap()
                        .delegate(),
                )
            });
            let executors = ExecutorStore::new(db, view, 137).unwrap();
            let operation = ExecutorOperationId::random().unwrap();
            executors
                .reserve(
                    operation,
                    delegate,
                    None,
                    &[wallet_ops::ExecutorAsset::Erc20(STUB_POLYGON_USDT)],
                )
                .unwrap();
            executors
                .bind_address(operation, Address::repeat_byte(3))
                .unwrap();
            record_setup(
                &executors,
                operation,
                delegate,
                B256::repeat_byte(4),
                ExecutorOwner::swap_note_identities_for_tests(&held),
            );
            let asset = crate::root::UnshieldAsset {
                chain_id: 137,
                token: STUB_POLYGON_USDT,
                label: "USDT".into(),
                decimals: Some(6),
                total: U256::from(5_000_000),
                poi_verified_total: U256::from(5_000_000),
                max_batched: U256::from(5_000_000),
                icon_path: None,
            };
            let key = crate::root::UnshieldAssetKey::from_asset(&asset);
            let amount = root.update_in(cx, |root, window, cx| {
                root.selected_network = crate::root::SelectedNetwork::Evm(137);
                root.last_evm_chain = 137;
                root.sync_utxo_table(cx);
                root.open_unshield_form(asset, window, cx);
                let amount = root.unshield_forms[&key].amount_input.clone();
                amount.update(cx, |input, cx| input.set_value("1", window, cx));
                amount
            });
            draw(cx);
            assert!(cx.debug_bounds("unshield-review-locked-notes").is_some());

            // Review takes focus and opens the dialog above the form.
            click(cx, "unshield-review-locked-notes");
            assert!(
                cx.debug_bounds("locked-notes-release").is_some(),
                "the dialog lists the lock"
            );
            click(cx, "locked-notes-release");
            let estimates = |cx: &mut gpui::VisualTestContext| {
                root.read_with(cx, |root, _| {
                    let form = &root.unshield_forms[&key];
                    (form.estimate_id, form.sponsored_estimate_id)
                })
            };
            let before = estimates(cx);
            click(cx, "locked-notes-confirm-release");
            assert!(cx.debug_bounds("unshield-review-locked-notes").is_none());
            assert_ne!(estimates(cx), before, "the form estimates again");

            // A click on the backdrop closes the locked notes dialog only.
            let dialog = cx
                .debug_bounds("dialog-1")
                .expect("the locked notes dialog");
            cx.simulate_click(
                gpui::point(dialog.origin.x * 0.5, dialog.center().y),
                gpui::Modifiers::none(),
            );
            draw(cx);
            assert!(cx.debug_bounds("dialog-1").is_none());
            assert!(cx.debug_bounds("dialog-0").is_some(), "the form stays open");
            cx.update(|window, cx| {
                let amount = amount.read(cx);
                assert_eq!(
                    amount.value().to_string(),
                    "1",
                    "the release keeps the amount"
                );
                assert!(amount.focus_handle(cx).is_focused(window));
            });
            runtime.block_on(session.stop()).unwrap();
        },
    );
}
