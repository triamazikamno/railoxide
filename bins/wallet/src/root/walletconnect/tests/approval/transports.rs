//! Exercise the relay and paired browser with the same account and signed messages.
use super::*;
use crate::root::walletconnect::fee::{
    WalletConnectFeeState, WalletConnectGas, walletconnect_request_payload_fingerprint,
};
use crate::root::walletconnect::intent::{
    AllowanceWarning, WalletConnectAmount, WalletConnectIntentAction, WalletConnectIntentContext,
    WalletConnectIntentView, WalletConnectRisk, build_walletconnect_review_intent,
};
use crate::root::walletconnect::requests::walletconnect_request_authorization_summary;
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
    context: WalletConnectIntentContext<'_>,
    order: &Value,
) {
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
    if native_intent.action == WalletConnectIntentAction::Approve {
        assert_allowance_review(request, &native_intent, context);
        assert_allowance_review(relay, &relay_intent, context);
        return;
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

fn assert_allowance_review(
    request: &WalletConnectRequestUi,
    unknown: &WalletConnectIntentView<'_>,
    context: WalletConnectIntentContext<'_>,
) {
    use wallet_ops::settings::{WalletSettings, build_effective_token_registry};

    let summary = walletconnect_request_authorization_summary(request, unknown);
    let raw = (U256::MAX - U256::ONE).to_string();
    assert!(
        matches!(&unknown.amount, WalletConnectAmount::RawToken { display, .. } if display.contains(&raw))
    );
    assert_eq!(unknown.risks, [] as [WalletConnectRisk; 0]);
    assert_eq!(summary.warnings_for_test(), [] as [String; 0]);
    let rows = summary.rows_for_test();
    assert!(
        rows.iter()
            .any(|(label, value)| label == "Intent" && value.contains(&raw))
    );
    let caveat = unknown.hero.approval_effect.clone().unwrap();
    assert!(caveat.contains("unknown contract"));
    assert!(rows.contains(&("Effect".to_owned(), caveat)));

    let tokens = build_effective_token_registry(&WalletSettings::default()).unwrap();
    let known = build_walletconnect_review_intent(
        request,
        WalletConnectIntentContext {
            token_registry: &tokens,
            ..context
        },
    );
    let summary = walletconnect_request_authorization_summary(request, &known);
    let expected = "115,792,089,237,316,195,423,570,985,008,687,907,853,269,984,665,640,564,039,457.584007913129639934 WETH";
    assert!(
        matches!(&known.amount, WalletConnectAmount::EffectivelyUnlimited { cap, .. } if cap == expected)
    );
    assert_eq!(
        known.amount.allowance_warning(),
        Some(AllowanceWarning::EffectivelyUnlimited)
    );
    let rows = summary.rows_for_test();
    let (_, authorization) = rows.iter().find(|(label, _)| label == "Intent").unwrap();
    assert!(authorization.contains("Effectively unlimited"));
    assert!(authorization.contains(expected));
    let effect = known.hero.approval_effect.unwrap();
    assert!(
        effect.contains("repeatedly")
            && effect.contains("total")
            && effect.contains("used or revoked")
    );
    assert!(rows.contains(&("Effect".to_owned(), effect)));
    let spender = BLUR_POOL.to_checksum(None);
    assert!(rows.contains(&("Spender".to_owned(), spender.clone())));
    let warning = known.risks[0].authorization_label();
    assert!(warning.contains(&spender) && warning.contains("cap"));
    assert_eq!(summary.warnings_for_test(), [warning]);
}
