use super::fixtures::*;
use super::*;

#[test]
fn hardware_typed_data_error_maps_to_unsupported_method() {
    let mut request = test_walletconnect_request("session-topic:7", Some(1_700_000_300));
    request.item.method = WalletConnectSupportedMethod::EthSignTypedDataV4;
    request.account_source = Some(PublicAccountSource::HardwareDerived);
    let error = eyre::eyre!(
        "WalletConnect eth_signTypedData_v4 is unsupported for hardware Public accounts"
    );

    assert_eq!(
        walletconnect_request_approval_error_kind(&request, &error),
        WalletConnectRequestErrorKind::UnsupportedMethod
    );
    request.item.method = WalletConnectSupportedMethod::EthSignTypedData;
    assert_eq!(
        walletconnect_request_approval_error_kind(&request, &error),
        WalletConnectRequestErrorKind::UnsupportedMethod
    );
}

#[test]
fn approval_errors_keep_wallet_detail_from_dapp() {
    let mut request = test_walletconnect_request("session-topic:7", Some(1_700_000_300));
    let rpc_failure =
        eyre::eyre!("error sending request for url (https://rpc.example/v2/secret-key)")
            .wrap_err("fetch public action nonce");

    let error = walletconnect_approval_dapp_error(&request, &rpc_failure);

    assert_eq!(error.kind, WalletConnectRequestErrorKind::Internal);
    assert!(!error.message.contains("rpc.example"));
    assert!(!error.message.contains("secret-key"));

    request.item.method = WalletConnectSupportedMethod::EthSignTypedDataV4;
    request.account_source = Some(PublicAccountSource::HardwareDerived);
    let mismatch = eyre::eyre!(
        "hardware public signer address mismatch: expected 0x1111111111111111111111111111111111111111, got 0x2222222222222222222222222222222222222222"
    );

    let error = walletconnect_approval_dapp_error(&request, &mismatch);

    assert_eq!(error.kind, WalletConnectRequestErrorKind::UnsupportedMethod);
    assert!(
        !error
            .message
            .contains("0x2222222222222222222222222222222222222222")
    );
}

#[test]
fn hardware_device_cancel_maps_to_user_rejected() {
    let request = test_walletconnect_request("session-topic:7", Some(1_700_000_300));
    let error = eyre::eyre!("Trezor ActionCancelled: user cancelled on device");

    assert!(is_walletconnect_user_rejected_error(&error));
    assert_eq!(
        walletconnect_request_approval_error_kind(&request, &error),
        WalletConnectRequestErrorKind::UserRejected
    );
}

#[test]
fn approval_relay_steps_store_before_first_publish() {
    let steps = vec![
        WalletConnectRelayStep::FetchMessages {
            topic: "session-topic".to_owned(),
        },
        WalletConnectRelayStep::Subscribe {
            topic: "session-topic".to_owned(),
        },
        WalletConnectRelayStep::Publish(WalletConnectRelayRpc::Publish {
            topic: "session-topic".to_owned(),
            message: "settle".to_owned(),
            ttl: 300,
            tag: 1102,
        }),
        WalletConnectRelayStep::Publish(WalletConnectRelayRpc::Publish {
            topic: "pairing-topic".to_owned(),
            message: "proposal-response".to_owned(),
            ttl: 300,
            tag: 1101,
        }),
    ];

    let (pre_persist, post_persist) = walletconnect_split_pre_persist_relay_steps(steps);

    assert_eq!(pre_persist.len(), 2);
    assert!(
        pre_persist
            .iter()
            .all(|step| !matches!(step, WalletConnectRelayStep::Publish(_)))
    );
    assert_eq!(post_persist.len(), 2);
    assert!(
        post_persist
            .iter()
            .all(|step| matches!(step, WalletConnectRelayStep::Publish(_)))
    );
}

