use super::*;

mod self_broadcast_finalization;

#[gpui::test]
fn pinned_form_keeps_its_pin_until_the_user_accepts_leaving_it(cx: &mut gpui::TestAppContext) {
    let path = std::env::temp_dir().join(format!(
        "pinned-private-form-{:032x}",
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
    let pin = wallet_ops::PublicBroadcasterInputPin {
        inputs: vec![wallet_ops::SelectedInputIdentity {
            tree: 0,
            position: 7,
        }],
        overridden: false,
    };
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.initialize_send_form(asset, window, cx);
            root.send_forms.get_mut(&key).unwrap().input_pin = Some(pin.clone());
            let amount = root.send_forms[&key].amount_input.clone();
            amount.update(cx, |input, cx| input.set_value("0.5", window, cx));
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            assert_eq!(root.send_forms[&key].input_pin, Some(pin.clone()));
            root.set_send_delivery_mode(key, DeliveryMode::ManualCalldata, window, cx);
            assert!(window.has_active_dialog(cx), "leaving the pin asks first");
            assert_eq!(
                root.send_forms[&key].delivery_mode,
                DeliveryMode::PublicBroadcaster
            );
        });
        // Cancel leaves the form as it was.
        window.close_all_dialogs(cx);
        root.update(cx, |root, cx| {
            assert_eq!(
                root.send_forms[&key].delivery_mode,
                DeliveryMode::PublicBroadcaster
            );
            assert_eq!(root.send_forms[&key].input_pin, Some(pin.clone()));
            root.set_send_delivery_mode(key, DeliveryMode::ManualCalldata, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.dispatch_action(gpui_component::dialog::Confirm { secondary: false });
    cx.run_until_parked();
    root.read_with(cx, |root, _| {
        let form = &root.send_forms[&key];
        assert_eq!(form.delivery_mode, DeliveryMode::ManualCalldata);
        assert_eq!(form.input_pin, None, "accepting the risk clears the pin");
    });
    cx.update(|window, _| window.remove_window());
    drop(host);
    drop(root);
    cx.run_until_parked();
    drop(entered);
    drop(runtime);
    std::fs::remove_dir_all(path).unwrap();
}

/// Picks a Ledger on a `kind` form, turns on sponsorship, which can't use it, then leaves
/// Self-broadcast and returns. The picker must show the signer the form now holds without a
/// balance refresh, which never succeeds here because chain 1 has no RPC endpoint.
fn returning_to_self_broadcast_shows_the_signer_it_selects(
    kind: DeliveryFormKind,
    cx: &mut gpui::TestAppContext,
) {
    fn set_mode(
        root: &mut WalletRoot,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        mode: DeliveryMode,
        window: &mut Window,
        cx: &mut Context<'_, WalletRoot>,
    ) {
        match kind {
            DeliveryFormKind::Send => root.set_send_delivery_mode(key, mode, window, cx),
            DeliveryFormKind::Unshield => root.set_unshield_delivery_mode(key, mode, window, cx),
        }
    }
    let path = std::env::temp_dir().join(format!(
        "self-broadcast-signer-{:032x}",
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
    macro_rules! form {
        ($root:expr, |$form:ident| $body:expr) => {
            match kind {
                DeliveryFormKind::Send => {
                    let $form = &$root.send_forms[&key];
                    $body
                }
                DeliveryFormKind::Unshield => {
                    let $form = &$root.unshield_forms[&key];
                    $body
                }
            }
        };
    }
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            // A Ledger, which sponsorship can't use, and an imported account, which it can.
            root.public_accounts.truncate(2);
            root.public_accounts[0].source = PublicAccountSource::HardwareDerived;
            root.public_accounts[1].source = PublicAccountSource::Imported;
            match kind {
                DeliveryFormKind::Send => root.initialize_send_form(asset, window, cx),
                DeliveryFormKind::Unshield => root.initialize_unshield_form(asset, window, cx),
            }
            set_mode(root, kind, key, DeliveryMode::SelfBroadcast, window, cx);
            root.set_self_broadcast_gas_payer(kind, key, Some(Arc::from("account-0")), window, cx);
            root.set_self_broadcast_funding_mode(
                kind,
                key,
                SelfBroadcastFundingMode::PrivateSponsorship,
                cx,
            );
            assert_eq!(
                form!(root, |form| form.self_broadcast_funding),
                SelfBroadcastFundingMode::PrivateSponsorship
            );
            set_mode(root, kind, key, DeliveryMode::PublicBroadcaster, window, cx);
            set_mode(root, kind, key, DeliveryMode::SelfBroadcast, window, cx);
            let (field, picker) = form!(root, |form| (
                form.gas_payer.selected_uuid.clone(),
                form.gas_payer.picker.read(cx).selected_value().cloned(),
            ));
            assert_eq!(field.as_deref(), Some("account-1"));
            assert_eq!(picker.as_deref(), Some("account-1"));
        });
    });
    // Start the sponsored-estimate debounce, a tokio timer, and let it fire before its runtime
    // shuts down.
    cx.run_until_parked();
    runtime.block_on(tokio::time::sleep(std::time::Duration::from_millis(250)));
    cx.run_until_parked();
    cx.update(|window, _| window.remove_window());
    drop(host);
    drop(root);
    cx.run_until_parked();
    drop(entered);
    drop(runtime);
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn returning_to_self_broadcast_shows_the_send_signer(cx: &mut gpui::TestAppContext) {
    returning_to_self_broadcast_shows_the_signer_it_selects(DeliveryFormKind::Send, cx);
}

#[gpui::test]
fn returning_to_self_broadcast_shows_the_unshield_signer(cx: &mut gpui::TestAppContext) {
    returning_to_self_broadcast_shows_the_signer_it_selects(DeliveryFormKind::Unshield, cx);
}

/// Clicks Generate, presses Enter in the amount and clicks the estimate Retry of a `kind` form
/// on a ready chain, and checks that each reaches that form's handler.
fn form_controls_reach_their_own_form(kind: DeliveryFormKind, cx: &mut gpui::TestAppContext) {
    let path = std::env::temp_dir().join(format!(
        "private-form-routing-{:032x}",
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
    root.update_in(cx, |root, window, cx| match kind {
        DeliveryFormKind::Send => root.open_send_form(asset, window, cx),
        DeliveryFormKind::Unshield => root.open_unshield_form(asset, window, cx),
    });
    assert_controls_reach_form(kind, key, &root, cx);
    assert_dialog_stays_put_on_estimate_failure(kind, key, &root, cx);
    assert_refresh_preserves_scroll(kind, key, &root, cx);
    assert_costlier_retry_is_reviewed(kind, key, &root, cx);

    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        session.stop().await.unwrap();
        sessions.shutdown().await;
    });
    drop((host, root, session, sessions));
    cx.run_until_parked();
    drop(entered);
    drop(runtime);
    std::fs::remove_dir_all(path).unwrap();
}

/// A tall estimate error should scroll within the form instead of pushing it up under the pointer.
fn assert_dialog_stays_put_on_estimate_failure(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    let draw_dialog = |cx: &mut gpui::VisualTestContext| {
        // The first frame measures overflow, the next shows or hides the hint.
        for _ in 0..2 {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        cx.debug_bounds("dialog-0").unwrap()
    };
    let before = draw_dialog(cx);
    assert!(cx.debug_bounds("scroll-for-more").is_none());
    root.update(cx, |root, cx| {
        let error = Some("Estimate failed\n".repeat(100).into());
        match kind {
            DeliveryFormKind::Send => root.send_forms.get_mut(&key).unwrap().error = error,
            DeliveryFormKind::Unshield => root.unshield_forms.get_mut(&key).unwrap().error = error,
        }
        cx.notify();
    });
    let after = draw_dialog(cx);
    assert!(after.size.height > before.size.height);
    // GPUI can round a fractional origin differently as the surface changes height.
    assert!((after.top() - before.top()).abs() <= px(1.0));

    assert!(cx.debug_bounds("scroll-for-more").is_some());
    cx.simulate_event(gpui::ScrollEvent {
        position: after.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-5_000.0))),
        ..Default::default()
    });
    draw_dialog(cx);
    assert!(cx.debug_bounds("scroll-for-more").is_none());
}

