//! The `pool:` modes: stand-in sources for the Pool tab. A hand-authored snapshot of the
//! network's USDC and wrapped native token, a forest of six trees and five notes of the selected
//! wallet take the place of the session's. Nothing is fetched, stored or sent.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::SharedString;
use serde_json::{Value, json};
use wallet_ops::{
    AmountStatisticsStatus, PoolMode, RAILGUN_PROTOCOL_FEE_BPS, WalletUtxo, shield_note_value,
    wallet_note_for_ui_fixture,
};

use super::wallet_screens::stand_in_fee_token;
#[allow(clippy::wildcard_imports)]
use super::*;
use crate::root::WalletTab;
use crate::root::pool::PoolSources;
use crate::root::sidebar::Activity;

const TREES: usize = 6;
/// Each tree's leaves: full trees but tree 3, which ended short when a batch did not fit, and
/// the current tree 5, 63% full.
const LEAF_COUNTS: [u64; TREES] = [65_536, 65_536, 65_536, 65_120, 65_536, 41_233];
/// The block the snapshot covers, mined 12 minutes before the stand-in is built.
const COVERED_BLOCK: u64 = 21_412_880;
const COVERED_AGE_SECS: u64 = 12 * 60;
/// A tree's deposits of a repeated amount in the last 30 days are its all-time deposits over
/// this, rounded up.
const RECENT_DIVISOR: u64 = 13;
const WRAPPED_NATIVE_DECIMALS: u8 = 18;

/// A token's figures. Amounts count `10^-scale` whole tokens, and a deposit amount is the amount
/// typed: its note value has the shield fee taken.
struct Figures {
    scale: u8,
    /// Whole tokens.
    pool_balance: u64,
    /// Deposits in the last 24 hours and 30 days.
    deposits: (u64, u64),
    /// Exits in the last 24 hours and 30 days.
    exits: (u64, u64),
    /// Each tree's share of every count, in percent; tree 0 takes the rounding.
    shares: [u64; TREES],
    /// Repeated deposit amounts with their all-time deposits.
    repeated: &'static [(u64, u64)],
    /// All-time deposits of amounts no other deposit used, by their note values' bit length,
    /// which is their size range.
    unique: &'static [(usize, u64)],
    /// Repeated exit amounts with their exits in the last 30 days.
    exit_amounts: &'static [(u64, u64)],
}

impl Figures {
    /// `total` across the trees by their shares.
    fn spread(&self, total: u64) -> [u64; TREES] {
        let mut trees = self.shares.map(|share| total * share / 100);
        trees[0] = total - trees[1..].iter().sum::<u64>();
        trees
    }
}

/// USDC in whole USDC: 20,733 deposits in 16 size ranges from about 1 to 69,000 USDC, five of
/// them without a repeated amount. 500 USDC has 1,204 deposits of the 2,260 in its size range,
/// and 1,500's 27 are below a minimum of 30.
static USDC_FIGURES: Figures = Figures {
    scale: 0,
    pool_balance: 2_350_000,
    deposits: (41, 1_210),
    exits: (18, 600),
    shares: [46, 21, 14, 8, 5, 6],
    repeated: &[
        (10, 412),
        (25, 96),
        (50, 655),
        (100, 2_113),
        (150, 74),
        (200, 486),
        (250, 391),
        (500, 1_204),
        (750, 58),
        (1_000, 1_688),
        (1_500, 27),
        (2_000, 402),
        (5_000, 318),
        (10_000, 176),
        (50_000, 33),
    ],
    unique: &[
        (21, 610),
        (22, 702),
        (23, 940),
        (24, 1_198),
        (25, 1_284),
        (26, 1_065),
        (27, 937),
        (28, 1_459),
        (29, 1_056),
        (30, 994),
        (31, 751),
        (32, 890),
        (33, 322),
        (34, 214),
        (35, 150),
        (36, 28),
    ],
    exit_amounts: &[
        (50, 20),
        (100, 85),
        (250, 12),
        (500, 40),
        (1_000, 62),
        (2_000, 9),
        (5_000, 4),
        (10_000, 3),
    ],
};

