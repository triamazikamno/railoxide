use std::sync::Arc;

use alloy::primitives::address;
use railgun_wallet::{Note, UtxoSource};
use sync_service::indexed_artifacts::{ChainScope, ChainType};
use sync_service::{RepeatedUnshieldAmount, TreeShieldAmountCount};

use super::super::shield_note_value;
use super::super::tests::{NOW, USDC, WETH, buckets, stats};
use super::*;
use crate::PrivacyLevel::{Bad, Good};
use crate::RAILGUN_PROTOCOL_FEE_BPS;
use crate::settings::EffectiveTokenInfo;

const COVERED_BLOCK: u64 = 100;
const UNKNOWN: Address = address!("0x4444444444444444444444444444444444444444");

fn snapshot_at(number: u64, tokens: Vec<TokenAmountStatistics>) -> AmountStatisticsStatus {
    AmountStatisticsStatus::Available(Arc::new(AmountStatisticsSnapshot {
        encoding_version: 1,
        scope: ChainScope {
            chain_type: ChainType::Evm,
            chain_id: 1,
            railgun_contract: Address::ZERO,
        },
        covered_block: AmountStatisticsCoveredBlock {
            number,
            hash: B256::ZERO,
            timestamp: NOW,
        },
        tokens,
    }))
}

fn snapshot(tokens: Vec<TokenAmountStatistics>) -> AmountStatisticsStatus {
    snapshot_at(COVERED_BLOCK, tokens)
}

fn registry() -> EffectiveTokenRegistry {
    let entry = |address: Address, symbol: &str, decimals| {
        let info = EffectiveTokenInfo {
            chain_id: 1,
            token_address: address.to_string(),
            symbol: symbol.into(),
            decimals,
            icon_path: None,
            price_anchor: None,
            built_in: true,
        };
        ((1, address.to_string().to_ascii_lowercase()), info)
    };
    EffectiveTokenRegistry {
        tokens: BTreeMap::from([entry(USDC, "USDC", 6), entry(WETH, "WETH", 18)]),
    }
}

/// WETH in every tree at the default minimum, without a shield fee or wallet data.
const fn input<'a>(
    statistics: &'a AmountStatisticsStatus,
    registry: &'a EffectiveTokenRegistry,
    mode: PoolMode,
) -> PoolViewInput<'a> {
    PoolViewInput {
        statistics,
        chain_id: 1,
        registry,
        token: Some(WETH),
        wrapped_native: None,
        mode,
        tree: None,
        min_count: POOL_DEFAULT_MIN_COUNT,
        leaf_counts: None,
        shield_fee_bps: U256::ZERO,
        wallet: None,
        now: NOW,
    }
}

fn view(input: &PoolViewInput<'_>) -> PoolTokenView {
    evaluate_pool_view(input)
        .content
        .expect("statistics are available")
        .expect("the token is listed")
}

fn weth(ten_thousandths: u64) -> U256 {
    U256::from(ten_thousandths) * U256::from(100_000_000_000_000_u64)
}

/// A repeated deposit amount with its (tree, all-time, last 30 days) counts.
fn shields(value: U256, trees: &[(u32, u64, u64)]) -> RepeatedShieldAmount {
    RepeatedShieldAmount {
        value,
        trees: trees
            .iter()
            .map(|&(tree, all_time, last_30d)| TreeShieldAmountCount {
                tree,
                all_time,
                last_30d,
            })
            .collect(),
    }
}

fn exit_rows(rows: &[(U256, u64)]) -> Vec<RepeatedUnshieldAmount> {
    rows.iter()
        .map(|&(value, last_30d)| RepeatedUnshieldAmount { value, last_30d })
        .collect()
}

