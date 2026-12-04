use std::sync::Arc;
use std::time::{Duration, Instant};

use wallet_ops::{
    Finalization, PublicBroadcasterResultKind, SelfBroadcastReceipt, SubmissionRouteProgress,
    SubmissionRouteState, TransactionGenerationStage,
};

use super::types::{
    PRIVATE_BROADCASTER_PROGRESS_STAGES, PUBLIC_BROADCASTER_STOP_RESEND_THRESHOLD,
    PrivateBroadcasterClosedActiveProgress, PrivateBroadcasterProgressState,
    PrivateBroadcasterProgressStepState, PrivateSubmissionProgressFlow,
    SELF_BROADCAST_PROGRESS_STAGES, SELF_BROADCAST_UNSHIELD_PROGRESS_STAGES,
    SelfBroadcastGasRetryKind,
};
use crate::root::public_action::{
    ProgressDialogCloseBehavior, ProgressFooterAction, PublicActionStepStatus,
    progress_dialog_close_behavior, progress_footer_action,
};
use crate::root::submission_route::SubmissionRouteCard;
use crate::root::{DeliveryFormKind, UnshieldAssetKey};

pub(in crate::root) fn private_broadcaster_progress_steps()
-> Vec<PrivateBroadcasterProgressStepState> {
    progress_steps(&PRIVATE_BROADCASTER_PROGRESS_STAGES)
}

/// A Send or Unshield refreshes its gas price before selecting notes. Setups and recoveries
/// share the other steps but don't report that one.
pub(in crate::root) fn private_broadcaster_submission_progress_steps()
-> Vec<PrivateBroadcasterProgressStepState> {
    let mut stages = vec![TransactionGenerationStage::RefreshingGasPrice];
    stages.extend(PRIVATE_BROADCASTER_PROGRESS_STAGES);
    progress_steps(&stages)
}

pub(in crate::root) fn self_broadcast_progress_steps(
    kind: DeliveryFormKind,
) -> Vec<PrivateBroadcasterProgressStepState> {
    match kind {
        DeliveryFormKind::Send => progress_steps(&SELF_BROADCAST_PROGRESS_STAGES),
        DeliveryFormKind::Unshield => progress_steps(&SELF_BROADCAST_UNSHIELD_PROGRESS_STAGES),
    }
}

pub(in crate::root) fn ensure_self_broadcast_unshield_progress_stage(
    steps: &mut Vec<PrivateBroadcasterProgressStepState>,
    stage: TransactionGenerationStage,
) {
    if stage != TransactionGenerationStage::GeneratingPoiProofs
        || steps.iter().any(|step| step.stage == stage)
    {
        return;
    }
    let insert_index = steps
        .iter()
        .position(|step| step.stage == TransactionGenerationStage::EstimatingSelfBroadcastGas)
        .unwrap_or(steps.len());
    let status = if steps
        .get(insert_index)
        .is_some_and(|step| step.status != PublicActionStepStatus::NotStarted)
    {
        PublicActionStepStatus::Done
    } else {
        PublicActionStepStatus::NotStarted
    };
    steps.insert(
        insert_index,
        PrivateBroadcasterProgressStepState {
            stage,
            status,
            message: None,
        },
    );
}

pub(super) fn ensure_private_broadcaster_progress_stage(
    progress: &mut PrivateBroadcasterProgressState,
    stage: TransactionGenerationStage,
) {
    if progress.flow == PrivateSubmissionProgressFlow::SelfBroadcast
        && progress.kind == DeliveryFormKind::Unshield
    {
        ensure_self_broadcast_unshield_progress_stage(&mut progress.steps, stage);
    }
}

fn progress_steps(
    stages: &[TransactionGenerationStage],
) -> Vec<PrivateBroadcasterProgressStepState> {
    stages
        .iter()
        .enumerate()
        .map(|(index, &stage)| PrivateBroadcasterProgressStepState {
            stage,
            status: if index == 0 {
                PublicActionStepStatus::Pending
            } else {
                PublicActionStepStatus::NotStarted
            },
            message: None,
        })
        .collect()
}

