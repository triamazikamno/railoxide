use super::*;
use crate::root::private_swap::{
    PublicSwapCheck, PublicSwapKey, model::SwapIdentity, public_progress::PublicSwapAction,
};
use wallet_ops::{
    PublicSwapProgress,
    vault::{PublicSwapObservations, SwapBridgeHandoff, SwapBridgeOutcome, SwapObservation},
};

const UNCHANGED: PublicSwapProgress = PublicSwapProgress {
    changed: false,
    finished: false,
    permit_used_up: false,
    destination_balance: None,
    refresh_public_balances: false,
};

fn handoff() -> SwapBridgeHandoff {
    SwapBridgeHandoff {
        observation: SwapObservation {
            block: alloy::eips::BlockNumHash::new(20, B256::ZERO),
            transaction_hash: Some(B256::ZERO),
        },
        deposit_id: Some(U256::ONE),
    }
}

fn order(submission: &str, handed_off: bool) -> ExecutorRecord {
    let observed = PublicSwapObservations {
        bridge_handoff: handed_off.then(handoff),
        ..Default::default()
    };
    let mut record =
        serde_json::to_value(model::tests::public_presentation_record(true, &observed)).unwrap();
    let order =
        &mut record["swap_uses"][0]["role"]["PublicSourceDestination"]["swap"]["path"]["Order"];
    let mut uid = [0_u8; 56];
    uid[52..].copy_from_slice(&u32::MAX.to_be_bytes());
    order["uid"] = serde_json::json!(alloy::hex::encode_prefixed(uid));
    order["submission_status"] = serde_json::json!(submission);
    serde_json::from_value(record).unwrap()
}

fn install(view: &mut PrivateSwapsView, chain: u64) -> PublicSwapKey {
    let record = order("Pending", false);
    let key = (chain, record.operation(), record.swap_uses()[0].id());
    view.public_records = vec![(chain, record)];
    view.public_tracking.stub = Some(Vec::new());
    key
}

fn check(
    view: &mut PrivateSwapsView,
    key: PublicSwapKey,
    window: &mut Window,
    cx: &mut Context<'_, PrivateSwapsView>,
) {
    view.perform_public_swap_action(
        SwapIdentity {
            operation: key.1,
            swap_use: key.2,
        },
        PublicSwapAction::CheckStatus,
        window,
        cx,
    );
}

fn finish(
    view: &mut PrivateSwapsView,
    key: PublicSwapKey,
    manual: bool,
    result: Result<PublicSwapProgress, &'static str>,
    window: &Window,
    cx: &mut Context<'_, PrivateSwapsView>,
) {
    let calls = view.public_tracking.stub.as_mut().unwrap();
    assert_eq!(calls.len(), 1);
    let (explicit, session) = calls.pop().unwrap();
    assert_eq!(explicit, manual);
    view.finish_public_tracking(
        key,
        1,
        explicit,
        &session,
        result.map_err(String::from),
        window,
        cx,
    );
}

#[gpui::test]
fn public_check_waits_for_one_poll_and_only_manual_success_sets_the_time(cx: &mut TestAppContext) {
    with_swap_view(cx, |_, swaps, _, _, _, cx| {
        swaps.update_in(cx, |view, window, cx| {
            let key = install(view, 1);
            view.track_public_swap_request(key, u64::MAX, true, window, cx);
            assert!(matches!(view.public_check(key), Some(PublicSwapCheck::Failed(reason)) if reason.contains("source network")));
            assert!(view.public_tracking.in_flight.is_empty());
            let failure = Err("Couldn't check this swap. Try again.");
            for poll in [Ok(UNCHANGED), failure] {
                view.track_public_swap_request(key, 1, false, window, cx);
                check(view, key, window, cx);
                check(view, key, window, cx);
                assert!(matches!(
                    view.public_check(key),
                    Some(PublicSwapCheck::Checking)
                ));
                finish(view, key, false, poll, window, cx);
                assert!(matches!(
                    view.public_check(key),
                    Some(PublicSwapCheck::Checking)
                ));
                assert!(!view.public_tracking_warning(key));
                check(view, key, window, cx);
                view.track_public_swap_request(key, 1, false, window, cx);
                finish(view, key, true, Ok(UNCHANGED), window, cx);
                assert!(!view.public_tracking.in_flight.contains(&key));
                assert!(view.public_tracking_failures.is_empty());
                assert!(matches!(view.public_check(key), Some(PublicSwapCheck::Checked(_))));
            }
            for retry in [true, false] {
                for _ in 0..3 {
                    view.track_public_swap_request(key, 1, false, window, cx);
                    finish(view, key, false, failure, window, cx);
                }
                assert!(view.public_tracking_warning(key));
                if retry {
                    check(view, key, window, cx);
                    finish(view, key, true, Ok(UNCHANGED), window, cx);
                    assert!(view.public_tracking_failures.is_empty());
                }
            }
            check(view, key, window, cx);
            finish(view, key, true, failure, window, cx);
            assert_eq!(view.public_tracking_failures[&(key.1, key.2)], 3);
            assert!(!view.public_tracking_warning(key));
            view.track_public_swap_request(key, 1, false, window, cx);
            finish(view, key, false, Ok(UNCHANGED), window, cx);
            assert!(view.public_tracking_failures.is_empty());
            assert!(matches!(
                view.public_check(key),
                Some(PublicSwapCheck::Failed(_))
            ));
            assert!(view.error.is_none());
            check(view, key, window, cx);
            finish(view, key, true, Ok(UNCHANGED), window, cx);
            assert!(matches!(
                view.public_check(key),
                Some(PublicSwapCheck::Checked(_))
            ));
        });
    });
}