macro_rules! with_form {
    ($root:expr, $kind:expr, $key:expr, |$form:ident| $body:expr) => {
        match $kind {
            DeliveryFormKind::Send => {
                let $form = $root.send_forms.get_mut(&$key).unwrap();
                $body
            }
            DeliveryFormKind::Unshield => {
                let $form = $root.unshield_forms.get_mut(&$key).unwrap();
                $body
            }
        }
    };
}

/// A shorter loading card would clamp the scroll offset and push Submit down the screen.
fn assert_refresh_preserves_scroll(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    cx.simulate_resize(gpui::size(px(1000.), px(620.)));
    root.update_in(cx, |root, window, cx| {
        let recipient = match kind {
            DeliveryFormKind::Send => root
                .view_session
                .as_ref()
                .unwrap()
                .receive_address()
                .unwrap(),
            DeliveryFormKind::Unshield => Address::repeat_byte(0x33).to_string(),
        };
        seed_refresh_broadcasters(root, key);
        with_form!(root, kind, key, |form| {
            form.recipient_input
                .update(cx, |input, cx| input.set_value(recipient, window, cx));
            form.amount_input.update(cx, |input, cx| {
                input.set_value("0.0000000000000001", window, cx);
            });
            form.error = None;
            form.selected_fee_token = key.token;
            form.transaction_fee_breakdown_open = true;
            form.cost_estimate = Some(crate::root::tests::test_broadcaster_estimate(key.token));
        });
        cx.notify();
    });
    let draw = |cx: &mut gpui::VisualTestContext| {
        for _ in 0..2 {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        cx.debug_bounds(match kind {
            DeliveryFormKind::Send => "send-generate",
            DeliveryFormKind::Unshield => "unshield-generate",
        })
        .unwrap()
        .top()
    };
    draw(cx);
    let position = cx.debug_bounds("dialog-0").unwrap().center();
    cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-5_000.0))),
        ..Default::default()
    });
    let before = draw(cx);
    root.update(cx, |root, cx| {
        root.reroll_public_broadcaster_cost_estimate(kind, key, cx);
        with_form!(root, kind, key, |form| {
            assert!(form.estimating_cost);
            assert!(!broadcaster_estimate_allows_submission(
                form.cost_estimate.as_ref(),
                form.estimating_cost
            ));
        });
    });
    assert_eq!(draw(cx), before);
    assert_fee_editor_waits_for_random_refresh(kind, key, root, cx);
}

