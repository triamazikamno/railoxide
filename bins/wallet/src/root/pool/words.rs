//! The Pool tab's wording, apart from the chart's own labels and tooltips. The tooltip's hint at
//! the chart's menu sits here with the menu's words.

use alloy::primitives::U256;
use railgun_ui::format_usd_micro_value;
use wallet_ops::{PoolMode, PoolNotice, PrivacyLevel};

use super::tab::PoolTab;

pub(super) const NO_LISTED_TOKEN: &str =
    "These amount statistics hold no token from your token list.";
pub(super) const WALLET_DATA_UNAVAILABLE: &str =
    "Available once this wallet has synced this chain.";

pub(super) fn wallet_switch_label(name: &str) -> String {
    format!("Include wallet \"{name}\"")
}

pub(super) fn min_count_label(count: u64) -> String {
    format!("At least {count}")
}

/// A micro-USD value short enough for a token row: whole dollars below $1,000, then three
/// significant digits with K, M, B or T and no trailing zeros, as "$950", "$12.3K" or "$1.2B".
pub(super) fn compact_usd(usd_micro: U256) -> String {
    const SUFFIXES: [&str; 4] = ["K", "M", "B", "T"];
    let rounded = |unit: U256| usd_micro.saturating_add(unit / U256::from(2)) / unit;
    let dollars = rounded(U256::from(1_000_000));
    if dollars < U256::from(1_000) {
        return format!("${dollars}");
    }
    // The leading digit's power of ten, and the three digits from it, which rounding can carry
    // into a fourth.
    let mut exponent = dollars.to_string().len() - 1;
    let mut digits = rounded(U256::from(10).pow(U256::from(exponent + 4)));
    if digits == U256::from(1_000) {
        digits = U256::from(100);
        exponent += 1;
    }
    let Some(suffix) = SUFFIXES.get(exponent / 3 - 1) else {
        // Past $999T, which no pool holds.
        return format_usd_micro_value(usd_micro);
    };
    let digits = digits.to_string();
    let (whole, fraction) = digits.split_at(exponent % 3 + 1);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        format!("${whole}{suffix}")
    } else {
        format!("${whole}.{fraction}{suffix}")
    }
}

pub(super) const fn mode_title(mode: PoolMode) -> &'static str {
    match mode {
        PoolMode::Deposits => "Deposits",
        PoolMode::Exits => "Exits",
    }
}

/// What the panel counts: the trees, the period and the minimum. Exits have no tree, so they
/// cover every tree whatever tree is selected.
pub(super) fn panel_subtitle(tab: &PoolTab, tree: Option<u32>, yours: bool) -> String {
    let min = tab.min_count();
    match tab.mode {
        PoolMode::Deposits => {
            let trees = tree.map_or_else(|| "all trees".to_owned(), |tree| format!("tree #{tree}"));
            let yours = if yours { ", and yours" } else { "" };
            format!("{trees} · all time · lines: amounts at least {min} deposits used{yours}")
        }
        PoolMode::Exits => format!("last 30 days · every tree · at least {min} exits"),
    }
}

/// Why the chart has no exact amount to show.
pub(super) fn pool_notice_text(
    notice: PoolNotice,
    mode: PoolMode,
    symbol: &str,
    min: u64,
) -> String {
    match (notice, mode) {
        (PoolNotice::NoRepeatedAmount, PoolMode::Deposits) => {
            format!("No amount of {symbol} has been used twice.")
        }
        (PoolNotice::NoRepeatedAmount, PoolMode::Exits) => {
            format!("No exit amount of {symbol} has been used twice in the last 30 days.")
        }
        (PoolNotice::NoneMeetsMinimum, PoolMode::Deposits) => {
            format!("No amount meets the minimum of {min} deposits.")
        }
        (PoolNotice::NoneMeetsMinimum, PoolMode::Exits) => {
            format!("No exit amount meets the minimum of {min} exits.")
        }
    }
}

pub(super) const RESET_TOOLTIP: &str = "Reset the zoom (0)";

/// The chart menu's item for a transaction of the wallet's deposits of the hovered amount, which
/// is followed by the transaction's short hash when there are several.
pub(super) const COPY_HASH: &str = "Copy transaction hash";
/// The last row of the tooltip over one of the wallet's deposit amounts.
pub(super) const COPY_HASH_HINT: &str = "Right-click to copy its transaction hash";

/// A zoom button's tooltip, which names its key and the gesture: Cmd on macOS, Ctrl elsewhere.
pub(super) fn zoom_tooltip(zoom_in: bool, mac: bool) -> String {
    let modifier = if mac { "Cmd" } else { "Ctrl" };
    let (action, key) = if zoom_in {
        ("Zoom in", "+")
    } else {
        ("Zoom out", "-")
    };
    format!("{action} ({key}). Pinch or {modifier}+scroll over the chart to zoom at the pointer.")
}

/// What a level of the wallet's deposit means, as the legend keys it, on the amount-privacy
/// hints' scale: the other deposits of its amount in Deposits mode, or within 5% of it in Exits
/// mode.
pub(super) const fn crowd_text(mode: PoolMode, level: PrivacyLevel) -> &'static str {
    match (mode, level) {
        (PoolMode::Deposits, PrivacyLevel::Bad) => "0–1 other deposits of the amount",
        (PoolMode::Deposits, PrivacyLevel::Caution) => "2–29 other deposits of the amount",
        (PoolMode::Deposits, PrivacyLevel::Good) => "30 or more other deposits of the amount",
        (PoolMode::Exits, PrivacyLevel::Bad) => "0–1 other deposits within 5% of yours",
        (PoolMode::Exits, PrivacyLevel::Caution) => "2–29 other deposits within 5% of yours",
        (PoolMode::Exits, PrivacyLevel::Good) => "30 or more other deposits within 5% of yours",
    }
}