#[gpui::test]
fn public_check_reconciles_loaded_stages_and_drops_late_results(cx: &mut TestAppContext) {
    with_swap_view(cx, |root, swaps, _, _, _, cx| {
        let key = swaps.update_in(cx, |view, window, cx| {
            let key = install(view, 1);
            check(view, key, window, cx);
            finish(view, key, true, Ok(UNCHANGED), window, cx);
            let Some(&PublicSwapCheck::Checked(prior)) = view.public_check(key) else {
                panic!("no completion time")
            };
            let other = (1, key.1, SwapUseId::random().unwrap());
            assert!(view.public_check(other).is_none());
            view.track_public_swap_request(key, 1, false, window, cx);
            check(view, key, window, cx);
            view.public_records.clear();
            finish(view, key, false, Ok(UNCHANGED), window, cx);
            assert!(
                matches!(view.public_check(key), Some(PublicSwapCheck::Checked(at)) if *at == prior)
            );
            assert!(view.public_tracking.stub.as_ref().unwrap().is_empty());

            for manual in [false, true] {
                view.public_records = vec![(1, order("Pending", false))];
                if !manual {
                    view.track_public_swap_request(key, 1, false, window, cx);
                }
                check(view, key, window, cx);
                view.public_records = vec![(1, order("Accepted", false))];
                view.refresh_public_swap_records(cx);
                assert!(view.public_check(key).is_none());
                view.public_records = vec![(1, order("Accepted", true))];
                finish(view, key, manual, Ok(UNCHANGED), window, cx);
                assert!(view.public_check(key).is_none());
                assert!(view.public_tracking.stub.as_ref().unwrap().is_empty());
            }
            view.track_public_swap_request(key, 1, false, window, cx);
            check(view, key, window, cx);
            key
        });
        let (_, session) = swaps.update(cx, |view, _| {
            view.public_tracking.stub.as_mut().unwrap().pop().unwrap()
        });
        root.update(cx, WalletRoot::clear_private_swaps);
        swaps.update_in(cx, |view, window, cx| {
            assert!(view.public_check(key).is_none());
            view.finish_public_tracking(key, 1, false, &session, Ok(UNCHANGED), window, cx);
            assert!(view.public_check(key).is_none());
            assert!(view.public_tracking.in_flight.is_empty());
        });
    });
}

#[gpui::test]
fn public_check_keeps_a_verified_held_amount_after_feedback_is_cleared(cx: &mut TestAppContext) {
    use alloy::eips::BlockNumHash;

    with_swap_view(cx, |_, swaps, _, _, _, cx| {
        swaps.update_in(cx, |view, window, cx| {
            let key = install(view, 1);
            check(view, key, window, cx);
            view.public_records = vec![(1, order("Accepted", false))];
            view.refresh_public_swap_records(cx);
            assert!(view.public_check(key).is_none());

            let held = PublicSwapObservations {
                bridge_handoff: Some(handoff()),
                bridge_outcome: Some(SwapBridgeOutcome::HeldOnDestination {
                    block: BlockNumHash::new(25, B256::ZERO),
                    transaction_hash: B256::ZERO,
                    amount: U256::from(100),
                }),
                ..Default::default()
            };
            view.public_records = vec![(1, model::tests::public_presentation_record(true, &held))];
            let progress = PublicSwapProgress {
                destination_balance: Some((U256::from(90), BlockNumHash::new(26, B256::ZERO))),
                ..UNCHANGED
            };
            finish(view, key, true, Ok(progress), window, cx);
            assert!(view.public_check(key).is_none());
            let record = &view.public_records[0].1;
            let claimed = &record.swap_uses()[0];
            assert_eq!(
                model::public_held_remaining(
                    claimed,
                    view.public_destination_balance(record, claimed)
                ),
                Some(U256::from(90))
            );
        });
    });
}