/// WETH in tree 2: 412 deposits of 0.1, 40 of 0.2 and 24 of 1.5, with 840, 470 and 170 deposits
/// in their size ranges; in tree 5: 200 deposits in the size range of 0.5.
fn weth_stats() -> TokenAmountStatistics {
    let mut weth_stats = stats(WETH);
    weth_stats.repeated_shield_amounts = vec![
        shields(weth(1_000), &[(2, 412, 37)]),
        shields(weth(2_000), &[(2, 40, 5)]),
        shields(weth(15_000), &[(2, 24, 3)]),
    ];
    weth_stats.shield_value_buckets = vec![
        buckets(
            2,
            &[
                (amount_value_bucket(weth(1_000)), 840),
                (amount_value_bucket(weth(2_000)), 470),
                (amount_value_bucket(weth(15_000)), 170),
            ],
        ),
        buckets(5, &[(amount_value_bucket(weth(5_000)), 200)]),
    ];
    weth_stats
}

/// A WETH note created in `block_number`.
fn note(tree: u32, value: U256, block_number: u64, kind: UtxoCommitmentKind) -> WalletUtxo {
    let source = UtxoSource {
        tx_hash: B256::ZERO,
        block_number,
        block_timestamp: NOW,
    };
    let note = Note::new_unshield(Address::ZERO, WETH, value);
    WalletUtxo::new(Utxo::new(note, tree, 0, source, kind))
}

fn deposit(tree: u32, value: U256, block_number: u64) -> WalletUtxo {
    note(tree, value, block_number, UtxoCommitmentKind::Shield)
}

fn spent(mut unspent: WalletUtxo) -> WalletUtxo {
    unspent.spent = Some(unspent.utxo.source.clone());
    unspent
}

/// Spent deposits in tree 2 of 0.1, 1.37 and, after the covered block, 0.2; an unspent deposit
/// of 0.5 in tree 5; an unspent 1.47 from a transfer in tree 2; and a USDC deposit.
fn wallet_notes() -> Vec<WalletUtxo> {
    let mut usdc = deposit(2, U256::from(9_000_000_u64), 80);
    usdc.utxo.note = Note::new_unshield(Address::ZERO, USDC, usdc.utxo.note.value);
    vec![
        spent(deposit(2, weth(1_000), 50)),
        spent(deposit(2, weth(13_700), 90)),
        spent(deposit(2, weth(2_000), 105)),
        deposit(5, weth(5_000), 60),
        note(2, weth(14_700), 80, UtxoCommitmentKind::Transact),
        usdc,
    ]
}

#[test]
fn token_list_holds_the_snapshot_tokens_the_registry_knows() {
    let registry = registry();
    // The snapshot holds the base token as its wrapped token.
    let statistics = snapshot(vec![stats(UNKNOWN), stats(WETH), stats(USDC)]);
    let listed =
        [(WETH, "WETH", 18), (USDC, "USDC", 6)].map(|(address, symbol, decimals)| PoolToken {
            address,
            symbol: symbol.into(),
            decimals,
            pool_balance: U256::ZERO,
        });
    let pool = evaluate_pool_view(&input(&statistics, &registry, PoolMode::Deposits));
    assert_eq!(pool.tokens, listed);

    let unknown_only = snapshot(vec![stats(UNKNOWN)]);
    let pool = evaluate_pool_view(&input(&unknown_only, &registry, PoolMode::Deposits));
    assert_eq!(
        (pool.tokens.len(), pool.token, pool.content),
        (0, None, Ok(None))
    );
}

#[test]
fn the_wrapped_native_token_is_shown_until_the_user_picks_another() {
    let registry = registry();
    let statistics = snapshot(vec![stats(USDC), stats(WETH)]);
    // A listed pick stays. Otherwise the wrapped native token shows while it is listed, and the
    // first listed token without one.
    for (wrapped_native, chosen, selected) in [
        (Some(WETH), None, WETH),
        (Some(WETH), Some(UNKNOWN), WETH),
        (Some(WETH), Some(USDC), USDC),
        (None, None, USDC),
        (Some(UNKNOWN), None, USDC),
    ] {
        let pool = evaluate_pool_view(&PoolViewInput {
            token: chosen,
            wrapped_native,
            ..input(&statistics, &registry, PoolMode::Deposits)
        });
        assert_eq!(pool.token, Some(selected), "{wrapped_native:?} {chosen:?}");
    }
}