pub(in crate::root) fn private_broadcaster_closed_active_progress(
    progress: Option<&PrivateBroadcasterProgressState>,
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    generation_id: u64,
) -> Option<PrivateBroadcasterClosedActiveProgress> {
    let progress = progress?;
    if !progress.accepts_update(kind, key, generation_id)
        || progress.dialog_open
        || !progress.stage_seen
    {
        return None;
    }
    let step = progress
        .steps
        .iter()
        .find(|step| step.status == PublicActionStepStatus::Pending)
        .or_else(|| {
            progress
                .steps
                .iter()
                .find(|step| step.status == PublicActionStepStatus::Error)
        })?;
    Some(PrivateBroadcasterClosedActiveProgress {
        flow: progress.flow,
        generation_id: progress.generation_id,
        requires_device_approval: progress.requires_device_approval,
        step: step.clone(),
    })
}

#[cfg(test)]
pub(in crate::root) fn private_broadcaster_closed_active_stage(
    progress: Option<&PrivateBroadcasterProgressState>,
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    generation_id: u64,
) -> Option<TransactionGenerationStage> {
    private_broadcaster_closed_active_progress(progress, kind, key, generation_id)
        .map(|active| active.step.stage)
}

pub(in crate::root) const fn private_submission_discard_attempt_available(
    active: &PrivateBroadcasterClosedActiveProgress,
) -> bool {
    matches!(active.step.status, PublicActionStepStatus::Error)
}

pub(in crate::root) const fn private_progress_stage_disables_stop(
    flow: PrivateSubmissionProgressFlow,
    sponsored_funding: bool,
    stage: TransactionGenerationStage,
) -> bool {
    match flow {
        PrivateSubmissionProgressFlow::PublicBroadcaster => matches!(
            stage,
            TransactionGenerationStage::PublishingToBroadcaster
                | TransactionGenerationStage::WaitingForBroadcasterResponse
        ),
        PrivateSubmissionProgressFlow::SelfBroadcast => {
            !sponsored_funding
                && matches!(
                    stage,
                    TransactionGenerationStage::SigningSelfBroadcast
                        | TransactionGenerationStage::WaitingForSelfBroadcastReceipt
                )
        }
    }
}

pub(in crate::root) const fn sponsored_stop_uses_session_command(
    stage: TransactionGenerationStage,
) -> bool {
    matches!(
        stage,
        TransactionGenerationStage::SigningSelfBroadcast
            | TransactionGenerationStage::WaitingForSelfBroadcastReceipt
    )
}

pub(in crate::root) fn private_broadcaster_progress_footer_action(
    progress: &PrivateBroadcasterProgressState,
) -> ProgressFooterAction {
    progress_footer_action(
        private_broadcaster_progress_stop_available(progress),
        private_broadcaster_progress_is_terminal(progress),
    )
}

pub(in crate::root) fn private_broadcaster_progress_dialog_close_behavior(
    progress: &PrivateBroadcasterProgressState,
) -> ProgressDialogCloseBehavior {
    if progress.gateway_execution.is_some() && private_self_broadcast_requires_attention(progress) {
        return ProgressDialogCloseBehavior::TopOnly;
    }
    if progress.gateway_execution.is_some() && private_broadcaster_progress_is_terminal(progress) {
        // Extension submissions have no desktop form to return to after closing their result.
        return ProgressDialogCloseBehavior::AllAndClear;
    }
    progress_dialog_close_behavior(
        private_broadcaster_progress_is_successful(progress),
        progress.stopped,
    )
}

pub(super) fn private_self_broadcast_requires_attention(
    progress: &PrivateBroadcasterProgressState,
) -> bool {
    progress.flow == PrivateSubmissionProgressFlow::SelfBroadcast
        && progress.self_broadcast_command_tx.is_some()
        && progress.self_broadcast_result.is_none()
        && progress.error.is_none()
        && !progress.stopped
        && (progress.self_broadcast_action_error.is_some()
            || progress.steps.iter().any(|step| {
                step.status == PublicActionStepStatus::Error
                    && self_broadcast_step_retry_kind(progress, step).is_some()
            }))
}

pub(super) fn private_broadcaster_progress_stop_available(
    progress: &PrivateBroadcasterProgressState,
) -> bool {
    progress.stop_available || public_broadcaster_waiting_can_stop(progress)
}

pub(super) fn public_broadcaster_waiting_can_stop(
    progress: &PrivateBroadcasterProgressState,
) -> bool {
    public_broadcaster_resend_count(progress)
        .is_some_and(|count| count >= PUBLIC_BROADCASTER_STOP_RESEND_THRESHOLD)
}

