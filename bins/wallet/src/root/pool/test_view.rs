//! Hand-built view models for the chart's tests, and stand-in sources for the tab's.

use std::collections::BTreeMap;
use std::sync::Arc;

use alloy::primitives::{Address, B256, U256};
use serde_json::{Value, json};
use wallet_ops::settings::{
    CustomTokenSettings, EffectiveTokenRegistry, WalletSettings, build_effective_token_registry,
};
use wallet_ops::{
    AmountStatisticsStatus, PoolBlock, PoolLine, PoolSizeRange, PoolSummary, PoolTokenView,
};

use crate::root::ui_helpers::now_unix;

use super::sources::PoolSources;

pub(super) const DECIMALS: u8 = 18;

/// The stand-in statistics' chain and tokens, which [`test_registry`] knows as WETH and USDC.
pub(in crate::root) const TEST_CHAIN: u64 = 1;
pub(in crate::root) const TEST_WETH: Address = Address::repeat_byte(0x42);
pub(in crate::root) const TEST_USDC: Address = Address::repeat_byte(0x43);

/// `hundredths` of a WETH, in raw units.
pub(in crate::root) fn test_weth(hundredths: u64) -> U256 {
    U256::from(hundredths) * U256::from(10_000_000_000_000_000_u64)
}

pub(in crate::root) fn test_registry() -> EffectiveTokenRegistry {
    let mut settings = WalletSettings::default();
    for (token, symbol, decimals) in [(TEST_WETH, "WETH", 18), (TEST_USDC, "USDC", 6)] {
        settings.tokens.custom_tokens.push(CustomTokenSettings {
            chain_id: TEST_CHAIN,
            token_address: token.to_string(),
            symbol: symbol.into(),
            decimals,
            ..Default::default()
        });
    }
    build_effective_token_registry(&settings).expect("valid test tokens")
}

