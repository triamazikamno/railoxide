#[allow(clippy::wildcard_imports)]
use super::*;

impl DraftRecord {
    pub(super) fn set_private_picker(&mut self, view_id: String, open: bool, query: &str) {
        if open {
            let query = query.trim().to_ascii_lowercase();
            if let Some(picker) = self
                .picker
                .as_mut()
                .filter(|picker| picker.view_id == view_id)
            {
                picker.query = query;
            } else {
                self.picker = Some(private::PrivateDraftPicker::new(view_id, query));
            }
        } else if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.view_id == view_id)
        {
            self.picker = None;
        }
    }

    fn owns_execution(&self, execution: &GatewayDraftExecution) -> bool {
        self.execution
            .as_ref()
            .is_some_and(|owner| owner.same_execution(execution))
    }

    fn owns_review(&self, execution: &GatewayDraftExecution) -> bool {
        self.owns_execution(execution)
            && execution.generation().is_none()
            && execution.snapshot().status == GatewayDraftStatus::Attention
    }

    /// Debug UI fixture: `delivery:estimate` shows a stand-in estimate on the view only, so the
    /// record stays Editing and can't be submitted.
    #[cfg(debug_assertions)]
    fn show_ui_fixture_estimate(&self, view: &mut GatewayDraftView, root: &WalletRoot) {
        let GatewayDraftPayload::Private(input) = &self.view.input else {
            return;
        };
        if input.delivery.broadcaster().is_none() || self.view.status != GatewayDraftStatus::Editing
        {
            return;
        }
        if self.prepared.is_some() || self.view.estimate.is_some() {
            return;
        }
        let Some((fixture_input, estimate)) =
            root.ui_fixture_gateway_draft_estimate(input.chain_id, &input.recipient)
        else {
            return;
        };
        view.estimate = Some(GatewayDraftEstimatePayload::Private(
            super::private::private_estimate_display(root, &fixture_input, &estimate),
        ));
    }
}

impl GatewayDraftBook {
    pub(in crate::root) fn retire_chain(&mut self, chain_id: u64) {
        self.records.retain(|_, record| {
            if record.view.input.chain_id() == chain_id {
                retire_record(record);
                false
            } else {
                true
            }
        });
    }

    pub(super) fn create(
        &mut self,
        peer_id: &str,
        request_id: String,
        input: GatewayDraftPayload,
        wallet: Arc<DesktopViewSession>,
        wallet_generation: u64,
    ) -> bool {
        if request_id.is_empty() || request_id.len() > 64 || !valid_input_size(&input) {
            return false;
        }
        if let Some(existing) = self.records.get(peer_id) {
            // A repeated Create cannot replace work or restart an estimate after reconnect.
            if existing.view.request_id == request_id || existing.execution.is_some() {
                return false;
            }
        } else if self.records.len() >= MAX_DRAFT_PEERS {
            return false;
        }
        if let Some(old) = self.records.remove(peer_id)
            && let Some(job) = old.estimation
        {
            job.abort();
        }
        let draft_id = alloy::hex::encode(rand::random::<[u8; 16]>());
        self.records.insert(
            peer_id.to_owned(),
            DraftRecord {
                view: GatewayDraftView {
                    peer_id: peer_id.to_owned(),
                    draft_id,
                    request_id,
                    revision: 0,
                    input,
                    status: GatewayDraftStatus::Editing,
                    estimate: None,
                    private_progress: None,
                    private_options: None,
                    gas_quote: None,
                    recipients: Vec::new(),
                    step_label: String::new(),
                    message: String::new(),
                    warning: false,
                    can_cancel: true,
                    can_retry: false,
                },
                wallet,
                wallet_generation,
                prepared: None,
                context_binding: None,
                estimated_at: None,
                estimation: None,
                execution: None,
                review_dialog: None,
                picker: None,
                operation: None,
            },
        );
        true
    }