fn seed_refresh_broadcasters(root: &WalletRoot, key: UnshieldAssetKey) {
    const OTHER: &str = "0zk1qykzjxctynyz4z43pukckpv43jyzhyvy0ehrd5wuc54l5enqf9qfrrv7j6fe3z53la7enqphqvxys9aqyp9xx0km95ehqslx8apmu8l7anc7emau4tvsultrkvd";
    let mut other = crate::root::tests::fee_row(key.chain_id, key.token, "other");
    other.railgun_address = Arc::from(OTHER);
    other.fee = U256::from(20);
    let mut monitor = root.monitor_state.write();
    monitor.upsert_fee(crate::root::tests::fee_row(
        key.chain_id,
        key.token,
        "quote",
    ));
    monitor.upsert_fee(other);
}

/// The two rates make an independent Random pick in the editor unsafe. Even a click queued
/// before the pencil was disabled must wait for the refreshed broadcaster.
fn assert_fee_editor_waits_for_random_refresh(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    let open_editor = |cx: &mut gpui::VisualTestContext| {
        root.update_in(cx, |root, window, cx| {
            root.open_broadcaster_fee_editor(kind, key, None, window, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("apply-broadcaster-fee").is_some()
    };
    assert!(!open_editor(cx));
    root.update(cx, |root, cx| {
        let policy = root.public_broadcaster_fee_policy(false);
        let candidates = root.current_public_broadcaster_candidates(
            key.chain_id,
            key.token,
            false,
            false,
            false,
            policy,
        );
        let eligible = fee_policy_eligible_public_broadcasters(&candidates, policy);
        assert_eq!(eligible.len(), 2);
        assert_ne!(eligible[0].fee, eligible[1].fee);
        let mut refreshed = crate::root::tests::test_broadcaster_estimate(key.token);
        refreshed.broadcaster = eligible
            .into_iter()
            .find(|candidate| candidate.railgun_address != refreshed.broadcaster.railgun_address)
            .unwrap();
        with_form!(root, kind, key, |form| {
            assert!(form.finish_broadcaster_estimate(form.estimate_id));
            form.shown_broadcaster = Some(refreshed.broadcaster.railgun_address.clone());
            form.cost_estimate = Some(refreshed);
        });
        cx.notify();
    });
    assert!(open_editor(cx));
    cx.simulate_keystrokes("escape");
    assert_refused_retry_drops_preview(kind, key, root, cx);
}

/// The current-thread runtime stays parked while the progress dialog closes, so the retry
/// has claimed the form but cannot have returned its estimate.
fn assert_refused_retry_drops_preview(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    root.update_in(cx, |root, window, cx| {
        let (generation, estimate, recipient) = with_form!(root, kind, key, |form| (
            form.generation_id,
            form.cost_estimate.clone().unwrap(),
            form.recipient_input.read(cx).value().to_string(),
        ));
        let result = crate::root::tests::test_broadcaster_submission(
            &estimate,
            PublicBroadcasterResultKind::Failed {
                error: "Fee too low".into(),
            },
        );
        root.start_private_broadcaster_progress(
            kind,
            key,
            generation,
            "TEST".into(),
            None,
            recipient,
            Some(estimate),
            Duration::from_mins(2),
            cx,
        );
        root.finish_private_broadcaster_progress(
            kind,
            key,
            generation,
            TransactionGenerationStage::WaitingForBroadcasterResponse,
            result,
            cx,
        );
        root.show_private_broadcaster_progress_dialog(window, cx);
    });
    cx.simulate_resize(gpui::size(px(1000.), px(1100.)));
    click(cx, "progress-retry-custom-fee");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("3");
    click(cx, "apply-broadcaster-fee");
    root.update_in(cx, |root, window, cx| {
        assert!(
            root.private_broadcaster_progress
                .as_ref()
                .unwrap()
                .refusal_retry_pending
        );
        root.close_private_broadcaster_progress_dialog(window, cx);
        with_form!(root, kind, key, |form| {
            assert_eq!(form.custom_fee_amount, Some(U256::from(3)));
            assert!(form.estimating_cost);
            assert!(
                form.preview_estimate().is_none(),
                "old quote exposed as the custom payment"
            );
        });
    });
}

/// Draws the window and clicks the element with that debug selector.
fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let button = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(button.center(), gpui::Modifiers::none());
}

/// A remembered approval covers another submission only within the allowance over the fee the
/// form's last attempt was submitted with, also once the user dismissed the review for it.
fn assert_costlier_retry_is_reviewed(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    // An alert's text is in the accessibility tree, not in an element snapshot.
    cx.simulate_accessibility_activation();
    let dismiss_review = |cx: &mut gpui::VisualTestContext| {
        assert!(submission_opened_review(kind, key, root, cx));
        cx.update(|window, cx| {
            let review = window.debug_a11y_tree_json().unwrap();
            assert!(review.contains("rose from 4 raw units of"));
            assert!(review.contains("on the last attempt to 6 raw units of"));
            window.close_dialog(cx);
        });
    };
    continue_failed_attempt(kind, key, 6, root, cx);
    dismiss_review(cx);
    // What Submit and Enter call. No fee token is funded here, so Submit itself is disabled.
    root.update_in(cx, |root, window, cx| match kind {
        DeliveryFormKind::Send => root.generate_send_calldata_from_form(key, window, cx),
        DeliveryFormKind::Unshield => root.generate_unshield_calldata_from_form(key, window, cx),
    });
    dismiss_review(cx);
    continue_failed_attempt(kind, key, 5, root, cx);
    assert!(!submission_opened_review(kind, key, root, cx));
    assert_unconfirmed_payment_is_reviewed(kind, key, root, cx);
}

/// An earlier payment to the form's recipient that isn't confirmed needs a review despite a
/// remembered approval, unless the form's pin makes the next attempt conflict with it.
fn assert_unconfirmed_payment_is_reviewed(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    let note = |position| wallet_ops::SelectedInputIdentity { tree: 0, position };
    let submit = |cx: &mut gpui::VisualTestContext, pinned: &[u64]| {
        root.update_in(cx, |root, window, cx| {
            with_form!(root, kind, key, |form| {
                form.error = None;
                // The last attempt's fee, which needs no review of its own.
                form.cost_estimate = Some(quote(key.token, 4));
                form.input_pin = Some(wallet_ops::PublicBroadcasterInputPin {
                    inputs: pinned.iter().copied().map(note).collect(),
                    overridden: false,
                });
            });
            match kind {
                DeliveryFormKind::Send => root.generate_send_calldata_from_form(key, window, cx),
                DeliveryFormKind::Unshield => {
                    root.generate_unshield_calldata_from_form(key, window, cx);
                }
            }
        });
        submission_opened_review(kind, key, root, cx)
    };
    root.update(cx, |root, cx| {
        let recipient = with_form!(root, kind, key, |form| {
            form.recipient_input.read(cx).value().to_string()
        });
        journal_unconfirmed_payment(root, kind, key, &recipient, &[1, 2]);
    });

    assert!(!submit(cx, &[1]), "the next attempt spends note 1 too");
    assert!(
        submit(cx, &[1, 3]),
        "the next attempt may spend only note 3"
    );
    cx.update(|window, cx| {
        let review = window.debug_a11y_tree_json().unwrap();
        assert!(review.contains("the recipient could be paid twice"));
        window.close_dialog(cx);
    });
}

/// Journals a submitted payment of 5 to `recipient` that spends the notes at `positions`.
fn journal_unconfirmed_payment(
    root: &WalletRoot,
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    recipient: &str,
    positions: &[u64],
) {
    use wallet_ops::vault::{
        ActivityAsset, ActivityCounterparty, ActivityDirection, ActivityEntry, ActivityInput,
        ActivityJournal, ActivityKind, ActivityLeg, ActivityMatch, ActivityNetwork, ActivityOwner,
    };
    let view = root.selected_view_session().unwrap();
    let (kind, counterparty) = match kind {
        DeliveryFormKind::Send => (
            ActivityKind::PrivateSend,
            ActivityCounterparty::Private(recipient.to_owned()),
        ),
        DeliveryFormKind::Unshield => (
            ActivityKind::Unshield,
            ActivityCounterparty::Evm(recipient.parse().unwrap()),
        ),
    };
    let entry = ActivityEntry {
        owner: ActivityOwner::Wallet(view.wallet_id().to_owned()),
        legs: vec![ActivityLeg {
            asset: ActivityAsset::Token(key.token),
            amount: U256::from(5),
            direction: ActivityDirection::Out,
        }],
        counterparty: Some(counterparty),
        match_key: ActivityMatch::Inputs(
            positions
                .iter()
                .map(|&position| ActivityInput { tree: 0, position })
                .collect(),
        ),
        ..crate::root::tests::activity::entry(ActivityNetwork::Evm(key.chain_id), kind, 1)
    };
    ActivityJournal::new(root.vault_store.as_ref().unwrap().db(), Arc::clone(view))
        .unwrap()
        .append(&entry)
        .unwrap();
}

fn quote(token: Address, fee: u64) -> PublicBroadcasterCostEstimate {
    PublicBroadcasterCostEstimate {
        fee_amount: U256::from(fee),
        max_receiver_amount: U256::from(1_000),
        max_entered_amount: U256::from(1_000),
        ..crate::root::tests::test_broadcaster_estimate(token)
    }
}

/// Confirms "Continue anyway" on an attempt submitted with a fee of 4, over a form quote of
/// `fee`, with the spend approval remembered.
fn continue_failed_attempt(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    fee: u64,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    root.update_in(cx, |root, window, cx| {
        let _ = crate::root::spend_authorization::tests::remember_spend(
            root,
            "public list test password",
        );
        let generation = with_form!(root, kind, key, |form| {
            form.custom_fee_amount = None;
            form.estimating_cost = false;
            form.error = None;
            form.cost_estimate = Some(quote(key.token, fee));
            form.generation_id
        });
        root.start_private_broadcaster_progress(
            kind,
            key,
            generation,
            "TEST".into(),
            None,
            String::new(),
            Some(quote(key.token, 4)),
            Duration::from_mins(2),
            cx,
        );
        let stage = TransactionGenerationStage::SelectingPrivateNotes;
        let message = "Different notes".into();
        root.fail_private_broadcaster_progress(kind, key, generation, stage, message, true, cx);
        root.show_private_broadcaster_progress_dialog(window, cx);
    });
    click(cx, "progress-continue-despite-pin");
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        gpui_kit::test::TestWindowExt::click(window, "ok", cx);
    });
}