#[test]
fn tree_tiles_show_fill_the_current_tree_and_the_tokens_deposits() {
    let registry = registry();
    let mut usdc = stats(USDC);
    usdc.shield_value_buckets = vec![
        buckets(0, &[(20, 9_000), (29, 812)]),
        buckets(2, &[(29, 2_980)]),
    ];
    let statistics = snapshot(vec![usdc]);
    // Tree 2 has deposits but no leaves in the forest, tree 5 leaves but no deposits.
    let forest = BTreeMap::from([(0, 65_536), (5, 41_233)]);
    let tiles = |leaf_counts: Option<&BTreeMap<u32, u64>>| {
        evaluate_pool_view(&PoolViewInput {
            token: Some(USDC),
            leaf_counts,
            ..input(&statistics, &registry, PoolMode::Deposits)
        })
        .tiles
        .iter()
        .map(|tile| (tile.tree, tile.fill_percent(), tile.current, tile.deposits))
        .collect::<Vec<_>>()
    };
    assert_eq!(
        tiles(Some(&forest)),
        [
            (None, None, false, Some(12_792)),
            (Some(0), Some(100), false, Some(9_812)),
            (Some(2), None, false, Some(2_980)),
            (Some(5), Some(63), true, Some(0)),
        ]
    );
    // A closed tree that ended short reads full; the current tree does not until it is full.
    let near_full = BTreeMap::from([(0, 65_530), (5, 65_300)]);
    let fill: Vec<_> = tiles(Some(&near_full)).iter().map(|tile| tile.1).collect();
    assert_eq!(fill, [None, Some(100), None, Some(99)]);
    // Without a synced forest, no tile shows fill or the current tree.
    assert_eq!(
        tiles(None),
        [
            (None, None, false, Some(12_792)),
            (Some(0), None, false, Some(9_812)),
            (Some(2), None, false, Some(2_980)),
        ]
    );
}

/// WETH deposits of 1 by 412 in tree 2 and 300 in tree 5 and of 2 by 61 in tree 5, with their
/// size ranges, and the two ranges' bit lengths.
fn two_tree_statistics() -> (AmountStatisticsStatus, u16, u16) {
    let mut weth_stats = stats(WETH);
    weth_stats.repeated_shield_amounts = vec![
        shields(weth(1_000), &[(2, 412, 37), (5, 300, 20)]),
        shields(weth(2_000), &[(5, 61, 4)]),
    ];
    let (small, large) = (
        amount_value_bucket(weth(1_000)),
        amount_value_bucket(weth(2_000)),
    );
    weth_stats.shield_value_buckets = vec![
        buckets(2, &[(small, 840)]),
        buckets(5, &[(small, 500), (large, 470)]),
    ];
    (snapshot(vec![weth_stats]), small, large)
}

type TreeFigures = (
    Vec<Option<u32>>,
    Vec<(u16, u64)>,
    Vec<(U256, u64, Option<u64>, Option<u64>)>,
);

/// With `tree` selected: the selected tile, each block's bucket and count, and each line's value,
/// count, 30-day count and block count.
fn tree_figures(
    statistics: &AmountStatisticsStatus,
    registry: &EffectiveTokenRegistry,
    tree: Option<u32>,
) -> TreeFigures {
    let pool = evaluate_pool_view(&PoolViewInput {
        tree,
        min_count: 2,
        ..input(statistics, registry, PoolMode::Deposits)
    });
    let selected = pool
        .tiles
        .iter()
        .filter(|tile| tile.selected)
        .map(|tile| tile.tree)
        .collect();
    let view = pool.content.expect("available").expect("listed");
    let blocks = view
        .blocks
        .iter()
        .map(|block| (block.range.bucket, block.count))
        .collect();
    let lines = view
        .lines
        .iter()
        .map(|line| {
            let block = line.block.map(|block| block.count);
            (line.value, line.count, line.count_30d, block)
        })
        .collect();
    (selected, blocks, lines)
}

