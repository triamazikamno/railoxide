use erc7730::plan::{Binding, Field, Step};
use serde_json::{Value, json};

use super::{Compiler, generate};

#[test]
fn shared_decoder_keeps_nested_names_local_to_each_signature() {
    use Step::{Component, Each};

    let mut compiler = Compiler::default();
    let mut rule =
        json!({"intent":"Buy", "fields":[{"path":"orders.[].bid.amount","label":"Offer"}]});
    for (signature, index) in [
        (
            "sell((address token,(uint24 amount,uint24 limit) bid)[] orders)",
            0,
        ),
        (
            "buy((address asset,(uint24 limit,uint24 amount) bid)[] orders)",
            1,
        ),
    ] {
        let (_, id) = compiler.format(&Value::Null, signature, &rule).unwrap();
        let format = &compiler.registry.formats[usize::from(id)];
        let [Field::Item(item)] = format.fields.as_slice() else {
            panic!()
        };
        assert_eq!(
            item.binding,
            Binding::Argument(vec![Component(0), Each, Component(1), Component(index)])
        );
    }
    assert_eq!(compiler.shapes.len(), 1);
    let rust = generate::decoders(&compiler.shapes).unwrap();
    let key = "inject((address a,(uint24 amount,uint24 b) bid)[] orders)";
    rule["intent"] = json!("\"); compile_error!(\"unexpected text\"); //");
    compiler.format(&Value::Null, key, &rule).unwrap();
    assert_eq!(generate::decoders(&compiler.shapes).unwrap(), rust);

    let wide = "sell((address token,(uint32 amount,uint24 limit) bid)[] orders)";
    compiler.format(&Value::Null, wide, &rule).unwrap();
    assert_eq!(compiler.shapes.len(), 2);
}

#[test]
fn rejects_ambiguous_dispatch_and_unrepresentable_display_rules() {
    use super::{compile, source::Descriptor};
    use alloy::primitives::Address;

    let valid = json!({"intent":"Burn","fields":[{"path":"amount","label":"Amount"}]});
    let key = "burn(uint256 amount)";
    let check = |formats| {
        let source = Descriptor {
            deployments: [(1, Address::ZERO)].into(),
            doc: json!({"display":{"formats":formats}}),
        };
        compile(&[("token.json".into(), source)].into())
    };
    check(json!({key:valid})).unwrap();
    // Two distinct canonical signatures with selector 0x42966c68.
    let collision = json!({key:valid, "collate_propagate_storage(bytes16 data)":{"intent":"Store","fields":[]}});
    let error = check(collision).unwrap_err();
    assert!(format!("{error:#}").contains("selector collision"));

    for bad in [
        json!({"fields":[{"label":"Amount", "path":"missing"}]}),
        json!({"fields":[{"label":"Amount", "path":"amount.[]"}]}),
        json!({"fields":[{"label":"Amount", "path":"amount","format":"unknown"}]}),
        json!({"fields":[{"label":"Call","path":"amount","format":"calldata","params":{"calleePath":"@.to"}}]}),
        json!({"fields":[{"label":"Amount","path":"amount","format":"tokenAmount","params":{"tokenPath":"missing"}}]}),
        json!({"fields":[{"label":"Ticker","value":"$.metadata.constants.missing"}]}),
        json!({"interpolatedIntent":"Burn {missing}"}),
        json!({"if":{"path":"amount"}}),
    ] {
        let mut rule = valid.clone();
        rule.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        let error = check(json!({key:rule})).unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("token.json") && message.contains(key),
            "{message}"
        );
    }
}

#[test]
fn pinned_lookup_preserves_inherited_vault_bindings_and_explicit_conduits() {
    use alloy::primitives::{address, fixed_bytes};
    use erc7730::plan::{AddressSource, Formatter, Registry};

    let registry: Registry =
        rmp_serde::from_slice(include_bytes!("../../generated/registry.msgpack")).unwrap();
    let vault = registry.deployments[&(1, address!("95EeF579155cd2C5510F312c8fA39208c3Be01a8"))];
    let deposit = registry.descriptors[usize::from(vault)].formats[&fixed_bytes!("6e553f65")];
    let [Field::Item(amount), Field::Item(ticker), _] =
        registry.formats[usize::from(deposit)].fields.as_slice()
    else {
        panic!()
    };
    let Formatter::TokenAmount(params) = &amount.formatter else {
        panic!()
    };
    assert_eq!(
        params.token,
        Some(AddressSource::Literal(address!(
            "dAC17F958D2ee523a2206206994597C13D831ec7"
        )))
    );
    assert_eq!(ticker.binding, Binding::Constant("Re7USDT".into()));

    let conduits: Vec<_> = registry
        .deployments
        .iter()
        .filter(|(_, id)| {
            registry.descriptors[usize::from(**id)].source
                == "registry/railnet/calldata-Conduit.json"
        })
        .collect();
    assert_eq!(conduits.len(), 6);
    assert!(conduits.iter().all(|((chain, _), id)| {
        *chain == 1
            && registry.descriptors[usize::from(**id)]
                .formats
                .contains_key(&fixed_bytes!("50bb3af4"))
    }));
    assert!(
        !registry
            .deployments
            .contains_key(&(1, address!("9A103cf026824Af04395e09516e68D96fcE6DC7a")))
    );
}