/// The route card of a public broadcaster submission's progress: its one route, which closed
/// once the submission ended, at whatever stage. `None` for a self-broadcast, which has none.
pub(in crate::root) fn private_broadcaster_route_card(
    progress: &PrivateBroadcasterProgressState,
) -> Option<SubmissionRouteCard> {
    if progress.flow != PrivateSubmissionProgressFlow::PublicBroadcaster {
        return None;
    }
    let route = progress
        .route
        .as_ref()
        .map_or_else(SubmissionRouteProgress::default, |route| *route.borrow());
    Some(SubmissionRouteCard {
        isolated: progress.route_isolated,
        // The job's end also covers a failure before delivery, which leaves no route.
        ended: private_broadcaster_progress_is_terminal(progress)
            || route.state == SubmissionRouteState::Closed,
        routes: vec![(None, route)],
    })
}

pub(in crate::root) fn private_broadcaster_progress_is_terminal(
    progress: &PrivateBroadcasterProgressState,
) -> bool {
    progress.stopped
        || progress.result.is_some()
        || progress.self_broadcast_finished().is_some()
        || progress.error.is_some()
        || (!progress.steps.is_empty()
            && (progress
                .steps
                .iter()
                .all(|step| step.status == PublicActionStepStatus::Done)
                || progress.steps.iter().any(|step| {
                    matches!(
                        step.status,
                        PublicActionStepStatus::Error | PublicActionStepStatus::Stopped
                    )
                })))
}

pub(in crate::root) fn private_broadcaster_progress_is_successful(
    progress: &PrivateBroadcasterProgressState,
) -> bool {
    match progress.flow {
        PrivateSubmissionProgressFlow::PublicBroadcaster => {
            progress.result.as_ref().is_some_and(|result| {
                matches!(result.result, PublicBroadcasterResultKind::Submitted { .. })
            })
        }
        PrivateSubmissionProgressFlow::SelfBroadcast => progress
            .self_broadcast_finished()
            .and_then(|finished| finished.receipt)
            .is_some_and(|receipt| receipt.receipt.status),
    }
}

pub(in crate::root) fn mark_private_broadcaster_active_step_stopped(
    steps: &mut [PrivateBroadcasterProgressStepState],
) -> bool {
    let step_index = steps
        .iter()
        .position(|step| step.status == PublicActionStepStatus::Pending)
        .or_else(|| {
            steps
                .iter()
                .position(|step| step.status == PublicActionStepStatus::Error)
        })
        .or_else(|| {
            steps
                .iter()
                .rposition(|step| step.status == PublicActionStepStatus::NotStarted)
        });
    let Some(step_index) = step_index else {
        return false;
    };
    let step = &mut steps[step_index];
    step.status = PublicActionStepStatus::Stopped;
    step.message = None;
    true
}

pub(in crate::root) fn apply_private_broadcaster_progress_stage(
    steps: &mut [PrivateBroadcasterProgressStepState],
    stage: TransactionGenerationStage,
) {
    let active_index = private_progress_stage_index(steps, stage);
    for (index, step) in steps.iter_mut().enumerate() {
        step.status = match index.cmp(&active_index) {
            std::cmp::Ordering::Less => PublicActionStepStatus::Done,
            std::cmp::Ordering::Equal => PublicActionStepStatus::Pending,
            std::cmp::Ordering::Greater => PublicActionStepStatus::NotStarted,
        };
        step.message = None;
    }
}

/// End a stage list with `status`. Success marks every step done. Any other status goes on the
/// step that was running, with `message`, which success puts on the last step.
pub(in crate::root) fn end_private_broadcaster_progress_steps(
    steps: &mut [PrivateBroadcasterProgressStepState],
    status: PublicActionStepStatus,
    message: Option<Arc<str>>,
) {
    if status == PublicActionStepStatus::Done {
        for step in steps.iter_mut() {
            step.status = PublicActionStepStatus::Done;
            step.message = None;
        }
    }
    let active = steps
        .iter()
        .position(|step| {
            matches!(
                step.status,
                PublicActionStepStatus::Pending | PublicActionStepStatus::Error
            )
        })
        .or_else(|| steps.len().checked_sub(1));
    if let Some(step) = active.and_then(|index| steps.get_mut(index)) {
        step.status = status;
        step.message = message;
    }
}

pub(super) const SELF_BROADCAST_INCLUSION_UNOBSERVED_MESSAGE: &str =
    "Unable to observe transaction inclusion. Check the transaction hash before sending again.";

