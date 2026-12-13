use std::sync::Arc;

use alloy::primitives::{B256, TxKind, U256};
use gpui::{Context, Focusable, Window};
use wallet_ops::{
    HttpContext, OperationHttpClientSlot, PublicActionFeeProjection, PublicActionFeeSource,
    PublicActionGasFeeQuote, PublicActionGasFeeSelection, PublicActionResolvedGasFee,
    PublicAdvancedTransactionEstimate, PublicAdvancedTransactionEstimateRequest,
    PublicAdvancedTransactionSimulationError, PublicAssetId, PublicShieldTransactionProfile,
    PublicTransactionIntent, SelfBroadcastGasFeeQuote, WalletConnectParsedRequest,
    WalletConnectReviewedFee, WalletConnectReviewedTransaction, project_public_action_fee,
    public_native_action_gas_units_from_walletconnect_intent,
    quote_public_action_gas_fee_with_reads, resolve_public_action_gas_fee,
    simulate_dapp_transaction,
};

use super::helpers::{
    current_unix_seconds, parse_caip2_chain_id, walletconnect_await_before_request_expiry,
    walletconnect_duration_until_expiry,
};
use super::requests::transaction_request_from_walletconnect;
use super::{WalletConnectRequestUi, WalletRoot};
use crate::root::retry::retry_backoff_delay_capped;

mod editing;
mod refresh;
mod review;

/// Keeps the tracing target of the moved methods at this module's path.
const LOG_TARGET: &str = module_path!();

/// The terms currently presented to the user, independent of outstanding RPC work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum WalletConnectFeeReview {
    Unresolved,
    Estimated(Box<PublicActionFeeProjection>),
    WouldRevert(Arc<str>),
}

impl WalletConnectFeeReview {
    pub(super) const fn projection(&self) -> Option<PublicActionFeeProjection> {
        match self {
            Self::Estimated(projection) => Some(**projection),
            Self::Unresolved | Self::WouldRevert(_) => None,
        }
    }

