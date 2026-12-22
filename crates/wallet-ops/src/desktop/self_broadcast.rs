use super::*;
use async_trait::async_trait;
use eyre::eyre;

use crate::block_observer::BlockObserver;
use crate::public_wallet::PublicTransactionObservationGuard;
use crate::rpc_broker::{EndpointHealthOutcome, RpcBrokerError, RpcCandidates};
use std::collections::HashSet;

mod fee_quote;
mod payer;
mod preflight;
mod raw_tx;
mod sponsored_session;
mod submission;

pub use fee_quote::*;
pub(crate) use payer::*;
pub(crate) use preflight::*;
pub(crate) use raw_tx::*;
pub use sponsored_session::*;
pub(crate) use submission::*;

/// Keeps the tracing target of the moved functions at this module's path.
const LOG_TARGET: &str = module_path!();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopSponsoredSelfBroadcastResult {
    pub prepared: PreparedSponsoredCall,
    pub outcome: SponsoredSelfBroadcastSessionOutcome,
}

/// The executor payload a self-broadcast transaction carries, with its recorded state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelfBroadcastExecution {
    pub identity: ExecutorTransactionIdentity,
    pub state: vault::ExecutorPayloadState,
}

/// How far a successful executor self-broadcast has got after its receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finalization {
    /// The owner has not resolved the payload yet.
    Finalizing,
    /// The owner resolved the payload.
    Confirmed,
}

/// The receipt of a self-broadcast transaction, plain or sponsored, which reports inclusion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfBroadcastReceipt {
    pub receipt: TxReceiptOutput,
    /// Set when the transaction ran an executor payload. `None` on a direct call.
    pub executor: Option<SelfBroadcastExecution>,
}

impl SelfBroadcastReceipt {
    /// The receipt's status decides success or revert. This only says how far a successful
    /// executor payload has got: `None` on a direct call and for a revert.
    #[must_use]
    pub const fn finalization(&self) -> Option<Finalization> {
        match self.executor {
            Some(execution) if self.receipt.status => Some(match execution.state {
                vault::ExecutorPayloadState::Pending => Finalization::Finalizing,
                vault::ExecutorPayloadState::Resolved => Finalization::Confirmed,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelfBroadcastTxOutcome {
    Receipt(SelfBroadcastReceipt),
    InclusionUnobserved { tx_hash: String },
}

impl SelfBroadcastTxOutcome {
    #[must_use]
    pub const fn receipt(&self) -> Option<&SelfBroadcastReceipt> {
        match self {
            Self::Receipt(receipt) => Some(receipt),
            Self::InclusionUnobserved { .. } => None,
        }
    }

    #[must_use]
    pub fn tx_hash(&self) -> &str {
        match self {
            Self::Receipt(receipt) => &receipt.receipt.tx_hash,
            Self::InclusionUnobserved { tx_hash } => tx_hash,
        }
    }
}

/// `receipt` with the recorded state of the executor payload it carries. `executor` is the
/// owner and that payload, `None` on a direct call. This reads that payload's record only:
/// no account or chain read follows the receipt, and the owner resolves the payload in the
/// background.
fn reconcile_self_broadcast_receipt(
    receipt: TxReceiptOutput,
    executor: Option<(&ExecutorOwner, ExecutorTransactionIdentity)>,
) -> SelfBroadcastReceipt {
    SelfBroadcastReceipt {
        receipt,
        executor: executor.map(|(owner, identity)| SelfBroadcastExecution {
            identity,
            state: owner.payload_state(identity),
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopSelfBroadcastResult {
    pub chain_id: u64,
    pub public_account_uuid: String,
    pub gas_payer: Address,
    pub gas_limit: u64,
    pub rpc_gas_price: u128,
    pub max_fee_per_gas: u128,
    pub max_priority_fee_per_gas: u128,
    pub estimated_native_gas_cost: U256,
    pub live_native_balance: U256,
    pub tx: SelfBroadcastTxOutcome,
    pub attempts: Vec<SelfBroadcastAttemptInfo>,
    pub native_top_up: Option<DesktopNativeTopUpPlan>,
}

pub(super) struct SelfBroadcastPreflight {
    pub(super) tx_req: TransactionRequest,
    pub(super) nonce: u64,
    pub(super) gas_limit: u64,
    pub(super) rpc_gas_price: u128,
    pub(super) max_fee_per_gas: u128,
    pub(super) max_priority_fee_per_gas: u128,
    pub(super) estimated_native_gas_cost: U256,
    pub(super) live_native_balance: U256,
}

pub(super) struct SubmittedSelfBroadcastAttempt {
    pub(super) info: SelfBroadcastAttemptInfo,
    pub(super) rpc_gas_price: u128,
    pub(super) estimated_native_gas_cost: U256,
    pub(super) live_native_balance: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SelfBroadcastWinnerOutput {
    gas_limit: u64,
    rpc_gas_price: u128,
    max_fee_per_gas: u128,
    max_priority_fee_per_gas: u128,
    estimated_native_gas_cost: U256,
    live_native_balance: U256,
}

const fn self_broadcast_winner_output(
    attempts: &[SubmittedSelfBroadcastAttempt],
    winner_index: usize,
) -> SelfBroadcastWinnerOutput {
    let winner = &attempts[winner_index];
    SelfBroadcastWinnerOutput {
        gas_limit: winner.info.gas_limit,
        rpc_gas_price: winner.rpc_gas_price,
        max_fee_per_gas: winner.info.max_fee_per_gas,
        max_priority_fee_per_gas: winner.info.max_priority_fee_per_gas,
        estimated_native_gas_cost: winner.estimated_native_gas_cost,
        live_native_balance: winner.live_native_balance,
    }
}

fn self_broadcast_observation_outcome(
    observation: Result<crate::block_observer::BlockObservation>,
    attempts: &[SubmittedSelfBroadcastAttempt],
) -> Result<Option<(usize, SelfBroadcastTxOutcome)>> {
    match observation {
        Ok(observation) => Ok(observation.receipt.map(|(index, receipt)| {
            (
                index,
                SelfBroadcastTxOutcome::Receipt(SelfBroadcastReceipt {
                    receipt,
                    executor: None,
                }),
            )
        })),
        Err(error) => {
            let index = attempts.len().checked_sub(1).ok_or(error)?;
            Ok(Some((
                index,
                SelfBroadcastTxOutcome::InclusionUnobserved {
                    tx_hash: attempts[index].info.tx_hash.clone(),
                },
            )))
        }
    }
}

const TREZOR_APP_PASSPHRASE_ERROR_TEXT: &str =
    "Trezor requested an app-entered passphrase but none was provided";
const TREZOR_SELF_BROADCAST_RESTART_GUIDANCE: &str = "Trezor app passphrase is required again. Re-unlock the hardware profile with the app passphrase, then restart this self-broadcast.";
const NATIVE_TOP_UP_SELF_BROADCAST_GAS_GUIDANCE: &str = "Native gas generated by this unshield is delivered after the self-broadcast transaction executes and cannot pay for the current outer transaction.";

#[cfg(test)]
mod tests;
