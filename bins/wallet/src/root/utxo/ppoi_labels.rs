#[allow(clippy::wildcard_imports)]
use super::*;

pub(super) fn is_shield_blocked_poi_status(status: &str) -> bool {
    status == "ShieldBlocked"
}

pub(super) fn utxo_cell_text_color(row: &UtxoDisplayRow, color: gpui::Rgba) -> gpui::Rgba {
    if row.is_spent {
        rgb(theme::SPENT_TEXT)
    } else if row.pending_new || row.pending_spent || row.local_pending_spent {
        rgb(theme::WARNING)
    } else {
        color
    }
}

pub(in crate::root) fn should_focus_utxo_table(
    active_activity: Activity,
    active_wallet_tab: WalletTab,
    state: Option<&ChainUtxoState>,
) -> bool {
    active_activity == Activity::Wallet
        && active_wallet_tab.shows_utxos()
        && state.is_some_and(ChainUtxoState::renders_table)
}

pub(in crate::root) fn should_refresh_utxo_ages(
    active_activity: Activity,
    active_wallet_tab: WalletTab,
    has_snapshot: bool,
) -> bool {
    active_activity == Activity::Wallet && active_wallet_tab.shows_utxos() && has_snapshot
}

pub(in crate::root) fn recoverable_poi_candidate_count(snapshot: &ListUtxosOutput) -> usize {
    recoverable_poi_candidates(snapshot).count()
}

pub(in crate::root) fn recoverable_poi_candidates(
    snapshot: &ListUtxosOutput,
) -> impl Iterator<Item = &UtxoOutput> {
    snapshot
        .utxos
        .iter()
        .filter(|row| row.is_ppoi_retry_eligible())
}

pub(in crate::root) fn should_show_ppoi_retry_action(row: &UtxoDisplayRow) -> bool {
    !row.is_spent
        && !row.pending_new
        && !row.pending_spent
        && !row.local_pending_spent
        && row.activity_classification == "Private Output"
        && row.ppoi_state.retry_eligible()
}

pub(in crate::root) fn should_show_ppoi_submission_age(row: &UtxoDisplayRow) -> bool {
    row.ppoi_last_submission_at
        .is_some_and(|timestamp| timestamp != 0)
        && should_show_ppoi_retry_action(row)
}

pub(in crate::root) const fn global_poi_retry_available(
    session_available: bool,
    _refreshing: bool,
    workflow_needs_attention: u64,
    owned_retry_candidates: usize,
) -> bool {
    session_available && (owned_retry_candidates > 0 || workflow_needs_attention > 0)
}

pub(in crate::root) const fn poi_retry_button_label(refreshing: bool) -> &'static str {
    if refreshing {
        "Queue PPOI retry"
    } else {
        "Retry PPOI submissions"
    }
}

pub(in crate::root) const fn ppoi_row_retry_label(refreshing: bool) -> &'static str {
    if refreshing { "Queue retry" } else { "Retry" }
}

pub(in crate::root) const fn ppoi_state_detail(state: UtxoPpoiState) -> &'static str {
    match state {
        UtxoPpoiState::Valid => "Verified and spendable.",
        UtxoPpoiState::Missing => {
            "No proof has been submitted for this output yet. Retrying usually resolves it."
        }
        UtxoPpoiState::ProofSubmitted => "Submitted, awaiting verification.",
        UtxoPpoiState::Unknown => "Status not yet checked.",
        UtxoPpoiState::ShieldBlocked => "Blocked — use refund instead.",
        UtxoPpoiState::Mixed => "Verification lists disagree; not spendable while this is checked.",
    }
}

pub(in crate::root) const fn ppoi_output_detail(
    state: UtxoPpoiState,
    maintenance: bool,
) -> &'static str {
    if !maintenance && matches!(state, UtxoPpoiState::Missing) {
        "No proof found. The sending wallet may need to supply one."
    } else {
        ppoi_state_detail(state)
    }
}

pub(in crate::root) fn ppoi_row_state_detail_with_submission(
    state: UtxoPpoiState,
    is_spent: bool,
    last_submission_at: Option<u64>,
    maintenance: bool,
) -> &'static str {
    if is_spent && matches!(state, UtxoPpoiState::Valid) {
        return "Verified — already spent.";
    }
    if last_submission_at.unwrap_or_default() != 0
        && matches!(
            state,
            UtxoPpoiState::Missing
                | UtxoPpoiState::Unknown
                | UtxoPpoiState::ProofSubmitted
                | UtxoPpoiState::Mixed
        )
    {
        return "Submission acknowledged; verification is pending.";
    }
    ppoi_output_detail(state, maintenance)
}

/// The worker's refresh flag covers both reads and proof maintenance. A read alone
/// must never look like a proof submission, even over the POI proxy.
#[derive(Clone, Copy)]
pub(in crate::root) struct PpoiActivity {
    pub(in crate::root) workflow: WalletPpoiWorkflowStatus,
    pub(in crate::root) maintenance: bool,
    pub(in crate::root) refreshing: bool,
    pub(in crate::root) in_flight: usize,
}

impl WalletRoot {
    pub(in crate::root) fn ppoi_activity(&self, state: Option<&ChainUtxoState>) -> PpoiActivity {
        PpoiActivity {
            workflow: state.map_or_else(
                WalletPpoiWorkflowStatus::default,
                ChainUtxoState::ppoi_workflow_status,
            ),
            maintenance: self.proof_maintenance_enabled(),
            refreshing: state.is_some_and(ChainUtxoState::poi_refreshing),
            in_flight: state
                .and_then(ChainUtxoState::poi_refresh_session)
                .map_or(0, |session| *session.ppoi_submissions_rx.borrow()),
        }
    }
}

