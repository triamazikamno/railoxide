//! A fixture on one vault does not exercise another vault's inherited bindings.
//! Use Alloy to *encode* a sample for every gap, then use normal lookup and
//! typed decoding. No dynamic ABI decoding is needed in the runner.

use alloy::{
    dyn_abi::{DynSolType as T, DynSolValue as V},
    primitives::{Address, B256, I256, Selector, U256},
};
use erc7730::{
    Call, Operation, evaluate,
    plan::{Binding, Descriptor, Field, Format, Formatter, Step},
    registry,
};
use eyre::{OptionExt, Result, ensure, eyre};
use serde_json::json;

use super::{presentation, signature};

pub(super) fn check(descriptor: &Descriptor, selector: Selector, format: &Format) -> Result<()> {
    let registry = registry();
    let (&(chain_id, target), _) = registry
        .deployments
        .iter()
        .find(|&(_, &id)| registry.descriptors[usize::from(id)].source == descriptor.source)
        .ok_or_eyre("descriptor has no deployment")?;
    let function = signature::parse(&format.signature)?;
    ensure!(function.selector() == selector, "incorrect selector");
    let args = arguments(&function)?;
    let mut data = selector.to_vec();
    data.extend(args.abi_encode_params());
    let operation = evaluate(Call {
        chain_id,
        to: Some(target),
        from: Some(Address::repeat_byte(0x77)),
        value: Some(U256::from(9)),
        data: data.into(),
    });
    let result = operation
        .description
        .as_ref()
        .map_err(|why| eyre!("opaque: {why}"))?;
    ensure!(
        result.descriptor.source == descriptor.source
            && result.format.signature == format.signature,
        "incorrect descriptor or format"
    );
    let mut expected = Vec::new();
    expansions(&format.fields, &mut expected);
    let mut counts = vec![0; expected.len()];
    for field in &result.fields {
        *counts.get_mut(field.index).ok_or_eyre("unexpected field")? += 1;
        if let Formatter::Calldata(params) = &field.item.formatter {
            let child = field
                .child
                .and_then(|i| result.children.get(i))
                .ok_or_eyre("missing child")?;
            ensure!(
                child.call.to.is_some()
                    && child.call.data.len() == 4
                    && params.amount.is_some() == child.call.value.is_some(),
                "incomplete child binding"
            );
        }
    }
    ensure!(
        counts == expected,
        "expected expansions {expected:?}, got {counts:?}"
    );
    check_display(&operation, &descriptor.source, &function.name)
}

fn arguments(function: &alloy::json_abi::Function) -> Result<V> {
    let mut args = sample(&signature::shape(function)?, 1)?;
    let V::Tuple(values) = &mut args else {
        return Err(eyre!("expected function parameters"));
    };
    for (param, value) in function.inputs.iter().zip(values) {
        match param.name.as_str() {
            // The high bits in Clipper's deadline must not affect its low four bytes.
            "goodUntil" => *value = V::Uint(U256::from(0x1_0000_003c_u64), 256),
            "interestRateMode" => *value = V::Uint(U256::from(2), 256),
            "data" if function.name.ends_with("OnBalancerV2") => *value = balancer_data(),
            _ => {}
        }
    }
    Ok(args)
}

// Each dynamic dimension has two distinct elements. The pin's only fixed
// array has fixture coverage and none of these gaps iterate a fixed array.
fn expansions(fields: &[Field], expected: &mut Vec<usize>) {
    for field in fields {
        match field {
            Field::Group { fields, .. } => expansions(fields, expected),
            Field::Item(item) => {
                let count = match &item.binding {
                    Binding::Argument(steps) => {
                        1 << steps.iter().filter(|s| **s == Step::Each).count()
                    }
                    _ => 1,
                };
                expected.push(count);
            }
        }
    }
}

