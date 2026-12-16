use alloy::primitives::{Address, Bytes, U256};

use super::{Asset, Call, Failure, Field, Value};
use crate::plan::{AddressSource, Binding, Calldata, Chain, Formatter, Step};

impl Value {
    /// Interpret a display quantity, including a big-endian byte slice.
    #[must_use]
    pub fn uint(&self) -> Option<U256> {
        match self {
            Self::Uint(n, _) => Some(*n),
            Self::Int(n, _) => (*n).try_into().ok(),
            Self::Bytes(b) => U256::try_from_be_slice(b),
            Self::FixedBytes(b, len) => U256::try_from_be_slice(b.get(..usize::from(*len))?),
            _ => None,
        }
    }

    /// Packed asset identifiers may carry flags above the address.
    #[must_use]
    pub fn address(&self) -> Option<Address> {
        match self {
            Self::Address(address) => Some(*address),
            Self::String(s) => s.parse().ok(),
            Self::Uint(n, _) => Some(Address::from_word((*n).into())),
            Self::Bytes(b) => address_bytes(b),
            Self::FixedBytes(b, len) => address_bytes(b.get(..usize::from(*len))?),
            _ => None,
        }
    }

    fn slice(&self, start: Option<i32>, end: Option<i32>) -> Option<Self> {
        let bytes = match self {
            Self::Bytes(b) => b.clone(),
            Self::String(s) => Bytes::copy_from_slice(s.as_bytes()),
            Self::FixedBytes(b, len) => Bytes::copy_from_slice(b.get(..usize::from(*len))?),
            Self::Uint(n, bits) => integer_bytes(*n, *bits),
            Self::Int(n, bits) => integer_bytes(n.into_raw(), *bits),
            _ => return None,
        };
        // ERC-7730 byte slices select only available bytes. In particular
        // [0:32] of an empty bytes value remains an empty byte string.
        let bound = |i| offset(i, bytes.len()).unwrap_or(0).min(bytes.len());
        let start = start.map_or(0, bound);
        let end = end.map_or(bytes.len(), bound);
        (start <= end).then(|| Self::Bytes(bytes.slice(start..end)))
    }
}

fn integer_bytes(n: U256, bits: u16) -> Bytes {
    Bytes::copy_from_slice(&n.to_be_bytes::<32>()[32 - usize::from(bits / 8)..])
}

fn address_bytes(data: &[u8]) -> Option<Address> {
    match data.len() {
        20 => Some(Address::from_slice(data)),
        32 => Some(Address::from_slice(&data[12..])),
        _ => None,
    }
}

fn offset(index: i32, len: usize) -> Option<usize> {
    if index < 0 {
        len.checked_sub(index.unsigned_abs() as usize)
    } else {
        index.try_into().ok()
    }
}

pub(super) struct Context<'a> {
    pub call: &'a Call,
    pub args: &'a Value,
}

