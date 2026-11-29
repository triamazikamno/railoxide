//! The Pool tab's figures for one token: its summary, tree tiles, size range blocks and exact
//! amount lines from the held amount-statistics snapshot, with the selected wallet's deposits and
//! balances only when its notes are passed in. Nothing here sends a request; the UI owns every
//! word.

use std::collections::{BTreeMap, BTreeSet};

use alloy::primitives::{Address, B256, U256};
use broadcaster_core::tree::TREE_LEAF_COUNT;
use railgun_wallet::{Utxo, UtxoCommitmentKind, WalletUtxo};
use sync_service::{
    AmountStatisticsCoveredBlock, AmountStatisticsSnapshot, AmountStatisticsStatus,
    RepeatedShieldAmount, TokenAmountStatistics, amount_value_bucket,
};

use super::own_deposits::{close_range, closest_own_deposit, own_deposit_crowds};
use super::{
    OwnDeposit, PrivacyLevel, StatisticsNotice, TreeDeposits, amount_for_note_value,
    available_snapshot, crowd_level, saturating_sum, smallest_amount_for_note_value,
};
use crate::settings::EffectiveTokenRegistry;

/// The lowest minimum count: an amount needs two deposits, or two exits, to be repeated.
pub const POOL_MIN_COUNT_FLOOR: u64 = 2;
/// The minimum count the tab starts with in both modes.
pub const POOL_DEFAULT_MIN_COUNT: u64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolMode {
    /// All-time deposits, per tree.
    Deposits,
    /// Exits in the last 30 days, which have no tree.
    Exits,
}

