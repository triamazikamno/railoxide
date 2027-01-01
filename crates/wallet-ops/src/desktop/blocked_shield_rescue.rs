use super::*;
use alloy::rpc::types::Log;
use eyre::eyre;
use railgun_wallet::tx::{GasEstimateMode, RailgunGasModel};

use crate::block_observer::resolve_source_transaction_by_block;
use crate::desktop::executors::Transfer;

/// Whether an origin's native balance covers a refund's gas, read at one point in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockedShieldRefundGasReadiness {
    /// The origin's native balance, in wei.
    pub balance: U256,
    /// The refund's gas limit at the quote's max fee per gas, in wei.
    pub estimate: U256,
    pub quote: SelfBroadcastGasFeeQuote,
}

impl BlockedShieldRefundGasReadiness {
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.balance >= self.estimate
    }

    /// What to add so the balance reaches ⌈1.5 × estimate⌉, a margin for fee movement before
    /// the refund. Zero once the balance covers it.
    #[must_use]
    pub fn funding_target(&self) -> U256 {
        let target = self
            .estimate
            .saturating_mul(U256::from(3))
            .saturating_add(U256::ONE)
            / U256::from(2);
        target.saturating_sub(self.balance)
    }
}

/// Gas limit of a refund: one `transact` with one input and one unshield, without change,
/// `RelayAdapt` or unwrap, as an upper bound plus the chain's buffer and, on Arbitrum One, the
/// data gas allowance. The submission preflight's estimate stays authoritative.
pub(crate) const fn blocked_shield_refund_gas_limit(chain_id: u64, gas_limit_buffer: u64) -> u64 {
    let execution_gas = approximate_public_broadcaster_gas(
        RailgunGasModel::for_chain(chain_id),
        GasEstimateMode::UpperBound,
        ApproximateTransactionShape {
            transaction_count: 1,
            input_count: 1,
            private_output_count: 0,
            public_output_count: 1,
            max_receiver_amount: U256::ZERO,
            relay_call_count: 0,
            uses_relay_adapt: false,
            unwrap_count: 0,
            executor: false,
        },
    );
    execution_gas
        .saturating_add(gas_limit_buffer)
        .saturating_add(arbitrum_data_gas_allowance(chain_id, execution_gas))
}

/// Reads `origin`'s native balance and a fee quote, both on `client`'s route, and prices a
/// refund's gas against them. The chain is verified before the address is sent, and the
/// balance read comes before the quote. Nothing here feeds Stealth accounts observations.
///
/// # Errors
///
/// Returns an error when the chain has no Sensitive endpoint, or the balance read or the fee
/// quote fails.
pub async fn check_blocked_shield_refund_gas(
    http: &HttpContext,
    effective_chain: &settings::EffectiveChainConfig,
    origin: Address,
    client: &OperationHttpClient,
) -> Result<BlockedShieldRefundGasReadiness> {
    let chain = effective_desktop_chain_config(effective_chain.chain_id, effective_chain)?;
    let (balance, _) = check_native_balance_on(http, effective_chain, origin, client).await?;
    let route = chain
        .rpc_route
        .for_class(RpcTrafficClass::Sensitive)?
        .isolated(client.clone());
    let quote = self_broadcast_gas_fee_quote_from_route(http, &route)
        .await
        .wrap_err("fetch refund gas price")?;
    let gas_limit =
        blocked_shield_refund_gas_limit(effective_chain.chain_id, chain.gas.gas_limit_buffer);
    Ok(BlockedShieldRefundGasReadiness {
        balance,
        estimate: U256::from(gas_limit) * U256::from(quote.suggested_max_fee_per_gas),
        quote,
    })
}

pub(super) struct PreparedBlockedShieldRescuePlan {
    pub(super) plan: UnshieldPlan,
    pub(super) public_account_uuid: String,
    pub(super) token: Address,
    /// The address the refund returns the Shield's value to.
    pub(super) origin_address: Address,
}

/// A refund is always local to the original Shield funder, even if a different
/// wallet has the same address available for Send and Unshield.
pub(crate) fn blocked_shield_refund_payer(
    vault_store: &vault::DesktopVaultStore,
    view_session: &vault::DesktopViewSession,
    public_account_uuid: &str,
    origin: Address,
) -> Result<vault::PublicAccountMetadata> {
    vault_store
        .list_active_public_accounts_for_session(view_session)
        .wrap_err("load active public accounts")?
        .into_iter()
        .find(|account| {
            account.public_account_uuid == public_account_uuid && account.address == origin
        })
        .ok_or_else(|| {
            eyre!("blocked Shield refund gas payer must be the matched origin Public account")
        })
}