pub(in crate::root) fn finish_private_self_broadcast_progress_steps(
    steps: &mut [PrivateBroadcasterProgressStepState],
    receipt_status: Option<bool>,
) {
    if receipt_status.is_none() {
        for step in steps {
            if step.stage == TransactionGenerationStage::WaitingForSelfBroadcastReceipt {
                step.status = PublicActionStepStatus::Warning;
                step.message = Some(Arc::from(SELF_BROADCAST_INCLUSION_UNOBSERVED_MESSAGE));
            } else {
                step.status = PublicActionStepStatus::Done;
                step.message = None;
            }
        }
    } else if receipt_status == Some(true) {
        for step in steps {
            step.status = PublicActionStepStatus::Done;
            step.message = None;
        }
    } else {
        fail_private_broadcaster_progress_steps(
            steps,
            "Transaction receipt indicates the self-broadcast transaction reverted.",
        );
    }
}

pub(in crate::root) fn finish_private_broadcaster_progress_steps(
    steps: &mut [PrivateBroadcasterProgressStepState],
    result: &PublicBroadcasterResultKind,
) {
    match result {
        PublicBroadcasterResultKind::Submitted { .. } => {
            for step in steps {
                step.status = PublicActionStepStatus::Done;
                step.message = None;
            }
        }
        PublicBroadcasterResultKind::Failed { error } => {
            let message = format!("Broadcaster returned an error: {error}");
            fail_private_broadcaster_progress_steps(steps, &message);
        }
        PublicBroadcasterResultKind::TimedOut => fail_private_broadcaster_progress_steps(
            steps,
            "No broadcaster response arrived before the timeout. The request may still be submitted, so check history first. Submitting again sends it from a new identity.",
        ),
    }
}

pub(in crate::root) fn finish_private_broadcaster_progress_steps_at_stage(
    steps: &mut [PrivateBroadcasterProgressStepState],
    final_stage: TransactionGenerationStage,
    result: &PublicBroadcasterResultKind,
) {
    apply_private_broadcaster_progress_stage(steps, final_stage);
    finish_private_broadcaster_progress_steps(steps, result);
}

pub(in crate::root) fn finish_private_self_broadcast_progress_steps_at_stage(
    steps: &mut [PrivateBroadcasterProgressStepState],
    final_stage: TransactionGenerationStage,
    receipt_status: Option<bool>,
) {
    apply_private_broadcaster_progress_stage(steps, final_stage);
    finish_private_self_broadcast_progress_steps(steps, receipt_status);
}

/// Ends a self-broadcast's steps at `final_stage` on its `receipt`'s status, `None` when
/// inclusion went unobserved. A successful receipt leaves every step done, whatever its
/// executor payload's finalization.
pub(in crate::root) fn finish_private_self_broadcast_progress_result(
    progress: &mut PrivateBroadcasterProgressState,
    final_stage: TransactionGenerationStage,
    receipt: Option<&SelfBroadcastReceipt>,
) {
    ensure_private_broadcaster_progress_stage(progress, final_stage);
    finish_private_self_broadcast_progress_steps_at_stage(
        &mut progress.steps,
        final_stage,
        receipt.map(|receipt| receipt.receipt.status),
    );
}

pub(in crate::root) fn fail_private_broadcaster_progress_steps_at_stage(
    steps: &mut [PrivateBroadcasterProgressStepState],
    final_stage: TransactionGenerationStage,
    message: &str,
) {
    apply_private_broadcaster_progress_stage(steps, final_stage);
    fail_private_broadcaster_progress_steps(steps, message);
}

fn fail_private_broadcaster_progress_steps(
    steps: &mut [PrivateBroadcasterProgressStepState],
    message: &str,
) {
    let message = Arc::<str>::from(message);
    let error_index = steps
        .iter()
        .position(|step| step.status == PublicActionStepStatus::Pending)
        .or_else(|| {
            steps
                .iter()
                .position(|step| step.status == PublicActionStepStatus::NotStarted)
        })
        .or_else(|| steps.len().checked_sub(1));
    if let Some(error_index) = error_index {
        for (index, step) in steps.iter_mut().enumerate() {
            if index < error_index && step.status != PublicActionStepStatus::Error {
                step.status = PublicActionStepStatus::Done;
                step.message = None;
            } else if index == error_index {
                step.status = PublicActionStepStatus::Error;
                step.message = Some(Arc::clone(&message));
            } else if step.status != PublicActionStepStatus::Error {
                step.status = PublicActionStepStatus::NotStarted;
                step.message = None;
            }
        }
    }
}

fn private_progress_stage_index(
    steps: &[PrivateBroadcasterProgressStepState],
    stage: TransactionGenerationStage,
) -> usize {
    steps
        .iter()
        .position(|step| step.stage == stage)
        .unwrap_or_else(|| steps.len().saturating_sub(1))
}