#[test]
fn selecting_a_tree_limits_deposit_figures_to_it() {
    let registry = registry();
    let (statistics, small, large) = two_tree_statistics();
    let figures = |tree| tree_figures(&statistics, &registry, tree);
    assert_eq!(
        figures(Some(2)),
        (
            vec![Some(2)],
            vec![(small, 840)],
            vec![(weth(1_000), 412, Some(37), Some(840))]
        )
    );
    assert_eq!(
        figures(None),
        (
            vec![None],
            vec![(small, 1_340), (large, 470)],
            vec![
                (weth(1_000), 712, Some(57), Some(1_340)),
                (weth(2_000), 61, Some(4), Some(470)),
            ]
        )
    );
    let all_trees = view(&input(&statistics, &registry, PoolMode::Deposits));
    assert_eq!(
        all_trees.lines[0].trees,
        [
            TreeDeposits {
                tree: 2,
                deposits: 412
            },
            TreeDeposits {
                tree: 5,
                deposits: 300
            },
        ]
    );
    // A tree without a tile counts every tree.
    assert_eq!(figures(Some(9)), figures(None));
}

#[test]
fn minimum_hides_exact_amounts_below_it_but_not_their_size_range() {
    let registry = registry();
    let mut weth_stats = weth_stats();
    // One deposit of 0.3 in each of trees 2 and 5.
    weth_stats
        .repeated_shield_amounts
        .push(shields(weth(3_000), &[(2, 1, 0), (5, 1, 0)]));
    let statistics = snapshot(vec![weth_stats]);
    let shown = |tree, min_count| {
        let pool = view(&PoolViewInput {
            tree,
            min_count,
            ..input(&statistics, &registry, PoolMode::Deposits)
        });
        let range = pool
            .blocks
            .iter()
            .find(|block| block.range.bucket == amount_value_bucket(weth(15_000)))
            .map(|block| block.count);
        let values: Vec<_> = pool.lines.iter().map(|line| line.value).collect();
        (values, range)
    };
    // 24 deposits of 1.5 still count in their size range.
    assert_eq!(shown(None, 30), (vec![weth(1_000), weth(2_000)], Some(170)));
    assert_eq!(
        shown(None, 24),
        (vec![weth(1_000), weth(2_000), weth(15_000)], Some(170))
    );
    // A minimum below two counts as two: 0.3 is repeated in all trees, not in tree 2.
    assert_eq!(
        shown(None, 0).0,
        [weth(1_000), weth(2_000), weth(3_000), weth(15_000)]
    );
    assert_eq!(
        shown(Some(2), 0).0,
        [weth(1_000), weth(2_000), weth(15_000)]
    );
}

#[test]
fn deposit_just_below_a_size_range_edge_is_labelled_between_its_edge_labels() {
    let registry = registry();
    let fee = RAILGUN_PROTOCOL_FEE_BPS;
    let edge = U256::from(1_u64 << 29);
    let value = edge - U256::ONE;
    let mut usdc = stats(USDC);
    usdc.repeated_shield_amounts = vec![shields(value, &[(0, 40, 0)])];
    usdc.shield_value_buckets = vec![buckets(0, &[(29, 40)])];
    let statistics = snapshot(vec![usdc]);
    let pool = view(&PoolViewInput {
        token: Some(USDC),
        shield_fee_bps: fee,
        ..input(&statistics, &registry, PoolMode::Deposits)
    });
    let line = &pool.lines[0];
    let range = line.block.expect("the line lies in a block").range;
    assert_eq!(range.high, edge);
    assert!(range.low_amount <= line.amount && line.amount < range.high_amount);
    // Each edge is labelled with the smallest amount whose note reaches it.
    for (edge, amount) in [
        (range.low, range.low_amount),
        (range.high, range.high_amount),
    ] {
        assert_eq!(shield_note_value(amount, fee), edge);
        assert!(shield_note_value(amount - U256::ONE, fee) < edge);
    }
}

