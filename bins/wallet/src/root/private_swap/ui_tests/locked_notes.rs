use super::*;
use crate::root::locked_notes::LockedNotesView;
use crate::root::utxo::{BlockedShieldRefundFunding, BlockedShieldRefundFundingState};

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
            let operation = reserve_in_recorded_setup(root, cx, &held);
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

            let dialog_view = std::rc::Rc::new(std::cell::OnceCell::new());
            let _observe = cx.update(|_, cx| {
                let dialog_view = dialog_view.clone();
                cx.observe_new::<LockedNotesView>(move |_, _, cx| {
                    let _ = dialog_view.set(cx.entity().downgrade());
                })
            });
            // Review takes focus and opens the dialog above the form.
            click(cx, "unshield-review-locked-notes");
            assert!(
                cx.debug_bounds("locked-notes-release").is_some(),
                "the dialog lists the lock"
            );
            let finish = |result, cx: &mut gpui::VisualTestContext| {
                cx.update(|_, cx| {
                    LockedNotesView::finish_check(
                        dialog_view.get().unwrap(),
                        &root.downgrade(),
                        operation,
                        Ok(result),
                        cx,
                    );
                });
                draw(cx);
            };
            let unchanged = || session.note_locks().unwrap().executor().first().cloned();
            finish(Ok(unchanged()), cx);
            assert!(cx.debug_bounds("locked-notes-checked").is_some());
            finish(Err(eyre::eyre!("read failed")), cx);
            assert!(cx.debug_bounds("locked-notes-error").is_some());
            assert!(cx.debug_bounds("locked-notes-checked").is_none());
            finish(Ok(unchanged()), cx);
            assert!(cx.debug_bounds("locked-notes-error").is_none());
            assert!(cx.debug_bounds("locked-notes-checked").is_some());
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
            finish(Ok(None), cx);
            assert!(cx.debug_bounds("locked-notes-checked").is_none());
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

/// Gives the session's executor owner one 5,000,000 wei note of Polygon's wrapped native token
/// and returns it.
fn hold_wrapped_native_note(
    root: &Entity<WalletRoot>,
    session: &WalletSession,
    cx: &gpui::VisualTestContext,
) -> [(Address, U256, B256, wallet_ops::UtxoPpoiState); 1] {
    let wrapped = root.read_with(cx, |root, _| {
        let chain = root.effective_chain_configs.get(137).unwrap();
        chain.wrapped_native_token.unwrap()
    });
    let held = [(
        wrapped,
        U256::from(5_000_000),
        B256::repeat_byte(6),
        wallet_ops::UtxoPpoiState::Valid,
    )];
    session
        .executor_owner()
        .unwrap()
        .swap_notes_for_tests(&held);
    held
}

/// Makes a blocked Shield on Polygon eligible for a refund whose checked gas is short of its
/// estimate, and returns its UTXO.
fn blocked_shield_short_of_refund_gas(
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) -> wallet_ops::BlockedShieldRescueUtxoId {
    let utxo_id = wallet_ops::BlockedShieldRescueUtxoId {
        tree: 0,
        position: 1,
        commitment: B256::repeat_byte(7),
        blinded_commitment: B256::repeat_byte(8),
    };
    root.update(cx, |root, _| {
        root.selected_network = crate::root::SelectedNetwork::Evm(137);
        root.last_evm_chain = 137;
        root.blocked_shield_rescue_rows.insert(
            utxo_id,
            crate::root::BlockedShieldRescueRowState::from_info(
                wallet_ops::BlockedShieldRescueInfo {
                    eligible: true,
                    disabled_reason: None,
                    origin_address: Some(Address::repeat_byte(0x11).to_checksum(None)),
                    public_account_uuid: None,
                    public_account_label: None,
                },
            ),
        );
        // No balance against a 1,000,000 wei estimate: the target is 1,500,000 wei.
        root.blocked_shield_refund_gas.insert(
            utxo_id,
            crate::root::BlockedShieldRefundGasState::Checked(
                crate::root::utxo::BlockedShieldRefundGasCheck {
                    readiness: wallet_ops::BlockedShieldRefundGasReadiness {
                        balance: U256::ZERO,
                        estimate: U256::from(1_000_000),
                        quote: wallet_ops::SelfBroadcastGasFeeQuote {
                            observed_fee_model: None,
                            rpc_gas_price: 1,
                            current_base_fee_per_gas: None,
                            suggested_max_fee_per_gas: 1,
                            suggested_max_priority_fee_per_gas: 1,
                        },
                    },
                    checked_at: std::time::SystemTime::UNIX_EPOCH,
                },
            ),
        );
    });
    utxo_id
}

