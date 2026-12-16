use alloy::primitives::{B256, address};
use wallet_ops::settings::{
    WalletSettings, build_effective_chain_configs, build_effective_token_registry,
};

use super::super::community::{Description, FieldValue, Source};
use super::*;
use crate::root::walletconnect::requests::walletconnect_request_authorization_summary;

#[cfg(debug_assertions)]
pub(super) fn permit_batch() -> WalletConnectRequestUi {
    use crate::root::{private_swap::WalletConnectFixture, walletconnect::ui_fixture};

    ui_fixture::fixture_request(
        &account(
            Address::repeat_byte(0x11),
            None,
            PublicAccountStatus::Active,
        ),
        WalletConnectFixture::ListedBatch,
    )
    .unwrap()
}

#[cfg(debug_assertions)]
#[test]
fn listed_permit_batch_warns_before_describing_the_exact_allowances_in_both_dialogs() {
    let request = permit_batch();
    let chain = chain(None);
    let lists = site_lists(&[("MetaMask", "uniswap-claim.example")]);
    let rates = TokenAnchorRateCache::new();
    let registry = build_effective_token_registry(&WalletSettings::default()).unwrap();
    let mut context = context(&chain, &registry, &rates, &[], &[]);
    context.site_lists = &lists;
    let intent = build_walletconnect_review_intent(&request, context);
    assert_eq!(intent.action, WalletConnectIntentAction::TypedDataSign);
    assert!(matches!(
        intent.risks.as_slice(),
        [
            WalletConnectRisk::ListedSite { .. },
            WalletConnectRisk::DescribedTypedData
        ]
    ));
    let summary = walletconnect_request_authorization_summary(&request, &intent);
    assert_eq!(
        summary.warnings_for_test(),
        intent
            .risks
            .iter()
            .map(WalletConnectRisk::authorization_label)
            .collect::<Vec<_>>()
    );
    let description = intent.hero.summary.description().unwrap();
    assert_eq!(description.source, Source::CommunitySignature);
    assert_eq!(summary.community_description.as_deref(), Some(description));
    let amounts: Vec<_> = description
        .fields
        .iter()
        .filter_map(|row| match &row.value {
            FieldValue::Amount { display, raw, .. } => Some((display, raw)),
            _ => None,
        })
        .collect();
    let [(known, maximum), (unknown, raw)] = amounts.as_slice() else {
        panic!("lost a signed allowance");
    };
    assert_eq!(**maximum, alloy::primitives::aliases::U160::MAX.to_string());
    assert!(known.ends_with(" WETH") && !known.contains("Unlimited"));
    assert_eq!(raw.as_str(), "1250500000");
    assert!(
        unknown.contains("decimals unknown")
            && unknown.contains(&Address::repeat_byte(0x11).to_string())
    );
}

pub(super) fn review_order(data: &Value) -> Option<Box<Description>> {
    let id = data["domain"]["chainId"].as_u64().unwrap();
    let mut request = signing_request("eth_signTypedData_v4", data);
    request.item.chain_id = format!("eip155:{id}");
    request.item.expiry_timestamp = Some(2_208_988_800);
    let settings = WalletSettings::default();
    let chains = build_effective_chain_configs(&settings).unwrap();
    let registry = build_effective_token_registry(&settings).unwrap();
    let rates = TokenAnchorRateCache::new();
    let intent = build_walletconnect_review_intent(
        &request,
        context(chains.get(id).unwrap(), &registry, &rates, &[], &[]),
    );
    assert_eq!(intent.action, WalletConnectIntentAction::TypedDataSign);
    assert_eq!(intent.raw_request, data);
    let summary = walletconnect_request_authorization_summary(&request, &intent);
    let description = intent.hero.summary.description();
    assert_eq!(summary.community_description.as_deref(), description);
    let risk = if description.is_some() {
        let rows = summary.rows_for_test();
        assert!(rows.contains(&("Request expiry".into(), "2040-01-01 00:00:00Z".into())));
        assert!(rows.contains(&("Signer".into(), request.item.account.unwrap().to_string())));
        assert!(!rows.iter().any(|(label, _)| label == "Native value"));
        WalletConnectRisk::DescribedTypedData
    } else {
        WalletConnectRisk::UnrecognizedTypedData
    };
    assert_eq!(summary.warnings_for_test(), [risk.authorization_label()]);
    assert_eq!(intent.risks, [risk]);
    summary.community_description
}

fn cow_vectors() -> Vec<Value> {
    let mut suite: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/erc7730/local/eip712-CoW.tests.json"
    )))
    .unwrap();
    serde_json::from_value(suite["tests"].take()).unwrap()
}

