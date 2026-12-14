use super::{Address, SolType, params, sol};

#[test]
fn memory_limit_applies_before_detokenizing_an_array() {
    // Exercise decoder accounting in isolation. The complete call cap would reject both.
    type Addresses = (sol::Array<sol::Address>,);
    let mut values = vec![Address::ZERO; 32_768];
    let encoded = Addresses::abi_encode_params(&(values.clone(),));
    assert_eq!(params::<Addresses>(&encoded).unwrap().0, values);
    values.push(Address::ZERO);
    let encoded = Addresses::abi_encode_params(&(values,));
    assert!(params::<Addresses>(&encoded).is_none());
}