#[test]
fn exits_show_exit_lines_at_their_value_in_every_tree_without_blocks() {
    let registry = registry();
    let mut weth_stats = weth_stats();
    weth_stats.repeated_unshield_amounts = exit_rows(&[(weth(500), 4), (weth(1_000), 140)]);
    let statistics = snapshot(vec![weth_stats]);
    // Exits have no tree, so a selected tree changes nothing.
    for tree in [None, Some(2)] {
        let pool = view(&PoolViewInput {
            tree,
            shield_fee_bps: RAILGUN_PROTOCOL_FEE_BPS,
            ..input(&statistics, &registry, PoolMode::Exits)
        });
        assert!(pool.blocks.is_empty(), "{tree:?}");
        let lines: Vec<_> = pool
            .lines
            .iter()
            .map(|line| {
                (
                    line.value,
                    line.amount,
                    line.count,
                    line.count_30d,
                    line.block,
                )
            })
            .collect();
        // 4 exits of 0.05 are below the default minimum of 5.
        assert_eq!(
            lines,
            [(weth(1_000), weth(1_000), 140, Some(140), None)],
            "{tree:?}"
        );
    }
}

#[test]
fn wallet_deposits_are_marked_with_the_crowd_of_the_other_deposits() {
    let registry = registry();
    let statistics = snapshot(vec![weth_stats()]);
    let notes = wallet_notes();
    let pool = view(&PoolViewInput {
        tree: Some(2),
        wallet: Some(&notes),
        ..input(&statistics, &registry, PoolMode::Deposits)
    });
    let line = |value| {
        pool.lines
            .iter()
            .find(|line| line.value == value)
            .expect("the amount is shown")
    };
    let own = |deposits, others, level, newer| {
        Some(PoolOwnAmount {
            deposits,
            others,
            level,
            newer,
        })
    };
    // One of the 412 deposits of 0.1 is the wallet's.
    let common = line(weth(1_000));
    assert_eq!((common.count, common.own), (412, own(1, 411, Good, false)));
    // The snapshot has no row for 1.37 and the wallet's deposit is covered: it is the only one.
    let lone = line(weth(13_700));
    assert_eq!(
        (lone.count, lone.at_least, lone.count_30d, lone.own),
        (1, false, None, own(1, 0, Bad, false))
    );
    assert_eq!(lone.block.map(|block| block.mine), Some(true));
    // The 0.5 deposit in tree 5 is not marked; the USDC deposit is another token's.
    let marks: Vec<_> = pool
        .marks
        .iter()
        .map(|mark| (mark.amount, mark.own.level))
        .collect();
    assert_eq!(
        marks,
        [
            (weth(1_000), Good),
            (weth(2_000), Good),
            (weth(13_700), Bad)
        ]
    );
}

#[test]
fn wallet_deposits_after_the_covered_block_are_added_and_flagged() {
    let registry = registry();
    let statistics = snapshot(vec![weth_stats()]);
    // After the covered block 100: 0.2, which 40 deposits used, and 1.37, which has no row.
    let notes = [deposit(2, weth(2_000), 105), deposit(2, weth(13_700), 105)];
    let pool = view(&PoolViewInput {
        wallet: Some(&notes),
        ..input(&statistics, &registry, PoolMode::Deposits)
    });
    let counts: Vec<_> = pool
        .marks
        .iter()
        .map(|mark| {
            let line = pool
                .lines
                .iter()
                .find(|line| line.value == mark.value)
                .expect("a marked amount is shown");
            let range = line.block.map(|block| block.count);
            (mark.value, line.count, line.at_least, range, mark.own.newer)
        })
        .collect();
    assert_eq!(
        counts,
        [
            (weth(2_000), 41, false, Some(471), true),
            (weth(13_700), 1, true, Some(171), true),
        ]
    );
}