/// The wrapped native token in ten-thousandths. Tree 2 holds a fifth of every count: 412
/// deposits of 0.1, 12 of 0.03, and 170 in the size range from 1.16 to 2.31, of which 58 are of
/// 2, 24 of 1.5, 19 of 1.2, 8 of 1.25 and 6 of 1.8. The size ranges from 0.0045 to 0.009 and
/// from 2.31 to 4.62 hold no repeated amount, and no repeated deposit amount is within 5% of
/// 1.37. Three size ranges from 8 wei to about 1e-10 hold 20 dust deposits, 4 of them in tree 2,
/// which the chart's default view leaves out. Exits used 1.25, 1.29, 1.3, 1.35, 1.4 and 1.5 from
/// 5 to 14 times.
static WRAPPED_NATIVE_FIGURES: Figures = Figures {
    scale: 4,
    pool_balance: 18_420,
    deposits: (96, 2_870),
    exits: (52, 1_640),
    shares: [15, 23, 20, 18, 14, 10],
    repeated: &[
        (100, 1_550),
        (200, 235),
        (300, 60),
        (500, 720),
        (1_000, 2_060),
        (2_000, 305),
        (2_500, 375),
        (3_000, 165),
        (5_000, 990),
        (10_000, 1_330),
        (12_000, 95),
        (12_500, 40),
        (15_000, 120),
        (18_000, 30),
        (20_000, 290),
        (50_000, 155),
    ],
    unique: &[
        (4, 5),
        (14, 10),
        (27, 5),
        (53, 1_300),
        (54, 850),
        (55, 2_305),
        (56, 2_330),
        (57, 2_140),
        (58, 1_670),
        (59, 995),
        (60, 1_270),
        (61, 275),
        (62, 360),
        (63, 70),
    ],
    exit_amounts: &[
        (100, 60),
        (500, 45),
        (1_000, 140),
        (2_500, 38),
        (5_000, 200),
        (10_000, 180),
        (12_500, 7),
        (12_900, 5),
        (13_000, 5),
        (13_500, 6),
        (14_000, 9),
        (15_000, 14),
        (20_000, 40),
        (50_000, 3),
    ],
};

/// How the wallet holds a stand-in note.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    Deposit,
    SpentDeposit,
    /// Received in a private transfer.
    Transfer,
}

/// The selected wallet's notes of the wrapped native token, by amount in ten-thousandths, tree
/// and source block: spent deposits of 0.03, 0.1 and 1.37 in tree 2, the last of an amount no
/// other deposit used; 1.47 received there in a private transfer; and a deposit of 0.5 in the
/// current tree 5, 4 blocks after the covered block.
const WALLET_NOTES: [(u64, u32, u64, Held); 5] = [
    (300, 2, 19_020_446, Held::SpentDeposit),
    (1_000, 2, 17_904_311, Held::SpentDeposit),
    (13_700, 2, 18_655_027, Held::SpentDeposit),
    (14_700, 2, 19_388_120, Held::Transfer),
    (5_000, 5, COVERED_BLOCK + 4, Held::Deposit),
];

/// The controls a `pool:` mode opens the tab with, on the tab's default token: the wrapped
/// native token.
struct Opening {
    mode: PoolMode,
    tree: Option<u32>,
    /// `None` keeps the mode's default.
    min_count: Option<u64>,
    wallet_data: bool,
    /// The visible amounts, in whole tokens; `None` at the default view.
    zoom: Option<(f64, f64)>,
}

impl Pool {
    const fn opening(self) -> Opening {
        let wallet = Opening {
            mode: PoolMode::Deposits,
            tree: Some(2),
            min_count: None,
            wallet_data: true,
            zoom: None,
        };
        match self {
            Self::Wallet => Opening {
                min_count: Some(30),
                ..wallet
            },
            Self::Zoomed => Opening {
                min_count: Some(5),
                zoom: Some((1.16, 2.25)),
                ..wallet
            },
            Self::Exits => Opening {
                mode: PoolMode::Exits,
                tree: None,
                zoom: Some((1.2, 1.6)),
                ..wallet
            },
            Self::Default | Self::OutOfDate | Self::Syncing | Self::Loading | Self::NoRepeat => {
                Opening {
                    tree: None,
                    wallet_data: false,
                    ..wallet
                }
            }
        }
    }
}

impl WalletRoot {
    /// In a `pool:` mode, puts the mode's sources in place of the Pool tab's on the selected
    /// network, built again when the network or the wallet's label changes. The first time a
    /// wallet session is open on a network with Railgun, also opens the Pool tab with the mode's
    /// controls; navigation then works as usual.
    pub(in crate::root) fn install_ui_fixture_pool(&mut self) {
        let Some(Mode::Pool(state)) = mode() else {
            return;
        };
        let chain_id = self.last_evm_chain;
        let wallet_name = self.selected_wallet_label();
        let wrapped_native = self
            .effective_chain_configs
            .get(chain_id)
            .and_then(|chain| chain.wrapped_native_token);
        if self.pool.stand_in.as_ref().is_none_or(|installed| {
            installed.chain_id != chain_id || installed.wallet_name != wallet_name
        }) {
            self.pool.stand_in = Some(stand_in(state, chain_id, wrapped_native, wallet_name));
        }
        self.open_ui_fixture_pool(&state.opening(), wrapped_native);
    }

