//! Metadata-independent presentation. Stream calldata-sized values through
//! [`crate::TextBudget`]. Numeric intermediates have a fixed maximum width.

use std::fmt::{self, Display};

use alloy::primitives::{U256, utils::format_units};
use chrono::DateTime;

use crate::Value;

/// Solidity's natural representation. Unlike `Bytes::fmt`, writing to a
/// bounded formatter can stop before encoding or allocating the entire input.
#[must_use]
pub fn raw(value: &Value) -> impl Display + '_ {
    fmt::from_fn(move |f| write_raw(value, f))
}

fn write_raw(value: &Value, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match value {
        Value::Address(v) => write!(f, "{v}"),
        Value::Bool(v) => write!(f, "{v}"),
        Value::Uint(v, _) => write!(f, "{v}"),
        Value::Int(v, _) => write!(f, "{v}"),
        Value::String(v) => f.write_str(v),
        Value::Bytes(v) => hex_bytes(v, f),
        Value::FixedBytes(v, width) => hex_bytes(&v[..usize::from(*width)], f),
        Value::Array(values) => sequence(values, "[", "]", f),
        Value::Tuple(values) => sequence(values, "(", ")", f),
    }
}

fn sequence(values: &[Value], start: &str, end: &str, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(start)?;
    let mut separator = "";
    for item in values {
        f.write_str(separator)?;
        write_raw(item, f)?;
        separator = ", ";
    }
    f.write_str(end)
}

fn hex_bytes(bytes: &[u8], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("0x")?;
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

/// Exact decimal scaling for a quantity in the supplied unit. Keep the
/// original typed value separate, including the sign of a negative quantity.
#[must_use]
pub fn quantity(value: &Value, decimals: u8) -> Option<String> {
    let (negative, amount) = match value {
        Value::Int(n, _) => (n.is_negative(), n.unsigned_abs()),
        _ => (false, value.uint()?),
    };
    let mut scaled = format_units(amount, decimals).ok()?;
    if scaled.contains('.') {
        scaled.truncate(scaled.trim_end_matches('0').trim_end_matches('.').len());
    }
    if negative {
        scaled.insert(0, '-');
    }
    Some(scaled)
}

#[must_use]
pub fn timestamp(seconds: U256) -> Option<String> {
    let utc = DateTime::from_timestamp(seconds.try_into().ok()?, 0)?;
    Some(utc.format("%Y-%m-%d %H:%M:%SZ").to_string())
}

#[must_use]
pub fn duration(seconds: U256) -> String {
    let hour = U256::from(3600);
    let hours = (seconds / hour).to_string();
    let rest = (seconds % hour).to::<u16>();
    format!("{hours:0>2}:{:02}:{:02}", rest / 60, rest % 60)
}