pub async fn resolve_blocked_shield_rescue_eligibility(
    request: BlockedShieldRescueEligibilityRequest,
    http: &HttpContext,
    client: &OperationHttpClient,
) -> Result<BlockedShieldRescueEligibility> {
    request
        .session
        .require_private_spend(&request.view_session)?;
    let Some(snapshot) = request.session.handle.current_snapshot() else {
        return Ok(blocked_shield_rescue_disabled(
            "Wallet state is temporarily unavailable while synchronization resets.",
            None,
        ));
    };
    let Some(utxo) = blocked_shield_rescue_candidate_from_records(
        &snapshot.utxos,
        &snapshot.pending_overlay,
        &request.utxo_id,
    ) else {
        return Ok(blocked_shield_rescue_disabled(
            "Selected UTXO is not an unspent blocked Shield that can be refunded.",
            None,
        ));
    };

    let origin = match resolve_source_tx_origin(
        request.chain_id,
        &request.effective_chain,
        utxo.source.block_number,
        utxo.source.tx_hash,
        utxo.token_address(),
        utxo.note.value,
        http,
        client,
    )
    .await
    {
        Ok(origin) => origin,
        Err(error) => {
            tracing::warn!(error = %format_args!("{error:#}"), "resolve blocked Shield source origin failed");
            return Ok(blocked_shield_rescue_disabled(
                "Couldn't read the Shield transaction. Check the connection and try again.",
                None,
            ));
        }
    };

    // Inactive accounts are listed too, so an inactive origin is named as such.
    let accounts = request
        .vault_store
        .list_public_accounts_for_session(&request.view_session, true)
        .wrap_err("load public accounts")?;
    let eligibility = blocked_shield_rescue_eligibility_for_origin(Some(origin), &accounts);
    if eligibility.eligible {
        return Ok(eligibility);
    }
    Ok(blocked_shield_rescue_eligibility_for_resolved_origin(
        origin,
        &accounts,
        &stealth_refund_origins(&request.session),
    ))
}

fn stealth_refund_origins(
    session: &WalletSession,
) -> Vec<(Address, vault::ExecutorOperationId, u32)> {
    match session.executor_owner().map(|owner| owner.records()) {
        Some(Ok(records)) => records
            .iter()
            .filter_map(|record| Some((record.address()?, record.operation(), record.index())))
            .collect(),
        Some(Err(_)) => {
            tracing::warn!("read stealth accounts for blocked Shield origin failed");
            Vec::new()
        }
        None => Vec::new(),
    }
}

/// Resolve the account that funded a Shield: the refund origin of its blocked UTXO.
pub async fn resolve_source_tx_origin(
    chain_id: u64,
    effective_chain: &settings::EffectiveChainConfig,
    source_block_number: u64,
    source_tx_hash: FixedBytes<32>,
    token: Address,
    value: U256,
    http: &HttpContext,
    client: &OperationHttpClient,
) -> Result<Address> {
    let chain = effective_desktop_chain_config(chain_id, effective_chain)?;
    // The delegate RelayAdapt7702 never holds tokens, so it is not a shared RelayAdapt here.
    // The history ends with the current legacy contract.
    let relay_adapt_history = effective_chain
        .require_railgun()?
        .deployment
        .relay_adapt_history;
    let query_rpc_pool = query_rpc_pool_for_route(
        &chain
            .rpc_route
            .verify_identity(&http.rpc_clients())
            .await?
            .for_class(RpcTrafficClass::Sensitive)?
            .isolated(client.clone()),
        http,
    );
    let source =
        resolve_source_transaction_by_block(&query_rpc_pool, source_block_number, source_tx_hash)
            .await?;
    shield_funding_account(
        &source.logs,
        token,
        value,
        chain.railgun_contract,
        relay_adapt_history,
        source.from,
    )
    .ok_or_else(|| eyre!("source transaction has ambiguous Shield funding accounts"))
}

/// The account the Railgun contract pulled a Shield's tokens from, read from the Shield
/// transaction's receipt logs. A shared `RelayAdapt` funder, current or historical, or a
/// receipt without a matching Transfer, resolves to `from`. `None` means several accounts
/// funded Shields of `token` that `value` cannot tell apart.
pub(crate) fn shield_funding_account(
    logs: &[Log],
    token: Address,
    value: U256,
    railgun: Address,
    relay_adapt_history: &[Address],
    from: Address,
) -> Option<Address> {
    let transfers = logs
        .iter()
        .filter(|log| log.address() == token)
        .filter_map(|log| log.log_decode::<Transfer>().ok())
        .map(|log| log.inner.data)
        .filter(|transfer| transfer.to == railgun)
        .collect::<Vec<_>>();
    let Some(first) = transfers.first() else {
        return Some(from);
    };
    let funder = if transfers.iter().all(|transfer| transfer.from == first.from) {
        first.from
    } else {
        let mut matching = transfers
            .iter()
            .filter(|transfer| transfer.value == value)
            .map(|transfer| transfer.from);
        let funder = matching.next()?;
        if matching.any(|other| other != funder) {
            return None;
        }
        funder
    };
    Some(if relay_adapt_history.contains(&funder) {
        from
    } else {
        funder
    })
}

