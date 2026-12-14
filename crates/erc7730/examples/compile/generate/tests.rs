use alloy::{
    dyn_abi::DynSolType,
    primitives::{Address, B256, Bytes, I256},
    sol_types::SolValue,
};
use erc7730::{Value, decode};

fn decoder(signature: &str) -> u16 {
    let shape = DynSolType::parse(signature).unwrap();
    let index = crate::linked_shapes()
        .iter()
        .position(|s| *s == shape)
        .unwrap();
    u16::try_from(index).unwrap()
}

fn call(args: &[u8]) -> Vec<u8> {
    [&[0; 4][..], args].concat()
}

#[test]
fn scalar_validation_precedes_projection() {
    // All four decode as a word. Merely validating offsets would silently truncate them.
    for (signature, byte) in [
        ("(address,)", 0),
        ("(uint8,)", 30),
        ("(bool,)", 31),
        ("(bytes20,)", 20),
    ] {
        let mut word = [0; 32];
        word[byte] = 2;
        assert!(
            decode(decoder(signature), &call(&word)).is_none(),
            "{signature}"
        );
    }

    let shape = decoder("((address,address,bytes32),int32)");
    let mut encoded =
        call(&((Address::ZERO, Address::ZERO, B256::ZERO), -1_i32).abi_encode_params());
    assert_eq!(
        decode(shape, &encoded).unwrap()[1],
        Value::Int(I256::MINUS_ONE, 32)
    );
    encoded[4 + 3 * 32] = 0;
    assert!(decode(shape, &encoded).is_none());
}

#[test]
fn large_bytes_and_strings_count_the_selector_and_validate_utf8() {
    let bytes = decoder("(bytes,)");
    let string = decoder("(string,)");
    // The last whole word that fits after selector, offset and length.
    let len = (512 * 1024 - 4 - 64) / 32 * 32;
    let text = "a".repeat(len);
    let mut input = call(&(text.as_str(),).abi_encode_params());
    assert_eq!(decode(string, &input).unwrap(), [Value::String(text)]);
    input[68] = 0xff;
    assert!(decode(string, &input).is_none());
    assert_eq!(
        decode(bytes, &input).unwrap(),
        [Value::Bytes(Bytes::copy_from_slice(&input[68..]))]
    );

    let too_large = call(&("a".repeat(len + 1),).abi_encode_params());
    assert!(decode(bytes, &too_large).is_none());
    assert!(decode(string, &too_large).is_none());
}

#[test]
fn dynamic_arrays_reject_overlaps_and_excessive_lengths() {
    let shape = decoder("(bytes[],)");
    let mut input = call(&(vec![Bytes::from_static(b"abc"); 2],).abi_encode_params());
    assert!(decode(shape, &input).is_some());
    let original = input.clone();
    input.copy_within(68..100, 100);
    input.truncate(input.len() - 64);
    assert!(decode(shape, &input).is_none());

    let mut input = original;
    input[36..68].fill(0xff);
    assert!(decode(shape, &input).is_none());
}

#[test]
fn suffix_on_one_child_survives_the_outer_decode_but_fails_its_own() {
    let child = decoder("(address,)");
    let good = call(&(Address::ZERO,).abi_encode_params());
    let mut suffixed = good.clone();
    suffixed.extend([0xaa; 8]);
    let input =
        call(&(vec![Bytes::from(suffixed.clone()), Bytes::from(good)],).abi_encode_params());
    let args = decode(decoder("(bytes[],)"), &input).unwrap();
    let [Value::Array(children)] = args.as_slice() else {
        panic!()
    };
    let [Value::Bytes(first), Value::Bytes(second)] = children.as_slice() else {
        panic!()
    };
    assert_eq!(first.as_ref(), suffixed);
    assert!(decode(child, first).is_none());
    assert!(decode(child, second).is_some());
}

#[test]
fn every_linked_shape_accepts_canonical_arguments_and_rejects_suffixes() {
    use alloy::dyn_abi::DynSolValue as V;
    fn sample(ty: &DynSolType, count: usize) -> V {
        use DynSolType as T;
        match ty {
            T::Address => V::Address(Address::repeat_byte(7)),
            T::Uint(n) => V::Uint(alloy::primitives::U256::from(9), *n),
            T::Int(n) => V::Int(I256::MINUS_ONE, *n),
            T::Bool => V::Bool(true),
            T::Bytes => V::Bytes(vec![9]),
            T::String => V::String("sample".into()),
            T::FixedBytes(n) => V::FixedBytes(B256::right_padding_from(&[1]), *n),
            T::Tuple(fields) => V::Tuple(fields.iter().map(|t| sample(t, count)).collect()),
            T::Array(element) => V::Array(vec![sample(element, 2); count]),
            T::FixedArray(element, len) => V::FixedArray(vec![sample(element, 2); *len]),
            _ => panic!("missing sample for {ty}"),
        }
    }

    let shapes = crate::linked_shapes();
    assert_eq!(
        super::decoders(shapes).unwrap(),
        include_str!("../../../generated/decoders.rs")
    );
    for (id, ty) in shapes.iter().enumerate() {
        let id = u16::try_from(id).unwrap();
        let mut input = call(&sample(ty, 1).abi_encode_params());
        assert!(decode(id, &input).is_some(), "{ty}");
        // Scale the outer arrays together while keeping nested arrays small.
        let two = sample(ty, 2).abi_encode_params().len() + 4;
        if two > input.len() {
            let count = 1 + (512 * 1024 - input.len()) / (two - input.len());
            let large = call(&sample(ty, count).abi_encode_params());
            assert!(decode(id, &large).is_some(), "near the input cap: {ty}");
        }
        input.extend([0; 32]);
        assert!(decode(id, &input).is_none(), "{ty}");
    }
}
