use alloy::{
    primitives::{Address, B256, Bytes, I256, U256},
    sol_types::{
        SolType, abi,
        sol_data::{self as sol, IntBitCount, SupportedInt},
    },
};

/// Positional values preserve the shape even when several formats name its fields differently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Address(Address),
    Bool(bool),
    Uint(U256, u16),
    Int(I256, u16),
    FixedBytes(B256, u8),
    Bytes(Bytes),
    String(String),
    Array(Vec<Self>),
    Tuple(Vec<Self>),
}

// Use Alloy's sign extension for both primitive and non-native widths (e.g. int24).
fn signed<const BITS: usize>(value: <IntBitCount<BITS> as SupportedInt>::Int) -> Value
where
    IntBitCount<BITS>: SupportedInt,
{
    let word = IntBitCount::<BITS>::tokenize_int(value);
    Value::Int(sol::Int::<256>::detokenize(word), BITS as u16)
}

const STRICT: abi::AbiDecoderConfig = abi::AbiDecoderConfig::new()
    .strict(true)
    .validate_allow_trailing_bytes(false)
    .memory_limit(1024 * 1024)
    .recursion_limit(16);

// Alloy Core 1.7.3's type error instantiates SOL_NAME even on success. Use the same
// steps as abi_decode_params_with_config without the 256-byte name buffer.
fn params<'a, T: SolType>(data: &'a [u8]) -> Option<T::RustType>
where
    T::Token<'a>: abi::TokenSeq<'a>,
{
    let token = abi::decode_params_with_config::<T::Token<'a>>(data, STRICT).ok()?;
    T::valid_token(&token).then(|| T::detokenize(token))
}

type Decoder = fn(&[u8]) -> Option<Vec<Value>>;
include!("../generated/decoders.rs");

pub const MAX_CALLDATA_BYTES: usize = 512 * 1024;

/// Decode one complete call using the shape selected by deployment and selector lookup.
/// Count the selector against the cap, even for an empty parameter list.
#[must_use]
pub fn decode(shape: u16, calldata: &[u8]) -> Option<Vec<Value>> {
    if calldata.len() > MAX_CALLDATA_BYTES {
        return None;
    }
    DECODERS.get(usize::from(shape))?(calldata.get(4..)?)
}

#[cfg(test)]
mod tests;