pub(crate) fn blocked_shield_rescue_candidate_from_records(
    utxos: &[WalletUtxo],
    pending_overlay: &WalletPendingOverlay,
    utxo_id: &BlockedShieldRescueUtxoId,
) -> Option<Utxo> {
    let chain_pending_spent_keys = chain_pending_spent_keys(pending_overlay);
    let active_poi_list_keys = default_active_poi_list_keys();
    utxos
        .iter()
        .filter(|entry| !entry.is_spent())
        .filter(|entry| {
            !chain_pending_spent_keys.contains(&(entry.utxo.tree, entry.utxo.position))
                && !pending_overlay
                    .local_pending_spent
                    .iter()
                    .any(|spent| spent.matches_local_utxo(entry))
        })
        .find(|entry| blocked_shield_rescue_utxo_matches(&entry.utxo, utxo_id))
        .filter(|entry| {
            utxos::activity_utxo_classification(&entry.utxo.poi, &active_poi_list_keys)
                == ActivityUtxoClassification::BlockedShield
        })
        .map(|entry| entry.utxo.clone())
}

pub(super) fn blocked_shield_rescue_utxo_matches(
    utxo: &Utxo,
    utxo_id: &BlockedShieldRescueUtxoId,
) -> bool {
    utxo.tree == utxo_id.tree
        && utxo.position == utxo_id.position
        && utxo.poi.commitment == utxo_id.commitment
        && utxo.poi.blinded_commitment == utxo_id.blinded_commitment
}

/// Eligibility against the wallet's Public accounts, active and inactive. An active account
/// at `origin` is eligible, an inactive one is named as the blocker, and any other origin
/// is unknown here.
pub(crate) fn blocked_shield_rescue_eligibility_for_origin(
    origin: Option<Address>,
    public_accounts: &[vault::PublicAccountMetadata],
) -> BlockedShieldRescueEligibility {
    let Some(origin) = origin else {
        return blocked_shield_rescue_disabled(
            "Couldn't read the Shield transaction. Check the connection and try again.",
            None,
        );
    };
    let account_with = |status: vault::PublicAccountStatus| {
        public_accounts
            .iter()
            .find(|account| account.address == origin && account.status == status)
    };
    let Some(account) = account_with(vault::PublicAccountStatus::Active) else {
        let blocker = account_with(vault::PublicAccountStatus::Inactive).map_or(
            BlockedShieldRescueBlocker::OriginUnknown,
            |account| BlockedShieldRescueBlocker::OriginInactive {
                public_account_uuid: account.public_account_uuid.clone(),
                label: account.label.clone(),
            },
        );
        return blocked_shield_rescue_blocked(blocker, origin);
    };

    BlockedShieldRescueEligibility {
        eligible: true,
        disabled_reason: None,
        blocker: None,
        origin_address: Some(origin),
        public_account_uuid: Some(account.public_account_uuid.clone()),
        public_account_label: account.label.clone(),
    }
}

/// Eligibility for a resolved origin. An origin that is not a Public account but is one of
/// the wallet's recorded stealth accounts, each given as its address, operation and index,
/// is blocked as that stealth account. An inactive Public account at the same address
/// stays the blocker.
pub(crate) fn blocked_shield_rescue_eligibility_for_resolved_origin(
    origin: Address,
    public_accounts: &[vault::PublicAccountMetadata],
    stealth_accounts: &[(Address, vault::ExecutorOperationId, u32)],
) -> BlockedShieldRescueEligibility {
    let eligibility = blocked_shield_rescue_eligibility_for_origin(Some(origin), public_accounts);
    if eligibility.blocker != Some(BlockedShieldRescueBlocker::OriginUnknown) {
        return eligibility;
    }
    let Some(&(_, operation, index)) = stealth_accounts
        .iter()
        .find(|(address, ..)| *address == origin)
    else {
        return eligibility;
    };
    blocked_shield_rescue_blocked(
        BlockedShieldRescueBlocker::OriginStealth { operation, index },
        origin,
    )
}

/// A refund that `blocker` holds back for the account at `origin`, with the sentence that
/// says so.
fn blocked_shield_rescue_blocked(
    blocker: BlockedShieldRescueBlocker,
    origin: Address,
) -> BlockedShieldRescueEligibility {
    let reason = match &blocker {
        BlockedShieldRescueBlocker::OriginUnknown => {
            "The Shield came from an account that isn't in this wallet.".to_owned()
        }
        BlockedShieldRescueBlocker::OriginStealth { index, .. } => {
            format!("The Shield came from stealth account #{index}, which isn't in Public.")
        }
        BlockedShieldRescueBlocker::OriginInactive {
            label: Some(label), ..
        } => {
            format!("The Shield came from Public account \"{label}\", which is inactive.")
        }
        BlockedShieldRescueBlocker::OriginInactive { label: None, .. } => {
            "The Shield came from a Public account that is inactive.".to_owned()
        }
    };
    BlockedShieldRescueEligibility {
        blocker: Some(blocker),
        ..blocked_shield_rescue_disabled(&reason, Some(origin))
    }
}

pub(super) fn blocked_shield_rescue_disabled(
    reason: &str,
    origin_address: Option<Address>,
) -> BlockedShieldRescueEligibility {
    BlockedShieldRescueEligibility {
        eligible: false,
        disabled_reason: Some(reason.to_string()),
        blocker: None,
        origin_address,
        public_account_uuid: None,
        public_account_label: None,
    }
}