fn field<'a>(description: &'a Description, label: &str) -> &'a FieldValue {
    &description
        .fields
        .iter()
        .find(|row| row.label == label)
        .unwrap_or_else(|| panic!("missing {label}"))
        .value
}

fn check_receiver(value: &FieldValue, receiver: Address) {
    let FieldValue::Address(party) = value else {
        panic!("missing receiver address")
    };
    assert_eq!(party.address, receiver);
    assert_eq!(party.display, receiver.to_checksum(None));
    assert_eq!(
        party.badge.as_deref(),
        receiver.is_zero().then_some("Order owner")
    );
}

#[test]
fn cow_signed_terms_match_the_deployment_vectors_in_both_dialogs() {
    for case in cow_vectors() {
        let data = &case["data"];
        let description = review_order(data).unwrap();
        assert_eq!(description.source, Source::WalletSignature);
        for expected in case["expected"]["fields"].as_array().unwrap() {
            let label = expected["label"].as_str().unwrap();
            let value = expected["value"].as_str().unwrap();
            match field(&description, label) {
                FieldValue::Text(text) => assert_eq!(text, value),
                FieldValue::Amount {
                    display,
                    raw,
                    contract,
                    ..
                } => {
                    let name = match label {
                        "Sell (maximum for buy orders)" => "sellAmount",
                        "Buy (minimum for sell orders)" => "buyAmount",
                        "Fee in sell token" => "feeAmount",
                        _ => panic!("unexpected amount {label}"),
                    };
                    assert_eq!(display.replace(',', ""), value);
                    assert_eq!(raw, data["message"][name].as_str().unwrap());
                    let token = if name == "buyAmount" {
                        "buyToken"
                    } else {
                        "sellToken"
                    };
                    let encoded: Address =
                        serde_json::from_value(data["message"][token].clone()).unwrap();
                    assert_eq!(
                        contract.as_ref().map(|token| token.address),
                        (encoded != Address::repeat_byte(0xee)).then_some(encoded)
                    );
                }
                recipient @ FieldValue::Address(_) => check_receiver(
                    recipient,
                    serde_json::from_value(data["message"]["receiver"].clone()).unwrap(),
                ),
                FieldValue::Child(_) | FieldValue::Token { .. } => panic!("unexpected order field"),
            }
        }
    }
}

#[test]
fn unsupported_cow_terms_drop_the_entire_description_in_both_dialogs() {
    let order = &cow_vectors()[0]["data"];
    for (field, invalid) in [
        ("kind", "Sell"),
        ("sellTokenBalance", "erc20 "),
        ("buyTokenBalance", "external"),
    ] {
        let mut data = order.clone();
        data["message"][field] = json!(invalid);
        assert!(review_order(&data).is_none());
    }
}

// A getter can change the amount the maker actually receives.
fn assert_reference_amount(order: &Description) {
    assert!(
        matches!(field(order, "Reference receive amount"), FieldValue::Amount {raw, ..} if raw == "2")
    );
}

#[test]
fn router_v6_zero_receiver_means_the_maker_in_both_dialogs() {
    let maker = Address::repeat_byte(0x33);
    for receiver in [Address::ZERO, Address::repeat_byte(0x44)] {
        let data = json!({
            "domain": {"name":"1inch Aggregation Router","version":"6","chainId":1,
                "verifyingContract":"0x111111125421cA6dc452d289314280a0f8842A65"},
            "primaryType":"Order",
            "types":{"Order":[
                {"type":"uint256","name":"salt"},{"type":"address","name":"maker"},
                {"type":"address","name":"receiver"},{"type":"address","name":"makerAsset"},
                {"type":"address","name":"takerAsset"},{"type":"uint256","name":"makingAmount"},
                {"type":"uint256","name":"takingAmount"},{"type":"uint256","name":"makerTraits"}
            ]},
            "message":{"salt":1,"maker":maker,"receiver":receiver,"makerTraits":(U256::ONE << 249_u32).to_string(),
                "makerAsset":address!("a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"),
                "takerAsset":Address::repeat_byte(0x22),"makingAmount":1,"takingAmount":2}
        });
        let order = review_order(&data).unwrap();
        assert!(
            matches!(field(&order, "From"), FieldValue::Address(value) if value.address == maker)
        );
        assert_reference_amount(&order);
        check_receiver(field(&order, "To"), receiver);
    }
}