impl PpoiActivity {
    pub(in crate::root) const fn submitting(self) -> bool {
        self.maintenance && self.in_flight > 0
    }

    pub(in crate::root) const fn has_outstanding(self) -> bool {
        self.maintenance && self.workflow.has_outstanding()
    }

    const MONITORING_TITLE: &'static str = "Monitoring PPOI status";

    pub(in crate::root) const fn refresh_title(self) -> Option<&'static str> {
        if self.submitting() {
            Some("Submitting PPOIs…")
        } else if self.refreshing {
            Some("Checking PPOI status…")
        } else {
            None
        }
    }

    pub(in crate::root) fn title(self) -> Option<&'static str> {
        self.refresh_title().or_else(|| {
            if self.maintenance {
                ppoi_workflow_status_title(self.workflow)
            } else {
                Some(Self::MONITORING_TITLE)
            }
        })
    }

    pub(in crate::root) const fn short_title(self) -> &'static str {
        if self.submitting() {
            "PPOI · Sending"
        } else if self.refreshing {
            "PPOI · Checking"
        } else if !self.maintenance {
            "PPOI · Monitoring"
        } else {
            "PPOI"
        }
    }

    pub(in crate::root) const fn monitoring_detail(self) -> Option<&'static str> {
        if self.maintenance {
            None
        } else {
            Some("Proof maintenance is off.")
        }
    }

    pub(in crate::root) const fn detail(self) -> Option<&'static str> {
        if self.submitting() {
            Some("Verification follows submission and can take longer.")
        } else if self.refreshing {
            Some("Refreshing the status of this wallet's private outputs.")
        } else {
            None
        }
    }

    pub(in crate::root) fn expanded_detail(self) -> Option<String> {
        if let Some(detail) = self.monitoring_detail() {
            return Some(detail.to_owned());
        }
        if !self.has_outstanding() {
            return self.detail().map(str::to_owned);
        }
        let workflow = ppoi_workflow_status_detail(self.workflow);
        if self.submitting() {
            return Some(format!("{} {workflow}", self.detail()?));
        }
        Some(workflow)
    }
}

pub(in crate::root) const fn ppoi_workflow_status_title(
    status: WalletPpoiWorkflowStatus,
) -> Option<&'static str> {
    if status.needs_attention > 0 || status.recovery_needs_attention > 0 {
        Some("PPOI submission needs attention")
    } else if status.awaiting_public_txid_data > 0 {
        Some("Waiting for public transaction proof data")
    } else if status.awaiting_poi_data > 0 {
        Some("Waiting for PPOI data")
    } else if status.retrying_recovery > 0 {
        Some("Outgoing proof recovery will retry")
    } else if status.awaiting_recovery > 0 || status.awaiting_submission > 0 {
        Some("Outgoing proof recovery pending")
    } else if status.awaiting_validation > 0 {
        Some("Awaiting PPOI verification")
    } else {
        None
    }
}

pub(in crate::root) fn ppoi_workflow_status_detail(status: WalletPpoiWorkflowStatus) -> String {
    let mut parts = Vec::with_capacity(8);
    let classified_recovery = status
        .awaiting_public_txid_data
        .saturating_add(status.awaiting_poi_data)
        .saturating_add(status.retrying_recovery)
        .saturating_add(status.recovery_needs_attention)
        .min(status.awaiting_recovery);
    let unclassified_recovery = status.awaiting_recovery.saturating_sub(classified_recovery);
    if status.awaiting_public_txid_data > 0 {
        parts.push(ppoi_workflow_count_label(
            status.awaiting_public_txid_data,
            "waiting for public transaction data",
        ));
    }
    if status.awaiting_poi_data > 0 {
        parts.push(ppoi_workflow_count_label(
            status.awaiting_poi_data,
            "waiting for PPOI data",
        ));
    }
    if status.retrying_recovery > 0 {
        parts.push(ppoi_workflow_count_label(
            status.retrying_recovery,
            "retrying recovery",
        ));
    }
    if status.recovery_needs_attention > 0 {
        parts.push(ppoi_workflow_count_label(
            status.recovery_needs_attention,
            "recovery needing attention",
        ));
    }
    if unclassified_recovery > 0 {
        parts.push(ppoi_workflow_count_label(
            unclassified_recovery,
            "awaiting recovery",
        ));
    }
    if status.awaiting_submission > 0 {
        parts.push(ppoi_workflow_count_label(
            status.awaiting_submission,
            "awaiting submission",
        ));
    }
    if status.awaiting_validation > 0 {
        parts.push(ppoi_workflow_count_label(
            status.awaiting_validation,
            "awaiting verification",
        ));
    }
    if status.needs_attention > 0 {
        parts.push(ppoi_workflow_count_label(
            status.needs_attention,
            "needs attention",
        ));
    }
    if parts.is_empty() {
        "Checking proofs from the sending wallet.".to_string()
    } else {
        parts.join(" · ")
    }
}

fn ppoi_workflow_count_label(count: u64, suffix: &str) -> String {
    let noun = if count == 1 { "PPOI" } else { "PPOIs" };
    format!("{count} {noun} {suffix}")
}

pub(in crate::root) const fn ppoi_retry_tooltip(state: UtxoPpoiState) -> &'static str {
    ppoi_state_detail(state)
}
