use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Pixels, px};
use tokio::sync::watch;
use wallet_ops::{
    DesktopSelfBroadcastResult, ExecutorTransactionIdentity, Finalization,
    PublicBroadcasterCostEstimate, PublicBroadcasterSubmissionResult, SelfBroadcastAttemptInfo,
    SelfBroadcastCommandSender, SelfBroadcastReceipt, SelfBroadcastTxOutcome,
    SponsoredSelfBroadcastCommandSender, SponsoredSelfBroadcastSessionOutcome,
    SubmissionRouteProgress, TransactionGenerationStage,
};

use crate::assets::WalletIconSource;
use crate::root::public_action::PublicActionStepStatus;
use crate::root::{DeliveryFormKind, UnshieldAssetKey};

pub(super) const PRIVATE_BROADCASTER_PROGRESS_STAGES: [TransactionGenerationStage; 6] = [
    TransactionGenerationStage::SelectingPrivateNotes,
    TransactionGenerationStage::ProvingTransaction,
    TransactionGenerationStage::EstimatingBroadcasterFee,
    TransactionGenerationStage::GeneratingPoiProofs,
    TransactionGenerationStage::PublishingToBroadcaster,
    TransactionGenerationStage::WaitingForBroadcasterResponse,
];

pub(super) const SELF_BROADCAST_PROGRESS_STAGES: [TransactionGenerationStage; 6] = [
    TransactionGenerationStage::SelectingPrivateNotes,
    TransactionGenerationStage::ProvingTransaction,
    TransactionGenerationStage::GeneratingPoiProofs,
    TransactionGenerationStage::EstimatingSelfBroadcastGas,
    TransactionGenerationStage::SigningSelfBroadcast,
    TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
];

pub(super) const SELF_BROADCAST_UNSHIELD_PROGRESS_STAGES: [TransactionGenerationStage; 5] = [
    TransactionGenerationStage::SelectingPrivateNotes,
    TransactionGenerationStage::ProvingTransaction,
    TransactionGenerationStage::EstimatingSelfBroadcastGas,
    TransactionGenerationStage::SigningSelfBroadcast,
    TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
];

