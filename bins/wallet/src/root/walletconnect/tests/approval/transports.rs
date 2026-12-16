//! Exercise the relay and paired browser with the same account and signed messages.
use super::*;
use wallet_ops::dapp_request::DappRequestControl;
use wallet_ops::gateway::GatewayApprovalRequest;
use wallet_ops::vault::GatewayPermission;

pub(super) fn gateway_approval(
    origin: &wallet_ops::RpcOrigin,
    account: &PublicAccountMetadata,
    deadline: tokio::time::Instant,
    method: &str,
    params: &Value,
) -> GatewayApprovalRequest {
    let parsed = wallet_ops::walletconnect::parse_dapp_request_for_account(
        0,
        method,
        params,
        account.address,
    )
    .unwrap();
    GatewayApprovalRequest {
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
        parsed,
        control: DappRequestControl::new(deadline, || Ok(())),
    }
}

pub(super) fn relay_approval(
    store: &DesktopVaultStore,
    view: &DesktopViewSession,
    account: &PublicAccountMetadata,
    method: &str,
    params: &Value,
) -> WalletConnectRequestUi {
    let mut session = test_walletconnect_session("session-topic");
    session.selected_public_account_uuid = account.public_account_uuid.clone();
    session.selected_public_account_scope = account.scope.clone();
    let namespace = session.approved_namespaces.get_mut("eip155").unwrap();
    namespace.accounts = vec![format!("eip155:1:{}", account.address)];
    namespace.methods = vec![method.to_owned()];
    let envelope = test_walletconnect_relay_message(
        &session,
        &WalletConnectJsonRpcRequest::new(
            7,
            "wc_sessionRequest",
            json!({"chainId": "eip155:1", "request": {"method": method, "params": params}}),
        ),
    );
    let process = |session: &WalletConnectSessionRecord| {
        process_walletconnect_session_message(
            store,
            view,
            session,
            &envelope,
            &BTreeSet::from([1]),
            current_unix_seconds(),
        )
        .unwrap()
    };
    if matches!(method, "eth_signTypedData" | "eth_signTypedData_v4") {
        let mut denied = session.clone();
        let other = if method == "eth_signTypedData" {
            "eth_signTypedData_v4"
        } else {
            "eth_signTypedData"
        };
        denied
            .approved_namespaces
            .get_mut("eip155")
            .unwrap()
            .methods = vec![other.to_owned()];
        let SessionMessageOutcome::Respond { response, .. } = process(&denied) else {
            panic!("the other typed signing permission must not grant {method}");
        };
        assert_eq!(
            response.error.unwrap().code,
            WalletConnectRequestErrorKind::UnsupportedMethod.code()
        );
    }
    let SessionMessageOutcome::Pending(request) = process(&session) else {
        panic!("expected relay approval for {method}");
    };
    *request
}

pub(super) async fn assert_typed_signature(
    request: &WalletConnectRequestUi,
    store: &Arc<DesktopVaultStore>,
    view: &Arc<DesktopViewSession>,
    chain: &EffectiveChainConfig,
    http: &HttpContext,
    order: &Value,
) {
    let raw = &request.item.raw_details;
    let digest = if raw["domain"]["version"] == "v2" {
        serde_json::from_value(order["digest"].clone()).unwrap()
    } else {
        serde_json::from_value::<alloy::dyn_abi::TypedData>(raw.clone())
            .unwrap()
            .eip712_signing_hash()
            .unwrap()
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sender = DappResponseSender::new(move |result| {
        tx.send(result.map_err(|error| error.kind)).unwrap();
        Box::pin(async { Ok(()) })
    });
    let outcome = Box::pin(approve_walletconnect_request_task(
        request.clone(),
        Arc::clone(store),
        Arc::clone(view),
        wallet_ops::DesktopPrivateSpendAuthorization::VaultPassword(Zeroizing::new(
            TEST_PASSWORD.to_owned(),
        )),
        None,
        None,
        chain.clone(),
        None,
        sender,
        http.clone(),
        wallet_ops::OperationHttpClientSlot::new(http.clone()),
        false,
        None,
        None,
        None,
    ))
    .await
    .unwrap();
    assert!(outcome.response_published && outcome.submitted_tx_hash.is_none());
    let response = rx.try_recv().unwrap().unwrap();
    let signature: alloy::primitives::Signature = response.as_str().unwrap().parse().unwrap();
    assert_eq!(
        signature.recover_address_from_prehash(&digest).unwrap(),
        request.item.account.unwrap()
    );
}

pub(super) fn assert_shared_approval_review(
    request: &WalletConnectRequestUi,
    relay: &WalletConnectRequestUi,
    context: crate::root::walletconnect::intent::WalletConnectIntentContext<'_>,
    order: &Value,
) {
    use crate::root::walletconnect::fee::{
        WalletConnectFeeState, WalletConnectGas, walletconnect_request_payload_fingerprint,
    };
    use crate::root::walletconnect::intent::{
        WalletConnectIntentAction, build_walletconnect_review_intent,
    };
    let native_intent = build_walletconnect_review_intent(request, context);
    let relay_intent = build_walletconnect_review_intent(relay, context);
    assert_eq!(native_intent.action, relay_intent.action);
    assert_eq!(native_intent.hero, relay_intent.hero);
    assert_eq!(native_intent.risks, relay_intent.risks);
    assert_eq!(request.item.raw_details, relay.item.raw_details);
    if matches!(
        request.item.method,
        WalletConnectSupportedMethod::EthSignTypedData
            | WalletConnectSupportedMethod::EthSignTypedDataV4
    ) {
        assert_eq!(
            native_intent.action,
            WalletConnectIntentAction::TypedDataSign
        );
        for review in [request, relay] {
            let mut hardware = review.clone();
            hardware.account_source = Some(PublicAccountSource::HardwareDerived);
            assert!(
                walletconnect_request_uses_hardware_typed_data_hash_fallback(
                    &hardware,
                    HardwareTypedDataSigningMode::Eip712HashFallback,
                )
            );
        }
        let expected = (relay.item.raw_details["domain"]["version"] == "v2")
            .then(|| order["expected"]["intent"].as_str().unwrap());
        assert_eq!(
            native_intent
                .hero
                .summary
                .description()
                .map(|d| d.intent.as_str()),
            expected
        );
    }
    if let WalletConnectParsedRequest::EthSendTransaction { transaction } = &relay.parsed {
        let wrap = transaction.to == context.chain.wrapped_native_token;
        assert_local_description(&native_intent, transaction.to);
        let action = if wrap {
            WalletConnectIntentAction::Wrap
        } else {
            WalletConnectIntentAction::ContractCall
        };
        assert_eq!(native_intent.action, action);
        for review in [request, relay] {
            let gas = WalletConnectGas::for_request(review, context.chains);
            assert_eq!(gas.operation_raw_gas.is_some(), wrap);
            let fingerprint = walletconnect_request_payload_fingerprint(review).unwrap();
            let fee = WalletConnectFeeState::new(review, fingerprint, gas, 0, 0);
            assert_eq!(fee.offers_simulation(), !wrap);
        }
    }
}
