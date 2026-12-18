// shortcut: bounds two costs alloy-core 1.8.1 leaves open; delete a check once alloy bounds its
// cost itself.

use std::collections::BTreeSet;

use alloy::dyn_abi::Eip712Types;

// Real schemas are 1-2 KB. alloy reparses a field's type string each time it expands the struct,
// up to 1024 times, so a long one stalls `coerce`.
pub(super) const MAX_TYPED_DATA_TYPES_BYTES: usize = 16 * 1024;

/// Checks every declared type, used or not.
/// Duplicate field names are rejected: alloy fills each from the same message key, so the coerced
/// value can grow to hundreds of times the message.
pub(super) fn typed_data_types_within_limits(types: &Eip712Types) -> bool {
    serde_json::to_vec(types).is_ok_and(|json| json.len() <= MAX_TYPED_DATA_TYPES_BYTES)
        && types.values().all(|fields| {
            let mut names = BTreeSet::new();
            fields.iter().all(|field| names.insert(field.name()))
        })
}
