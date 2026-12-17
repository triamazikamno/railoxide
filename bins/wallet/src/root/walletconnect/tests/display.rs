use super::fixtures::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

#[test]
fn request_dialog_nav_reports_position_and_edges() {
    let mut pending_requests = BTreeMap::new();
    pending_requests.insert(
        "session-topic:1".to_owned(),
        test_walletconnect_request("session-topic:1", None),
    );
    pending_requests.insert(
        "session-topic:2".to_owned(),
        test_walletconnect_request("session-topic:2", None),
    );
    pending_requests.insert(
        "session-topic:3".to_owned(),
        test_walletconnect_request("session-topic:3", None),
    );

    assert_eq!(
        walletconnect_request_dialog_nav(&pending_requests, "session-topic:1"),
        Some(WalletConnectRequestDialogNav {
            index: 1,
            total: 3,
            previous_key: None,
            next_key: Some("session-topic:2".to_owned()),
        })
    );
    assert_eq!(
        walletconnect_request_dialog_nav(&pending_requests, "session-topic:2"),
        Some(WalletConnectRequestDialogNav {
            index: 2,
            total: 3,
            previous_key: Some("session-topic:1".to_owned()),
            next_key: Some("session-topic:3".to_owned()),
        })
    );
    assert_eq!(
        walletconnect_request_dialog_nav(&pending_requests, "session-topic:3"),
        Some(WalletConnectRequestDialogNav {
            index: 3,
            total: 3,
            previous_key: Some("session-topic:2".to_owned()),
            next_key: None,
        })
    );
}

#[test]
fn request_dialog_nav_returns_none_for_missing_request() {
    let mut pending_requests = BTreeMap::new();
    pending_requests.insert(
        "session-topic:1".to_owned(),
        test_walletconnect_request("session-topic:1", None),
    );

    assert_eq!(
        walletconnect_request_dialog_nav(&pending_requests, "session-topic:missing"),
        None
    );
}

#[test]
fn approved_chain_display_items_use_known_chain_names_and_icons() {
    let mut session = test_walletconnect_session("chain-display-topic");
    session
        .approved_namespaces
        .get_mut("eip155")
        .expect("eip155 namespace")
        .chains = vec![
        "eip155:42161".to_owned(),
        "eip155:1".to_owned(),
        "eip155:42161".to_owned(),
        "eip155:56".to_owned(),
    ];

    let items = approved_chain_display_items(&session);
    let labels = items
        .iter()
        .map(|item| item.label.as_str())
        .collect::<Vec<_>>();

    assert_eq!(labels, vec!["Arbitrum", "BSC", "Ethereum"]);
    assert!(items.iter().all(|item| item.icon_path.is_some()));
    assert!(labels.iter().all(|label| !label.contains("eip155")));
}

#[test]
fn approved_chain_display_items_fall_back_to_raw_unknown_chain() {
    let mut session = test_walletconnect_session("unknown-chain-display-topic");
    session
        .approved_namespaces
        .get_mut("eip155")
        .expect("eip155 namespace")
        .chains = vec!["eip155:31337".to_owned()];

    let items = approved_chain_display_items(&session);

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "eip155:31337");
    assert_eq!(items[0].icon_path, None);
}

#[test]
fn format_unix_seconds_uses_local_datetime() {
    let formatted = format_unix_seconds(1_700_000_000);

    assert_ne!(formatted, "1700000000");
    assert!(formatted.contains('-'));
    assert!(formatted.contains(':'));
}

#[test]
fn request_expiry_status_is_missing_bounded_and_expired() {
    assert_eq!(
        walletconnect_request_expiry_status(None, 100),
        WalletConnectRequestExpiryStatus::Missing
    );
    assert_eq!(
        walletconnect_request_expiry_status(Some(125), 100),
        WalletConnectRequestExpiryStatus::Remaining(25)
    );
    assert_eq!(
        walletconnect_request_expiry_status(Some(100), 101),
        WalletConnectRequestExpiryStatus::Expired
    );
    assert_eq!(
        walletconnect_request_expiry_status(Some(0), u64::MAX),
        WalletConnectRequestExpiryStatus::Expired
    );
    assert!(walletconnect_request_approval_admitted(None, u64::MAX));
    assert!(!walletconnect_request_approval_admitted(Some(100), 100));
}

