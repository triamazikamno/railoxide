use alloy::{
    dyn_abi::{PropertyDef, Resolver, TypeDef, TypedData},
    primitives::{Address, B256, Bytes, U256, address},
};
use serde_json::{Value as Json, json};

use super::{UMA, batch, children, stake_data};
use crate::{Failure, Operation, Value, evaluate_typed};

const PERMIT_TWO: Address = address!("000000000022D473030F116dDEE9F6B43aC78BA3");
const SIGNER: Address = Address::repeat_byte(0x11);

fn message(signature: &str, domain: Json, message: Json) -> TypedData {
    let mut resolver = Resolver::default();
    resolver.ingest_string(signature).unwrap();
    TypedData {
        primary_type: signature.split_once('(').unwrap().0.to_owned(),
        resolver,
        domain: serde_json::from_value(domain).unwrap(),
        message,
    }
}

fn describe(data: &TypedData) -> Option<Operation> {
    evaluate_typed(1, SIGNER, data)
}

fn order() -> Json {
    let mut vectors: Json =
        serde_json::from_str(include_str!("../../../local/eip712-CoW.tests.json")).unwrap();
    vectors["tests"][0]["data"].take()
}

#[test]
fn local_match_requires_the_signed_domain_and_exact_deployment() {
    let order = order();
    let data: TypedData = serde_json::from_value(order.clone()).unwrap();
    assert!(describe(&data).unwrap().is_local());
    assert!(evaluate_typed(56, SIGNER, &data).is_none());
    for (field, value) in [
        ("salt", json!(B256::ZERO)),
        ("name", json!("Gnosis Protocol ")),
        ("version", json!("v1")),
        ("chainId", Json::Null),
        ("chainId", json!(10)),
        ("verifyingContract", json!(SIGNER)),
    ] {
        let mut changed = order.clone();
        changed["domain"][field] = value;
        let changed: TypedData = serde_json::from_value(changed).unwrap();
        let chain = changed.domain.chain_id.map_or(1, |id| id.to::<u64>());
        assert!(evaluate_typed(chain, SIGNER, &changed).is_none(), "{field}");
    }
}

#[test]
fn exact_reachable_layout_is_required_even_with_identical_type_hash() {
    let original = message(
        "PermitSingle(PermitDetails details,address spender,uint256 sigDeadline)PermitDetails(address token,uint160 amount,uint48 expiration,uint48 nonce)",
        permit_domain(),
        json!({"details":{"token":UMA,"amount":42,"expiration":75,"nonce":7},
            "spender":SIGNER,"sigDeadline":777}),
    );
    assert!(describe(&original).is_some());
    // The plan uses expiration but never reads nonce. Every positional
    // binding would still succeed without checking the nested declaration.
    // alloy rejects this name when deserializing, so the declaration is built unchecked.
    let mut changed = original.clone();
    changed.resolver.ingest(TypeDef::new_unchecked(
        "PermitDetails".to_owned(),
        vec![
            PropertyDef::new_unchecked("address", "token"),
            PropertyDef::new_unchecked("uint160", "amount"),
            PropertyDef::new_unchecked("uint48", "expiration,uint48 nonce"),
        ],
    ));
    changed.message["details"]["expiration,uint48 nonce"] = json!(75);
    assert_eq!(
        original.encode_type().unwrap(),
        changed.encode_type().unwrap()
    );
    assert_eq!(original.type_hash().unwrap(), changed.type_hash().unwrap());
    assert!(changed.coerce().is_ok());
    assert!(describe(&changed).is_none());
}

#[test]
fn unsigned_extensions_and_equivalent_quantities_do_not_change_fields() {
    let mut equivalent = order();
    let original: TypedData = serde_json::from_value(equivalent.clone()).unwrap();
    equivalent["types"]["Other"] = json!([{"type":"uint256", "name":"salt"}]);
    equivalent["domain"]["url"] = json!("https://example.invalid");
    equivalent["message"]["amount"] = json!("0");
    equivalent["message"]["sellAmount"] = json!(2_500_000_000_u64);
    let equivalent: TypedData = serde_json::from_value(equivalent).unwrap();
    assert_eq!(
        original.eip712_signing_hash().unwrap(),
        equivalent.eip712_signing_hash().unwrap()
    );
    let fields = |data| describe(data).unwrap().description.unwrap().fields;
    let expected = fields(&original);
    let actual = fields(&equivalent);
    assert_eq!(expected.len(), actual.len());
    for (a, b) in expected.iter().zip(actual) {
        assert_eq!(a.value, b.value);
        assert_eq!(a.asset, b.asset);
        assert_eq!(a.visible, b.visible);
    }
}

