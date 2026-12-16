//! Data shared by the maintainer compiler and the typed decoder's consumer.
//! Calldata uses deployment and selector. Typed messages use an independent index.

use std::collections::BTreeMap;

use alloy::{
    dyn_abi::Eip712Types,
    primitives::{Address, B256, Selector},
};
use serde::{Deserialize, Serialize};

mod formatter;
pub use formatter::*;

/// Typed signatures have no ABI selector. The full hash narrows the search
/// to one candidate whose primary type, declarations and domain must match.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedRegistry {
    pub mappings: BTreeMap<(u64, Address, B256), u16>,
    pub descriptors: Vec<Descriptor>,
    pub formats: Vec<TypedFormat>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedFormat {
    pub descriptor: u16,
    pub local: bool,
    pub name: Option<String>,
    pub version: Option<String>,
    pub primary_type: String,
    pub types: Eip712Types,
    /// Signed call versus delegate call selector, when specified.
    pub operation: Option<Binding>,
    /// Signed bit mask for the asset call in a Wyvern order.
    pub replacement_pattern: Option<Binding>,
    pub format: Format,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub deployments: BTreeMap<(u64, Address), u16>,
    pub descriptors: Vec<Descriptor>,
    pub formats: Vec<Format>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Descriptor {
    pub source: String,
    pub id: Option<String>,
    pub owner: Option<String>,
    pub contract_name: Option<String>,
    pub formats: BTreeMap<Selector, u16>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Format {
    /// Original key for coverage and diagnostics. Runtime bindings are positional.
    pub signature: String,
    /// ABI decoder ID. Unused for typed messages, which use Alloy coercion.
    pub shape: u16,
    pub intent: String,
    pub interpolation: Vec<Part>,
    pub fields: Vec<Field>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    Text(String),
    /// Zero-based index among leaf fields in display order, before expansion.
    Field(u16),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Field {
    Group {
        label: Option<String>,
        scope: Option<Binding>,
        iteration: Option<Iteration>,
        fields: Vec<Self>,
    },
    Item(Box<Item>),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub label: String,
    pub binding: Binding,
    pub formatter: Formatter,
    pub visibility: Visibility,
    pub encrypted_fallback: Option<String>,
    /// Text before and after the array index.
    pub separator: Option<(String, String)>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Iteration {
    Bundled,
    Sequential,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Visibility {
    #[default]
    Always,
    Optional,
    Never,
    IfNotIn(Vec<Literal>),
    MustMatch(Vec<Literal>),
    /// Display the bound chain ID only if it matches the request chain.
    /// A mismatch invalidates the entire description.
    RequireCurrentChain,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Literal {
    Text(String),
    Number(u64),
    Bool(bool),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Binding {
    To,
    From,
    Value,
    ChainId,
    Constant(String),
    Argument(Vec<Step>),
}

/// Steps start at the outer parameter tuple, including for relative group paths.
/// Repeated Each steps in a field and its parameters bind the same array indices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    Component(u16),
    Each,
    Index(i32),
    Slice(Option<i32>, Option<i32>),
}