pub(in crate::root) const fn self_broadcast_step_retry_kind(
    progress: &PrivateBroadcasterProgressState,
    step: &PrivateBroadcasterProgressStepState,
) -> Option<SelfBroadcastGasRetryKind> {
    match (step.stage, step.status) {
        (TransactionGenerationStage::EstimatingSelfBroadcastGas, PublicActionStepStatus::Error) => {
            Some(SelfBroadcastGasRetryKind::RetryEstimate)
        }
        (TransactionGenerationStage::SigningSelfBroadcast, PublicActionStepStatus::Error) => {
            Some(SelfBroadcastGasRetryKind::RetryStep)
        }
        (
            TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
            PublicActionStepStatus::Pending,
        ) if !progress.self_broadcast_attempts.is_empty() => {
            Some(SelfBroadcastGasRetryKind::SpeedUp)
        }
        _ => None,
    }
}

pub(super) const fn private_broadcaster_retry_button_id(
    kind: SelfBroadcastGasRetryKind,
) -> &'static str {
    match kind {
        SelfBroadcastGasRetryKind::RetryStep => "retry-self-step",
        SelfBroadcastGasRetryKind::RetryEstimate => "retry-self-gas",
        SelfBroadcastGasRetryKind::SpeedUp => "speed-up-self-tx",
    }
}

pub(in crate::root) fn private_broadcaster_step_detail(
    progress: &PrivateBroadcasterProgressState,
    step: &PrivateBroadcasterProgressStepState,
    now: Instant,
) -> String {
    if let Some(detail) = self_broadcast_included_detail(progress, step) {
        return detail;
    }
    if step.status == PublicActionStepStatus::Pending
        && progress.flow == PrivateSubmissionProgressFlow::PublicBroadcaster
        && step.stage == TransactionGenerationStage::WaitingForBroadcasterResponse
        && let Some(detail) = public_broadcaster_wait_status_detail(progress, now)
    {
        return detail;
    }
    private_broadcaster_stage_detail(step.stage, step.status, progress.requires_device_approval)
        .to_string()
}

/// A done receipt step's block, with the close hint while its executor payload is finalizing.
fn self_broadcast_included_detail(
    progress: &PrivateBroadcasterProgressState,
    step: &PrivateBroadcasterProgressStepState,
) -> Option<String> {
    if step.stage != TransactionGenerationStage::WaitingForSelfBroadcastReceipt
        || step.status != PublicActionStepStatus::Done
    {
        return None;
    }
    let receipt = progress.self_broadcast_finished()?.receipt?;
    let included = format!("Included in block {}.", receipt.receipt.block_number);
    Some(
        if receipt.finalization() == Some(Finalization::Finalizing) {
            format!(
                "{included} You can close this. The wallet finishes confirming in the background."
            )
        } else {
            included
        },
    )
}

pub(in crate::root) fn public_broadcaster_wait_status_detail(
    progress: &PrivateBroadcasterProgressState,
    now: Instant,
) -> Option<String> {
    Some(broadcaster_wait_detail(
        public_broadcaster_resend_count(progress)?,
        progress.public_broadcaster_wait_started_at?,
        progress.public_broadcaster_response_timeout,
        now,
    ))
}

/// What a wait for a broadcaster's answer that began at `started_at` says at `now`: how often
/// the request was re-sent, `resend_count`, and the time left before `timeout`, when the wait
/// has one.
pub(in crate::root) fn broadcaster_wait_detail(
    resend_count: u32,
    started_at: Instant,
    timeout: Option<Duration>,
    now: Instant,
) -> String {
    if resend_count == 0 {
        return "Waiting for broadcaster response".to_string();
    }
    let Some(timeout) = timeout else {
        return format!("Still waiting - re-sent {resend_count}x");
    };
    let elapsed = now.saturating_duration_since(started_at);
    format!(
        "Still waiting - re-sent {resend_count}x - {} left",
        format_public_broadcaster_wait_remaining(timeout.saturating_sub(elapsed))
    )
}

/// How often a public broadcaster submission re-sent its request: each publish its route
/// reports after the first. `None` without a route.
fn public_broadcaster_resend_count(progress: &PrivateBroadcasterProgressState) -> Option<u32> {
    if progress.flow != PrivateSubmissionProgressFlow::PublicBroadcaster {
        return None;
    }
    Some(
        progress
            .route
            .as_ref()?
            .borrow()
            .publishes
            .saturating_sub(1),
    )
}