#[test]
fn request_disclosures_are_isolated_and_pruned_when_requests_disappear() {
    let mut states = BTreeMap::from([
        (
            "session-topic:1".to_owned(),
            WalletConnectRequestDisclosureState::default(),
        ),
        (
            "session-topic:2".to_owned(),
            WalletConnectRequestDisclosureState::default(),
        ),
    ]);
    toggle_request_disclosure_state(
        states.get_mut("session-topic:1").expect("first state"),
        WalletConnectRequestDisclosure::TransactionDetails,
    );
    toggle_request_disclosure_state(
        states.get_mut("session-topic:1").expect("first state"),
        WalletConnectRequestDisclosure::NetworkFee,
    );
    toggle_request_disclosure_state(
        states.get_mut("session-topic:2").expect("second state"),
        WalletConnectRequestDisclosure::RawRequest,
    );

    assert!(states["session-topic:1"].transaction_details_open);
    assert!(states["session-topic:1"].network_fee_open);
    assert!(!states["session-topic:1"].raw_request_open);
    assert!(!states["session-topic:2"].transaction_details_open);
    assert!(!states["session-topic:2"].network_fee_open);
    assert!(states["session-topic:2"].raw_request_open);

    let replacement = states.insert(
        "session-topic:1".to_owned(),
        WalletConnectRequestDisclosureState::default(),
    );
    assert!(replacement.is_some());
    assert!(!states["session-topic:1"].network_fee_open);
    assert!(!states["session-topic:1"].transaction_details_open);
    assert!(!states["session-topic:1"].raw_request_open);

    let mut pending = BTreeMap::new();
    pending.insert(
        "session-topic:1".to_owned(),
        test_walletconnect_request("session-topic:1", None),
    );
    prune_request_disclosure_states(&mut states, &pending);
    assert_eq!(states.len(), 1);
    assert!(states.contains_key("session-topic:1"));
}

#[test]
fn raw_request_text_escapes_bidi_controls_and_round_trips() {
    let value = serde_json::json!({ "message": "Pay 1\u{202e}00\u{61c} USDC", "path": "a\\b" });

    let text = walletconnect_raw_request_text(&value);

    assert!(!text.contains(['\u{202e}', '\u{61c}']));
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), value);
}

fn relay_deposit(
    root: &WalletRoot,
    account: &PublicAccountMetadata,
    target: alloy::primitives::Address,
) -> WalletConnectRequestUi {
    let store = root.vault_store.as_ref().unwrap();
    let view = root.view_session.as_ref().unwrap();
    let mut session = test_walletconnect_session("review");
    session
        .selected_public_account_uuid
        .clone_from(&account.public_account_uuid);
    session
        .approved_namespaces
        .get_mut("eip155")
        .unwrap()
        .accounts = vec![format!("eip155:1:{}", account.address)];
    store.store_walletconnect_session(view, &session).unwrap();
    let params = json!({
        "chainId": "eip155:1",
        "request": {"method": "eth_sendTransaction", "params": [{
            "from": account.address, "to": target, "data": "0xd0e30db0", "value": "0x1"
        }]}
    });
    let message = WalletConnectRelayMessage {
        topic: session.session_topic.clone(),
        message: String::new(),
    };
    let Ok(SessionMessageOutcome::Pending(request)) = process_walletconnect_session_request_message(
        store,
        view,
        &session,
        &message,
        &BTreeSet::from([1]),
        7,
        &params,
        current_unix_seconds(),
    ) else {
        panic!("expected pending relay request");
    };
    *request
}