    fn authorization_terms(&self) -> Self {
        let mut terms = self.clone();
        if let Self::Estimated(projection) = &mut terms {
            // Fiat conversions can change independently of the approved network cost.
            projection.expected_native_usd_micro_value = None;
            projection.maximum_native_usd_micro_value = None;
        }
        terms
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum FeeRetry {
    Quote,
    Simulation,
}

pub(super) enum WalletConnectSimulation {
    Idle,
    WaitingForQuote,
    // Dropping the task also cancels a pending header read before it can dispatch an estimate.
    Running { _task: gpui::Task<()> },
    Failed(Arc<str>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct WalletConnectGas {
    pub(super) operation_raw_gas: Option<u64>,
    pub(super) buffer: u64,
}

impl WalletConnectGas {
    pub(super) fn for_request(
        request: &WalletConnectRequestUi,
        chains: &wallet_ops::settings::EffectiveChainRegistry,
    ) -> Self {
        let chain = parse_caip2_chain_id(&request.item.chain_id).and_then(|id| chains.get(id));
        Self {
            operation_raw_gas: chain.and_then(|chain| {
                let decoded = request.item.decoded_transaction.as_ref()?;
                public_native_action_gas_units_from_walletconnect_intent(
                    decoded,
                    chain.wrapped_native_token,
                )
            }),
            buffer: chain.map_or(0, |chain| chain.gas.gas_limit_buffer),
        }
    }
}

pub(super) const fn walletconnect_request_fee_eligible(
    request: &WalletConnectParsedRequest,
) -> bool {
    matches!(
        request,
        WalletConnectParsedRequest::EthSendTransaction { .. }
    )
}

pub(super) const fn validate_walletconnect_reviewed_fee_pairing(
    request: &WalletConnectParsedRequest,
    reviewed_fee: Option<&WalletConnectReviewedFeeProjection>,
) -> Result<(), &'static str> {
    match (
        walletconnect_request_fee_eligible(request),
        reviewed_fee.is_some(),
    ) {
        (true, true) | (false, false) => Ok(()),
        (true, false) => Err("WalletConnect transaction approval is missing current fee review."),
        (false, true) => Err("WalletConnect non-transaction approval has unexpected fee review."),
    }
}

pub(super) struct WalletConnectFeeState {
    pub(super) request_key: Arc<str>,
    pub(super) review_token: u64,
    pub(super) payload_fingerprint: B256,
    pub(super) gas: WalletConnectGas,
    pub(super) request_generation: u64,
    pub(super) editor_generation: u64,
    pub(super) expiry_timestamp: Option<u64>,
    pub(super) review: WalletConnectFeeReview,
    pub(super) simulation: WalletConnectSimulation,
    pub(super) retry_attempt: u8,
    pub(super) generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct WalletConnectFeeCompletionGuard {
    pub(super) request_generation: u64,
    pub(super) editor_generation: u64,
    pub(super) generation: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum WalletConnectSimulationError {
    Reverted(Arc<str>),
    Unavailable(Arc<str>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct WalletConnectReviewedFeeProjection {
    pub(super) request_key: Arc<str>,
    pub(super) review_token: u64,
    pub(super) payload_fingerprint: B256,
    pub(super) editor_generation: u64,
    pub(super) selection: PublicActionGasFeeSelection,
    pub(super) review: WalletConnectFeeReview,
}

impl WalletConnectReviewedFeeProjection {
    #[cfg(test)]
    pub(super) fn unresolved(request_key: &str, review_token: u64) -> Self {
        Self {
            request_key: Arc::from(request_key),
            review_token,
            payload_fingerprint: B256::ZERO,
            editor_generation: 0,
            selection: PublicActionGasFeeSelection::Auto,
            review: WalletConnectFeeReview::Unresolved,
        }
    }

    pub(super) const fn projection(&self) -> Option<PublicActionFeeProjection> {
        self.review.projection()
    }

    pub(super) const fn wallet_ops_fee(&self) -> Option<WalletConnectReviewedFee> {
        if let Some(projection) = self.projection() {
            return Some(WalletConnectReviewedFee {
                max_fee_per_gas: projection.max_fee_per_gas,
                max_priority_fee_per_gas: projection.max_priority_fee_per_gas,
            });
        }
        match self.selection {
            PublicActionGasFeeSelection::Custom {
                max_fee_per_gas,
                max_priority_fee_per_gas,
            } => Some(WalletConnectReviewedFee {
                max_fee_per_gas,
                max_priority_fee_per_gas,
            }),
            PublicActionGasFeeSelection::Auto => None,
        }
    }

    pub(super) fn reviewed_transaction(&self) -> Option<WalletConnectReviewedTransaction> {
        let projection = self.projection()?;
        (projection.source == PublicActionFeeSource::NetworkSimulation).then_some(
            WalletConnectReviewedTransaction {
                payload_fingerprint: self.payload_fingerprint,
                gas_limit: projection.gas_limit,
            },
        )
    }
}

pub(super) fn walletconnect_reviewed_fee_request_context_matches(
    reviewed: &WalletConnectReviewedFeeProjection,
    request_key: &str,
    review_token: u64,
    payload_fingerprint: B256,
) -> bool {
    reviewed.request_key.as_ref() == request_key
        && reviewed.review_token == review_token
        && reviewed.payload_fingerprint == payload_fingerprint
}

pub(super) fn walletconnect_reviewed_fee_editor_is_current(
    reviewed: &WalletConnectReviewedFeeProjection,
    editor_generation: u64,
    selection: PublicActionGasFeeSelection,
) -> bool {
    reviewed.editor_generation == editor_generation && reviewed.selection == selection
}

impl WalletConnectFeeState {
    pub(super) fn new(
        request: &WalletConnectRequestUi,
        payload_fingerprint: B256,
        gas: WalletConnectGas,
        request_generation: u64,
        editor_generation: u64,
    ) -> Self {
        Self {
            request_key: Arc::from(request.key.as_str()),
            review_token: request.review_token,
            payload_fingerprint,
            gas,
            request_generation,
            editor_generation,
            expiry_timestamp: request.timeout_timestamp(),
            review: WalletConnectFeeReview::Unresolved,
            simulation: WalletConnectSimulation::Idle,
            retry_attempt: 0,
            generation: 0,
        }
    }

    pub(super) fn matches_review(&self, request_key: &str, review_token: u64) -> bool {
        self.request_key.as_ref() == request_key && self.review_token == review_token
    }

    fn matches_request(&self, request: &WalletConnectRequestUi, fingerprint: B256) -> bool {
        self.matches_review(&request.key, request.review_token)
            && self.payload_fingerprint == fingerprint
    }

    pub(super) const fn offers_simulation(&self) -> bool {
        self.gas.operation_raw_gas.is_none()
            && matches!(self.review, WalletConnectFeeReview::Unresolved)
            && !matches!(self.simulation, WalletConnectSimulation::Failed(_))
    }

    pub(super) const fn simulation_pending(&self) -> bool {
        matches!(
            self.simulation,
            WalletConnectSimulation::WaitingForQuote | WalletConnectSimulation::Running { .. }
        )
    }

    pub(super) fn retry(
        &self,
        editor: &crate::root::gas_fee::Eip1559GasFeeEditorState,
    ) -> Option<FeeRetry> {
        if editor.refreshing || self.simulation_pending() {
            return None;
        }
        if matches!(self.simulation, WalletConnectSimulation::Failed(_)) {
            return Some(FeeRetry::Simulation);
        }
        editor.quote_error.as_ref().map(|_| FeeRetry::Quote)
    }

    pub(super) const fn completion_guard(&self) -> WalletConnectFeeCompletionGuard {
        WalletConnectFeeCompletionGuard {
            request_generation: self.request_generation,
            editor_generation: self.editor_generation,
            generation: self.generation,
        }
    }

    pub(super) fn is_completion_current(
        &self,
        request_key: &str,
        review_token: u64,
        payload_fingerprint: B256,
        guard: WalletConnectFeeCompletionGuard,
        open: bool,
        now: u64,
    ) -> bool {
        open && self.matches_review(request_key, review_token)
            && self.payload_fingerprint == payload_fingerprint
            && self.request_generation == guard.request_generation
            && self.editor_generation == guard.editor_generation
            && self.generation == guard.generation
            && self.expiry_timestamp.is_none_or(|expiry| expiry > now)
    }

    pub(super) const fn begin_attempt(
        &mut self,
        editor_generation: u64,
    ) -> WalletConnectFeeCompletionGuard {
        self.editor_generation = editor_generation;
        self.generation = self.generation.wrapping_add(1);
        self.completion_guard()
    }

    pub(super) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.simulation = WalletConnectSimulation::Idle;
        self.review = WalletConnectFeeReview::Unresolved;
    }

    fn begin_quote(&mut self, editor_generation: u64) -> WalletConnectFeeCompletionGuard {
        // A fixed operation can still use its last reviewed price while refreshing.
        if self.gas.operation_raw_gas.is_none() {
            self.review = WalletConnectFeeReview::Unresolved;
        }
        self.simulation = WalletConnectSimulation::Idle;
        self.begin_attempt(editor_generation)
    }

    pub(super) fn finish_simulation(
        &mut self,
        result: Result<PublicAdvancedTransactionEstimate, WalletConnectSimulationError>,
        native_usd_micro_rate: Option<U256>,
        native_decimals: u8,
    ) {
        self.simulation = WalletConnectSimulation::Idle;
        self.review = match result {
            Ok(estimate) => WalletConnectFeeReview::Estimated(Box::new(
                estimate.fee_projection(native_usd_micro_rate, native_decimals),
            )),
            Err(WalletConnectSimulationError::Reverted(error)) => {
                WalletConnectFeeReview::WouldRevert(error)
            }
            Err(WalletConnectSimulationError::Unavailable(error)) => {
                self.simulation = WalletConnectSimulation::Failed(error);
                WalletConnectFeeReview::Unresolved
            }
        };
    }
}

pub(super) fn walletconnect_request_payload_fingerprint(
    request: &WalletConnectRequestUi,
) -> Result<B256, String> {
    let WalletConnectParsedRequest::EthSendTransaction { transaction } = &request.parsed else {
        return Err("WalletConnect request is not a transaction".to_owned());
    };
    let chain_id = parse_chain_id(&request.item.chain_id)?;
    let tx_req = transaction_request_from_walletconnect(chain_id, transaction.clone())
        .map_err(|error| error.to_string())?;
    let tx_req =
        wallet_ops::sanitize_walletconnect_transaction_request(tx_req, chain_id, transaction.from);
    Ok(wallet_ops::walletconnect_transaction_payload_fingerprint(
        chain_id,
        transaction.from,
        &tx_req,
    ))
}

pub(super) fn walletconnect_fee_projection(
    chain_id: u64,
    raw_gas_limit: u64,
    gas_limit_buffer: u64,
    quote: Option<PublicActionGasFeeQuote>,
    selection: PublicActionGasFeeSelection,
    native_usd_micro_rate: Option<U256>,
    native_decimals: u8,
) -> Result<(PublicActionFeeProjection, PublicActionResolvedGasFee), String> {
    let resolved = resolve_public_action_gas_fee(
        chain_id,
        PublicShieldTransactionProfile::Railoxide,
        PublicAssetId::Native,
        selection,
        quote,
    )
    .map_err(|error| error.to_string())?;
    let projection_quote = quote
        .unwrap_or_else(|| SelfBroadcastGasFeeQuote::from_rpc_gas_price(resolved.max_fee_per_gas));
    Ok((
        project_public_action_fee(
            raw_gas_limit,
            raw_gas_limit.saturating_add(gas_limit_buffer),
            projection_quote,
            resolved,
            PublicActionFeeSource::OperationTable,
            native_usd_micro_rate,
            native_decimals,
        ),
        resolved,
    ))
}

pub(super) fn walletconnect_transaction_estimate_request(
    request: &WalletConnectRequestUi,
    effective_chain: wallet_ops::settings::EffectiveChainConfig,
    gas_fee: PublicActionGasFeeSelection,
) -> Result<PublicAdvancedTransactionEstimateRequest, String> {
    let chain_id = effective_chain.chain_id;
    let WalletConnectParsedRequest::EthSendTransaction { transaction } = &request.parsed else {
        return Err("WalletConnect request is not a transaction".to_owned());
    };
    let tx_req = transaction_request_from_walletconnect(chain_id, transaction.clone())
        .map_err(|error| error.to_string())?;
    let to = match tx_req.to {
        Some(TxKind::Call(to)) => Some(to),
        Some(TxKind::Create) | None => None,
    };
    let data = tx_req.input.input().cloned().unwrap_or_default();
    Ok(PublicAdvancedTransactionEstimateRequest {
        chain_id,
        effective_chain,
        from: transaction.from,
        intent: PublicTransactionIntent::Raw {
            to,
            value: tx_req.value.unwrap_or(U256::ZERO),
            data,
        },
        gas_fee,
        access_list: tx_req.access_list,
    })
}

pub(super) async fn quote_walletconnect_fee_with_retry(
    chain_id: u64,
    effective_chain: wallet_ops::settings::EffectiveChainConfig,
    http: HttpContext,
    expiry_timestamp: Option<u64>,
    rpc_reads: Option<wallet_ops::DappRpcReadClient>,
    request_control: Option<wallet_ops::dapp_request::DappRequestControl>,
) -> Result<PublicActionGasFeeQuote, String> {
    const MAX_ATTEMPTS_WITHOUT_EXPIRY: u8 = 4;
    let mut attempt = 0;
    let network_mode = http.network_mode();
    loop {
        if request_control
            .as_ref()
            .is_some_and(|control| control.ensure_current().is_err())
        {
            return Err("Dapp approval is no longer current".to_owned());
        }
        let remaining = expiry_timestamp.and_then(walletconnect_duration_until_expiry);
        if expiry_timestamp.is_some() && remaining.is_none() {
            tracing::debug!(
                chain_id,
                network_mode = %network_mode,
                attempt,
                "WalletConnect fee quote exhausted at request expiry"
            );
            return Err("WalletConnect request expired before fee quote completed".to_owned());
        }
        tracing::debug!(
            chain_id,
            network_mode = %network_mode,
            attempt,
            "WalletConnect fee quote attempt started"
        );
        let quote = async {
            match remaining {
                Some(remaining) => {
                    if let Ok(result) = tokio::time::timeout(
                        remaining,
                        quote_public_action_gas_fee_with_reads(
                            chain_id,
                            &effective_chain,
                            &http,
                            rpc_reads.as_ref(),
                        ),
                    )
                    .await
                    {
                        result
                    } else {
                        tracing::debug!(
                            chain_id,
                            network_mode = %network_mode,
                            attempt,
                            "WalletConnect fee quote exhausted at request expiry"
                        );
                        Err(eyre::eyre!(
                            "WalletConnect request expired while fetching fee quote"
                        ))
                    }
                }
                None => {
                    quote_public_action_gas_fee_with_reads(
                        chain_id,
                        &effective_chain,
                        &http,
                        rpc_reads.as_ref(),
                    )
                    .await
                }
            }
        };
        let result = if let Some(control) = &request_control {
            tokio::select! {
                result = quote => result,
                () = control.cancelled() => return Err("Dapp approval is no longer current".to_owned()),
            }
        } else {
            quote.await
        };
        if request_control
            .as_ref()
            .is_some_and(|control| control.ensure_current().is_err())
        {
            return Err("Dapp approval is no longer current".to_owned());
        }
        match result {
            Ok(quote) => {
                tracing::debug!(
                    chain_id,
                    network_mode = %network_mode,
                    attempt,
                    "WalletConnect fee quote attempt succeeded"
                );
                return Ok(quote);
            }
            Err(error)
                if matches!(
                    error.downcast_ref::<wallet_ops::RpcBrokerError>(),
                    Some(
                        wallet_ops::RpcBrokerError::OriginRejected
                            | wallet_ops::RpcBrokerError::Shutdown
                    )
                ) =>
            {
                return Err(error.to_string());
            }
            Err(error)
                if expiry_timestamp.is_none()
                    && request_control.is_none()
                    && attempt + 1 >= MAX_ATTEMPTS_WITHOUT_EXPIRY =>
            {
                tracing::debug!(
                    chain_id,
                    network_mode = %network_mode,
                    attempt,
                    "WalletConnect fee quote retries exhausted"
                );
                return Err(error.to_string());
            }
            Err(_error) => {
                let remaining = expiry_timestamp.and_then(walletconnect_duration_until_expiry);
                let Some(wait) = retry_backoff_delay_capped(attempt, remaining) else {
                    tracing::debug!(
                        chain_id,
                        network_mode = %network_mode,
                        attempt,
                        "WalletConnect fee quote retries exhausted at request expiry"
                    );
                    return Err("WalletConnect request expired before fee retry".to_owned());
                };
                tracing::debug!(
                    chain_id,
                    network_mode = %network_mode,
                    attempt,
                    delay_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                    "WalletConnect fee quote failed; backing off before retry"
                );
                if let Some(control) = &request_control {
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {},
                        () = control.cancelled() => return Err("Dapp approval is no longer current".to_owned()),
                    }
                } else {
                    tokio::time::sleep(wait).await;
                }
                if expiry_timestamp.is_some()
                    && walletconnect_duration_until_expiry(expiry_timestamp.unwrap()).is_none()
                {
                    tracing::debug!(
                        chain_id,
                        network_mode = %network_mode,
                        attempt,
                        "WalletConnect fee quote retries exhausted at request expiry"
                    );
                    return Err("WalletConnect request expired before fee retry".to_owned());
                }
                attempt = attempt.saturating_add(1);
            }
        }
    }
}

pub(super) async fn simulate_walletconnect_transaction(
    request: PublicAdvancedTransactionEstimateRequest,
    quote: Option<PublicActionGasFeeQuote>,
    http: &HttpContext,
    operation: &OperationHttpClientSlot,
    rpc_reads: Option<&wallet_ops::DappRpcReadClient>,
) -> Result<PublicAdvancedTransactionEstimate, WalletConnectSimulationError> {
    let client = operation
        .client()
        .await
        .map_err(|error| WalletConnectSimulationError::Unavailable(Arc::from(error.to_string())))?;
    simulate_dapp_transaction(request, quote, http, &client, rpc_reads)
        .await
        .map_err(|error| match error {
            PublicAdvancedTransactionSimulationError::RpcRead(_) => {
                WalletConnectSimulationError::Unavailable(Arc::from("RPC read is unavailable."))
            }
            PublicAdvancedTransactionSimulationError::Reverted(error) => {
                WalletConnectSimulationError::Reverted(Arc::from(error))
            }
            PublicAdvancedTransactionSimulationError::Unavailable(error) => {
                WalletConnectSimulationError::Unavailable(Arc::from(error))
            }
        })
}

fn parse_chain_id(value: &str) -> Result<u64, String> {
    if !value.starts_with("eip155:") {
        return Err("WalletConnect request is not EIP-155".to_owned());
    }
    parse_caip2_chain_id(value).ok_or_else(|| "WalletConnect request chain is invalid".to_owned())
}

#[cfg(test)]
mod tests;
