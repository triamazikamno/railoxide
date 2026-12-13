use super::fixtures::*;
use super::*;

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
    assert!(
        cx.debug_bounds("walletconnect-request-risk-review:7-0")
            .is_some()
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