fn queue_deposits(
    root: &mut WalletRoot,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) -> (wallet_ops::gateway::GatewayHandle, PublicAccountMetadata) {
    use wallet_ops::dapp_request::DappRequestControl;
    use wallet_ops::gateway::{GatewayApprovalAccount, GatewayApprovalRequest};
    use wallet_ops::vault::GatewayPermission;

    let handle = root.gateway.take_shutdown_handle().unwrap();
    let account = root
        .vault_store
        .as_ref()
        .unwrap()
        .import_public_account(
            "public list test password",
            root.view_session.as_ref().unwrap(),
            TEST_IMPORTED_PRIVATE_KEY,
            None,
            true,
        )
        .unwrap();
    root.public_accounts.push(account.clone());
    let mut chain = root.effective_chain_configs.get(1).unwrap().clone();
    let weth = chain.wrapped_native_token.take().unwrap();
    root.effective_chain_configs = std::iter::once(chain).collect();
    let relay = relay_deposit(root, &account, weth);
    let origin = wallet_ops::RpcOrigin::dapp("paired-browser", "https://example.com").unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_mins(5);
    let approval = Arc::new(GatewayApprovalRequest {
        id: "deposit".into(),
        deadline,
        origin: origin.clone(),
        authorization: Some(GatewayApprovalAccount {
            permission: GatewayPermission {
                permission_id: "grant".into(),
                origin,
                public_account_uuid: account.public_account_uuid.clone(),
                public_account_scope: account.scope.clone(),
                owning_private_wallet_uuid: None,
                chain_id: 1,
            },
            account: account.clone(),
        }),
        chain_id: 1,
        parsed: relay.parsed.clone(),
        control: DappRequestControl::new(deadline, || Ok(())),
    });
    root.walletconnect
        .pending_requests
        .insert(relay.key.clone(), relay);
    root.reconcile_gateway_approvals(&handle, &[approval], cx);
    assert_eq!(root.gateway_request_summaries().len(), 1);
    assert!(
        root.walletconnect
            .pending_requests
            .values()
            .all(|r| r.description.cached_for_test().is_none())
    );
    root.open_walletconnect_request_dialog("review:7".into(), window, cx);
    (handle, account)
}

fn replace_completed_deposit(
    root: &mut WalletRoot,
    account: &PublicAccountMetadata,
    revalidated: &WalletConnectRequestUi,
) {
    let relay = root
        .walletconnect
        .remove_pending_request("review:7")
        .unwrap();
    assert!(std::ptr::eq(
        relay.description.cached_for_test().unwrap(),
        revalidated.description.cached_for_test().unwrap()
    ));
    let outcome = WalletConnectRequestApprovalOutcome::expired(true, None, None);
    let completed = WalletConnectCompletedRequestUi::from_outcome(relay, &outcome);
    assert!(completed.request.description.cached_for_test().is_none());

    // A new envelope may reuse an old key once replay suppression has aged out.
    let replacement = relay_deposit(root, account, account.address);
    assert!(replacement.description.cached_for_test().is_none());
    root.walletconnect
        .pending_requests
        .insert(replacement.key.clone(), replacement);
}