/// Whether the form's submission opened a review instead of going out.
fn submission_opened_review(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let reviewed = cx
        .debug_bounds("wallet-spend-auth-lifetime-select")
        .is_some();
    let error = root.update(cx, |root, _| {
        with_form!(root, kind, key, |form| form.error.clone())
    });
    // With no Waku client here, an approved submission gets no further than this error.
    let submitted = error.as_ref().is_some_and(|error| error.contains("Waku"));
    assert_ne!(reviewed, submitted, "{error:?}");
    reviewed
}

/// Starts chain 1's session against a closed RPC port and marks the chain ready, which enables
/// Generate.
fn start_ready_chain(
    root: &Entity<WalletRoot>,
    runtime: &tokio::runtime::Runtime,
    cx: &mut gpui::VisualTestContext,
) -> (
    Arc<wallet_ops::WalletSession>,
    wallet_ops::WalletSessionStore,
) {
    let rpc_url = reqwest::Url::parse("http://127.0.0.1:1").unwrap();
    let poi = wallet_ops::PoiReadSource::PoiProxy {
        rpc_url: rpc_url.clone().into(),
    };
    let (sessions, request, http) = root.read_with(cx, |root, _| {
        let mut chain = root.effective_chain_configs.get(1).unwrap().clone();
        chain.rpc_route = wallet_ops::RpcChainRoute::new(1, vec![rpc_url]);
        let private = chain.railgun.as_mut().unwrap();
        private.archive_rpc_url = None;
        private.sync.quick_sync_endpoint = None;
        private.sync.indexed_artifact_source = None;
        let sessions = wallet_ops::WalletSessionStore::from_db(
            root.vault_store.as_ref().unwrap().db(),
            poi.clone(),
        )
        .unwrap();
        let request = wallet_ops::ViewWalletChainSessionRequest {
            view_session: root.view_session.clone().unwrap(),
            wallet_scope_generation: 0,
            chain_id: 1,
            effective_chain: chain,
            sync_start_policy: wallet_ops::DesktopWalletSyncStartPolicy::ImportedHistoricalBackfill,
            init_block_number: Some(0),
            sync_to_block: Some(0),
            use_indexed_wallet_catch_up: false,
            poi_read_source: poi,
            rewind_wallet_cache: false,
            progress_tx: None,
        };
        (sessions, request, root.http.clone())
    });
    let session = Arc::new(
        runtime
            .block_on(sessions.start_view_wallet_session_immediate(request, &http))
            .unwrap(),
    );
    let observation = session.observation_rx.borrow().clone();
    root.update(cx, |root, _| {
        root.chain_states.insert(
            1,
            ChainUtxoState::Ready {
                snapshot: observation.snapshot,
                session: Arc::clone(&session),
                observer_token: root.wallet_sync_lifecycle.prepare_startup(1).observer_token,
                sync_tip: *session.sync_tip_rx.borrow(),
                poi_refreshing: false,
                ppoi_workflow_status: observation.ppoi_workflow_status,
            },
        );
    });
    (session, sessions)
}

