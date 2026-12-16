//! EIP-712 dispatch and conversion of the exact Alloy values used for signing.

use std::sync::LazyLock;

use alloy::{
    dyn_abi::{DynSolValue, TypedData},
    primitives::{Address, Bytes, U256},
};

use super::{Budget, Call, Failure, Operation, Value, binding::Context};
use crate::plan::{TypedFormat, TypedRegistry};

#[must_use]
pub fn typed_registry() -> &'static TypedRegistry {
    static REGISTRY: LazyLock<TypedRegistry> = LazyLock::new(|| {
        rmp_serde::from_slice(include_bytes!("../../generated/typed.msgpack"))
            .expect("invalid compiled ERC-7730 typed registry")
    });
    &REGISTRY
}

/// Resolve a non-permit signature after wallet admission. The signer is only
/// context for field bindings. A signed domain must identify the deployment.
#[must_use]
pub fn evaluate_typed(chain_id: u64, signer: Address, data: &TypedData) -> Option<Operation> {
    let domain = &data.domain;
    if domain.salt.is_some() || domain.chain_id? != U256::from(chain_id) {
        return None;
    }
    let key = (chain_id, domain.verifying_contract?, data.type_hash().ok()?);
    let registry = typed_registry();
    let id = registry.mappings.get(&key)?;
    let plan = &registry.formats[usize::from(*id)];
    if plan
        .name
        .as_deref()
        .is_some_and(|name| domain.name.as_deref() != Some(name))
        || plan
            .version
            .as_deref()
            .is_some_and(|version| domain.version.as_deref() != Some(version))
    {
        return None;
    }
    evaluate_typed_plan(chain_id, signer, data, plan).ok()
}

// Alloy writes member names verbatim in encodeType. A name containing a
// comma can encode identically to two members, with different positions.
fn check_layout(data: &TypedData, plan: &TypedFormat) -> Result<(), Failure> {
    if data.primary_type != plan.primary_type {
        return Err(Failure::Binding);
    }
    let declarations = data
        .resolver
        .linearize(&data.primary_type)
        .map_err(|_| Failure::Binding)?;
    if declarations.len() != plan.types.len()
        || declarations
            .iter()
            .any(|ty| plan.types.get(ty.type_name()).map(Vec::as_slice) != Some(ty.props()))
    {
        return Err(Failure::Binding);
    }
    Ok(())
}

/// Maintainer fixture check only. This exercises the field plan independently
/// of domain eligibility (notably the chainless Rarible fixture).
#[doc(hidden)]
pub fn evaluate_typed_plan(
    chain_id: u64,
    signer: Address,
    data: &TypedData,
    plan: &'static TypedFormat,
) -> Result<Operation, Failure> {
    check_layout(data, plan)?;
    let call = Call {
        chain_id,
        to: data.domain.verifying_contract,
        from: Some(signer),
        value: None,
        data: Bytes::new(),
    };
    let mut budget = Budget::default();
    let coerced = data.coerce().map_err(|_| Failure::Binding)?;
    let mut array_items = budget.fields;
    let args = positional(coerced, &mut array_items)?;
    let descriptor = &typed_registry().descriptors[usize::from(plan.descriptor)];
    let context = Context {
        call: &call,
        args: &args,
    };
    let description = budget.expand(&context, 0, descriptor, &plan.format, Some(plan))?;
    Ok(Operation {
        call,
        position: None,
        description: Ok(description),
        delegate_call: false,
    })
}

// Tuple widths and depth are fixed by the matched declarations. Bound the
// dynamic fan-out *before* allocating each array, even for hidden fields.
// Consume Alloy's strings and byte buffers by move. Field expansion charges
// the actual display plan separately, including repeated uses of each value.
fn positional(value: DynSolValue, remaining: &mut usize) -> Result<Value, Failure> {
    use DynSolValue as V;
    Ok(match value {
        V::Address(v) => Value::Address(v),
        V::Bool(v) => Value::Bool(v),
        V::Uint(v, bits) => Value::Uint(v, bits.try_into().map_err(|_| Failure::Binding)?),
        V::Int(v, bits) => Value::Int(v, bits.try_into().map_err(|_| Failure::Binding)?),
        V::FixedBytes(v, len) => {
            Value::FixedBytes(v, len.try_into().map_err(|_| Failure::Binding)?)
        }
        V::Bytes(v) => Value::Bytes(v.into()),
        V::String(v) => Value::String(v),
        V::Array(values) | V::FixedArray(values) => {
            *remaining = remaining.checked_sub(values.len()).ok_or(Failure::Fields)?;
            Value::Array(members(values, remaining)?)
        }
        V::Tuple(values) | V::CustomStruct { tuple: values, .. } => {
            Value::Tuple(members(values, remaining)?)
        }
        V::Function(_) => return Err(Failure::Binding),
    })
}

fn members(values: Vec<DynSolValue>, remaining: &mut usize) -> Result<Vec<Value>, Failure> {
    values
        .into_iter()
        .map(|value| positional(value, remaining))
        .collect()
}