pub(in crate::root) fn format_public_broadcaster_wait_remaining(duration: Duration) -> String {
    let total_secs = duration.as_secs();
    let seconds = total_secs % 60;
    let total_minutes = total_secs / 60;
    if total_minutes < 60 {
        format!("{total_minutes}:{seconds:02}")
    } else {
        let minutes = total_minutes % 60;
        let hours = total_minutes / 60;
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

/// A step's title: its stage's label, except a done receipt step, which reads as included.
pub(in crate::root) const fn private_broadcaster_step_label(
    step: &PrivateBroadcasterProgressStepState,
    requires_device_approval: bool,
) -> &'static str {
    if matches!(
        (step.stage, step.status),
        (
            TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
            PublicActionStepStatus::Done
        )
    ) {
        "Transaction included"
    } else {
        private_broadcaster_stage_label(step.stage, requires_device_approval)
    }
}

pub(in crate::root) const fn private_broadcaster_stage_label(
    stage: TransactionGenerationStage,
    requires_device_approval: bool,
) -> &'static str {
    if requires_device_approval && matches!(stage, TransactionGenerationStage::SigningSelfBroadcast)
    {
        "Approve self-broadcast transaction"
    } else {
        stage.label()
    }
}

pub(in crate::root) const fn private_broadcaster_stage_detail(
    stage: TransactionGenerationStage,
    status: PublicActionStepStatus,
    requires_device_approval: bool,
) -> &'static str {
    match status {
        PublicActionStepStatus::NotStarted => match stage {
            TransactionGenerationStage::RefreshingGasPrice => "Waiting to refresh the gas price.",
            TransactionGenerationStage::SelectingPrivateNotes => "Waiting to select private notes.",
            TransactionGenerationStage::ProvingTransaction => "Waiting to generate the proof.",
            TransactionGenerationStage::EstimatingBroadcasterFee => {
                "Waiting to settle the transaction fee."
            }
            TransactionGenerationStage::GeneratingPoiProofs => "Waiting to generate POI proofs.",
            TransactionGenerationStage::PublishingToBroadcaster => {
                "Waiting to publish the encrypted request."
            }
            TransactionGenerationStage::WaitingForBroadcasterResponse => {
                "Waiting to listen for broadcaster response."
            }
            TransactionGenerationStage::EstimatingSelfBroadcastGas => "Waiting to estimate gas.",
            TransactionGenerationStage::SigningSelfBroadcast if requires_device_approval => {
                "Waiting for approval on your hardware device."
            }
            TransactionGenerationStage::SigningSelfBroadcast => "Waiting to sign transaction.",
            TransactionGenerationStage::WaitingForSelfBroadcastReceipt => {
                "Waiting for self-broadcast receipt."
            }
        },
        PublicActionStepStatus::Pending
            if requires_device_approval
                && matches!(stage, TransactionGenerationStage::SigningSelfBroadcast) =>
        {
            "Review and approve the transaction on your hardware device."
        }
        PublicActionStepStatus::Pending => stage.detail(),
        PublicActionStepStatus::Done => "Complete.",
        PublicActionStepStatus::Warning => SELF_BROADCAST_INCLUSION_UNOBSERVED_MESSAGE,
        PublicActionStepStatus::Error => "Failed.",
        PublicActionStepStatus::Stopped => {
            "Stopped locally. Already-submitted network work may continue."
        }
    }
}

pub(in crate::root) const fn private_broadcaster_stage_id(
    stage: TransactionGenerationStage,
) -> &'static str {
    match stage {
        TransactionGenerationStage::RefreshingGasPrice => "refresh-gas",
        TransactionGenerationStage::SelectingPrivateNotes => "select-notes",
        TransactionGenerationStage::ProvingTransaction => "prove",
        TransactionGenerationStage::EstimatingBroadcasterFee => "estimate-fee",
        TransactionGenerationStage::GeneratingPoiProofs => "poi-proofs",
        TransactionGenerationStage::PublishingToBroadcaster => "publish",
        TransactionGenerationStage::WaitingForBroadcasterResponse => "wait-response",
        TransactionGenerationStage::EstimatingSelfBroadcastGas => "estimate-self-gas",
        TransactionGenerationStage::SigningSelfBroadcast => "sign-self-broadcast",
        TransactionGenerationStage::WaitingForSelfBroadcastReceipt => "wait-self-receipt",
    }
}