#[tokio::test]
async fn approval_post_persist_relay_error_removes_session() {
    let (root_dir, store) = walletconnect_test_store();
    let store = Arc::new(store);
    let view_session = Arc::new(import_test_wallet(
        store.as_ref(),
        "wc-approval-timeout",
        "WC Approval Timeout",
    ));
    let mut session = test_walletconnect_session("approval-timeout-topic");
    session.session_uuid = "approval-timeout-session".to_owned();
    let steps = vec![WalletConnectRelayStep::Publish(
        WalletConnectRelayRpc::Publish {
            topic: "approval-timeout-topic".to_owned(),
            message: "settle-or-proposal-response".to_owned(),
            ttl: 300,
            tag: 1101,
        },
    )];
    let (command_tx, mut command_rx) = mpsc::unbounded_channel();
    let worker = WalletConnectRelayWorkerHandle {
        worker_id: 1,
        project_id: "project-a".to_owned(),
        command_tx,
    };
    let task_store = Arc::clone(&store);
    let task_view_session = Arc::clone(&view_session);
    let task_session = session.clone();
    let approval = tokio::spawn(async move {
        execute_walletconnect_approval_relay_steps(
            &worker,
            task_store.as_ref(),
            task_view_session.as_ref(),
            &task_session,
            steps,
        )
        .await
    });

    let command = command_rx.recv().await.expect("pre-persist command");
    let WalletConnectRelayWorkerCommand::Execute {
        steps, response_tx, ..
    } = command
    else {
        panic!("expected pre-persist execute command");
    };
    assert_eq!(steps, [] as [WalletConnectRelayStep; 0]);
    assert!(
        response_tx
            .send(Ok(WalletConnectRelayOutput::default()))
            .is_ok()
    );

    let command = command_rx.recv().await.expect("post-persist command");
    let WalletConnectRelayWorkerCommand::Execute {
        steps, response_tx, ..
    } = command
    else {
        panic!("expected post-persist execute command");
    };
    assert!(matches!(
        &steps[0],
        WalletConnectRelayStep::Publish(WalletConnectRelayRpc::Publish { topic, .. })
            if topic == "approval-timeout-topic"
    ));
    assert!(
        response_tx
            .send(Err("relay response timed out".to_owned()))
            .is_ok()
    );

    let result = approval.await.expect("approval task").unwrap();

    assert_eq!(
        result.post_persist_error.as_deref(),
        Some("relay response timed out")
    );
    assert!(
        store
            .load_walletconnect_session(view_session.as_ref(), &session.session_uuid)
            .is_err()
    );

    drop(view_session);
    drop(store);
    fs::remove_dir_all(root_dir).expect("remove temp db dir");
}

#[test]
fn walletconnect_hash_fallback_mode_uses_request_session_account() {
    let (root_dir, store) = walletconnect_test_store();
    let wallet_id = "wc-hardware-fallback-mode";
    let profile_fingerprint = "ledger:evm:0x1111111111111111111111111111111111111111";
    let descriptor = HardwareDerivationDescriptor::ledger_eip1024_v1(
        parse_bip32_path("m/44'/60'/0'/0/0").expect("hardware path"),
        0,
        profile_fingerprint.to_owned(),
        HardwareWalletSyncIntent::CreateNew,
    );
    let metadata = store
        .new_hardware_wallet_metadata(TEST_PASSWORD, wallet_id, "Hardware wallet", descriptor)
        .expect("hardware metadata");
    let view_key = HardwareViewAccessKey::new([9u8; 32]);
    store
        .store_hardware_derived_wallet_from_entropy_with_metadata(
            TEST_PASSWORD,
            wallet_id,
            0,
            &[7u8; 32],
            &metadata,
            &view_key,
        )
        .expect("store hardware wallet");
    let mut hardware_session = store
        .hardware_profile_session_for_fingerprint(
            TEST_PASSWORD,
            HardwareDeviceKind::Ledger,
            profile_fingerprint,
            None,
        )
        .expect("hardware profile session");
    let public_descriptor =
        HardwarePublicAccountDescriptor::for_wallet_public_index(HardwareDeviceKind::Ledger, 0, 0)
            .expect("hardware public descriptor");
    hardware_session
        .cache_typed_data_signing_mode(
            &public_descriptor,
            HardwareTypedDataSigningMode::Eip712HashFallback,
        )
        .expect("cache fallback mode");
    let view_session = store
        .load_hardware_view_session(TEST_PASSWORD, &hardware_session, wallet_id, &view_key)
        .expect("hardware view session");
    let mut request = test_walletconnect_request("session-topic:7", Some(1_700_000_300));
    request.account_source = Some(PublicAccountSource::HardwareDerived);
    request.item.method = WalletConnectSupportedMethod::EthSignTypedDataV4;
    request
        .binding
        .account
        .as_mut()
        .unwrap()
        .public_account_uuid = "hardware-account-a".to_owned();
    request
        .binding
        .account
        .as_mut()
        .unwrap()
        .public_account_scope = PublicAccountScope::Global;
    let other_account = PublicAccountMetadata {
        public_account_uuid: "selected-account-b".to_owned(),
        address: alloy::primitives::Address::from([0x22; 20]),
        label: None,
        source: PublicAccountSource::Imported,
        scope: PublicAccountScope::Global,
        derivation_index: None,
        hardware_descriptor: None,
        status: PublicAccountStatus::Active,
        display_order: 0,
    };
    let request_account = PublicAccountMetadata {
        public_account_uuid: "hardware-account-a".to_owned(),
        address: request.item.account.unwrap(),
        label: None,
        source: PublicAccountSource::HardwareDerived,
        scope: PublicAccountScope::Global,
        derivation_index: Some(0),
        hardware_descriptor: Some(public_descriptor),
        status: PublicAccountStatus::Active,
        display_order: 1,
    };
    let public_accounts = vec![other_account, request_account];

    assert_eq!(
        walletconnect_hardware_typed_data_mode_for_request(
            &request,
            &public_accounts,
            Some(&view_session),
        ),
        HardwareTypedDataSigningMode::Eip712HashFallback
    );

    drop(store);
    fs::remove_dir_all(root_dir).expect("remove temp db dir");
}