#[test]
fn explicit_zero_verifier_cannot_be_substituted_for_an_omission() {
    let mut data = message(
        "HyperliquidTransaction:Withdraw(string hyperliquidChain,string destination,string amount,uint64 time)",
        json!({"name":"HyperliquidSignTransaction","version":"1","chainId":1,"verifyingContract":Address::ZERO}),
        json!({"hyperliquidChain":"Mainnet","destination":"0x1234","amount":"13","time":100}),
    );
    assert!(describe(&data).is_some());
    data.domain.verifying_contract = None;
    assert!(describe(&data).is_none());
}

fn permit_domain() -> Json {
    json!({"chainId":1, "verifyingContract":PERMIT_TWO, "name":"Permit2"})
}

#[test]
fn changed_permit_witness_type_misses_even_if_the_message_still_coerces() {
    let signature = concat!(
        "PermitWitnessTransferFrom(TokenPermissions permitted,address spender,uint256 nonce,uint256 deadline,LimitOrder witness)",
        "LimitOrder(OrderInfo info,address inputToken,uint256 inputAmount,OutputToken[] outputs)",
        "OrderInfo(address reactor,address swapper,uint256 nonce,uint256 deadline,address additionalValidationContract,bytes additionalValidationData)",
        "OutputToken(address token,uint256 amount,address recipient)",
        "TokenPermissions(address token,uint256 amount)"
    );
    let values = json!({
        "permitted":{"token":UMA,"amount":42},"spender":SIGNER,"nonce":12,"deadline":1200,
        "witness":{
            "info":{"reactor":SIGNER,"swapper":SIGNER,"nonce":3,"deadline":1000,
                "additionalValidationContract":Address::ZERO,"additionalValidationData":"0x"},
            "inputToken":UMA,"inputAmount":42,"outputs":[{"token":SIGNER,"amount":50,"recipient":SIGNER}]
        }
    });
    let data = message(signature, permit_domain(), values.clone());
    // Even matching spender and reactor addresses cannot prove a payout.
    let order = describe(&data).unwrap().description.unwrap();
    assert!(order.format.intent.starts_with("Permit2 transfer"));
    assert!(order.fields.iter().any(|field| {
        field.visible
            && field.value.uint() == Some(U256::from(50))
            && field
                .item
                .label
                .contains("Permit2 does not enforce payment")
    }));
    let changed = message(
        &signature.replace(
            "uint256 amount,address recipient",
            "uint160 amount,address recipient",
        ),
        permit_domain(),
        values,
    );
    assert!(changed.coerce().is_ok());
    assert!(describe(&changed).is_none());
}

#[test]
fn velora_minimum_only_applies_on_the_signed_chain() {
    let contract = address!("0000000000bbf5c5fd284e657f01bd000933c96d");
    let registry = crate::typed_registry();
    let id = registry
        .mappings
        .iter()
        .find(|((chain, address, _), _)| *chain == 1 && *address == contract)
        .unwrap()
        .1;
    let mut order = message(
        &registry.formats[usize::from(*id)].format.signature,
        json!({"chainId":1,"name":"Portikus","version":"2.0.0","verifyingContract":contract}),
        json!({
            "owner":SIGNER,"beneficiary":SIGNER,"srcToken":UMA,"destToken":SIGNER,
            "srcAmount":1,"destAmount":2,"expectedAmount":2,"deadline":1200,"kind":0,
            "nonce":1,"partnerAndFee":0,"permit":"0x","metadata":"0x",
            "bridge":{"protocolSelector":"0x00000000","destinationChainId":"1",
                "outputToken":SIGNER,"scalingFactor":0,"protocolData":"0x"}
        }),
    );
    assert!(describe(&order).is_some());
    order.message["bridge"] = json!({"protocolSelector":"0x12345678","destinationChainId":8453,
        "outputToken":UMA,"scalingFactor":-12,"protocolData":"0x"});
    assert!(order.coerce().is_ok());
    assert!(describe(&order).is_none());
}