/// Clicks Generate, presses Enter in the amount and clicks the estimate Retry of the open `kind`
/// form of `key`.
fn assert_controls_reach_form(
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
) {
    // Only the `kind` form exists, so a control routed to the other kind's handler finds no
    // form, changes nothing, and fails its assertion.
    let (generate, retry) = match kind {
        DeliveryFormKind::Send => ("send-generate", "send-estimate-retry"),
        DeliveryFormKind::Unshield => ("unshield-generate", "unshield-estimate-retry"),
    };
    let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
    let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let has_error = |cx: &mut gpui::VisualTestContext| {
        root.update(cx, |root, _| {
            with_form!(root, kind, key, |form| form.error.is_some())
        })
    };
    root.update(cx, |root, cx| {
        with_form!(root, kind, key, |form| form.delivery_mode =
            DeliveryMode::ManualCalldata);
        cx.notify();
    });
    cx.run_until_parked();
    draw(cx);
    // An empty recipient fails the spend draft with a form error, before any dialog.
    assert!(!has_error(cx));
    click(cx, generate);
    assert!(has_error(cx), "Generate reaches its form");

    root.update_in(cx, |root, window, cx| {
        let amount = with_form!(root, kind, key, |form| {
            form.error = None;
            form.amount_input.clone()
        });
        amount.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    });
    draw(cx);
    cx.simulate_keystrokes("enter");
    assert!(has_error(cx), "amount Enter reaches its form");

    root.update(cx, |root, cx| {
        with_form!(root, kind, key, |form| {
            form.delivery_mode = DeliveryMode::PublicBroadcaster;
            form.cost_estimate = None;
            form.cost_estimate_pending = false;
            form.estimating_cost = false;
            form.error = Some("stand-in".into());
        });
        cx.notify();
    });
    draw(cx);
    click(cx, retry);
    // Retry restarts the estimate, which clears the error. The blank amount then ends the
    // estimate at once, so its `estimate_id` is back at 0 and can't show the restart.
    assert!(!has_error(cx), "Retry reaches its form");
}