#[test]
fn switch_chain_event_uses_eip1193_hex_chain_id() {
    let (root_dir, store) = walletconnect_test_store();
    let view_session = import_test_wallet(&store, "wc-switch-event", "WC Switch Event");
    let account = store
        .import_public_account(
            TEST_PASSWORD,
            &view_session,
            TEST_IMPORTED_PRIVATE_KEY,
            Some("Switch WC"),
            true,
        )
        .expect("import public account");
    let mut session = test_walletconnect_session("switch-session-topic");
    session.selected_public_account_uuid = account.public_account_uuid.clone();
    session.selected_public_account_scope = account.scope.clone();
    session.approved_namespaces.insert(
        "eip155".to_owned(),
        WalletConnectApprovedNamespace {
            chains: vec!["eip155:1".to_owned(), "eip155:42161".to_owned()],
            accounts: vec![
                format!("eip155:1:{}", account.address),
                format!("eip155:42161:{}", account.address),
            ],
            methods: vec!["wallet_switchEthereumChain".to_owned()],
            events: vec!["chainChanged".to_owned()],
        },
    );
    let request = WalletConnectJsonRpcRequest::new(
        93,
        "wc_sessionRequest",
        json!({
            "chainId": "eip155:1",
            "request": {
                "method": "wallet_switchEthereumChain",
                "params": [{ "chainId": "0xa4b1" }]
            }
        }),
    );
    let relay_message = test_walletconnect_relay_message(&session, &request);

    let outcome = process_walletconnect_session_message(
        &store,
        &view_session,
        &session,
        &relay_message,
        &BTreeSet::from([1, 42161]),
        current_unix_seconds(),
    )
    .expect("process switch chain");

    let SessionMessageOutcome::Respond {
        response,
        post_response_requests,
        ..
    } = outcome
    else {
        panic!("expected switch response");
    };
    assert_eq!(response.error, None);
    assert_eq!(post_response_requests.len(), 1);
    assert_eq!(
        post_response_requests[0].params["event"]["data"],
        json!("0xa4b1")
    );

    drop(store);
    fs::remove_dir_all(root_dir).expect("remove temp db dir");
}

#[test]
fn malformed_send_transaction_params_return_invalid_params_error() {
    let (root_dir, store) = walletconnect_test_store();
    let view_session = import_test_wallet(&store, "wc-malformed-params", "WC Malformed Params");
    let session = test_walletconnect_session("malformed-session-topic");
    let request = WalletConnectJsonRpcRequest::new(
        94,
        "wc_sessionRequest",
        json!({
            "chainId": "eip155:1",
            "request": {
                "method": "eth_sendTransaction",
                "params": [{
                    "from": "0x1111111111111111111111111111111111111111",
                    "data": "0xzz"
                }]
            }
        }),
    );
    let relay_message = test_walletconnect_relay_message(&session, &request);

    let outcome = process_walletconnect_session_message(
        &store,
        &view_session,
        &session,
        &relay_message,
        &BTreeSet::from([1]),
        current_unix_seconds(),
    )
    .expect("process malformed request");

    let SessionMessageOutcome::Respond { response, .. } = outcome else {
        panic!("expected error response");
    };
    let error = response.error.expect("json-rpc error");
    assert_eq!(
        error.code,
        WalletConnectRequestErrorKind::MalformedParams.code()
    );
    assert!(error.message.contains("transaction data must be valid hex"));

    drop(store);
    fs::remove_dir_all(root_dir).expect("remove temp db dir");
}

