//! Whether an exit is close to one of the wallet's own deposits.

use std::collections::BTreeSet;

use alloy::primitives::U256;
use sync_service::TokenAmountStatistics;

use super::{OWN_DEPOSIT_MATCH_DIVISOR, OwnDeposit, UnshieldLines, saturating_sum};

/// The own deposit that a planned unshield spending no deposit directly is within 1/20 of, with
/// the other deposits within 1/20 of it; across all matches, the one with the fewest.
pub(super) fn close_to_own_deposit(
    stats: Option<&TokenAmountStatistics>,
    lines: &UnshieldLines,
    own_deposits: &[OwnDeposit],
) -> Option<(U256, u64)> {
    lines
        .unshields
        .iter()
        .filter(|unshield| unshield.direct_exit.is_none())
        .filter_map(|unshield| own_deposit_close_to(stats, unshield.value, own_deposits))
        .min_by_key(|(_, others)| *others)
}

/// The own deposit that an exit of `value` is within 1/20 of, with the other deposits within 1/20
/// of it; across all matches, the one with the fewest.
pub(super) fn own_deposit_close_to(
    stats: Option<&TokenAmountStatistics>,
    value: U256,
    own_deposits: &[OwnDeposit],
) -> Option<(U256, u64)> {
    own_deposits
        .iter()
        .filter(|own| close_to_deposit(value, own.value))
        .map(|own| (own.value, deposits_near(stats, own.value, own_deposits)))
        .min_by_key(|(_, others)| *others)
}

/// Each distinct value of `own_deposits`, in their order, with [`deposits_near`] it, for
/// [`closest_own_deposit`] to pick from.
pub(super) fn own_deposit_crowds(
    stats: Option<&TokenAmountStatistics>,
    own_deposits: &[OwnDeposit],
) -> Vec<(U256, u64)> {
    let mut seen = BTreeSet::new();
    own_deposits
        .iter()
        .filter(|own| seen.insert(own.value))
        .map(|own| (own.value, deposits_near(stats, own.value, own_deposits)))
        .collect()
}

/// [`own_deposit_close_to`] from the wallet's deposit `crowds`: the first with the fewest others
/// of those an exit of `value` is within 1/20 of.
pub(super) fn closest_own_deposit(value: U256, crowds: &[(U256, u64)]) -> Option<(U256, u64)> {
    crowds
        .iter()
        .copied()
        .filter(|&(deposit, _)| close_to_deposit(value, deposit))
        .min_by_key(|&(_, others)| others)
}

/// Deposits whose value is within 1/20 of `deposit`, less the wallet's own of each such value. A
/// lower bound: the snapshot omits values used only once.
pub(super) fn deposits_near(
    stats: Option<&TokenAmountStatistics>,
    deposit: U256,
    own_deposits: &[OwnDeposit],
) -> u64 {
    let rows = stats.map_or(&[][..], |stats| stats.repeated_shield_amounts.as_slice());
    saturating_sum(
        rows.iter()
            .filter(|row| close_to_deposit(row.value, deposit))
            .map(|row| {
                let own = own_deposits
                    .iter()
                    .filter(|own| own.value == row.value)
                    .count() as u64;
                saturating_sum(row.trees.iter().map(|tree| tree.all_time)).saturating_sub(own)
            }),
    )
}

/// `|value - deposit| * 20 <= deposit`.
fn close_to_deposit(value: U256, deposit: U256) -> bool {
    value
        .abs_diff(deposit)
        .saturating_mul(U256::from(OWN_DEPOSIT_MATCH_DIVISOR))
        <= deposit
}

/// The lowest and highest values `close_to_deposit` accepts for `deposit`.
pub(super) fn close_range(deposit: U256) -> (U256, U256) {
    let margin = deposit / U256::from(OWN_DEPOSIT_MATCH_DIVISOR);
    (deposit - margin, deposit.saturating_add(margin))
}