    /// `opening`'s zoom is on `wrapped_native`, the tab's default token; without one the tab
    /// opens unzoomed.
    fn open_ui_fixture_pool(&mut self, opening: &Opening, wrapped_native: Option<Address>) {
        static OPENED: AtomicBool = AtomicBool::new(false);
        let ready = self.view_session.is_some() && self.selected_chain_has_railgun();
        if !ready || OPENED.swap(true, Ordering::Relaxed) {
            return;
        }
        let chain_id = self.last_evm_chain;
        self.active_activity = Activity::Wallet;
        self.active_wallet_tab = WalletTab::Pool;
        let pool = &mut self.pool;
        pool.mode = opening.mode;
        pool.tree = opening.tree;
        if let Some(count) = opening.min_count {
            pool.set_min_count(count);
        }
        pool.wallet_data = opening.wallet_data;
        if let (Some(range), Some(token)) = (opening.zoom, wrapped_native) {
            pool.zoom_to(chain_id, token, range);
        }
    }
}

/// The sources of `state` on `chain_id` for a wallet labelled `wallet_name`.
fn stand_in(
    state: Pool,
    chain_id: u64,
    wrapped_native: Option<Address>,
    wallet_name: SharedString,
) -> PoolSources {
    let statistics = match state {
        Pool::OutOfDate => AmountStatisticsStatus::OutOfDate,
        Pool::Loading => AmountStatisticsStatus::NotYetAvailable,
        _ => available_statistics(
            chain_id,
            &tokens(chain_id, wrapped_native),
            state != Pool::NoRepeat,
        ),
    };
    // The session reads the forest and the notes once the wallet has synced the network.
    let synced = !matches!(state, Pool::Syncing | Pool::Loading);
    PoolSources {
        chain_id,
        wrapped_native,
        statistics,
        leaf_counts: synced.then(|| (0..).zip(LEAF_COUNTS).collect()),
        wallet_synced: synced,
        notes: synced.then(|| wallet_notes(wrapped_native).into()),
        wallet_name,
    }
}

/// The snapshot's tokens: the network's USDC, or Ethereum's where it lists none, then its
/// wrapped native token.
fn tokens(chain_id: u64, wrapped_native: Option<Address>) -> Vec<(Address, u8, &'static Figures)> {
    let usdc = stand_in_fee_token(chain_id);
    let mut tokens = vec![(usdc.token, usdc.decimals, &USDC_FIGURES)];
    tokens.extend(
        wrapped_native.map(|token| (token, WRAPPED_NATIVE_DECIMALS, &WRAPPED_NATIVE_FIGURES)),
    );
    tokens
}

/// The snapshot of `tokens` on `chain_id`. Without `repeats` it lists no repeated amount, and
/// every deposit still counts in its size range.
fn available_statistics(
    chain_id: u64,
    tokens: &[(Address, u8, &Figures)],
    repeats: bool,
) -> AmountStatisticsStatus {
    let tokens: Vec<Value> = tokens
        .iter()
        .map(|&(token, decimals, figures)| token_statistics(token, decimals, figures, repeats))
        .collect();
    let snapshot = serde_json::from_value(json!({
        "encoding_version": 1,
        "scope": { "chain_type": "evm", "chain_id": chain_id, "railgun_contract": Address::ZERO },
        "covered_block": {
            "number": COVERED_BLOCK,
            "hash": B256::ZERO,
            "timestamp": now_unix().saturating_sub(COVERED_AGE_SECS),
        },
        "tokens": tokens,
    }));
    snapshot.map_or(AmountStatisticsStatus::NotYetAvailable, |snapshot| {
        AmountStatisticsStatus::Available(Arc::new(snapshot))
    })
}