pub(in crate::root) const SELF_BROADCAST_GAS_RETRY_DIALOG_WIDTH: Pixels = px(460.0);
pub(super) const PUBLIC_BROADCASTER_STOP_RESEND_THRESHOLD: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum PrivateSubmissionProgressFlow {
    PublicBroadcaster,
    SelfBroadcast,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct PrivateBroadcasterProgressStepState {
    pub(in crate::root) stage: TransactionGenerationStage,
    pub(in crate::root) status: PublicActionStepStatus,
    pub(in crate::root) message: Option<Arc<str>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct PrivateBroadcasterClosedActiveProgress {
    pub(in crate::root) flow: PrivateSubmissionProgressFlow,
    pub(in crate::root) generation_id: u64,
    pub(in crate::root) requires_device_approval: bool,
    pub(in crate::root) step: PrivateBroadcasterProgressStepState,
}

pub(in crate::root) struct PrivateBroadcasterProgressState {
    pub(in crate::root) gateway_execution: Option<wallet_ops::gateway::GatewayDraftExecution>,
    pub(in crate::root) stealth_account:
        Option<crate::root::stealth_accounts::StealthAccountTarget>,
    pub(in crate::root) flow: PrivateSubmissionProgressFlow,
    pub(in crate::root) kind: DeliveryFormKind,
    pub(in crate::root) key: UnshieldAssetKey,
    pub(in crate::root) generation_id: u64,
    pub(in crate::root) asset_label: Arc<str>,
    pub(in crate::root) icon_path: Option<WalletIconSource>,
    pub(in crate::root) recipient: Arc<str>,
    pub(in crate::root) recipient_output: Option<Arc<str>>,
    pub(in crate::root) gas_payer: Option<Arc<str>>,
    pub(in crate::root) requires_device_approval: bool,
    pub(in crate::root) sponsored_funding: bool,
    pub(in crate::root) steps: Vec<PrivateBroadcasterProgressStepState>,
    pub(in crate::root) estimate: Option<PublicBroadcasterCostEstimate>,
    pub(in crate::root) result: Option<PublicBroadcasterSubmissionResult>,
    pub(in crate::root) self_broadcast_result: Option<DesktopSelfBroadcastResult>,
    pub(in crate::root) self_broadcast_command_tx: Option<SelfBroadcastCommandSender>,
    pub(in crate::root) sponsored_self_broadcast_command_tx:
        Option<SponsoredSelfBroadcastCommandSender>,
    pub(in crate::root) sponsored_self_broadcast_outcome:
        Option<SponsoredSelfBroadcastSessionOutcome>,
    pub(in crate::root) self_broadcast_attempts: Vec<SelfBroadcastAttemptInfo>,
    pub(in crate::root) self_broadcast_current_gas_fee: Option<(u128, u128)>,
    pub(in crate::root) self_broadcast_action_error: Option<Arc<str>>,
    /// A refused broadcaster submission's retry is fetching its new estimate.
    pub(in crate::root) refusal_retry_pending: bool,
    pub(in crate::root) refusal_retry_error: Option<Arc<str>>,
    /// The submission stopped before sending because it shared no note with the form's pin.
    pub(in crate::root) input_pin_conflict: bool,
    pub(in crate::root) public_broadcaster_response_timeout: Option<Duration>,
    pub(in crate::root) public_broadcaster_wait_started_at: Option<Instant>,
    /// The public broadcaster submission's route, as its delivery reports it. A self-broadcast
    /// has none.
    pub(in crate::root) route: Option<watch::Receiver<SubmissionRouteProgress>>,
    /// Whether the submission runs on routes of its own: the network mode at its start wasn't
    /// Direct.
    pub(in crate::root) route_isolated: bool,
    pub(in crate::root) task_abort_handle: Option<tokio::task::AbortHandle>,
    /// The single payload's notes, sent before publication; an attempt abandoned while
    /// running pins its form to them.
    pub(in crate::root) payload_inputs_rx:
        Option<tokio::sync::oneshot::Receiver<Vec<wallet_ops::SelectedInputIdentity>>>,
    pub(in crate::root) stop_available: bool,
    pub(in crate::root) stopped: bool,
    pub(in crate::root) error: Option<Arc<str>>,
    pub(in crate::root) dialog_open: bool,
    pub(in crate::root) stage_seen: bool,
    /// Follows the executor owner while the dialog is open and the successful receipt is
    /// finalizing. Dropping it ends the watch.
    pub(in crate::root) finalization_watch: Option<gpui::Task<()>>,
}

impl PrivateBroadcasterProgressState {
    pub(in crate::root) fn accepts_update(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        generation_id: u64,
    ) -> bool {
        self.kind == kind
            && self.key == key
            && self.generation_id == generation_id
            && self.result.is_none()
            && self.self_broadcast_finished().is_none()
            && self.error.is_none()
            && !self.stopped
    }

    /// Set once either self-broadcast flow has its result.
    pub(in crate::root) fn self_broadcast_finished(&self) -> Option<SelfBroadcastFinished<'_>> {
        self.self_broadcast_result
            .as_ref()
            .map(|result| result.tx.receipt())
            .or_else(|| {
                self.sponsored_self_broadcast_outcome
                    .as_ref()
                    .map(SponsoredSelfBroadcastSessionOutcome::receipt)
            })
            .map(|receipt| SelfBroadcastFinished { receipt })
    }

    /// The executor payload an open dialog follows while no watch is held: that of a
    /// successful receipt still finalizing.
    pub(in crate::root) fn finalization_watch_target(&self) -> Option<ExecutorTransactionIdentity> {
        if !self.dialog_open || self.finalization_watch.is_some() {
            return None;
        }
        self.self_broadcast_finished()?
            .receipt
            .filter(|receipt| receipt.finalization() == Some(Finalization::Finalizing))?
            .executor
            .map(|execution| execution.identity)
    }

    /// The stored receipt of either self-broadcast flow.
    pub(in crate::root) const fn self_broadcast_receipt_mut(
        &mut self,
    ) -> Option<&mut SelfBroadcastReceipt> {
        if let Some(DesktopSelfBroadcastResult {
            tx: SelfBroadcastTxOutcome::Receipt(receipt),
            ..
        }) = &mut self.self_broadcast_result
        {
            return Some(receipt);
        }
        match &mut self.sponsored_self_broadcast_outcome {
            Some(SponsoredSelfBroadcastSessionOutcome::CanonicalReceipt(receipt)) => Some(receipt),
            _ => None,
        }
    }
}

/// A finished self-broadcast, plain or sponsored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) struct SelfBroadcastFinished<'a> {
    /// `None` when a plain transaction's inclusion went unobserved or a sponsored session
    /// stopped.
    pub(in crate::root) receipt: Option<&'a SelfBroadcastReceipt>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum SelfBroadcastGasRetryKind {
    RetryStep,
    RetryEstimate,
    SpeedUp,
}

pub(super) const fn private_broadcaster_dialog_title_action(
    kind: DeliveryFormKind,
) -> &'static str {
    match kind {
        DeliveryFormKind::Send => "Send via broadcaster",
        DeliveryFormKind::Unshield => "Unshield via broadcaster",
    }
}

pub(super) const fn private_submission_dialog_title_action(
    flow: PrivateSubmissionProgressFlow,
    kind: DeliveryFormKind,
) -> &'static str {
    match flow {
        PrivateSubmissionProgressFlow::PublicBroadcaster => {
            private_broadcaster_dialog_title_action(kind)
        }
        PrivateSubmissionProgressFlow::SelfBroadcast => match kind {
            DeliveryFormKind::Send => "Self-broadcast send",
            DeliveryFormKind::Unshield => "Self-broadcast unshield",
        },
    }
}