#[test]
fn tree_tiles_show_the_wallet_balance_of_its_unspent_notes() {
    let registry = registry();
    let statistics = snapshot(vec![weth_stats()]);
    let notes = wallet_notes();
    let pool = evaluate_pool_view(&PoolViewInput {
        wallet: Some(&notes),
        ..input(&statistics, &registry, PoolMode::Deposits)
    });
    let tiles: Vec<_> = pool
        .tiles
        .iter()
        .map(|tile| (tile.tree, tile.balance, tile.deposits))
        .collect();
    // Spent deposits leave the balance, the 1.47 from a transfer counts, and the 0.2 deposit
    // after the covered block joins tree 2's deposits.
    assert_eq!(
        tiles,
        [
            (None, Some(weth(19_700)), Some(1_681)),
            (Some(2), Some(weth(14_700)), Some(1_481)),
            (Some(5), Some(weth(5_000)), Some(200)),
        ]
    );
}

#[test]
fn deposit_transactions_are_the_trees_deposits_of_the_amount_oldest_first() {
    let from = |mut held: WalletUtxo, byte: u8| {
        held.utxo.source.tx_hash = B256::repeat_byte(byte);
        held
    };
    // Transaction 1 shields two notes of 0.1 in tree 2.
    let notes = [
        from(deposit(2, weth(1_000), 90), 1),
        from(deposit(2, weth(1_000), 90), 1),
        from(deposit(5, weth(1_000), 60), 2),
        from(spent(deposit(2, weth(1_000), 50)), 3),
        from(note(2, weth(1_000), 40, UtxoCommitmentKind::Transact), 4),
    ];
    assert_eq!(
        pool_deposit_transactions(&notes, WETH, weth(1_000), Some(2)),
        [B256::repeat_byte(3), B256::repeat_byte(1)]
    );
}

/// Exits mode in tree 2 with the shield fee, with exits of 1.3, 1.35, 1.4, `high` and one wei
/// more, for the wallet's deposits of 1.37 in tree 2, which no other deposit is near, and 0.1 in
/// tree 5, beside 412 in tree 2.
fn exits_beside_wallet_deposits(high: U256) -> PoolTokenView {
    let registry = registry();
    let mut weth_stats = weth_stats();
    weth_stats.repeated_unshield_amounts = exit_rows(&[
        (weth(13_000), 5),
        (weth(13_500), 6),
        (weth(14_000), 9),
        (high, 5),
        (high + U256::ONE, 5),
    ]);
    let statistics = snapshot(vec![weth_stats]);
    let notes = [deposit(2, weth(13_700), 90), deposit(5, weth(1_000), 90)];
    view(&PoolViewInput {
        tree: Some(2),
        shield_fee_bps: RAILGUN_PROTOCOL_FEE_BPS,
        wallet: Some(&notes),
        ..input(&statistics, &registry, PoolMode::Exits)
    })
}

#[test]
fn exits_shade_the_values_close_to_the_wallet_deposits() {
    let high = weth(14_385);
    let pool = exits_beside_wallet_deposits(high);
    // The wallet's deposits are named by the amount shielded, as in Deposits mode, and placed at
    // their note value.
    let paid = |value| deposit_label(value, RAILGUN_PROTOCOL_FEE_BPS);
    assert_ne!(paid(weth(1_000)), weth(1_000), "the fee tells them apart");
    assert_eq!(
        pool.shading,
        [
            PoolShade {
                low: weth(950),
                high: weth(1_050),
                close: PoolCloseDeposit {
                    deposit: weth(1_000),
                    amount: paid(weth(1_000)),
                    others: 411,
                    level: Good,
                },
            },
            PoolShade {
                low: weth(13_015),
                high,
                close: PoolCloseDeposit {
                    deposit: weth(13_700),
                    amount: paid(weth(13_700)),
                    others: 0,
                    level: Bad,
                },
            },
        ]
    );
    let close: Vec<_> = pool
        .lines
        .iter()
        .map(|line| (line.value, line.close_to.map(|close| close.deposit)))
        .collect();
    assert_eq!(
        close,
        [
            (weth(13_000), None),
            (weth(13_500), Some(weth(13_700))),
            (weth(14_000), Some(weth(13_700))),
            (high, Some(weth(13_700))),
            (high + U256::ONE, None),
        ]
    );
    // Marks cover every tree.
    let marks: Vec<_> = pool
        .marks
        .iter()
        .map(|mark| (mark.value, mark.amount))
        .collect();
    assert_eq!(
        marks,
        [
            (weth(1_000), paid(weth(1_000))),
            (weth(13_700), paid(weth(13_700)))
        ]
    );
}