/// WETH, then USDC with deposits of one size range only. WETH deposits, all time, by tree
/// (and in the last 30 days): 0.1 by 300 (20) in tree 0 and 112 (17) in tree 2, 1 by 200 (10)
/// and 66 (9), 1.5 by 24 (3) in tree 2, and 2 by 500 (40) in tree 2. Size ranges of 57, 60 and
/// 61 bits hold 500 and 400 deposits in tree 0, and 340, 300 and 600 in tree 2, and 2 dust
/// deposits of 8 to 15 wei lie in tree 0. Exits in the last 30 days used 0.1 140 times, 0.3 3
/// times and 0.5 200 times. Without `repeated`, no amount is listed as repeated.
pub(in crate::root) fn test_statistics(repeated: bool) -> AmountStatisticsStatus {
    let (shields, exits) = if repeated {
        (
            vec![
                repeated_shield(test_weth(10), &[(0, 300, 20), (2, 112, 17)]),
                repeated_shield(test_weth(100), &[(0, 200, 10), (2, 66, 9)]),
                repeated_shield(test_weth(150), &[(2, 24, 3)]),
                repeated_shield(test_weth(200), &[(2, 500, 40)]),
            ],
            [(10, 140), (30, 3), (50, 200)]
                .map(|(hundredths, last_30d)| {
                    json!({ "value": test_weth(hundredths), "last_30d": last_30d })
                })
                .to_vec(),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let weth = token_statistics(
        TEST_WETH,
        &shields,
        &[
            (0, vec![(4, 2), (57, 500), (60, 400)]),
            (2, vec![(57, 340), (60, 300), (61, 600)]),
        ],
        &exits,
    );
    let usdc = token_statistics(TEST_USDC, &[], &[(0, vec![(30, 50)])], &[]);
    let snapshot = json!({
        "encoding_version": 1,
        "scope": { "chain_type": "evm", "chain_id": TEST_CHAIN, "railgun_contract": Address::ZERO },
        "covered_block": { "number": 100, "hash": B256::ZERO, "timestamp": now_unix() },
        "tokens": [weth, usdc],
    });
    AmountStatisticsStatus::Available(Arc::new(
        serde_json::from_value(snapshot).expect("valid test snapshot"),
    ))
}

/// `statistics` on [`TEST_CHAIN`], whose wrapped native token is WETH and whose forest holds two
/// full trees and tree 2 63% full, for a wallet named "Main". Without `synced`, the wallet has
/// not synced the chain.
pub(in crate::root) fn test_sources(
    statistics: AmountStatisticsStatus,
    synced: bool,
) -> PoolSources {
    PoolSources {
        chain_id: TEST_CHAIN,
        wrapped_native: Some(TEST_WETH),
        statistics,
        leaf_counts: synced.then(|| BTreeMap::from([(0, 65_536), (1, 65_536), (2, 41_233)])),
        wallet_synced: synced,
        notes: synced.then(|| Arc::from(Vec::new())),
        wallet_name: "Main".into(),
    }
}

/// `trees` holds each tree's all-time and 30-day deposits of `value`.
fn repeated_shield(value: U256, trees: &[(u32, u64, u64)]) -> Value {
    let trees: Vec<Value> = trees
        .iter()
        .map(|(tree, all_time, last_30d)| {
            json!({ "tree": tree, "all_time": all_time, "last_30d": last_30d })
        })
        .collect();
    json!({ "value": value, "trees": trees })
}

/// `buckets` holds each tree's deposits by bit length.
fn token_statistics(
    token: Address,
    repeated_shields: &[Value],
    buckets: &[(u32, Vec<(u16, u64)>)],
    repeated_exits: &[Value],
) -> Value {
    let buckets: Vec<Value> = buckets
        .iter()
        .map(|(tree, counts)| {
            let counts: Vec<Value> = counts
                .iter()
                .map(|(bit_length, count)| json!({ "bit_length": bit_length, "count": count }))
                .collect();
            json!({ "tree": tree, "buckets": counts })
        })
        .collect();
    json!({
        "token": token,
        "pool_balance": test_weth(1_842_000),
        "shields_last_24h": 96,
        "shields_last_30d": 2_870,
        "unshields_last_24h": 52,
        "unshields_last_30d": 1_640,
        "repeated_shield_amounts": repeated_shields,
        "shield_value_buckets": buckets,
        "repeated_unshield_amounts": repeated_exits,
    })
}

/// `ten_thousandths` of a WETH, in raw units.
pub(super) fn weth(ten_thousandths: u64) -> U256 {
    U256::from(ten_thousandths) * U256::from(100_000_000_000_000_u64)
}

/// A block of `count` deposits with note values of `bucket` bits, without a shield fee.
pub(super) fn block(bucket: u16, count: u64, mine: bool) -> PoolBlock {
    let low = U256::ONE << usize::from(bucket - 1);
    let high = U256::ONE << usize::from(bucket);
    PoolBlock {
        range: PoolSizeRange {
            bucket,
            low,
            high,
            low_amount: low,
            high_amount: high,
        },
        count,
        mine,
    }
}

/// `count` deposits of `value`, without a shield fee, a 30-day count, trees or wallet data.
pub(super) const fn line(value: U256, count: u64) -> PoolLine {
    PoolLine {
        value,
        amount: value,
        count,
        at_least: false,
        count_30d: None,
        block: None,
        trees: Vec::new(),
        own: None,
        close_to: None,
    }
}

pub(super) fn token_view(blocks: Vec<PoolBlock>, lines: Vec<PoolLine>) -> PoolTokenView {
    PoolTokenView {
        summary: PoolSummary {
            pool_balance: U256::ZERO,
            deposits_24h: 0,
            deposits_30d: 0,
            exits_24h: 0,
            exits_30d: 0,
            covered_block: 0,
            covered_timestamp: 0,
            age_secs: 0,
        },
        blocks,
        lines,
        marks: Vec::new(),
        shading: Vec::new(),
        notice: None,
    }
}
