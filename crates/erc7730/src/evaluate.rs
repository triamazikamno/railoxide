//! Evaluate only the bundled plans. The tree is independent of mutable presentation
//! settings, including any built-in interpretations a consumer may prefer.

use std::{fmt, sync::LazyLock};

use alloy::primitives::{Address, Bytes, Selector, U256};

use crate::{
    Value, decode,
    plan::{Descriptor, Format, Formatter, Item, Registry},
};

mod binding;
mod fields;
mod text;
pub use text::TextBudget;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub chain_id: u64,
    pub to: Option<Address>,
    pub from: Option<Address>,
    pub value: Option<U256>,
    pub data: Bytes,
}

impl Call {
    #[must_use]
    pub fn selector(&self) -> Option<Selector> {
        self.data.get(..4).map(Selector::from_slice)
    }
}

/// Only the root is the actual transaction. Every child, including its sender,
/// target, chain and amount, is an inference from a community descriptor.
#[derive(Debug)]
pub struct Operation {
    pub call: Call,
    /// Zero-based in the enclosing operation, absent at the root.
    pub position: Option<usize>,
    pub description: Result<Description, Failure>,
}

impl Operation {
    /// Community coverage before a consumer applies any local interpretations.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        self.description.as_ref().is_ok_and(|description| {
            description
                .children
                .iter()
                .any(|child| child.description.is_err() || child.is_partial())
        })
    }
}

#[derive(Debug)]
pub struct Description {
    pub descriptor: &'static Descriptor,
    pub format: &'static Format,
    pub fields: Vec<Field>,
    /// Independent of field visibility, including for opaque operations.
    pub children: Vec<Operation>,
}

#[derive(Debug)]
pub struct Field {
    pub item: &'static Item,
    pub group: Option<&'static str>,
    /// Leaf number before expansion, for compiled interpolation references.
    pub index: usize,
    pub indices: Vec<usize>,
    pub visible: bool,
    pub value: Value,
    /// None when the field has no resolvable asset.
    pub asset: Option<Asset>,
    /// Position in the enclosing description's children.
    pub child: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asset {
    pub chain_id: u64,
    /// None denotes an explicitly native amount.
    pub address: Option<Address>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Deployment,
    Selector,
    Abi,
    Binding,
    Condition,
    Depth,
    Calls,
    Bytes,
    Fields,
    Text,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Failure {}

#[must_use]
pub fn registry() -> &'static Registry {
    static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
        // Only compiler output, round-tripped and linked by the publication gate.
        rmp_serde::from_slice(include_bytes!("../generated/registry.msgpack"))
            .expect("invalid compiled ERC-7730 registry")
    });
    &REGISTRY
}

struct Budget {
    calls: usize,
    bytes: usize,
    fields: usize,
}

#[must_use]
pub fn evaluate(call: Call) -> Operation {
    let mut budget = Budget {
        calls: 64 - 1, // The root already occupies one slot.
        bytes: 1024 * 1024,
        fields: 512,
    };
    budget.operation(call, None, 0)
}

impl Budget {
    fn operation(&mut self, call: Call, position: Option<usize>, depth: usize) -> Operation {
        let description = self.describe(&call, depth);
        Operation {
            call,
            position,
            description,
        }
    }

    fn describe(&mut self, call: &Call, depth: usize) -> Result<Description, Failure> {
        if depth > 4 {
            return Err(Failure::Depth);
        }
        self.bytes = self
            .bytes
            .checked_sub(call.data.len())
            .ok_or(Failure::Bytes)?;
        let registry = registry();
        let target = call.to.ok_or(Failure::Binding)?;
        let id = registry
            .deployments
            .get(&(call.chain_id, target))
            .ok_or(Failure::Deployment)?;
        let descriptor = &registry.descriptors[usize::from(*id)];
        let selector = call.selector().ok_or(Failure::Selector)?;
        let format_id = descriptor.formats.get(&selector).ok_or(Failure::Selector)?;
        let format = &registry.formats[usize::from(*format_id)];
        let args = Value::Tuple(decode(format.shape, &call.data).ok_or(Failure::Abi)?);
        let context = binding::Context { call, args: &args };
        let mut fields = fields::expand(&context, &format.fields, &mut self.fields)?;

        // Reserve every sibling before descent. A deeper subtree cannot crowd
        // out a later sibling, even if it runs out of calls partway through.
        let count = fields
            .iter()
            .filter(|f| matches!(f.item.formatter, Formatter::Calldata(_)))
            .count();
        self.calls = self.calls.checked_sub(count).ok_or(Failure::Calls)?;
        let mut children = Vec::with_capacity(count);
        for field in &mut fields {
            if let Formatter::Calldata(params) = &field.item.formatter {
                let child = context.child(field, params)?;
                field.child = Some(children.len());
                children.push(self.operation(child, field.child, depth + 1));
            }
        }
        Ok(Description {
            descriptor,
            format,
            fields,
            children,
        })
    }
}

#[cfg(test)]
mod tests;