    pub(super) fn update(
        &mut self,
        peer_id: &str,
        draft_id: &str,
        revision: u64,
        input: GatewayDraftPayload,
        wallet: &Arc<DesktopViewSession>,
        wallet_generation: u64,
    ) -> bool {
        if !valid_input_size(&input) {
            return false;
        }
        let Some(record) = self.records.get_mut(peer_id).filter(|record| {
            record.view.draft_id == draft_id
                && record.execution.is_none()
                && revision > record.view.revision
                && record.matches_session(wallet, wallet_generation)
                && std::mem::discriminant(&record.view.input) == std::mem::discriminant(&input)
        }) else {
            return false;
        };
        if let Some(job) = record.estimation.take() {
            job.abort();
        }
        if quote_identity(&record.view.input) != quote_identity(&input) {
            record.view.gas_quote = None;
        }
        record.picker = None;
        if record.view.input.public().map(|input| &input.account)
            != input.public().map(|input| &input.account)
        {
            record.operation = None;
        }
        record.view.input = input;
        record.view.revision = revision;
        record.view.estimate = None;
        record.prepared = None;
        record.estimated_at = None;
        true
    }

    pub(super) fn dismiss(&mut self, peer_id: &str, draft_id: &str) -> bool {
        if !self.records.get(peer_id).is_some_and(|record| {
            record.view.draft_id == draft_id
                && record.execution.as_ref().is_none_or(|execution| {
                    matches!(
                        execution.snapshot().status,
                        GatewayDraftStatus::Done | GatewayDraftStatus::Failed
                    )
                })
        }) {
            return false;
        }
        self.records.remove(peer_id).is_some_and(|record| {
            if let Some(job) = record.estimation {
                job.abort();
            }
            true
        })
    }

    #[cfg(feature = "hardware")]
    pub(in crate::root) fn refresh_hardware_session(
        &mut self,
        previous: &Arc<DesktopViewSession>,
        refreshed: &Arc<DesktopViewSession>,
        generation: u64,
    ) {
        for record in self.records.values_mut() {
            if record.matches_session(previous, generation)
                && record.execution.as_ref().is_some_and(|execution| {
                    execution.generation().is_some() || execution.has_review_approval()
                })
            {
                // Only the known hardware-profile refresh may carry running progress, or an
                // approved execution (private or public) that has not bound its generation yet,
                // to its replacement view. Unapproved drafts keep their original authority binding.
                record.wallet = refreshed.clone();
            }
        }
    }

    /// Discarding an expired Trezor session during review keeps that execution retryable,
    /// even before its first approval. It grants no authority to unrelated drafts.
    #[cfg(feature = "hardware")]
    pub(in crate::root) fn refresh_review_session(
        &mut self,
        previous: &Arc<DesktopViewSession>,
        refreshed: &Arc<DesktopViewSession>,
        generation: u64,
        execution: &GatewayDraftExecution,
    ) {
        if previous.is_same_wallet_session(refreshed)
            && let Some(record) = self.records.values_mut().find(|record| {
                record.matches_session(previous, generation) && record.owns_review(execution)
            })
        {
            record.wallet = refreshed.clone();
        }
    }

    pub(in crate::root) fn stopped(&self, generation: u64) {
        for execution in self
            .records
            .values()
            .filter_map(|record| record.execution.as_ref())
        {
            if execution.snapshot().private.is_none() && execution.generation() == Some(generation)
            {
                execution.stopped();
            }
        }
    }
    pub(in crate::root) fn reconcile_wallet(
        &mut self,
        wallet: Option<&Arc<DesktopViewSession>>,
        generation: u64,
        selected_chain: u64,
    ) {
        self.records.retain(|_, record| {
            let keep = wallet.is_some_and(|wallet| record.matches_session(wallet, generation));
            if !keep {
                retire_record(record);
            } else if record.view.input.chain_id() != selected_chain {
                // The extension drops the form on a chain switch and may never send Close.
                record.picker = None;
            }
            keep
        });
    }