/// Self-broadcast's fee card names the gas price and opens its editor. Choosing Custom there
/// reaches the form, and Enter in a custom input doesn't submit it, though Submit does.
#[gpui_kit::test]
fn self_broadcast_gas_price_opens_from_the_fee_card(cx: &mut gpui::TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let path = std::env::temp_dir().join(format!(
        "self-broadcast-gas-price-{:032x}",
        rand::random::<u128>()
    ));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    cx.update(gpui_kit::init);
    let mut root = None;
    let (host, cx) = cx.add_window_view(|window, cx| {
        let wallet = crate::root::tests::public_accounts::fixture_root(&path, &runtime, window, cx);
        root = Some(wallet.clone());
        gpui_component::Root::new(wallet, window, cx)
    });
    let root = root.unwrap();
    let (session, sessions) = start_ready_chain(&root, &runtime, cx);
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
    let custom = SharedString::from(format!(
        "wallet-eip1559-gas-private-1-{}-send-custom",
        key.token
    ));
    let generate = delivery_element_id(key, DeliveryFormKind::Send, "generate");
    cx.simulate_resize(gpui::size(px(1000.), px(1100.)));
    root.update_in(cx, |root, window, cx| {
        root.open_send_form(asset, window, cx);
        let form = root.send_forms.get_mut(&key).unwrap();
        form.delivery_mode = DeliveryMode::SelfBroadcast;
        form.self_broadcast_funding = SelfBroadcastFundingMode::PublicBalance;
        form.gas_payer.selected_uuid = Some(Arc::from("account-0"));
        form.self_broadcast_gas_fee.quote = Some(wallet_ops::SelfBroadcastGasFeeQuote {
            observed_fee_model: None,
            rpc_gas_price: 1_000_000_000,
            current_base_fee_per_gas: Some(1_000_000_000),
            suggested_max_fee_per_gas: 2_000_000_000,
            suggested_max_priority_fee_per_gas: 1_000_000_000,
        });
        root.sync_self_broadcast_gas_payer_selects(cx);
        cx.notify();
    });
    cx.run_until_parked();
    let has_error = |cx: &mut gpui::VisualTestContext| {
        root.read_with(cx, |root, _| root.send_forms[&key].error.is_some())
    };
    let label = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.find("gas-price").label().map(str::to_owned)
        })
    };

    // No recipient yet: the card shows with its button, and Submit is enabled.
    assert_eq!(label(cx).as_deref(), Some("Gas price: Auto · 2 gwei"));
    cx.update(|window, _| assert_ne!(window.find(generate.clone()).disabled(), Some(true)));
    cx.update(|window, cx| window.click("gas-price", cx));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click(custom, cx);
    });
    cx.run_until_parked();
    root.read_with(cx, |root, _| {
        assert_eq!(
            root.send_forms[&key].self_broadcast_gas_fee.mode,
            Eip1559GasFeeMode::Custom
        );
    });
    assert_eq!(label(cx).as_deref(), Some("Gas price: Custom · 2 gwei"));

    // The custom values came from the quote and are valid, so only a submit could set an error.
    root.update_in(cx, |root, window, cx| {
        let input = root.send_forms[&key]
            .self_broadcast_gas_fee
            .max_fee_input
            .clone();
        input.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.update(gpui_kit::test::TestWindowExt::render_frame);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!has_error(cx), "Enter in the popover doesn't submit");
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click(generate, cx);
    });
    cx.run_until_parked();
    assert!(has_error(cx), "Submit reaches the form");

    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        session.stop().await.unwrap();
        sessions.shutdown().await;
    });
    drop((host, root, session, sessions));
    cx.run_until_parked();
    drop(entered);
    drop(runtime);
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn send_form_controls_reach_the_send_handlers(cx: &mut gpui::TestAppContext) {
    form_controls_reach_their_own_form(DeliveryFormKind::Send, cx);
}

#[gpui::test]
fn unshield_form_controls_reach_the_unshield_handlers(cx: &mut gpui::TestAppContext) {
    form_controls_reach_their_own_form(DeliveryFormKind::Unshield, cx);
}