pub struct PoolViewInput<'a> {
    pub statistics: &'a AmountStatisticsStatus,
    pub chain_id: u64,
    pub registry: &'a EffectiveTokenRegistry,
    /// `None`, or a token that is not listed, selects `wrapped_native` while it is listed, and
    /// otherwise the first listed token.
    pub token: Option<Address>,
    /// The chain's wrapped native token.
    pub wrapped_native: Option<Address>,
    pub mode: PoolMode,
    /// The selected tree tile; `None`, or a tree without a tile, for all trees. Exits mode covers
    /// every tree whatever the selection.
    pub tree: Option<u32>,
    /// Raised to [`POOL_MIN_COUNT_FLOOR`].
    pub min_count: u64,
    /// From `WalletSession::merkle_forest_tree_leaf_counts`; `None` while the forest is not
    /// synced.
    pub leaf_counts: Option<&'a BTreeMap<u32, u64>>,
    pub shield_fee_bps: U256,
    /// The selected wallet's notes, only while wallet data is on and available. `None` keeps
    /// everything from the wallet out of the view.
    pub wallet: Option<&'a [WalletUtxo]>,
    /// Unix seconds.
    pub now: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolView {
    /// The snapshot's tokens that the registry knows, in snapshot order; empty when statistics
    /// are unavailable.
    pub tokens: Vec<PoolToken>,
    /// The token the figures are for; `None` when none is listed.
    pub token: Option<Address>,
    /// The all-trees tile, then one per tree in the forest or the token's statistics, ascending.
    pub tiles: Vec<PoolTreeTile>,
    /// `Err` when statistics are unavailable for the chain, `Ok(None)` when no token is listed.
    pub content: Result<Option<PoolTokenView>, StatisticsNotice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolToken {
    pub address: Address,
    pub symbol: String,
    pub decimals: u8,
    pub pool_balance: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolTreeTile {
    /// `None` for the all-trees tile.
    pub tree: Option<u32>,
    /// The tree's leaves in the local Merkle forest; `None` on the all-trees tile and while the
    /// forest is not synced.
    pub leaves: Option<u64>,
    /// The tree new deposits enter, the forest's highest; only known while it is synced.
    pub current: bool,
    /// The token's all-time deposits in the tree, with the wallet's deposits after the covered
    /// block while wallet data is on; `None` without statistics or a listed token.
    pub deposits: Option<u64>,
    /// The wallet's unspent balance of the token in the tree, from notes of either kind; `None`
    /// while wallet data is off, and without statistics or a listed token.
    pub balance: Option<U256>,
    pub selected: bool,
}

impl PoolTreeTile {
    /// `leaves` out of a full tree, in whole percent rounded to the nearest.
    /// The current tree reads at most 99 until it is full; a closed tree can end short of full.
    #[must_use]
    pub fn fill_percent(&self) -> Option<u64> {
        self.leaves.map(|leaves| {
            let percent = leaves
                .saturating_mul(100)
                .saturating_add(TREE_LEAF_COUNT / 2)
                / TREE_LEAF_COUNT;
            if self.current && leaves < TREE_LEAF_COUNT {
                percent.min(99)
            } else {
                percent
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolTokenView {
    pub summary: PoolSummary,
    /// Deposits mode: one per size range with deposits in the selected trees, ascending. Empty in
    /// Exits mode.
    pub blocks: Vec<PoolBlock>,
    /// One per exact amount shown, ascending by value.
    pub lines: Vec<PoolLine>,
    /// The wallet's deposit amounts, ascending: in the selected trees in Deposits mode, in every
    /// tree in Exits mode. Empty while wallet data is off.
    pub marks: Vec<PoolMark>,
    /// Exits mode with wallet data: one per deposit amount of the wallet, ascending.
    pub shading: Vec<PoolShade>,
    pub notice: Option<PoolNotice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolSummary {
    pub pool_balance: U256,
    pub deposits_24h: u64,
    pub deposits_30d: u64,
    pub exits_24h: u64,
    pub exits_30d: u64,
    pub covered_block: u64,
    /// Unix seconds.
    pub covered_timestamp: u64,
    /// The covered block's age at `now`.
    pub age_secs: u64,
}

/// A power-of-two range of note values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolSizeRange {
    /// The note values' bit length.
    pub bucket: u16,
    /// Note values from `low` up to, not including, `high`, which stops at `U256::MAX`.
    pub low: U256,
    pub high: U256,
    /// The edges' labels: the smallest amounts to shield whose note value reaches each edge.
    pub low_amount: U256,
    pub high_amount: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolBlock {
    pub range: PoolSizeRange,
    /// All-time deposits in the range in the selected trees, with the wallet's after the covered
    /// block.
    pub count: u64,
    /// The wallet has a deposit in the range in the selected trees.
    pub mine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolLine {
    /// Where the line sits: the note value in Deposits mode, the exit value in Exits mode.
    pub value: U256,
    /// The label: the amount to shield for a deposit, the value itself for an exit.
    pub amount: U256,
    /// All-time deposits of the value in the selected trees, or exits of it in the last 30 days.
    pub count: u64,
    /// `count` is a lower bound: the snapshot has no row for the value and the wallet no deposit
    /// of it at or below the covered block, so someone else may have one.
    pub at_least: bool,
    /// Deposits of the value in the last 30 days in the selected trees, or `count` for an exit;
    /// `None` when the snapshot has no row for the value.
    pub count_30d: Option<u64>,
    /// Deposits mode: the block the value lies in.
    pub block: Option<PoolBlock>,
    /// Deposits mode: `count` per tree in the selected trees, ascending by tree.
    pub trees: Vec<TreeDeposits>,
    /// Deposits mode: the wallet's deposits of the value in the selected trees; `None` without
    /// any, and while wallet data is off.
    pub own: Option<PoolOwnAmount>,
    /// Exits mode: the wallet's deposit that the exit value is close to, as the Unshield hint
    /// finds it; `None` without one, and while wallet data is off.
    pub close_to: Option<PoolCloseDeposit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolOwnAmount {
    pub deposits: u64,
    /// The other deposits of the amount: its count less the wallet's.
    pub others: u64,
    /// `others` on the hints' crowd scale.
    pub level: PrivacyLevel,
    /// One of the wallet's deposits was made after the covered block.
    pub newer: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolCloseDeposit {
    /// The deposit's note value.
    pub deposit: U256,
    /// The label: the amount to shield.
    pub amount: U256,
    /// Other deposits within 5% of it, a lower bound.
    pub others: u64,
    /// The level the Unshield hint gives an exit close to the deposit.
    pub level: PrivacyLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolMark {
    pub value: U256,
    /// The label: the amount to shield, in either mode.
    pub amount: U256,
    pub own: PoolOwnAmount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolShade {
    /// The exit values close to the deposit, inclusive.
    pub low: U256,
    pub high: U256,
    pub close: PoolCloseDeposit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolNotice {
    /// No amount has a count of at least two in the selected mode and trees.
    NoRepeatedAmount,
    /// Some amount has, but none reaches the minimum.
    NoneMeetsMinimum,
}

#[must_use]
pub fn evaluate_pool_view(input: &PoolViewInput<'_>) -> PoolView {
    let snapshot = available_snapshot(input.statistics);
    let tokens = snapshot.map_or_else(
        |_| Vec::new(),
        |snapshot| listed_tokens(snapshot, input.chain_id, input.registry),
    );
    let token = selected_token(&tokens, input);
    let data = snapshot.map(|snapshot| {
        let stats = snapshot.token(token?)?;
        Some(TokenData::new(snapshot, stats, input))
    });
    let data_ref = data.as_ref().ok().and_then(Option::as_ref);
    let trees = tile_trees(input.leaf_counts, data_ref);
    let tree = input.tree.filter(|tree| trees.contains(tree));
    let tiles = tree_tiles(&trees, tree, input.leaf_counts, data_ref);
    let content =
        data.map(|data| data.map(|data| token_view(&Scope::new(data, input, tree), input.now)));
    PoolView {
        tokens,
        token,
        tiles,
        content,
    }
}

/// The selected token's statistics and the wallet's notes of it.
struct TokenData<'a> {
    stats: &'a TokenAmountStatistics,
    /// `stats.repeated_shield_amounts` by value, so each amount's row is found in log time.
    rows: BTreeMap<U256, &'a RepeatedShieldAmount>,
    covered: &'a AmountStatisticsCoveredBlock,
    fee_bps: U256,
    /// `None` while wallet data is off.
    notes: Option<Vec<&'a WalletUtxo>>,
    /// The wallet's notes from a shield, spent or not; empty while wallet data is off.
    deposits: Vec<WalletDeposit>,
}

struct WalletDeposit {
    tree: u32,
    value: U256,
    /// Made after the covered block, so the snapshot does not count it.
    newer: bool,
}

impl<'a> TokenData<'a> {
    fn new(
        snapshot: &'a AmountStatisticsSnapshot,
        stats: &'a TokenAmountStatistics,
        input: &PoolViewInput<'a>,
    ) -> Self {
        let notes: Option<Vec<_>> = input.wallet.map(|notes| {
            notes
                .iter()
                .filter(|note| note.utxo.token_address() == stats.token)
                .collect()
        });
        let deposits = notes
            .iter()
            .flatten()
            .map(|note| &note.utxo)
            .filter(|utxo| is_deposit(utxo))
            .map(|utxo| WalletDeposit {
                tree: utxo.tree,
                value: utxo.note.value,
                newer: utxo.source.block_number > snapshot.covered_block.number,
            })
            .collect();
        Self {
            stats,
            rows: stats
                .repeated_shield_amounts
                .iter()
                .map(|row| (row.value, row))
                .collect(),
            covered: &snapshot.covered_block,
            fee_bps: input.shield_fee_bps,
            notes,
            deposits,
        }
    }

    /// The wallet's deposits as the Unshield hint's close-deposit rule takes them.
    fn as_own_deposits(&self) -> Vec<OwnDeposit> {
        self.deposits
            .iter()
            .map(|deposit| OwnDeposit {
                tree: deposit.tree,
                value: deposit.value,
            })
            .collect()
    }
}

/// What the token's figures count.
struct Scope<'a> {
    data: TokenData<'a>,
    mode: PoolMode,
    /// The selected tree in Deposits mode; `None` for every tree, always in Exits mode.
    tree: Option<u32>,
    min_count: u64,
}

impl<'a> Scope<'a> {
    fn new(data: TokenData<'a>, input: &PoolViewInput<'_>, tree: Option<u32>) -> Self {
        Self {
            data,
            mode: input.mode,
            tree: match input.mode {
                PoolMode::Deposits => tree,
                PoolMode::Exits => None,
            },
            min_count: input.min_count.max(POOL_MIN_COUNT_FLOOR),
        }
    }

    fn in_trees(&self, tree: u32) -> bool {
        in_tree(self.tree, tree)
    }

    fn deposits_in_trees(&self) -> impl Iterator<Item = &WalletDeposit> {
        self.data
            .deposits
            .iter()
            .filter(|deposit| self.in_trees(deposit.tree))
    }

    /// The wallet's deposit of note value `deposit`, with `others` other deposits within 5% of it.
    fn close_deposit(&self, deposit: U256, others: u64) -> PoolCloseDeposit {
        PoolCloseDeposit {
            deposit,
            amount: deposit_label(deposit, self.data.fee_bps),
            others,
            level: crowd_level(others),
        }
    }
}

fn in_tree(selected: Option<u32>, tree: u32) -> bool {
    selected.is_none_or(|selected| selected == tree)
}

/// A note the wallet received from a shield, spent or not: one of its deposits.
fn is_deposit(utxo: &Utxo) -> bool {
    utxo.poi.commitment_kind == UtxoCommitmentKind::Shield
}

/// The transactions of the wallet's deposits of `token` with note value `value` in `tree`, or in
/// every tree for `None`: each once, oldest first.
#[must_use]
pub fn pool_deposit_transactions(
    notes: &[WalletUtxo],
    token: Address,
    value: U256,
    tree: Option<u32>,
) -> Vec<B256> {
    let mut sources: Vec<_> = notes
        .iter()
        .map(|note| &note.utxo)
        .filter(|utxo| {
            is_deposit(utxo)
                && utxo.token_address() == token
                && utxo.note.value == value
                && in_tree(tree, utxo.tree)
        })
        .map(|utxo| (utxo.source.block_number, utxo.source.tx_hash))
        .collect();
    // One transaction can shield several notes of the amount.
    sources.sort_unstable();
    sources.dedup();
    sources.into_iter().map(|(_, hash)| hash).collect()
}

fn listed_tokens(
    snapshot: &AmountStatisticsSnapshot,
    chain_id: u64,
    registry: &EffectiveTokenRegistry,
) -> Vec<PoolToken> {
    snapshot
        .tokens
        .iter()
        .filter_map(|stats| {
            let info = registry.get(chain_id, &stats.token)?;
            Some(PoolToken {
                address: stats.token,
                symbol: info.symbol.clone(),
                decimals: info.decimals,
                pool_balance: stats.pool_balance,
            })
        })
        .collect()
}

/// The chosen token while it is listed, else the wrapped native token while it is, else the
/// first listed token.
fn selected_token(tokens: &[PoolToken], input: &PoolViewInput<'_>) -> Option<Address> {
    let listed = |token: &Address| tokens.iter().any(|listed| listed.address == *token);
    input
        .token
        .filter(listed)
        .or_else(|| input.wrapped_native.filter(listed))
        .or_else(|| tokens.first().map(|listed| listed.address))
}

fn tile_trees(
    leaf_counts: Option<&BTreeMap<u32, u64>>,
    data: Option<&TokenData<'_>>,
) -> BTreeSet<u32> {
    let forest = leaf_counts.into_iter().flat_map(BTreeMap::keys).copied();
    let snapshot = data
        .into_iter()
        .flat_map(|data| &data.stats.shield_value_buckets)
        .map(|row| row.tree);
    forest.chain(snapshot).collect()
}

fn tree_tiles(
    trees: &BTreeSet<u32>,
    selected: Option<u32>,
    leaf_counts: Option<&BTreeMap<u32, u64>>,
    data: Option<&TokenData<'_>>,
) -> Vec<PoolTreeTile> {
    let current = leaf_counts
        .and_then(BTreeMap::last_key_value)
        .map(|(tree, _)| *tree);
    std::iter::once(None)
        .chain(trees.iter().copied().map(Some))
        .map(|tree| PoolTreeTile {
            tree,
            leaves: tree.and_then(|tree| leaf_counts?.get(&tree).copied()),
            current: current.is_some_and(|current| tree == Some(current)),
            deposits: data.map(|data| tile_deposits(data, tree)),
            balance: data.and_then(|data| tile_balance(data, tree)),
            selected: tree == selected,
        })
        .collect()
}

fn tile_deposits(data: &TokenData<'_>, tree: Option<u32>) -> u64 {
    let published = data
        .stats
        .shield_value_buckets
        .iter()
        .filter(|row| in_tree(tree, row.tree))
        .flat_map(|row| &row.buckets)
        .map(|bucket| bucket.count);
    let newer = data
        .deposits
        .iter()
        .filter(|deposit| deposit.newer && in_tree(tree, deposit.tree))
        .count() as u64;
    saturating_sum(published).saturating_add(newer)
}

fn tile_balance(data: &TokenData<'_>, tree: Option<u32>) -> Option<U256> {
    let notes = data.notes.as_ref()?;
    Some(
        notes
            .iter()
            .filter(|note| !note.is_spent() && in_tree(tree, note.utxo.tree))
            .fold(U256::ZERO, |sum, note| {
                sum.saturating_add(note.utxo.note.value)
            }),
    )
}

fn token_view(scope: &Scope<'_>, now: u64) -> PoolTokenView {
    let (blocks, lines, shading) = match scope.mode {
        PoolMode::Deposits => {
            let blocks = deposit_blocks(scope);
            let lines = deposit_lines(scope, &blocks);
            (blocks, lines, Vec::new())
        }
        PoolMode::Exits => {
            // Each deposit amount's crowd, counted once for the shading and every exit line.
            let own = scope.data.as_own_deposits();
            let crowds = own_deposit_crowds(Some(scope.data.stats), &own);
            (
                Vec::new(),
                exit_lines(scope, &crowds),
                shading(scope, &crowds),
            )
        }
    };
    PoolTokenView {
        summary: summary(&scope.data, now),
        marks: marks(scope),
        shading,
        notice: notice(scope, &lines),
        blocks,
        lines,
    }
}

const fn summary(data: &TokenData<'_>, now: u64) -> PoolSummary {
    PoolSummary {
        pool_balance: data.stats.pool_balance,
        deposits_24h: data.stats.shields_last_24h,
        deposits_30d: data.stats.shields_last_30d,
        exits_24h: data.stats.unshields_last_24h,
        exits_30d: data.stats.unshields_last_30d,
        covered_block: data.covered.number,
        covered_timestamp: data.covered.timestamp,
        age_secs: now.saturating_sub(data.covered.timestamp),
    }
}

fn deposit_blocks(scope: &Scope<'_>) -> Vec<PoolBlock> {
    // Bucket to its count and whether the wallet has a deposit in it.
    let mut buckets: BTreeMap<u16, (u64, bool)> = BTreeMap::new();
    let published = scope
        .data
        .stats
        .shield_value_buckets
        .iter()
        .filter(|row| scope.in_trees(row.tree))
        .flat_map(|row| &row.buckets);
    for bucket in published {
        let entry = buckets.entry(bucket.bit_length).or_default();
        entry.0 = entry.0.saturating_add(bucket.count);
    }
    for deposit in scope.deposits_in_trees() {
        let entry = buckets
            .entry(amount_value_bucket(deposit.value))
            .or_default();
        entry.0 = entry.0.saturating_add(u64::from(deposit.newer));
        entry.1 = true;
    }
    buckets
        .into_iter()
        .map(|(bucket, (count, mine))| PoolBlock {
            range: size_range(bucket, scope.data.fee_bps),
            count,
            mine,
        })
        .collect()
}

fn size_range(bucket: u16, fee_bps: U256) -> PoolSizeRange {
    let low = bucket.checked_sub(1).map_or(U256::ZERO, power_of_two);
    let high = power_of_two(bucket);
    PoolSizeRange {
        bucket,
        low,
        high,
        low_amount: pool_deposit_edge_amount(low, fee_bps),
        high_amount: pool_deposit_edge_amount(high, fee_bps),
    }
}

fn power_of_two(bits: u16) -> U256 {
    U256::ONE
        .checked_shl(usize::from(bits))
        .unwrap_or(U256::MAX)
}

/// The round amount a depositor typed; the value itself only where the fee arithmetic overflows,
/// far beyond any token's supply.
fn deposit_label(value: U256, fee_bps: U256) -> U256 {
    amount_for_note_value(value, fee_bps, U256::MAX).unwrap_or(value)
}

/// The smallest amount to shield whose note value reaches `value`, an edge of a size range or of
/// the Pool chart's visible range in Deposits mode, so every amount labelled inside lies between
/// its edges' labels; `value` itself where the arithmetic overflows.
#[must_use]
pub fn pool_deposit_edge_amount(value: U256, fee_bps: U256) -> U256 {
    smallest_amount_for_note_value(value, fee_bps).unwrap_or(value)
}

/// Every repeated amount and every amount the wallet deposited, in the selected trees.
fn deposit_lines(scope: &Scope<'_>, blocks: &[PoolBlock]) -> Vec<PoolLine> {
    let repeated = scope.data.rows.keys().copied();
    let own = scope.deposits_in_trees().map(|deposit| deposit.value);
    let values: BTreeSet<U256> = repeated.chain(own).collect();
    values
        .into_iter()
        .filter_map(|value| deposit_line(scope, blocks, value))
        .collect()
}

fn deposit_line(scope: &Scope<'_>, blocks: &[PoolBlock], value: U256) -> Option<PoolLine> {
    let count = amount_count(scope, value);
    // The wallet's own amounts show whatever the minimum.
    if count.own.is_none() && count.count < scope.min_count {
        return None;
    }
    let bucket = amount_value_bucket(value);
    Some(PoolLine {
        value,
        amount: deposit_label(value, scope.data.fee_bps),
        count: count.count,
        at_least: count.at_least,
        count_30d: count.count_30d,
        block: blocks
            .iter()
            .find(|block| block.range.bucket == bucket)
            .copied(),
        trees: count.trees,
        own: count.own,
        close_to: None,
    })
}

struct AmountCount {
    count: u64,
    at_least: bool,
    count_30d: Option<u64>,
    trees: Vec<TreeDeposits>,
    own: Option<PoolOwnAmount>,
}

/// The deposits of `value` in the scope's trees: the snapshot's row, if any, plus the wallet's
/// deposits it cannot count.
fn amount_count(scope: &Scope<'_>, value: U256) -> AmountCount {
    let row = scope.data.rows.get(&value).copied();
    let row_trees: Vec<_> = row
        .into_iter()
        .flat_map(|row| &row.trees)
        .filter(|tree| scope.in_trees(tree.tree))
        .collect();
    let mut trees: BTreeMap<u32, u64> = row_trees
        .iter()
        .map(|tree| (tree.tree, tree.all_time))
        .collect();
    let own: Vec<_> = scope
        .deposits_in_trees()
        .filter(|deposit| deposit.value == value)
        .collect();
    // Without a row, the value had at most one covered deposit chain-wide, so the wallet's covered
    // deposits of it are its whole covered count.
    for deposit in own.iter().filter(|deposit| deposit.newer || row.is_none()) {
        let entry = trees.entry(deposit.tree).or_default();
        *entry = entry.saturating_add(1);
    }
    let covered = scope
        .data
        .deposits
        .iter()
        .any(|deposit| deposit.value == value && !deposit.newer);
    let count = saturating_sum(trees.values().copied());
    AmountCount {
        count,
        at_least: row.is_none() && !covered,
        count_30d: row
            .is_some()
            .then(|| saturating_sum(row_trees.iter().map(|tree| tree.last_30d))),
        trees: trees
            .into_iter()
            .map(|(tree, deposits)| TreeDeposits { tree, deposits })
            .collect(),
        own: own_amount(count, &own),
    }
}

/// The wallet's share of `count`; `None` when it has no deposit among them.
fn own_amount(count: u64, own: &[&WalletDeposit]) -> Option<PoolOwnAmount> {
    let deposits = own.len() as u64;
    let others = count.saturating_sub(deposits);
    (deposits > 0).then(|| PoolOwnAmount {
        deposits,
        others,
        level: crowd_level(others),
        newer: own.iter().any(|deposit| deposit.newer),
    })
}

/// The repeated exit amounts at the minimum, each with the deposit of `crowds` it is close to.
fn exit_lines(scope: &Scope<'_>, crowds: &[(U256, u64)]) -> Vec<PoolLine> {
    let stats = scope.data.stats;
    let mut lines: Vec<_> = stats
        .repeated_unshield_amounts
        .iter()
        .filter(|row| row.last_30d >= scope.min_count)
        .map(|row| PoolLine {
            value: row.value,
            amount: row.value,
            count: row.last_30d,
            at_least: false,
            count_30d: Some(row.last_30d),
            block: None,
            trees: Vec::new(),
            own: None,
            close_to: closest_own_deposit(row.value, crowds)
                .map(|(deposit, others)| scope.close_deposit(deposit, others)),
        })
        .collect();
    lines.sort_unstable_by_key(|line| line.value);
    lines
}

fn marks(scope: &Scope<'_>) -> Vec<PoolMark> {
    let values: BTreeSet<U256> = scope
        .deposits_in_trees()
        .map(|deposit| deposit.value)
        .collect();
    values
        .into_iter()
        .filter_map(|value| {
            Some(PoolMark {
                value,
                amount: deposit_label(value, scope.data.fee_bps),
                own: amount_count(scope, value).own?,
            })
        })
        .collect()
}

/// The exit values close to each of the wallet's deposit amounts in `crowds`, at the Unshield
/// hint's level, ascending.
fn shading(scope: &Scope<'_>, crowds: &[(U256, u64)]) -> Vec<PoolShade> {
    let mut shading: Vec<_> = crowds
        .iter()
        .map(|&(deposit, others)| {
            let (low, high) = close_range(deposit);
            PoolShade {
                low,
                high,
                close: scope.close_deposit(deposit, others),
            }
        })
        .collect();
    shading.sort_unstable_by_key(|shade| shade.close.deposit);
    shading
}

fn notice(scope: &Scope<'_>, lines: &[PoolLine]) -> Option<PoolNotice> {
    let stats = scope.data.stats;
    let repeated = match scope.mode {
        // A line also counts the wallet's newer deposits, which can repeat a published amount.
        PoolMode::Deposits => {
            stats
                .repeated_shield_amounts
                .iter()
                .any(|row| row_count(scope, row) >= POOL_MIN_COUNT_FLOOR)
                || lines.iter().any(|line| line.count >= POOL_MIN_COUNT_FLOOR)
        }
        PoolMode::Exits => stats
            .repeated_unshield_amounts
            .iter()
            .any(|row| row.last_30d >= POOL_MIN_COUNT_FLOOR),
    };
    if !repeated {
        return Some(PoolNotice::NoRepeatedAmount);
    }
    lines
        .iter()
        .all(|line| line.count < scope.min_count)
        .then_some(PoolNotice::NoneMeetsMinimum)
}

/// A row's all-time deposits in the scope's trees.
fn row_count(scope: &Scope<'_>, row: &RepeatedShieldAmount) -> u64 {
    saturating_sum(
        row.trees
            .iter()
            .filter(|tree| scope.in_trees(tree.tree))
            .map(|tree| tree.all_time),
    )
}

#[cfg(test)]
mod tests;
