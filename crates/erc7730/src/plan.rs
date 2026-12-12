//! Data shared by the maintainer compiler and the typed decoder's consumer.
//! Each deployment selects one descriptor. Each selector then selects one plan.

use std::collections::BTreeMap;

use alloy::primitives::{Address, Selector};
use serde::{Deserialize, Serialize};

mod formatter;
pub use formatter::*;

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