fn draw_review(cx: &mut gpui::VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn check_software_authorization(root: &Entity<WalletRoot>, cx: &mut gpui::VisualTestContext) {
    draw_review(cx);
    cx.update(|window, _| {
        window
            .within("community-review:7")
            .find("community-disclaimer");
    });
    assert!(
        cx.debug_bounds("walletconnect-request-risk-review:7-0")
            .is_none()
    );
    let reviewed = root.update_in(cx, |root, window, cx| {
        let description = root.walletconnect.pending_requests["review:7"]
            .description
            .clone();
        assert!(matches!(description.cached_for_test(), Some(Some(_))));
        root.approve_walletconnect_request("review:7", window, cx);
        description
    });
    draw_review(cx);
    cx.update(|window, _| {
        window
            .within("authorization-community")
            .find("community-disclaimer");
    });
    assert!(
        cx.debug_bounds("wallet-spend-auth-lifetime-select")
            .is_some()
    );
    root.update_in(cx, |root, window, cx| {
        window.close_dialog(cx);
        let current = &root.walletconnect.pending_requests["review:7"].description;
        assert!(std::ptr::eq(
            reviewed.cached_for_test().unwrap(),
            current.cached_for_test().unwrap()
        ));
    });
}

#[gpui::test]
fn transaction_descriptions_follow_pending_reviews_across_transports(
    cx: &mut gpui::TestAppContext,
) {
    with_request_window(cx, |root, cx, runtime| {
        let (handle, account) = root.update_in(cx, queue_deposits);
        check_software_authorization(root, cx);
        let revalidated = root.update_in(cx, |root, window, cx| {
            let pending = &root.walletconnect.pending_requests;
            assert!(
                pending["gateway:deposit"]
                    .description
                    .cached_for_test()
                    .is_none()
            );
            let relay = &pending["review:7"];
            let mut checked = relay.clone();
            let Ok(_) = root.revalidate_walletconnect_pending_request(
                &mut checked,
                root.vault_store.as_ref().unwrap(),
                root.view_session.as_ref().unwrap(),
                current_unix_seconds(),
            ) else {
                panic!("could not revalidate the same relay request");
            };
            root.navigate_walletconnect_request_dialog("gateway:deposit", window, cx);
            checked
        });
        draw_review(cx);
        root.update_in(cx, |root, window, cx| {
            let gateway = &root.walletconnect.pending_requests["gateway:deposit"];
            let hit = gateway.description.cached_for_test().unwrap();
            assert!(hit.is_some());
            assert!(!std::ptr::eq(
                hit,
                revalidated.description.cached_for_test().unwrap()
            ));
            root.navigate_walletconnect_request_dialog("review:7", window, cx);
        });
        draw_review(cx);
        root.update_in(cx, |root, window, cx| {
            replace_completed_deposit(root, &account, &revalidated);
            root.navigate_walletconnect_request_dialog("review:7", window, cx);
        });
        draw_review(cx);
        cx.update(|window, _| assert!(window.try_find("community-disclaimer").is_none()));
        assert!(
            cx.debug_bounds("walletconnect-request-risk-review:7-0")
                .is_some()
        );
        root.update_in(cx, |root, window, cx| {
            assert!(matches!(
                root.walletconnect.pending_requests["review:7"]
                    .description
                    .cached_for_test(),
                Some(None)
            ));
            root.clear_walletconnect_request_dialog_state(window, cx);
        });
        runtime.block_on(handle.shutdown()).unwrap();
    });
}

#[cfg(debug_assertions)]
fn stage_partial_request(root: &mut WalletRoot, key: &str) {
    use crate::root::private_swap::WalletConnectFixture;

    let mut request = ui_fixture::fixture_request(
        &root.public_accounts[1],
        WalletConnectFixture::ListedPartial,
    )
    .unwrap();
    request.key = key.into();
    root.walletconnect
        .pending_requests
        .insert(key.into(), request);
}

#[cfg(debug_assertions)]
fn inspect_calldata_with_enter(cx: &mut gpui::VisualTestContext, section: &'static str) {
    cx.update(|window, cx| {
        for _ in 0..32 {
            window.press("tab", cx);
            if window.within(section).find("toggle-calldata").focused() == Some(true) {
                break;
            }
        }
        let mut section = window.within(section);
        assert_eq!(section.find("toggle-calldata").focused(), Some(true));
        section.press("enter", cx);
        // Expanding the last call can put its bytes below the review viewport.
        section.scroll(
            "toggle-calldata",
            gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-200.))),
            cx,
        );
        section.click("copy-calldata", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "0xdeadbeef12345678"
        );
    });
}

#[cfg(all(debug_assertions, feature = "hardware"))]
fn inspect_hardware_executor_risks(cx: &mut gpui::VisualTestContext) {
    let submit_label = cx.update(|window, cx| {
        let mut section = window.within("authorization-community");
        section.find("community-disclaimer");
        let mut approval = section.within(("inferred-call", 0_usize));
        approval.click("Spender", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "0x000000000022D473030F116dDEE9F6B43aC78BA3"
        );
        // Bring the final call into view below the hardware instructions.
        approval.scroll(
            "Spender",
            gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-300.))),
            cx,
        );
        window
            .find("wallet-hardware-spend-auth-submit")
            .label()
            .unwrap()
            .to_owned()
    });
    inspect_calldata_with_enter(cx, "authorization-community");
    cx.update(|window, _| {
        // Starting authorization would disable the button or put it in retry mode.
        let submit = window.find("wallet-hardware-spend-auth-submit");
        assert_ne!(submit.disabled(), Some(true));
        assert_eq!(submit.label(), Some(submit_label.as_str()));
    });
}