/// `figures` of `token` as the snapshot holds them: each size range counts its repeated and
/// unique deposits in each tree.
fn token_statistics(token: Address, decimals: u8, figures: &Figures, repeats: bool) -> Value {
    let to_raw = |amount| raw(amount, figures.scale, decimals);
    let listed = |rows: Vec<Value>| if repeats { rows } else { Vec::new() };
    let mut buckets = BTreeMap::new();
    let mut repeated = Vec::new();
    for &(typed, total) in figures.repeated {
        let value = shield_note_value(to_raw(typed), RAILGUN_PROTOCOL_FEE_BPS);
        let trees = figures.spread(total);
        count_in(&mut buckets, value.bit_len(), trees);
        repeated.push(repeated_shield(value, trees));
    }
    for &(bit_length, total) in figures.unique {
        count_in(&mut buckets, bit_length, figures.spread(total));
    }
    let exits = figures
        .exit_amounts
        .iter()
        .map(|&(exit, last_30d)| json!({ "value": to_raw(exit), "last_30d": last_30d }))
        .collect();
    json!({
        "token": token,
        "pool_balance": raw(figures.pool_balance, 0, decimals),
        "shields_last_24h": figures.deposits.0,
        "shields_last_30d": figures.deposits.1,
        "unshields_last_24h": figures.exits.0,
        "unshields_last_30d": figures.exits.1,
        "repeated_shield_amounts": listed(repeated),
        "shield_value_buckets": value_buckets(buckets),
        "repeated_unshield_amounts": listed(exits),
    })
}

/// A repeated deposit amount of note `value` with each tree's deposits of it.
fn repeated_shield(value: U256, trees: [u64; TREES]) -> Value {
    let trees: Vec<Value> = tree_counts(trees)
        .map(|(tree, all_time)| {
            json!({
                "tree": tree,
                "all_time": all_time,
                "last_30d": all_time.div_ceil(RECENT_DIVISOR),
            })
        })
        .collect();
    json!({ "value": value, "trees": trees })
}

/// Adds each tree's count of `trees` to its size range of `bit_length`.
fn count_in(
    buckets: &mut BTreeMap<u32, BTreeMap<usize, u64>>,
    bit_length: usize,
    trees: [u64; TREES],
) {
    for (tree, count) in tree_counts(trees) {
        *buckets
            .entry(tree)
            .or_default()
            .entry(bit_length)
            .or_default() += count;
    }
}

fn value_buckets(buckets: BTreeMap<u32, BTreeMap<usize, u64>>) -> Vec<Value> {
    buckets
        .into_iter()
        .map(|(tree, counts)| {
            let counts: Vec<Value> = counts
                .into_iter()
                .map(|(bit_length, count)| json!({ "bit_length": bit_length, "count": count }))
                .collect();
            json!({ "tree": tree, "buckets": counts })
        })
        .collect()
}

/// The trees with a count, by number.
fn tree_counts(trees: [u64; TREES]) -> impl Iterator<Item = (u32, u64)> {
    (0..).zip(trees).filter(|&(_, count)| count > 0)
}

/// [`WALLET_NOTES`] of `wrapped_native`; none without one.
fn wallet_notes(wrapped_native: Option<Address>) -> Vec<WalletUtxo> {
    let Some(token) = wrapped_native else {
        return Vec::new();
    };
    WALLET_NOTES
        .iter()
        .map(|&(amount, tree, block, held)| {
            let amount = raw(
                amount,
                WRAPPED_NATIVE_FIGURES.scale,
                WRAPPED_NATIVE_DECIMALS,
            );
            let shield = held != Held::Transfer;
            let value = if shield {
                shield_note_value(amount, RAILGUN_PROTOCOL_FEE_BPS)
            } else {
                amount
            };
            let mut note = wallet_note_for_ui_fixture(token, tree, value, block, shield);
            if held == Held::SpentDeposit {
                note.spent = Some(note.utxo.source.clone());
            }
            note
        })
        .collect()
}

/// `amount` in `10^-scale` whole tokens of `decimals`, in raw units.
fn raw(amount: u64, scale: u8, decimals: u8) -> U256 {
    U256::from(amount) * U256::from(10_u8).pow(U256::from(decimals.saturating_sub(scale)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The summary counts at least the 30-day deposits and exits of the rows it covers, and the
    /// snapshot parses, which a mode would otherwise show as statistics not yet available.
    #[test]
    fn stand_in_summary_covers_its_rows() {
        let listed = tokens(1, Some(Address::repeat_byte(0x42)));
        let AmountStatisticsStatus::Available(snapshot) = available_statistics(1, &listed, true)
        else {
            panic!("the stand-in snapshot parses");
        };
        assert_eq!(snapshot.tokens.len(), 2);
        for stats in &snapshot.tokens {
            let deposits: u64 = stats
                .repeated_shield_amounts
                .iter()
                .flat_map(|row| &row.trees)
                .map(|tree| tree.last_30d)
                .sum();
            let exits: u64 = stats
                .repeated_unshield_amounts
                .iter()
                .map(|row| row.last_30d)
                .sum();
            assert!((1..=stats.shields_last_30d).contains(&deposits));
            assert!(exits <= stats.unshields_last_30d);
        }
    }
}