#[test]
fn community_order_owner_is_distinct_from_the_signer_and_incomplete_terms_stay_generic() {
    let mut ophis = cow_vectors()[0]["data"].take();
    ophis["domain"]["chainId"] = json!(10);
    ophis["domain"]["verifyingContract"] = json!("0x310784c7FCE12d578dA6f53460777bAc9718B859");
    let description = review_order(&ophis).unwrap();
    assert_eq!(description.source, Source::CommunitySignature);
    check_receiver(field(&description, "Recipient"), Address::ZERO);

    let maker = Address::repeat_byte(0x33);
    let mut data = json!({
        "domain": {"name":"1inch Limit Order Protocol","version":"2","chainId":1,
            "verifyingContract":"0x119c71d3bbac22029622cbaec24854d3d32d2828"},
        "primaryType":"Order",
        "types":{"Order":[
            {"type":"uint256","name":"salt"},{"type":"address","name":"makerAsset"},
            {"type":"address","name":"takerAsset"},{"type":"address","name":"maker"},
            {"type":"address","name":"receiver"},{"type":"address","name":"allowedSender"},
            {"type":"uint256","name":"makingAmount"},{"type":"uint256","name":"takingAmount"},
            {"type":"bytes","name":"makerAssetData"},{"type":"bytes","name":"takerAssetData"},
            {"type":"bytes","name":"getMakerAmount"},{"type":"bytes","name":"getTakerAmount"},
            {"type":"bytes","name":"predicate"},{"type":"bytes","name":"permit"},
            {"type":"bytes","name":"interaction"}
        ]},
        "message":{"salt":1,"maker":maker,"makerAsset":address!("a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"),
            "takerAsset":Address::repeat_byte(0x22),"receiver":Address::ZERO,"allowedSender":Address::ZERO,
            "makingAmount":1,"takingAmount":2,"makerAssetData":"0x","takerAssetData":"0x",
            "getMakerAmount":"0x","getTakerAmount":"0x1111111111111111111111111111111111111111deadbeef","predicate":"0x","permit":"0x","interaction":"0x"}
    });
    let order = review_order(&data).unwrap();
    assert_reference_amount(&order);
    check_receiver(field(&order, "To"), Address::ZERO);
    assert!(matches!(field(&order, "From"), FieldValue::Address(value) if value.address == maker));
    let mut salted = data.clone();
    salted["domain"]["salt"] = json!(B256::ZERO);
    assert!(review_order(&salted).is_none());

    // Hex doubles the signed byte count. Preserve all bytes in raw review on overflow.
    for (kib, fits) in [(31, true), (32, false)] {
        data["message"]["interaction"] = json!(alloy::hex::encode_prefixed(vec![0xab; kib * 1024]));
        assert_eq!(review_order(&data).is_some(), fits);
    }
}