#[cfg(any(debug_assertions, feature = "hardware"))]
fn hardware_executor_wallet(root: &mut WalletRoot, index: usize) -> PathBuf {
    crate::root::spend_authorization::tests::mixed::hardware_wallet(root);
    root.public_accounts[index].source = PublicAccountSource::ExecutorDerived(
        serde_json::from_value(json!({
            "chain_id": 1,
            "index": index,
            "operation": wallet_ops::vault::ExecutorOperationId::random().unwrap(),
        }))
        .unwrap(),
    );
    root.options.db_path.clone()
}

#[cfg(feature = "hardware")]
#[gpui::test]
fn hardware_executor_request_can_retry_after_loading_its_chain(cx: &mut gpui::TestAppContext) {
    with_request_window(cx, |root, cx, runtime| {
        cx.simulate_resize(gpui::size(px(900.), px(1200.)));
        let path = root.update_in(cx, |root, window, cx| {
            let path = hardware_executor_wallet(root, 0);
            test_spend_request(root);
            let request = root
                .walletconnect
                .pending_requests
                .get_mut("spend-test")
                .unwrap();
            request.item.method = WalletConnectSupportedMethod::PersonalSign;
            request.parsed = WalletConnectParsedRequest::PersonalSign {
                message: "0x68656c6c6f".into(),
                account: request.item.account.unwrap(),
            };
            root.open_walletconnect_request_dialog("spend-test".into(), window, cx);
            path
        });
        draw_review(cx);
        cx.update(|window, cx| window.click("walletconnect-request-approve-spend-test", cx));
        root.update(cx, |root, cx| {
            let token = root.walletconnect.pending_requests["spend-test"].review_token;
            root.reject_walletconnect_spend(
                "spend-test",
                token.wrapping_add(1),
                "obsolete".into(),
                cx,
            );
        });
        draw_review(cx);
        root.read_with(cx, |root, _| {
            let request = &root.walletconnect.pending_requests["spend-test"];
            let reason = request.admission_error.as_deref().unwrap();
            assert!(reason.contains("chain 1"), "{reason}");
        });
        assert!(
            cx.debug_bounds("walletconnect-request-dialog-error")
                .is_some()
        );
        cx.update(|window, _| {
            assert!(
                window
                    .try_find("wallet-hardware-spend-auth-submit")
                    .is_none()
            );
        });
        let (store, session) = crate::root::tests::start_ready_session(root, &path, runtime, cx);
        cx.update(|window, cx| window.click("walletconnect-request-approve-spend-test", cx));
        draw_review(cx);
        cx.update(|window, cx| {
            window.find("wallet-hardware-spend-auth-submit");
            assert!(
                root.read(cx).walletconnect.pending_requests["spend-test"]
                    .admission_error
                    .is_none()
            );
        });
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
        runtime.block_on(async {
            session.stop().await.unwrap();
            store.shutdown().await;
        });
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn hardware_executor_authorization_keeps_partial_batch_and_inferred_risks(
    cx: &mut gpui::TestAppContext,
) {
    with_request_window(cx, |root, cx, runtime| {
        cx.simulate_resize(gpui::size(px(900.), px(1700.)));
        let path = root.update(cx, |root, _| hardware_executor_wallet(root, 1));
        let (store, session) = crate::root::tests::start_ready_session(root, &path, runtime, cx);
        root.update_in(cx, |root, window, cx| {
            stage_partial_request(root, "review:7");
            root.open_walletconnect_request_dialog("review:7".into(), window, cx);
        });
        draw_review(cx);
        root.update_in(cx, |root, window, cx| {
            root.approve_walletconnect_request("review:7", window, cx);
        });
        draw_review(cx);
        #[cfg(not(feature = "hardware"))]
        assert!(
            cx.debug_bounds("walletconnect-request-dialog-error")
                .is_some()
        );
        #[cfg(not(feature = "hardware"))]
        cx.update(|window, _| {
            assert!(
                window
                    .try_find("wallet-hardware-spend-auth-submit")
                    .is_none()
            );
            assert!(window.try_find("wallet-spend-auth-submit").is_none());
        });
        #[cfg(feature = "hardware")]
        inspect_hardware_executor_risks(cx);
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
        runtime.block_on(async {
            session.stop().await.unwrap();
            store.shutdown().await;
        });
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn permit_batch_exposes_the_signed_maximum_in_review_and_authorization(
    cx: &mut gpui::TestAppContext,
) {
    use crate::root::private_swap::WalletConnectFixture;

    with_request_window(cx, |root, cx, _| {
        cx.simulate_resize(gpui::size(px(900.), px(1700.)));
        root.update_in(cx, |root, window, cx| {
            let mut request = ui_fixture::fixture_request(
                &root.public_accounts[1],
                WalletConnectFixture::ListedBatch,
            )
            .unwrap();
            request.key = "review:7".into();
            root.walletconnect
                .pending_requests
                .insert(request.key.clone(), request);
            root.open_walletconnect_request_dialog("review:7".into(), window, cx);
        });
        for section in ["community-review:7", "authorization-community"] {
            if section == "authorization-community" {
                root.update_in(cx, |root, window, cx| {
                    root.approve_walletconnect_request("review:7", window, cx);
                });
            }
            draw_review(cx);
            cx.update(|window, cx| {
                let mut section = window.within(section);
                section.find("community-disclaimer");
                section.click(("field", 1_usize), cx);
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    alloy::primitives::aliases::U160::MAX.to_string()
                );
            });
        }
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn enter_inspects_calldata_in_review_and_password_dialog(cx: &mut gpui::TestAppContext) {
    with_request_window(cx, |root, cx, _| {
        cx.simulate_resize(gpui::size(px(900.), px(1700.)));
        root.update_in(cx, |root, window, cx| {
            stage_partial_request(root, "review:7");
            root.open_walletconnect_request_dialog("review:7".into(), window, cx);
        });
        draw_review(cx);
        inspect_calldata_with_enter(cx, "community-review:7");
        root.update_in(cx, |root, window, cx| {
            root.approve_walletconnect_request("review:7", window, cx);
        });
        draw_review(cx);
        cx.simulate_resize(gpui::size(px(900.), px(750.)));
        draw_review(cx);
        cx.update(|window, cx| window.click("wallet-spend-auth-submit", cx));
        draw_review(cx);
        let error = cx.debug_bounds("wallet-spend-auth-error").unwrap();
        cx.update(|window, _| {
            let submit = window.find("wallet-spend-auth-submit").bounds();
            assert!(error.bottom() <= submit.top() && submit.bottom() < px(750.));
        });
        cx.simulate_resize(gpui::size(px(900.), px(1700.)));
        draw_review(cx);
        inspect_calldata_with_enter(cx, "authorization-community");
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn resizing_a_request_keeps_approval_and_opaque_values_inside_the_dialog(
    cx: &mut gpui::TestAppContext,
) {
    with_request_window(cx, |root, cx, _| {
        cx.simulate_resize(gpui::size(px(900.), px(780.)));
        root.update_in(cx, |root, window, cx| {
            root.effective_token_registry = wallet_ops::settings::build_effective_token_registry(
                &wallet_ops::settings::WalletSettings::default(),
            )
            .unwrap();
            stage_partial_request(root, "review:7");
            root.open_walletconnect_request_dialog("review:7".into(), window, cx);
        });
        draw_review(cx);
        cx.simulate_resize(gpui::size(px(450.), px(780.)));
        draw_review(cx);
        cx.update(|window, _| {
            let right = window.find("community-disclaimer").bounds().right();
            assert!(right < px(450.));
            for (call, id) in [
                (0_usize, "Spender"),
                (0, "amount"),
                (0, "contract"),
                (1, "Target"),
                (1, "selector"),
            ] {
                let button = window.within(("inferred-call", call)).find(id).bounds();
                assert!(button.right() <= right);
            }
        });
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn short_spend_review_can_scroll_from_warnings_to_validation(cx: &mut gpui::TestAppContext) {
    with_request_window(cx, |root, cx, _| {
        cx.simulate_resize(gpui::size(px(900.), px(750.)));
        root.update_in(cx, |root, window, cx| {
            root.spend_authorization_lifetime =
                crate::root::SpendAuthorizationLifetime::FiveMinutes;
            stage_partial_request(root, "review:7");
            root.open_walletconnect_request_dialog("review:7".into(), window, cx);
        });
        draw_review(cx);
        root.update_in(cx, |root, window, cx| {
            root.approve_walletconnect_request("review:7", window, cx);
        });
        draw_review(cx);
        cx.update(|window, cx| window.click("wallet-spend-auth-submit", cx));
        draw_review(cx);
        for (width, height) in [(900., 280.), (320., 515.), (320., 510.)] {
            cx.simulate_resize(gpui::size(px(width), px(height)));
            draw_review(cx);
            let scroll = |cx: &mut gpui::VisualTestContext, delta| {
                cx.simulate_event(gpui::ScrollEvent {
                    position: gpui::point(px(width / 2.), px(height / 2.)),
                    delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(delta))),
                    ..Default::default()
                });
                draw_review(cx);
            };
            let disclaimer = |cx: &mut gpui::VisualTestContext| {
                cx.update(|window, _| {
                    window
                        .within("authorization-community")
                        .find("community-disclaimer")
                        .bounds()
                })
            };
            let start = disclaimer(cx);
            scroll(cx, -4000.);
            let error = cx.debug_bounds("wallet-spend-auth-error").unwrap();
            let cancel = cx.update(|window, _| window.find("wallet-spend-auth-cancel").bounds());
            assert!(error.top() > px(0.) && error.bottom() <= cancel.top());
            assert!(disclaimer(cx).bottom() < px(0.));
            scroll(cx, 4000.);
            assert_eq!(disclaimer(cx), start);
        }
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn keyboard_navigation_starts_each_batch_at_its_warnings(cx: &mut gpui::TestAppContext) {
    with_request_window(cx, |root, cx, _| {
        cx.simulate_resize(gpui::size(px(900.), px(750.)));
        root.update_in(cx, |root, window, cx| {
            for key in ["review:7", "review:8", "review:9"] {
                stage_partial_request(root, key);
            }
            root.open_walletconnect_request_dialog("review:7".into(), window, cx);
        });
        draw_review(cx);
        cx.update(|window, cx| {
            window.press("tab", cx);
            assert_eq!(
                window.find("walletconnect-request-next").focused(),
                Some(true)
            );
            let first = window.find("community-disclaimer").bounds().origin.y;
            window.scroll(
                "community-disclaimer",
                gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-460.))),
                cx,
            );
            assert!(window.find("community-disclaimer").bounds().origin.y < first);
            window.press("right", cx);
            let second = window
                .within("community-review:8")
                .find("community-disclaimer");
            assert_eq!(second.bounds().origin.y, first);
            window.press("right", cx);
            let third = window
                .within("community-review:9")
                .find("community-disclaimer");
            assert_eq!(third.bounds().origin.y, first);
            window.press("left", cx);
            window.press("left", cx);
            let back = window
                .within("community-review:7")
                .find("community-disclaimer");
            assert_eq!(back.bounds().origin.y, first);
        });
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
    });
}

#[gpui::test]
fn enter_in_session_dialogs_disconnects_only_from_a_focused_button(cx: &mut gpui::TestAppContext) {
    with_request_window(cx, |root, cx, _| {
        let mut session = test_walletconnect_session("session-topic");
        session.selected_public_account_uuid = "account-0".to_owned();
        root.update(cx, |root, _| root.walletconnect.sessions = vec![session]);
        for account_dialog in [false, true] {
            root.update_in(cx, |root, window, cx| {
                root.walletconnect.error = None;
                if account_dialog {
                    root.open_walletconnect_account_sessions_dialog(
                        Arc::from("account-0"),
                        window,
                        cx,
                    );
                } else {
                    root.open_walletconnect_sessions_dialog(window, cx);
                }
            });
            cx.run_until_parked();
            draw_review(cx);
            cx.update(|window, cx| window.press("enter", cx));
            cx.run_until_parked();
            cx.update(|window, cx| assert!(window.has_active_dialog(cx)));
            // Disconnect has no relay identity in this vault, so running it only sets an error.
            root.read_with(cx, |root, _| assert!(root.walletconnect.error.is_none()));
            cx.update(|window, cx| {
                window.press("tab", cx);
                assert_eq!(
                    window
                        .find("walletconnect-disconnect-session-uuid")
                        .focused(),
                    Some(true)
                );
                window.press("enter", cx);
            });
            cx.run_until_parked();
            root.read_with(cx, |root, _| assert!(root.walletconnect.error.is_some()));
        }
    });
}