#[test]
fn request_params_over_the_size_limit_get_a_limit_error() {
    use wallet_ops::dapp_request::MAX_APPROVAL_PARAMS_LEN;
    let (root_dir, store) = walletconnect_test_store();
    let view_session = import_test_wallet(&store, "wc-params-limit", "WC Params Limit");
    let account = store
        .import_public_account(
            TEST_PASSWORD,
            &view_session,
            TEST_IMPORTED_PRIVATE_KEY,
            Some("Limit WC"),
            true,
        )
        .expect("import public account");
    let mut session = test_walletconnect_session("limit-session-topic");
    session.selected_public_account_uuid = account.public_account_uuid.clone();
    session.selected_public_account_scope = account.scope.clone();
    let namespace = session
        .approved_namespaces
        .get_mut("eip155")
        .expect("namespace");
    namespace.accounts = vec![format!("eip155:1:{}", account.address)];
    namespace.methods = vec!["personal_sign".to_owned()];
    let address = account.address.to_string();
    let message = WalletConnectRelayMessage {
        topic: session.session_topic.clone(),
        message: String::new(),
    };
    // A message this long makes the compact params exactly the limit.
    let limit_message_len =
        MAX_APPROVAL_PARAMS_LEN - serde_json::to_vec(&json!(["", address])).unwrap().len();
    let process = |message_len: usize| {
        let params = json!(["a".repeat(message_len), address]);
        let request_params = json!({
            "chainId": "eip155:1",
            "request": { "method": "personal_sign", "params": params }
        });
        process_walletconnect_session_request_message(
            &store,
            &view_session,
            &session,
            &message,
            &BTreeSet::from([1]),
            95,
            &request_params,
            current_unix_seconds(),
        )
    };

    assert!(matches!(
        process(limit_message_len),
        Ok(SessionMessageOutcome::Pending(_))
    ));
    let Err(failure) = process(limit_message_len + 1) else {
        panic!("params over the limit should be refused before review");
    };
    assert_eq!(failure.kind, WalletConnectRequestErrorKind::LimitExceeded);

    drop(store);
    fs::remove_dir_all(root_dir).expect("remove temp db dir");
}

#[gpui::test]
fn ended_sessions_free_pending_slots_and_drop_their_requests(cx: &mut gpui::TestAppContext) {
    use wallet_ops::dapp_request::MAX_APPROVALS;
    let path = temp_db_root();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui::theme::apply_zenburn_component_theme(cx);
    });
    let mut root = None;
    let (host, cx) = cx.add_window_view(|window, cx| {
        let entity = crate::root::tests::public_accounts::fixture_root(&path, &runtime, window, cx);
        root = Some(entity.clone());
        gpui_component::Root::new(entity, window, cx)
    });
    let root = root.unwrap();
    let session_a = test_walletconnect_session("session-topic");
    let mut session_b = test_walletconnect_session("b-topic");
    session_b.session_uuid = "session-b".to_owned();
    let request = |session: &WalletConnectSessionRecord, n: usize| {
        let mut request =
            test_walletconnect_request(&format!("{}:{n}", session.session_topic), None);
        request.session_identity = DappSessionIdentity::walletconnect(session.session_uuid.clone());
        (request, WalletConnectRequestRoute::from_session(session))
    };
    let result = |pending_requests, removed_sessions| WalletConnectRelayProcessingResult {
        proposals: Vec::new(),
        removed_pairings: Vec::new(),
        pending_requests,
        removed_sessions,
        subscriptions: BTreeMap::new(),
        error: None,
    };

    root.update(cx, |root, cx| {
        root.walletconnect.sessions.push(session_b.clone());
        // Session A is still being approved, so only the handoff map holds it.
        root.walletconnect
            .approval_handoff_sessions
            .insert(session_a.session_topic.clone(), session_a.clone());
        let flood = (1..=MAX_APPROVALS)
            .map(|n| request(&session_a, n))
            .collect();
        root.apply_walletconnect_relay_processing_result(Ok(result(flood, Vec::new())), cx);
        assert_eq!(root.walletconnect.pending_requests.len(), MAX_APPROVALS);
        // A resync batch can end session A and still carry A's late request and B's request.
        let batch = vec![request(&session_a, 0), request(&session_b, 1)];
        let ended = vec![session_a.session_uuid.clone()];
        root.apply_walletconnect_relay_processing_result(Ok(result(batch, ended)), cx);
        let pending = root
            .walletconnect
            .pending_requests
            .keys()
            .collect::<Vec<_>>();
        assert_eq!(pending, ["b-topic:1"]);
    });

    cx.update(|window, _| window.remove_window());
    drop(host);
    drop(root);
    cx.run_until_parked();
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn walletconnect_transaction_request_preserves_explicit_execution_fields() {
    let from = alloy::primitives::Address::from([0x11; 20]);
    let to = alloy::primitives::Address::from([0x22; 20]);
    let access_list: alloy::rpc::types::transaction::AccessList = serde_json::from_value(json!([
        {
            "address": to.to_string(),
            "storageKeys": ["0x0000000000000000000000000000000000000000000000000000000000000003"]
        }
    ]))
    .unwrap();
    let tx = transaction_request_from_walletconnect(
        1,
        WalletConnectEvmTransaction {
            from,
            to: Some(to),
            value: Some(U256::from(5_u64)),
            data: None,
            access_list: Some(access_list.clone()),
            gas: Some(U256::from(21_000_u64)),
            gas_price: None,
            max_fee_per_gas: Some(U256::from(20_000_000_000_u64)),
            max_priority_fee_per_gas: Some(U256::from(2_000_000_000_u64)),
            chain_id: Some(1),
            nonce: Some(U256::from(7_u64)),
            transaction_type: Some(1),
            raw: json!({}),
        },
    )
    .unwrap();

    assert_eq!(tx.chain_id, Some(1));
    assert_eq!(tx.from, Some(from));
    assert_eq!(tx.to, Some(to.into()));
    assert_eq!(tx.value, Some(U256::from(5_u64)));
    assert_eq!(tx.gas, Some(21_000));
    assert_eq!(tx.max_fee_per_gas, Some(20_000_000_000));
    assert_eq!(tx.max_priority_fee_per_gas, Some(2_000_000_000));
    assert_eq!(tx.nonce, Some(7));
    assert_eq!(tx.access_list, Some(access_list));
    assert_eq!(tx.transaction_type, Some(1));
}