#[test]
fn notices_tell_no_repeated_amount_from_none_meeting_the_minimum() {
    use PoolMode::{Deposits, Exits};
    use PoolNotice::{NoRepeatedAmount, NoneMeetsMinimum};

    let registry = registry();
    let mut weth_stats = stats(WETH);
    // One deposit of 0.3 in each of trees 2 and 3, and 3 exits of 0.1.
    let bucket = amount_value_bucket(weth(3_000));
    weth_stats.repeated_shield_amounts = vec![shields(weth(3_000), &[(2, 1, 0), (3, 1, 0)])];
    weth_stats.shield_value_buckets = vec![buckets(2, &[(bucket, 1)]), buckets(3, &[(bucket, 1)])];
    weth_stats.repeated_unshield_amounts = exit_rows(&[(weth(1_000), 3)]);
    let statistics = snapshot(vec![weth_stats, stats(USDC)]);
    for (token, mode, tree, min_count, expected) in [
        (WETH, Deposits, None, 2, None),
        (WETH, Deposits, None, 3, Some(NoneMeetsMinimum)),
        (WETH, Deposits, Some(3), 2, Some(NoRepeatedAmount)),
        (WETH, Exits, None, 3, None),
        (WETH, Exits, None, 5, Some(NoneMeetsMinimum)),
        (USDC, Exits, None, 5, Some(NoRepeatedAmount)),
    ] {
        let pool = view(&PoolViewInput {
            token: Some(token),
            tree,
            min_count,
            ..input(&statistics, &registry, mode)
        });
        let case = format!("{token} {mode:?} {tree:?} {min_count}");
        assert_eq!(pool.notice, expected, "{case}");
        assert_eq!(pool.lines.is_empty(), expected.is_some(), "{case}");
    }

    // The wallet's deposit of 0.3 in tree 3 after the covered block repeats the amount there.
    let notes = [deposit(3, weth(3_000), COVERED_BLOCK + 5)];
    let pool = view(&PoolViewInput {
        tree: Some(3),
        min_count: 2,
        wallet: Some(&notes),
        ..input(&statistics, &registry, Deposits)
    });
    let counts: Vec<_> = pool
        .lines
        .iter()
        .map(|line| (line.value, line.count))
        .collect();
    assert_eq!((counts, pool.notice), (vec![(weth(3_000), 2)], None));
}

#[test]
fn unavailable_statistics_leave_only_the_tree_fill() {
    let registry = registry();
    let forest = BTreeMap::from([(0, 65_536), (1, 12_000)]);
    let notes = wallet_notes();
    for (statistics, notice) in [
        (
            AmountStatisticsStatus::NotConfigured,
            StatisticsNotice::NotConfigured,
        ),
        (
            AmountStatisticsStatus::NotYetAvailable,
            StatisticsNotice::NotYetAvailable,
        ),
        (
            AmountStatisticsStatus::OutOfDate,
            StatisticsNotice::OutOfDate,
        ),
    ] {
        let pool = evaluate_pool_view(&PoolViewInput {
            leaf_counts: Some(&forest),
            wallet: Some(&notes),
            ..input(&statistics, &registry, PoolMode::Deposits)
        });
        let tiles: Vec<_> = pool
            .tiles
            .iter()
            .map(|tile| (tile.tree, tile.fill_percent(), tile.deposits, tile.balance))
            .collect();
        assert_eq!(
            tiles,
            [
                (None, None, None, None),
                (Some(0), Some(100), None, None),
                (Some(1), Some(18), None, None),
            ],
            "{notice:?}"
        );
        assert_eq!(
            (pool.tokens.len(), pool.token, pool.content),
            (0, None, Err(notice))
        );
    }
}