    pub(in crate::root) fn retain_peers(
        &mut self,
        peers: &[wallet_ops::gateway::GatewayPeerSummary],
    ) {
        self.records.retain(|id, record| {
            let keep = peers
                .iter()
                .any(|peer| alloy::hex::encode(peer.id.to_bytes()) == *id);
            if !keep {
                retire_record(record);
            }
            keep
        });
    }
    pub(in crate::root) fn retire(&mut self) {
        for (_, record) in self.records.drain() {
            if let Some(job) = record.estimation {
                job.abort();
            }
            if let Some(execution) = record.execution {
                execution.cancel_review();
            }
        }
    }

    pub(in crate::root) fn views(&self, root: &WalletRoot) -> Vec<GatewayDraftView> {
        let mut views: Vec<_> = self
            .records
            .values()
            .filter(|record| record.matches_wallet(root))
            .map(|record| {
                let mut view = record.view.clone();
                if let GatewayDraftPayload::Private(input) = &record.view.input {
                    let prepared = match &record.prepared {
                        Some(PreparedDraft::Private(prepared)) => Some(prepared.as_ref()),
                        _ => None,
                    };
                    view.private_options = (record.execution.is_none()).then(|| {
                        root.gateway_private_draft_options(input, prepared, record.picker.as_ref())
                    });
                }
                #[cfg(debug_assertions)]
                record.show_ui_fixture_estimate(&mut view, root);
                if record.execution.is_none()
                    && let Some(PreparedDraft::Private(prepared)) = &record.prepared
                    && (!prepared.is_current(root, &record.view.input)
                        || record
                            .estimated_at
                            .is_none_or(|at| at.elapsed() > ESTIMATE_LIFETIME))
                {
                    view.status = GatewayDraftStatus::Editing;
                    view.message =
                        "Private funds or fee estimate changed. Refresh the estimate.".into();
                }
                if let Some(execution) = &record.execution {
                    let progress = execution.snapshot();
                    view.private_progress.clone_from(&progress.private);
                    view.status = progress.status;
                    view.step_label = progress.step_label;
                    view.message = progress.message;
                    view.warning = progress.warning;
                    view.can_retry = progress.can_retry;
                    view.can_cancel = matches!(
                        view.status,
                        GatewayDraftStatus::Attention | GatewayDraftStatus::InProgress
                    ) && execution.generation().is_none_or(|generation| {
                        if let Some(private) = &view.private_progress {
                            return private.stop || private.stop_waiting;
                        }
                        generation == root.public_form.action_generation
                            && root.public_form.action_stop_available
                    });
                }
                if record.execution.is_none()
                    && let Some(PreparedDraft::PrivateSelfBroadcast(prepared)) = &record.prepared
                    && (!prepared.is_current(root, &record.view.input)
                        || (!prepared.retains_background_estimate()
                            && record
                                .estimated_at
                                .is_none_or(|at| at.elapsed() > ESTIMATE_LIFETIME)))
                {
                    view.status = GatewayDraftStatus::Editing;
                    view.message =
                        "Private funds or self-broadcast estimate changed. Refresh the estimate."
                            .into();
                }
                view
            })
            .collect();
        views.sort_by(|a, b| a.draft_id.cmp(&b.draft_id));
        views
    }
}

impl WalletRoot {
    pub(in crate::root) fn bind_gateway_review(
        &self,
        execution: &GatewayDraftExecution,
        id: DialogId,
    ) {
        if let Some(record) = self
            .gateway
            .drafts
            .borrow_mut()
            .records
            .values_mut()
            .find(|record| record.owns_execution(execution))
        {
            record.review_dialog = Some(id);
        }
    }

    pub(in crate::root) fn gateway_review_current(
        &self,
        execution: &GatewayDraftExecution,
    ) -> bool {
        self.gateway
            .drafts
            .borrow()
            .records
            .values()
            .any(|record| record.owns_review(execution) && record.accepts_action(self))
    }
}