impl Context<'_> {
    /// Walk a field's arrays lazily. Parameter bindings use the same path
    /// evaluator with the field's indices already supplied, never a product.
    pub(super) fn visit(
        &self,
        binding: &Binding,
        indices: &mut Vec<usize>,
        mut emit: impl FnMut(&Value, &[usize]) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        if let Binding::Argument(steps) = binding {
            return walk(self.args, steps, indices, 0, &mut emit);
        }
        let value = match binding {
            Binding::To => Value::Address(self.call.to.ok_or(Failure::Binding)?),
            Binding::From => Value::Address(self.call.from.ok_or(Failure::Binding)?),
            Binding::Value => Value::Uint(self.call.value.ok_or(Failure::Binding)?, 256),
            Binding::ChainId => Value::Uint(U256::from(self.call.chain_id), 256),
            Binding::Constant(text) => Value::String(text.clone()),
            Binding::Argument(_) => unreachable!(),
        };
        emit(&value, indices)
    }

    fn resolve<T>(
        &self,
        binding: &Binding,
        indices: &[usize],
        get: impl Fn(&Value) -> Option<T>,
    ) -> Result<T, Failure> {
        let mut result = None;
        self.visit(binding, &mut indices.to_vec(), |value, _| {
            result = get(value);
            Ok(())
        })?;
        result.ok_or(Failure::Binding)
    }

    fn address(
        &self,
        source: &AddressSource,
        indices: &[usize],
    ) -> Result<Option<Address>, Failure> {
        match source {
            AddressSource::Literal(address) => Ok(Some(*address)),
            AddressSource::Path(path) => self.resolve(path, indices, Value::address).map(Some),
            AddressSource::Map { key, values } => {
                let key = self.resolve(key, indices, |v| match v {
                    Value::Address(a) => Some(a.to_checksum(None)),
                    Value::Uint(n, _) => Some(n.to_string()),
                    _ => None,
                })?;
                Ok(values.get(&key).copied())
            }
        }
    }

    fn chain(&self, chain: Option<&Chain>, indices: &[usize]) -> Result<u64, Failure> {
        match chain {
            None => Ok(self.call.chain_id),
            Some(Chain::Literal(id)) => Ok(*id),
            Some(Chain::Path(path)) => self.resolve(path, indices, |v| v.uint()?.try_into().ok()),
        }
    }

    pub(super) fn asset(
        &self,
        formatter: &Formatter,
        value: &Value,
        indices: &[usize],
    ) -> Result<Option<Asset>, Failure> {
        let (chain, address) = match formatter {
            Formatter::Amount => (None, None),
            Formatter::TokenAmount(params) => {
                let Some(source) = &params.token else {
                    return Ok(None);
                };
                let Some(address) = self.address(source, indices)? else {
                    return Ok(None);
                };
                let native = params.native_currency_address.contains(&address);
                (params.chain.as_ref(), (!native).then_some(address))
            }
            Formatter::TokenTicker(chain) => (
                chain.as_ref(),
                Some(value.address().ok_or(Failure::Binding)?),
            ),
            Formatter::NftName(source) => (
                None,
                Some(self.address(source, indices)?.ok_or(Failure::Binding)?),
            ),
            _ => return Ok(None),
        };
        Ok(Some(Asset {
            chain_id: self.chain(chain, indices)?,
            address,
        }))
    }

    pub(super) fn delegate_call(&self, binding: Option<&Binding>) -> Result<bool, Failure> {
        let Some(path) = binding else {
            return Ok(false);
        };
        match self.resolve(path, &[], |v| u8::try_from(v.uint()?).ok())? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Failure::Condition),
        }
    }

    pub(super) fn replaceable(&self, binding: Option<&Binding>) -> Result<bool, Failure> {
        let Some(path) = binding else {
            return Ok(false);
        };
        self.resolve(path, &[], |value| match value {
            Value::Bytes(mask) => Some(mask.iter().any(|&byte| byte != 0)),
            _ => None,
        })
    }

    pub(super) fn child(&self, field: &Field, params: &Calldata) -> Result<Call, Failure> {
        let Value::Bytes(data) = &field.value else {
            return Err(Failure::Binding);
        };
        let indices = &field.indices;
        Ok(Call {
            chain_id: params.chain_id.unwrap_or(self.call.chain_id),
            to: self.address(&params.callee, indices)?,
            from: params
                .spender
                .as_ref()
                .and_then(|s| self.address(s, indices).ok().flatten()),
            value: params
                .amount
                .as_ref()
                .and_then(|p| self.resolve(p, indices, Value::uint).ok()),
            data: data.clone(),
        })
    }
}

fn walk(
    value: &Value,
    steps: &[Step],
    indices: &mut Vec<usize>,
    depth: usize,
    emit: &mut impl FnMut(&Value, &[usize]) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let Some((step, rest)) = steps.split_first() else {
        return emit(value, indices);
    };
    let next = match (step, value) {
        (Step::Component(i), Value::Tuple(values)) => values.get(usize::from(*i)),
        (Step::Index(i), Value::Array(values)) => {
            offset(*i, values.len()).and_then(|i| values.get(i))
        }
        (Step::Each, Value::Array(values)) => {
            if let Some(&i) = indices.get(depth) {
                let element = values.get(i).ok_or(Failure::Binding)?;
                return walk(element, rest, indices, depth + 1, emit);
            }
            for (i, element) in values.iter().enumerate() {
                indices.push(i);
                walk(element, rest, indices, depth + 1, emit)?;
                indices.pop();
            }
            return Ok(());
        }
        (Step::Slice(start, end), _) if rest.is_empty() => {
            return emit(&value.slice(*start, *end).ok_or(Failure::Binding)?, indices);
        }
        _ => None,
    };
    walk(next.ok_or(Failure::Binding)?, rest, indices, depth, emit)
}