#[test]
fn batch_pairs_amounts_with_tokens_and_counts_repeated_and_hidden_fields() {
    let maximum = "0xffffffffffffffffffffffffffffffffffffffff";
    let first = json!({"token":UMA,"amount":maximum,"expiration":75,"nonce":0});
    let second = json!({"token":SIGNER,"amount":10,"expiration":378,"nonce":1});
    let mut items = vec![first; 255];
    items[1] = second;
    let mut data = message(
        "PermitBatch(PermitDetails[] details,address spender,uint256 sigDeadline)PermitDetails(address token,uint160 amount,uint48 expiration,uint48 nonce)",
        permit_domain(),
        json!({"details":items,"spender":SIGNER,"sigDeadline":777}),
    );
    let fields = describe(&data).unwrap().description.unwrap().fields;
    assert_eq!(fields.len(), 512);
    assert_eq!(fields[1].value, Value::Uint(maximum.parse().unwrap(), 160));
    assert_eq!(fields[1].asset.unwrap().address, Some(UMA));
    assert_eq!(fields[2].value, Value::Uint(U256::from(75), 48));
    assert_eq!(fields[3].value, Value::Uint(U256::from(10), 160));
    assert_eq!(fields[3].asset.unwrap().address, Some(SIGNER));
    assert_eq!(fields[4].value, Value::Uint(U256::from(378), 48));
    assert!(!fields.last().unwrap().visible);
    let details = data.message["details"].as_array_mut().unwrap();
    details.push(details[0].clone());
    assert!(data.coerce().is_ok());
    assert!(describe(&data).is_none());
}

const IMPLEMENTATION: Address = address!("41675C099F32341bf84BFc5382aF534df5C7461a");

pub(super) fn safe(data: &Bytes, operation: u8) -> TypedData {
    message(
        "SafeTx(address to,uint256 value,bytes data,uint8 operation,uint256 safeTxGas,uint256 baseGas,uint256 gasPrice,address gasToken,address refundReceiver,uint256 nonce)",
        json!({"chainId":1,"verifyingContract":IMPLEMENTATION}),
        json!({"to":UMA,"value":7,"data":data,"operation":operation,"safeTxGas":0,"baseGas":0,
            "gasPrice":0,"gasToken":Address::ZERO,"refundReceiver":Address::ZERO,"nonce":42}),
    )
}

#[test]
fn only_signed_implementation_calls_are_inferred_with_their_operation_and_opaque_siblings() {
    let mut trailing = stake_data().to_vec();
    trailing.push(1);
    let payload = batch(vec![stake_data(), trailing.clone().into()]);
    for operation in [0, 1] {
        let mut data = safe(&payload, operation);
        let root = describe(&data).unwrap();
        let call = &children(&root)[0];
        assert_eq!(call.is_delegate_call(), operation == 1);
        assert_eq!(call.call.from, Some(IMPLEMENTATION));
        assert_eq!(call.call.value, (operation == 0).then_some(U256::from(7)));
        if operation == 0 {
            let [stake, opaque] = children(call) else {
                panic!("missing sibling")
            };
            assert!(stake.description.is_ok());
            assert_eq!(opaque.call.data.as_ref(), trailing);
            assert!(matches!(opaque.description, Err(Failure::Abi)));
        } else {
            // The multicall would dispatch against the caller's address.
            assert!(call.description.is_err());
            assert_eq!(call.call.data, payload);
        }
        assert!(root.is_partial());
        data.domain.verifying_contract = Some(SIGNER);
        assert!(describe(&data).is_none());
    }
}

#[test]
fn signed_root_counts_against_depth_and_call_limits() {
    let signed = |payload: &Bytes| describe(&safe(payload, 0)).unwrap();
    assert!(!signed(&batch(vec![stake_data(); 62])).is_partial());
    let full = signed(&batch(vec![stake_data(); 63]));
    assert!(matches!(
        children(&full)[0].description,
        Err(Failure::Calls)
    ));
    let mut nested = stake_data();
    for _ in 0..3 {
        nested = batch(vec![nested]);
    }
    assert!(!signed(&nested).is_partial());
    let over = signed(&batch(vec![nested]));
    let mut current = &over;
    for _ in 0..5 {
        current = &children(current)[0];
    }
    assert!(matches!(current.description, Err(Failure::Depth)));
}

#[test]
fn raw_function_bytes_do_not_create_a_child() {
    let data = message(
        "MetaTransaction(uint256 nonce,address from,bytes functionSignature)",
        json!({"name":"Rarible", "chainId":137, "verifyingContract":"0x7f19564c35c681099c0c857a7141836cf7edaa53"}),
        json!({"nonce":1,"from":SIGNER,"functionSignature":stake_data()}),
    );
    let root = evaluate_typed(137, SIGNER, &data).unwrap();
    assert!(children(&root).is_empty());
}