#[gpui::test]
fn public_check_loads_idle_destination_and_explains_retry(cx: &mut TestAppContext) {
    let stubs = SwapStubs::start();
    with_swap_view(cx, |root, swaps, _, _, _, cx| {
        root.update(cx, |root, _| {
            enable_stub_chain(root, &stubs, 137);
            root.chain_states.insert(137, ChainUtxoState::Idle);
        });
        swaps.update_in(cx, |view, window, cx| {
            let key = install(view, 137);
            view.public_tracking.stub = None;
            let identity = SwapIdentity { operation: key.1, swap_use: key.2 };
            view.show_view(SwapDialogView::PublicDetail(identity), window, cx);
            check(view, key, window, cx);
            assert!(matches!(view.public_check(key), Some(PublicSwapCheck::Failed(reason)) if reason.contains("isn't loaded") && reason.contains(&network_name(137))));
            assert!(view.public_tracking.in_flight.is_empty());
            view.refresh_public_swap_records(cx);
            assert!(view.public_swap_record(identity).is_none());
        });
        root.read_with(cx, |root, _| {
            assert!(matches!(
                root.chain_states.get(&137),
                Some(ChainUtxoState::Loading { .. })
            ));
            assert_eq!(root.last_evm_chain, 1);
        });
        cx.simulate_accessibility_activation();
        let detail = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.debug_a11y_tree_json().unwrap()
            })
        };
        assert!(detail(cx).contains(&format!("{} is still loading", network_name(137))));
        root.update(cx, |root, _| {
            root.chain_states.insert(
                137,
                ChainUtxoState::Error {
                    message: "private details".into(),
                    no_endpoint: false,
                    start_block: None,
                    ppoi_workflow_status: wallet_ops::WalletPpoiWorkflowStatus::default(),
                },
            );
        });
        let failed = detail(cx);
        assert!(failed.contains(&format!("{} couldn't sync", network_name(137))));
        assert!(!failed.contains("private details"));
    });
}

#[gpui::test]
fn public_check_accepts_syncing_owner_and_discards_replaced_session(cx: &mut TestAppContext) {
    let stubs = SwapStubs::start();
    with_swap_view_and_store(
        cx,
        Some(stubs.rpc()),
        |root, swaps, _, _, runtime, store, cx| {
            root.update(cx, |root, _| enable_stub_chain(root, &stubs, 137));
            let polygon = start_polygon_session(root, &stubs, runtime, store, cx);
            root.update(cx, |root, _| resume_polygon_sync(root));
            for manual in [true, false] {
                let key = swaps.update_in(cx, |view, window, cx| {
                    let key = install(view, 137);
                    if !manual {
                        view.track_public_swap_request(key, 1, false, window, cx);
                    }
                    check(view, key, window, cx);
                    assert!(matches!(
                        view.public_check(key),
                        Some(PublicSwapCheck::Checking)
                    ));
                    key
                });
                // Keep an owner available, but replace the session the worker captured.
                let replace = |root: &mut WalletRoot, replacement| {
                    let Some(ChainUtxoState::Syncing { session, .. }) =
                        root.chain_states.get_mut(&137)
                    else {
                        panic!("syncing fixture")
                    };
                    std::mem::replace(session, replacement)
                };
                let previous = root.update(cx, |root, _| {
                    let replacement = root.chain_states[&1].synced_session().unwrap().clone();
                    replace(root, replacement)
                });
                swaps.update_in(cx, |view, window, cx| {
                    finish(view, key, manual, Ok(UNCHANGED), window, cx);
                    let Some(PublicSwapCheck::Failed(reason)) = view.public_check(key) else {
                        panic!("expected a session error");
                    };
                    assert!(reason.contains("session changed"));
                    assert!(view.public_tracking.in_flight.is_empty());
                    assert!(view.public_tracking.stub.as_ref().unwrap().is_empty());
                });
                root.update(cx, |root, _| {
                    replace(root, previous);
                });
            }
            runtime.block_on(polygon.stop()).unwrap();
        },
    );
}