#[test]
fn personal_sign_message_bytes_decode_only_explicit_hex_prefix() {
    assert_eq!(walletconnect_personal_message_bytes("0x616263"), b"abc");
    assert_eq!(walletconnect_personal_message_bytes("616263"), b"616263");
    assert_eq!(
        walletconnect_personal_message_bytes("deadbeef"),
        b"deadbeef"
    );
}

const BLUR_POOL: alloy::primitives::Address =
    alloy::primitives::address!("0000000000a39bb272e79075ade125fd351887ac");

fn shared_approval_cases(
    account: alloy::primitives::Address,
    wrapper: Option<alloy::primitives::Address>,
) -> [(&'static str, Value); 5] {
    let typed_data = json!({
        "types": {"EIP712Domain": [{"name":"chainId","type":"uint256"}], "Message": [{"name":"contents","type":"string"}]},
        "domain": {"chainId": 1}, "primaryType": "Message", "message": {"contents": "Approve this message"}
    });
    [
        ("personal_sign", json!(["0x68656c6c6f", account])),
        ("eth_signTypedData_v4", json!([account, typed_data])),
        (
            "eth_sendTransaction",
            json!([{
                "from": account, "to": account, "data": "0xd0e30db0", "value": "0x1",
                "descriptorUrl": "https://example.invalid/deposit.json"
            }]),
        ),
        (
            "eth_sendTransaction",
            json!([{"from": account, "to": wrapper, "data": "0xd0e30db0", "value": "0x1"}]),
        ),
        (
            "eth_sendTransaction",
            json!([{
                "from": account, "to": BLUR_POOL,
                "data": "0x2e1a7d4d0000000000000000000000000000000000000000000000000000000000000007",
                "erc7730": {"display": {"formats": {"withdraw(uint256)": {"intent": "Claim rewards"}}}}
            }]),
        ),
    ]
}

fn assert_local_description(
    intent: &super::super::intent::WalletConnectIntentView<'_>,
    target: Option<alloy::primitives::Address>,
) {
    use super::super::intent::{WalletConnectIntentAction, WalletConnectRisk};

    let description = intent.hero.summary.description();
    let bundled = (target == Some(BLUR_POOL)).then_some("Withdraw from Blur Pool");
    assert_eq!(description.map(|d| d.intent.as_str()), bundled);
    let undecoded = intent
        .risks
        .iter()
        .any(|risk| matches!(risk, WalletConnectRisk::UndecodedContractCall { .. }));
    assert_eq!(
        undecoded,
        intent.action == WalletConnectIntentAction::ContractCall && bundled.is_none()
    );
}

fn assert_shared_approval_review(
    request: &WalletConnectRequestUi,
    parsed: WalletConnectParsedRequest,
    context: super::super::intent::WalletConnectIntentContext<'_>,
    account: alloy::primitives::Address,
) {
    use super::super::fee::{
        WalletConnectFeeState, WalletConnectGas, walletconnect_request_payload_fingerprint,
    };
    use super::super::intent::{WalletConnectIntentAction, build_walletconnect_review_intent};
    let mut relay = test_walletconnect_request("session-topic:7", request.item.expiry_timestamp);
    relay.parsed = parsed;
    relay.item = relay
        .parsed
        .pending_approval(
            7,
            "session-topic",
            "Example",
            "eip155:1",
            account,
            request.item.expiry_timestamp,
        )
        .unwrap();
    let native_intent = build_walletconnect_review_intent(request, context);
    let relay_intent = build_walletconnect_review_intent(&relay, context);
    assert_eq!(native_intent.action, relay_intent.action);
    assert_eq!(native_intent.hero, relay_intent.hero);
    assert_eq!(native_intent.risks, relay_intent.risks);
    assert_eq!(request.item.raw_details, relay.item.raw_details);
    if let WalletConnectParsedRequest::EthSendTransaction { transaction } = &relay.parsed {
        let wrap = transaction.to == context.chain.wrapped_native_token;
        assert_local_description(&native_intent, transaction.to);
        let action = if wrap {
            WalletConnectIntentAction::Wrap
        } else {
            WalletConnectIntentAction::ContractCall
        };
        assert_eq!(native_intent.action, action);
        for review in [request, &relay] {
            let gas = WalletConnectGas::for_request(review, context.chains);
            assert_eq!(gas.operation_raw_gas.is_some(), wrap);
            let fingerprint = walletconnect_request_payload_fingerprint(review).unwrap();
            let fee = WalletConnectFeeState::new(review, fingerprint, gas, 0, 0);
            assert_eq!(fee.offers_simulation(), !wrap);
        }
    }
}

#[tokio::test]
async fn gateway_ready_requests_use_shared_intent_and_frozen_approval_identity() {
    use super::super::intent::WalletConnectIntentContext;
    use wallet_ops::dapp_request::DappRequestControl;
    use wallet_ops::gateway::GatewayApprovalRequest;
    use wallet_ops::settings::{
        EffectiveTokenRegistry, IndexedArtifactSettings, WalletSettings,
        build_effective_chain_configs,
    };
    use wallet_ops::vault::GatewayPermission;

    let account = PublicAccountMetadata {
        public_account_uuid: "approved-account".to_owned(),
        address: alloy::primitives::Address::from([0x11; 20]),
        label: None,
        source: PublicAccountSource::Imported,
        scope: PublicAccountScope::Global,
        derivation_index: None,
        hardware_descriptor: None,
        status: PublicAccountStatus::Active,
        display_order: 0,
    };
    let origin =
        wallet_ops::RpcOrigin::dapp("paired-browser", "https://example.com/path?q=1#fragment")
            .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_mins(5);
    let settings = WalletSettings {
        indexed_artifacts: IndexedArtifactSettings::disabled_preset(),
        ..WalletSettings::default()
    };
    let chains = build_effective_chain_configs(&settings).unwrap();
    let http = wallet_ops::HttpContext::with_rpc_client_for_tests(
        reqwest::Client::new(),
        wallet_ops::WalletNetworkMode::Direct,
    );
    let operation = || wallet_ops::OperationHttpClientSlot::new(http.clone());
    let accounts = [account.clone()];
    let context = WalletConnectIntentContext {
        chain: chains.get(1).unwrap(),
        chains: &chains,
        description: None,
        selected_chain_id: 1,
        token_registry: &EffectiveTokenRegistry {
            tokens: BTreeMap::new(),
        },
        anchor_rates: &TokenAnchorRateCache::new(),
        public_accounts: &accounts,
        public_address_book: &[],
        site_lists: &wallet_ops::HeldSiteLists::default(),
    };
    for (method, params) in
        shared_approval_cases(account.address, context.chain.wrapped_native_token)
    {
        let parsed = wallet_ops::walletconnect::parse_dapp_request_for_account(
            0,
            method,
            &params,
            account.address,
        )
        .unwrap();
        let control = DappRequestControl::new(deadline, || Ok(()));
        let approval = GatewayApprovalRequest {
            id: format!("opaque-{method}"),
            deadline,
            origin: origin.clone(),
            authorization: Some(wallet_ops::gateway::GatewayApprovalAccount {
                permission: GatewayPermission {
                    permission_id: "grant".to_owned(),
                    origin: origin.clone(),
                    public_account_uuid: account.public_account_uuid.clone(),
                    public_account_scope: account.scope.clone(),
                    owning_private_wallet_uuid: None,
                    chain_id: 1,
                },
                account: account.clone(),
            }),
            chain_id: 1,
            parsed: parsed.clone(),
            control: control.clone(),
        };
        let reads = || {
            wallet_ops::DappRpcReadClient::new(|_, _| {
                Box::pin(async { panic!("intent rendering must not read RPC") })
            })
        };
        let request =
            super::super::root::gateway_pending_request(&approval, reads(), operation()).unwrap();
        assert_shared_approval_review(&request, parsed, context, account.address);
        assert_eq!(
            request
                .binding
                .account
                .as_ref()
                .expect("account-bound request")
                .public_account_uuid,
            account.public_account_uuid
        );
        let support = WalletConnectNamespaceAccountSupport::for_account_source(account.source);
        assert!(
            wallet_ops::walletconnect::validate_dapp_request_account(
                &request.parsed,
                &account,
                1,
                support
            )
            .is_ok()
        );
        let mut changed_account = account.clone();
        changed_account.address = alloy::primitives::Address::from([0x22; 20]);
        assert_eq!(
            wallet_ops::walletconnect::validate_dapp_request_account(
                &request.parsed,
                &changed_account,
                1,
                support
            ),
            Err(wallet_ops::walletconnect::DappRequestValidationError::AccountMismatch)
        );
        assert_eq!(
            request.binding.peer_url,
            "https://example.com/path?q=1#fragment"
        );
        assert_eq!(request.binding.peer_name, "paired-browser");
        assert!(
            request
                .session_identity
                .walletconnect_session_id()
                .is_none()
        );
        assert!(
            request.approval_admitted(u64::MAX),
            "wall clock must not expire native authority"
        );
        let queued = BTreeMap::from([(request.key.clone(), request.clone())]);
        assert!(!walletconnect_request_should_queue(
            &queued,
            &BTreeSet::new(),
            &request.key
        ));
        control.invalidate(&wallet_ops::RpcBrokerError::OriginRejected);
        assert!(!request.is_current());
        assert!(
            super::super::root::gateway_pending_request(&approval, reads(), operation()).is_none()
        );
        assert_eq!(
            expired_walletconnect_request_keys(&queued, &BTreeSet::new(), 0),
            vec![request.key]
        );
    }
    let approval = GatewayApprovalRequest {
        id: "unconnected-chain-add".to_owned(),
        deadline,
        origin,
        authorization: None,
        chain_id: 8453,
        parsed: WalletConnectParsedRequest::WalletAddEthereumChain {
            chain_id: 8453,
            raw: json!([{"chainId":"0x2105"}]),
            definition: None,
        },
        control: DappRequestControl::new(deadline, || Ok(())),
    };
    let reads = wallet_ops::DappRpcReadClient::new(|_, _| {
        Box::pin(async { panic!("chain addition must not get account RPC access") })
    });
    let request =
        super::super::root::gateway_pending_request(&approval, reads, operation()).unwrap();
    assert!(request.binding.account.is_none());
    assert!(request.item.account.is_none());
    assert!(request.account_source.is_none());
    assert!(request.rpc_reads.is_none());
    assert_eq!(
        walletconnect_hardware_typed_data_mode_for_request(&request, &accounts, None),
        HardwareTypedDataSigningMode::Unsupported
    );
}

#[test]
fn gateway_errors_use_typed_failures_and_ignore_remote_rejection_text() {
    use wallet_ops::gateway::{GatewayApprovalFailure, LocalProviderFailure};
    let mut request = test_walletconnect_request("gateway:opaque", None);
    request.parsed = parse_walletconnect_session_request(
        0,
        "eth_sendTransaction",
        &json!([{"from": request.item.account, "to": request.item.account}]),
    )
    .unwrap();
    assert_eq!(
        gateway_approval_error(&request, &eyre::eyre!("User rejected: upstream said 4001")),
        GatewayApprovalFailure::Local(LocalProviderFailure::TransactionRejected)
    );
    assert_eq!(
        gateway_approval_error(
            &request,
            &eyre::Report::new(wallet_ops::RpcBrokerError::OriginRejected)
        ),
        GatewayApprovalFailure::Broker(wallet_ops::RpcBrokerError::OriginRejected)
    );
    assert_eq!(
        gateway_approval_error(
            &request,
            &eyre::Report::new(
                wallet_ops::hardware::HardwareDerivationError::RequestAuthority(
                    wallet_ops::RpcBrokerError::OriginRejected
                )
            )
            .wrap_err("hardware signing")
        ),
        GatewayApprovalFailure::Broker(wallet_ops::RpcBrokerError::OriginRejected)
    );
    assert_eq!(
        gateway_approval_error(
            &request,
            &eyre::Report::new(wallet_ops::vault::VaultError::UnlockFailed)
        ),
        GatewayApprovalFailure::Local(LocalProviderFailure::Unauthorized)
    );
    let remote = wallet_ops::RpcBrokerError::Remote(wallet_ops::RpcRemoteError::from(
        serde_json::from_value::<
            alloy::serde::WithOtherFields<alloy::rpc::json_rpc::ErrorPayload<serde_json::Value>>,
        >(json!({"code": 4001, "message": "remote rejection",
            "data": {"details": [1, false]}, "extension": "preserved"}))
        .unwrap(),
    ));
    assert_eq!(
        gateway_approval_error(
            &request,
            &eyre::Report::new(remote.clone()).wrap_err("nonce preflight")
        ),
        GatewayApprovalFailure::Broker(remote)
    );
    let unsupported = gateway_approval_error(
        &request,
        &eyre::Report::new(WalletConnectError::UnsupportedMethod(
            "eth_signTypedData_v4".into(),
        ))
        .wrap_err("hardware capability"),
    );
    assert_eq!(
        unsupported,
        GatewayApprovalFailure::Local(LocalProviderFailure::Unsupported)
    );
    if let GatewayApprovalFailure::Local(failure) = unsupported {
        assert_eq!(
            wallet_ops::gateway::ProviderRpcError::local(failure).expose_value()["code"],
            4200
        );
    }
    #[cfg(feature = "hardware")]
    assert_eq!(
        gateway_approval_error(
            &request,
            &eyre::Report::new(
                wallet_ops::hardware::HardwareDerivationError::LedgerStatus {
                    operation: "sign",
                    status: 0x6985,
                    message: "Device rejected request",
                }
            )
        ),
        GatewayApprovalFailure::Local(LocalProviderFailure::UserRejected)
    );
}

#[gpui::test]
fn transaction_approval_activates_its_chain_without_changing_selection(
    cx: &mut gpui::TestAppContext,
) {
    let path = temp_db_root();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui::theme::apply_zenburn_component_theme(cx);
    });
    let mut root = None;
    let (host, cx) = cx.add_window_view(|window, cx| {
        let entity = crate::root::tests::public_accounts::fixture_root(&path, &runtime, window, cx);
        root = Some(entity.clone());
        gpui_component::Root::new(entity, window, cx)
    });
    let root = root.unwrap();
    root.update_in(cx, |root, window, cx| {
        let template = root.effective_chain_configs.get(1).unwrap().clone();
        root.effective_chain_configs = [10, 20, 30]
            .into_iter()
            .map(|chain_id| {
                let mut chain = template.clone();
                chain.chain_id = chain_id;
                chain.railgun = None;
                chain.rpc_route =
                    wallet_ops::RpcChainRoute::new(chain_id, Vec::<reqwest::Url>::new());
                chain
            })
            .collect();
        root.selected_network = crate::root::SelectedNetwork::Evm(10);
        root.last_evm_chain = 10;
        root.install_chain_background();
        assert!(!root.active_rpc_chains.contains(&20));

        let request_key = "approval:7";
        let mut request = test_walletconnect_request(request_key, None);
        request.item.chain_id = "eip155:20".into();
        request.parsed = WalletConnectParsedRequest::EthSendTransaction {
            transaction: WalletConnectEvmTransaction {
                from: request.item.account.unwrap(),
                to: Some(alloy::primitives::Address::repeat_byte(1)),
                value: None,
                data: None,
                access_list: None,
                gas: None,
                gas_price: None,
                max_fee_per_gas: None,
                max_priority_fee_per_gas: None,
                chain_id: Some(20),
                nonce: None,
                transaction_type: None,
                raw: json!({}),
            },
        };
        root.walletconnect
            .pending_requests
            .insert(request_key.to_owned(), request);
        root.attach_walletconnect_fee_state(request_key, window, cx);

        assert!(root.walletconnect.walletconnect_fee_state.is_some());
        assert!(root.active_rpc_chains.contains(&20));
        assert_eq!(root.selected_network, crate::root::SelectedNetwork::Evm(10));
        assert!(!root.active_rpc_chains.contains(&30));
    });
    cx.update(|window, _| window.remove_window());
    drop(host);
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}