#[cfg(debug_assertions)]
#[test]
fn zero_permit2_expiration_follows_the_inclusion_timestamp() {
    use crate::root::{private_swap::WalletConnectFixture as Fixture, walletconnect::ui_fixture};

    for fixture in [Fixture::TypedData, Fixture::ListedBatch] {
        let mut data = ui_fixture::fixture_params(fixture, Address::ZERO, Address::ZERO)[1].take();
        data["domain"]["chainId"] = json!(42161);
        let details = &mut data["message"]["details"];
        let batch = details.is_array();
        let first = if batch { &mut details[0] } else { details };
        first["expiration"] = json!(0);
        let description = review_order(&data).unwrap();
        let mut expirations = description
            .fields
            .iter()
            .filter(|row| row.label == "Approval expires")
            .map(|row| &row.value);
        assert_eq!(
            expirations.next(),
            Some(&FieldValue::Text(
                "When the block timestamp passes the permit inclusion timestamp (0)".into()
            ))
        );
        if batch {
            assert_eq!(
                expirations.next(),
                Some(&FieldValue::Text("2027-02-01 00:00:00Z".into()))
            );
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn empty_safe_delegate_call_is_opaque_even_with_a_signed_value() {
    use super::super::community::Interpretation;
    use crate::root::{private_swap::WalletConnectFixture as Fixture, walletconnect::ui_fixture};

    let mut data =
        ui_fixture::fixture_params(Fixture::ListedSafe, Address::ZERO, Address::ZERO)[1].take();
    data["message"]["data"] = json!("0x");
    let ordinary = review_order(&data).unwrap();
    let transfer = &ordinary.children[0];
    assert!(matches!(
        transfer.interpretation,
        Interpretation::BuiltIn {
            kind: WalletConnectDecodedCallKind::NativeTransfer,
            ..
        }
    ));
    assert!(transfer.native_display.is_some());

    data["message"]["operation"] = json!(1);
    let delegated = review_order(&data).unwrap();
    let child = &delegated.children[0];
    assert!(child.delegate && delegated.partial);
    assert!(matches!(child.interpretation, Interpretation::Opaque(_)));
    assert_eq!(field(&delegated, "Value"), field(&ordinary, "Value"));
    assert_eq!(child.call.to, transfer.call.to);
    assert!(child.call.data.is_empty() && child.call.value.is_none());
    assert!(child.native_display.is_none());
}

fn wyvern_order() -> Value {
    let name = "Wyvern Exchange Contract";
    let plan = erc7730::typed_registry()
        .formats
        .iter()
        .find(|p| p.name.as_deref() == Some(name))
        .unwrap();
    let exchange = address!("7f268357a8c2552623316e2562d90e642bb538e5");
    json!({
        "domain":{"name":name,"version":"2.3","chainId":1,"verifyingContract":exchange},
        "primaryType":"Order", "types":plan.types,
        "message":{
            "exchange":exchange, "maker":Address::repeat_byte(0x11), "taker":Address::ZERO,
            "makerRelayerFee":0, "takerRelayerFee":0, "makerProtocolFee":0, "takerProtocolFee":0,
            "feeRecipient":Address::ZERO, "feeMethod":1, "side":1, "saleKind":0,
            "target":Address::repeat_byte(0x22), "howToCall":0, "calldata":"0x",
            "replacementPattern":"0x", "staticTarget":Address::ZERO, "staticExtradata":"0x",
            "paymentToken":Address::ZERO, "basePrice":1, "extra":0, "listingTime":0,
            "expirationTime":0, "salt":7, "nonce":1
        }
    })
}

#[test]
fn wyvern_zero_expiration_does_not_change_the_listing_time() {
    let order = review_order(&wyvern_order()).unwrap();
    assert_eq!(
        field(&order, "Expires"),
        &FieldValue::Text("No expiration (0)".into())
    );
    assert_eq!(
        field(&order, "Listing time"),
        &FieldValue::Text("1970-01-01 00:00:00Z".into())
    );
}

#[test]
fn wyvern_delegate_call_does_not_infer_an_allowance_on_the_code_contract() {
    use super::super::community::Interpretation;
    use alloy::{primitives::Bytes, sol_types::SolCall};

    alloy::sol! { function increaseAllowance(address spender, uint256 addedValue); }
    let reth = address!("ae78736Cd615f374D3085123A210448E74Fc6393");
    let payload = Bytes::from(
        increaseAllowanceCall {
            spender: Address::repeat_byte(0x33),
            addedValue: U256::from(42),
        }
        .abi_encode(),
    );
    let mut data = wyvern_order();
    data["message"]["target"] = json!(reth);
    data["message"]["calldata"] = json!(payload);
    let ordinary = review_order(&data).unwrap();
    assert!(matches!(
        ordinary.children[0].interpretation,
        Interpretation::Community(_)
    ));

    data["message"]["howToCall"] = json!(1);
    let delegated = review_order(&data).unwrap();
    let child = &delegated.children[0];
    assert!(child.delegate && delegated.partial);
    assert!(matches!(child.interpretation, Interpretation::Opaque(_)));
    assert_eq!(child.call.to, Some(reth));
    assert_eq!(child.call.data, payload);
}

#[test]
fn wyvern_rewritable_recipient_is_not_a_fixed_transfer() {
    use super::super::community::Interpretation;
    use alloy::{primitives::Bytes, sol_types::SolCall};

    alloy::sol! { function transferFrom(address from, address to, uint256 amount); }
    let signer = Address::repeat_byte(0x11);
    let transfer = transferFromCall {
        from: Address::repeat_byte(0x33),
        to: signer,
        amount: U256::from(42),
    };
    let template = Bytes::from(transfer.abi_encode());
    let mut data = wyvern_order();
    data["message"]["side"] = json!(0);
    data["message"]["calldata"] = json!(template);
    let mut mask = vec![0_u8; template.len()];
    for fixed_mask in [&[][..], mask.as_slice()] {
        data["message"]["replacementPattern"] = json!(alloy::hex::encode_prefixed(fixed_mask));
        let fixed = review_order(&data).unwrap();
        assert!(matches!(
            fixed.children[0].interpretation,
            Interpretation::BuiltIn {
                kind: WalletConnectDecodedCallKind::Erc20TransferFrom { to, .. },
                ..
            } if to == signer
        ));
    }

    // Only the second ABI word can be supplied by the matching order.
    mask[4 + 32..4 + 64].fill(0xff);
    data["message"]["replacementPattern"] = json!(alloy::hex::encode_prefixed(&mask));
    let order = review_order(&data).unwrap();
    let child = &order.children[0];
    assert!(matches!(
        child.interpretation,
        Interpretation::Opaque(erc7730::Failure::ReplaceableCalldata)
    ));
    assert!(order.partial);
    assert_eq!(child.call.data, template);
}
