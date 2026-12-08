#[allow(clippy::wildcard_imports)]
use super::*;

/// The record of the `self-delivered` mode's swap of 0.05 WETH for USDC to a Public address
/// that is the swap's own stealth account, #4: one order, signed 50 minutes ago, whose verified
/// trade paid the account in the settlement that ran its pre-hook.
pub(super) fn staged_self_delivered() -> Option<ExecutorRecord> {
    let signed = now_unix().saturating_sub(3_000);
    let settlement = SwapObservation {
        block: BlockNumHash::new(SWAP_ORIGIN_BLOCK + 40, keccak256(40_u64.to_be_bytes())),
        transaction_hash: Some(keccak256("settlement")),
    };
    let observations = SwapOrderObservations {
        pre_hook_executed: Some(settlement),
        traded: Some(settlement),
        delivered: Some(settlement),
        trade_amounts: Some(SwapTradeAmounts {
            sell_amount: U256::from(SWAP_SELL),
            buy_amount: U256::from(SWAP_BOUGHT),
            fee_amount: U256::ZERO,
            settlement_gas_used: None,
            settlement_effective_gas_price: None,
            executed_fee: None,
            executed_fee_token: None,
        }),
        ..Default::default()
    };
    let mut order = staged_order(
        0,
        signed,
        RETRY,
        0xa1,
        &serde_json::to_value(observations).ok()?,
    )?;
    order["delivery"] = serde_json::to_value(SwapDelivery::External {
        receiver: SWAP_ACCOUNT,
    })
    .ok()?;
    order["post_hook"] = serde_json::Value::Null;
    order["bridge"] = serde_json::Value::Null;
    order["bounds"]["destination_minimum"] = serde_json::Value::Null;
    order["bounds"]["post_hook_gas_limit"] = serde_json::Value::Null;
    let mut record = staged_swap_json(&[order], 2, signed)?;
    // An External order issues only its pre-hook: drop the post-hook after it.
    record["issued"].as_array_mut()?.truncate(2);
    serde_json::from_value(record).ok()
}

/// The record of a `setup:` mode's swap of 0.05 WETH for USDC back to the private balance,
/// whose one order was placed on its own setup while that setup was included: the setup at
/// nonce 0, which the record's confirmed nonce read leaves unresolved, and the order's hooks at
/// nonces 1 and 2. The order was signed five minutes ago, or with `expired` 25 minutes ago, past
/// its 20-minute validity, and ended at its expiry with its pre-hook never run.
pub(super) fn staged_setup_under_order(expired: bool) -> Option<ExecutorRecord> {
    let signed = now_unix().saturating_sub(if expired { 1_500 } else { 300 });
    let observations = if expired {
        let observation = SwapObservation {
            block: BlockNumHash::new(SWAP_ORIGIN_BLOCK + 1_600, keccak256("expired")),
            transaction_hash: None,
        };
        SwapOrderObservations {
            pre_hook_dead: Some(SwapPreHookDeath {
                cause: SwapPreHookDeathCause::Expired,
                observation,
            }),
            expired: Some(observation),
            ..Default::default()
        }
    } else {
        SwapOrderObservations::default()
    };
    let mut order = staged_order(
        0,
        signed,
        RETRY,
        0xa1,
        &serde_json::to_value(observations).ok()?,
    )?;
    order["delivery"] = serde_json::to_value(SwapDelivery::Reshield).ok()?;
    order["bridge"] = serde_json::Value::Null;
    order["bounds"]["destination_minimum"] = serde_json::Value::Null;
    let mut record = staged_swap_json(&[order], 0, signed)?;
    // The account was last read at nonce 0, below the setup's inclusion.
    record["nonce_observation"] = serde_json::to_value(ExecutorNonceObservation::new(
        BlockNumHash::new(SWAP_ORIGIN_BLOCK + 1_500, keccak256("observed")),
        U256::ZERO,
    ))
    .ok()?;
    // The approval saved with the swap, which keeps the fee limit of a setup sent again.
    record["swap_approval"] = serde_json::to_value(staged_setup_approval(None)?).ok()?;
    serde_json::from_value(record).ok()
}
