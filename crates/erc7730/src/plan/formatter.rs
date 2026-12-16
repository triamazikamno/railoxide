use std::collections::BTreeMap;

use alloy::primitives::{Address, U256};
use serde::{Deserialize, Serialize};

use super::Binding;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Formatter {
    Unspecified,
    Raw,
    Amount,
    Duration,
    ChainId,
    Timestamp,
    Unit {
        base: String,
        decimals: u8,
        prefix: bool,
    },
    Enum(BTreeMap<String, String>),
    AddressName {
        types: Vec<AddressType>,
        sources: Vec<NameSource>,
        sender_address: Vec<Address>,
    },
    NftName(AddressSource),
    TokenTicker(Option<Chain>),
    TokenAmount(Box<TokenAmount>),
    Calldata(Box<Calldata>),
    /// Zero expires at the timestamp of the block that processes the permit.
    Permit2Expiration,
    /// Zero means the order has no expiration time.
    WyvernExpiration,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TokenAmount {
    pub token: Option<AddressSource>,
    pub chain: Option<Chain>,
    pub native_currency_address: Vec<Address>,
    pub threshold: Option<(U256, String)>,
}

/// The child selector is always part of the bound calldata at this pin.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Calldata {
    pub callee: AddressSource,
    pub spender: Option<AddressSource>,
    pub amount: Option<Binding>,
    pub chain_id: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum AddressSource {
    Literal(Address),
    Path(Binding),
    Map {
        key: Binding,
        /// Decimal integers or checksummed addresses.
        values: BTreeMap<String, Address>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Chain {
    Literal(u64),
    Path(Binding),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AddressType {
    Eoa,
    Contract,
    Wallet,
    Token,
    Collection,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NameSource {
    Local,
    Ens,
}
