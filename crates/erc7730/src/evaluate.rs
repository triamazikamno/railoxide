//! Evaluate only the bundled plans. The tree is independent of mutable presentation
//! settings, including any built-in interpretations a consumer may prefer.

use std::{fmt, sync::LazyLock};

use alloy::primitives::{Address, Bytes, Selector, U256};

use crate::{
    Value, decode,
    plan::{Descriptor, Format, Formatter, Item, Registry, TypedFormat},
};

mod binding;
mod fields;
mod text;
mod typed;
pub use text::TextBudget;
pub use typed::{evaluate_typed, evaluate_typed_plan, typed_registry};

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

/// The root represents a transaction or a typed signature. Every child, including
/// its sender, target, chain and amount, is inferred from a descriptor.
#[derive(Debug)]
pub struct Operation {
    pub call: Call,
    /// Zero-based in the enclosing operation, absent at the root.
    pub position: Option<usize>,
    pub description: Result<Description, Failure>,
    delegate_call: bool,
}

impl Operation {
    #[must_use]
    pub const fn is_delegate_call(&self) -> bool {
        self.delegate_call
    }

    #[must_use]
    pub fn is_local(&self) -> bool {
        self.description.as_ref().is_ok_and(Description::is_local)
    }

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
    typed: Option<&'static TypedFormat>,
}

impl Description {
    #[must_use]
    pub const fn is_typed(&self) -> bool {
        self.typed.is_some()
    }

    #[must_use]
    pub fn is_local(&self) -> bool {
        self.typed.is_some_and(|plan| plan.local)
    }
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
    /// The matching order can change the signed calldata before execution.
    ReplaceableCalldata,
    /// The target supplies code but the caller owns the execution context.
    DelegateCall,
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
    Operation {
        description: Budget::default().describe(&call, 0, None),
        call,
        position: None,
        delegate_call: false,
    }
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            calls: 64 - 1, // The root already occupies one slot.
            bytes: 1024 * 1024,
            fields: 512,
        }
    }
}

impl Budget {
    fn describe(
        &mut self,
        call: &Call,
        depth: usize,
        opaque: Option<Failure>,
    ) -> Result<Description, Failure> {
        if depth > 4 {
            return Err(Failure::Depth);
        }
        self.bytes = self
            .bytes
            .checked_sub(call.data.len())
            .ok_or(Failure::Bytes)?;
        if let Some(reason) = opaque {
            return Err(reason);
        }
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
        self.expand(&context, depth, descriptor, format, None)
    }

    fn expand(
        &mut self,
        context: &binding::Context<'_>,
        depth: usize,
        descriptor: &'static Descriptor,
        format: &'static Format,
        typed: Option<&'static TypedFormat>,
    ) -> Result<Description, Failure> {
        let delegate_call =
            context.delegate_call(typed.and_then(|plan| plan.operation.as_ref()))?;
        // A Wyvern mask can change even the selector. A delegated target
        // supplies code only, so neither its own plan nor its child bindings
        // can establish effects on the target's storage.
        let opaque =
            if context.replaceable(typed.and_then(|plan| plan.replacement_pattern.as_ref()))? {
                Some(Failure::ReplaceableCalldata)
            } else if delegate_call {
                Some(Failure::DelegateCall)
            } else {
                None
            };
        let mut fields = fields::expand(context, &format.fields, &mut self.fields)?;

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
                let mut child = context.child(field, params)?;
                // DELEGATECALL takes no value argument. Keep the signed field
                // on the parent, but do not bind it as the child's @.value.
                if delegate_call {
                    child.value = None;
                }
                field.child = Some(children.len());
                children.push(Operation {
                    description: self.describe(&child, depth + 1, opaque),
                    call: child,
                    position: field.child,
                    delegate_call,
                });
            }
        }
        Ok(Description {
            descriptor,
            format,
            fields,
            children,
            typed,
        })
    }
}

#[cfg(test)]
mod tests;