fn sample(ty: &T, seed: u8) -> Result<V> {
    Ok(match ty {
        T::Address => V::Address(Address::repeat_byte(seed)),
        T::Uint(n) => V::Uint(U256::from(seed), *n),
        T::Int(n) => V::Int(-I256::try_from(seed)?, *n),
        T::Bool => V::Bool(seed.is_multiple_of(2)),
        T::Bytes => V::Bytes(vec![seed; 4]),
        T::String => V::String(format!("sample {seed}")),
        T::FixedBytes(n) => V::FixedBytes(B256::right_padding_from(&[seed; 32][..*n]), *n),
        T::Tuple(types) => V::Tuple(
            types
                .iter()
                .enumerate()
                .map(|(i, t)| sample(t, seed + u8::try_from(i)?))
                .collect::<Result<_>>()?,
        ),
        T::Array(t) => V::Array(vec![sample(t, seed)?, sample(t, seed + 1)?]),
        T::FixedArray(t, n) => V::FixedArray(
            (0..*n)
                .map(|i| sample(t, seed + u8::try_from(i)?))
                .collect::<Result<_>>()?,
        ),
        _ => return Err(eyre!("unsupported sample type {ty}")),
    })
}

fn balancer_data() -> V {
    let mut data = vec![0; 356];
    data[0] = 82; // Single swap
    data[304..324].fill(0x55);
    data[336..356].fill(0x66);
    V::Bytes(data)
}

// Exercise the negative index, packed deadline, token slices and units that
// have no upstream example. Expectations come from the source descriptors.
fn check_display(operation: &Operation, source: &str, name: &str) -> Result<()> {
    let provider = provider(name)?;
    let actual = presentation::render(operation, &provider)?;
    match (source, name) {
        ("registry/1inch/calldata-AggregationRouterV4-eth.json", "unoswap") => {
            ensure!(
                actual["fields"][3]
                    == json!({
                        "label": "Last pool", "value": "0x0505050505050505050505050505050505050505"
                    }),
                "expected the second pool, got {actual}"
            );
        }
        ("registry/1inch/calldata-AggregationRouterV6.json", "clipperSwap") => {
            ensure!(
                actual["fields"][3]
                    == json!({
                        "label": "Expiration time", "value": "1970-01-01 00:01:00Z"
                    }),
                "wrong packed deadline: {actual}"
            );
        }
        (
            "registry/paraswap/calldata-AugustusSwapper-v6.2.json",
            "swapExactAmountInOnBalancerV2",
        ) => {
            ensure!(
                actual["fields"]
                    == json!([
                        {"label":"Swap type","value":"Single swap"},
                        {"label":"Amount to Send","value":"1 SRC"},
                        {"label":"Minimum to Receive","value":"2 DST"},
                        {"label":"Beneficiary","value":"0x0000000000000000000000000000000000000005"}
                    ]),
                "wrong packed token bindings: {actual}"
            );
        }
        ("registry/celo/calldata-celo_validators.json", "registerValidatorGroup") => {
            ensure!(
                actual["fields"]
                    == json!([
                        {"label":"Commission","value":"0.0000000000000000000001%"}
                    ]),
                "wrong commission scaling: {actual}"
            );
        }
        ("registry/opencover/calldata-Quote.json", "submitQuote") => {
            ensure!(
                actual
                    == json!({
                        "intent":"Buy cover","interpolatedIntent":"Buy cover in USDT","owner":"OpenCover",
                        "fields":[
                            {"label":"Cover asset","value":"USDT"},
                            {"label":"Cover amount","value":"4"},
                            {"label":"Cover duration","value":"8days"},
                            {"label":"Payment asset","value":"cbBTC"},
                            {"label":"Premium amount","value":"6"},
                            {"label":"Fee amount","value":"7"}
                        ]
                    }),
                "wrong quote fields: {actual}"
            );
        }
        _ => {}
    }
    Ok(())
}

fn provider(name: &str) -> Result<presentation::Provider> {
    if name.ends_with("OnBalancerV2") {
        serde_json::from_value(json!({"tokens":{
            "0x5555555555555555555555555555555555555555": {"symbol":"SRC","decimals":0,"name":"Source"},
            "0x6666666666666666666666666666666666666666": {"symbol":"DST","decimals":0,"name":"Destination"}
        }})).map_err(Into::into)
    } else {
        Ok(presentation::Provider::default())
    }
}