/// Reserves the `held` note for a new stealth-account operation on Polygon, through a recorded
/// setup that spends it.
fn reserve_in_recorded_setup(
    root: &Entity<WalletRoot>,
    cx: &gpui::VisualTestContext,
    held: &[(Address, U256, B256, wallet_ops::UtxoPpoiState)],
) -> ExecutorOperationId {
    let (db, view, delegate) = root.read_with(cx, |root, _| {
        let chain = root.effective_chain_configs.get(137).unwrap();
        (
            root.vault_store.as_ref().unwrap().db(),
            root.view_session.clone().unwrap(),
            chain.accepted_executor_profile().unwrap().delegate(),
        )
    });
    let executors = ExecutorStore::new(db, view, 137).unwrap();
    let operation = ExecutorOperationId::random().unwrap();
    executors
        .reserve(
            operation,
            delegate,
            None,
            &[wallet_ops::ExecutorAsset::Erc20(held[0].0)],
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
        ExecutorOwner::swap_note_identities_for_tests(held),
    );
    operation
}

/// A blocked Shield's refund is funded by Unshield only from wrapped native notes that no
/// executor operation reserves. The one note that covers the target offers Unshield until a
/// stealth-account operation's recorded setup reserves it.
#[gpui::test]
fn refund_funding_offers_no_unshield_from_a_reserved_note(cx: &mut TestAppContext) {
    let stubs = SwapStubs::start();
    with_swap_view_and_store(
        cx,
        Some(stubs.rpc()),
        |root, _, _, _, runtime, store, cx| {
            root.update(cx, |root, _| enable_stub_chain(root, &stubs, 137));
            let session = start_polygon_session(root, &stubs, runtime, store, cx);
            let held = hold_wrapped_native_note(root, &session, cx);
            let utxo_id = blocked_shield_short_of_refund_gas(root, cx);
            let unshield_offered = |cx: &mut gpui::VisualTestContext| {
                root.read_with(cx, |root, _| {
                    matches!(
                        root.blocked_shield_refund_funding(utxo_id),
                        Some(BlockedShieldRefundFunding::Unshield { .. })
                    )
                })
            };
            assert!(
                unshield_offered(cx),
                "the unreserved note covers the target"
            );
            reserve_in_recorded_setup(root, cx, &held);
            assert!(
                !unshield_offered(cx),
                "a note an operation reserves can't fund the refund"
            );
            runtime.block_on(session.stop()).unwrap();
        },
    );
}

/// A press on a blocked Shield refund's funding offer that the Gas step drew before the offer
/// changed opens nothing and shows the new offer.
#[gpui::test]
fn refund_funding_press_on_a_stale_offer_shows_the_new_offer(cx: &mut TestAppContext) {
    let stubs = SwapStubs::start();
    with_swap_view_and_store(
        cx,
        Some(stubs.rpc()),
        |root, _, _, _, runtime, store, cx| {
            root.update(cx, |root, _| enable_stub_chain(root, &stubs, 137));
            let session = start_polygon_session(root, &stubs, runtime, store, cx);
            hold_wrapped_native_note(root, &session, cx);
            let utxo_id = blocked_shield_short_of_refund_gas(root, cx);

            // The step last drew a swap that reuses stealth account #38, and the offer is
            // Unshield by the press. The press shows Unshield and opens no form.
            let drawn = BlockedShieldRefundFunding::Swap {
                target: U256::from(1_500_000),
                reuse: Some((ExecutorOperationId::random().unwrap(), 38)),
            };
            let forms = root.update(cx, |root, _| {
                root.blocked_shield_refund_funding_options.insert(
                    utxo_id,
                    BlockedShieldRefundFundingState {
                        funding: drawn,
                        failure: None,
                    },
                );
                root.unshield_forms.len()
            });
            cx.update(|window, cx| {
                root.update(cx, |root, cx| {
                    root.open_blocked_shield_refund_funding(utxo_id, drawn, window, cx);
                });
            });
            draw(cx);
            let (stored, hint, forms_after) = root.read_with(cx, |root, cx| {
                (
                    root.blocked_shield_refund_funding_options
                        .get(&utxo_id)
                        .copied(),
                    root.blocked_shield_refund_dialog_steps(utxo_id, cx)
                        .gas
                        .and_then(|step| step.hint)
                        .unwrap_or_default(),
                    root.unshield_forms.len(),
                )
            });
            assert!(
                matches!(
                    stored,
                    Some(BlockedShieldRefundFundingState {
                        funding: BlockedShieldRefundFunding::Unshield { .. },
                        failure: None,
                    })
                ),
                "the press must keep the new offer and try no form"
            );
            assert_eq!(forms_after, forms, "the press must open no form");
            assert!(
                !hint.contains("#38"),
                "the step must drop the old offer's account: {hint}"
            );
            runtime.block_on(session.stop()).unwrap();
        },
    );
}
