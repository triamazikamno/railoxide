use super::{
    Context, DesktopPrivateSpendAuthorization, ExecutorOperationId, SpendAuthorizationSummary,
    SpendAuthorizationSummaryRow, StealthAccountsView, StealthAction, WalletRoot, Window,
};
use crate::root::private_swap::{SwapUseWait, registration_swap_wait};
use gpui_component::WindowExt as _;
use wallet_ops::BlockedShieldRescueUtxoId;
use wallet_ops::vault::{
    ExecutorRecord, PublicAccountMetadata, PublicAccountStatus, SwapDestinationOutcome, SwapUseRole,
};

#[cfg(test)]
mod tests;

impl WalletRoot {
    /// Add to Public for the stealth account `operation` from the refund dialog of `refund`,
    /// without opening Stealth accounts: its authorization opens over the dialog, and the
    /// dialog gets the result.
    pub(in crate::root) fn request_stealth_public_registration(
        &mut self,
        operation: ExecutorOperationId,
        refund: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.ensure_stealth_accounts(window, cx);
        let Some(view) = self
            .stealth_accounts
            .as_ref()
            .map(|panel| panel.view.clone())
        else {
            return;
        };
        // The view reads WalletRoot to validate its session. Release this update first.
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| {
                view.request_public_registration(operation, Some(refund), window, cx);
            });
        });
    }

    /// What registering the stealth account `operation` in Public waits for, from the swaps
    /// view's order job and the account's record as Stealth accounts last loaded it.
    pub(in crate::root) fn stealth_public_registration_wait(
        &self,
        operation: ExecutorOperationId,
        cx: &gpui::App,
    ) -> Option<SwapUseWait> {
        let job_running = self
            .private_swaps_view()
            .is_some_and(|swaps| swaps.read(cx).runs_order_job(operation));
        let record = self
            .stealth_accounts
            .as_ref()
            .filter(|panel| self.stealth_session_is_current(&panel.session))
            .and_then(|panel| {
                panel
                    .view
                    .read(cx)
                    .records
                    .iter()
                    .find(|record| record.operation() == operation)
            });
        match record {
            Some(record) => registration_swap_wait(record, job_running),
            None => job_running.then_some(SwapUseWait::Unsettled),
        }
    }

    /// Whether the current Stealth accounts view runs a job, which turns Add to Public away.
    pub(in crate::root) fn stealth_accounts_job_running(&self, cx: &gpui::App) -> bool {
        self.stealth_accounts
            .as_ref()
            .filter(|panel| self.stealth_session_is_current(&panel.session))
            .is_some_and(|panel| panel.view.read(cx).job.is_some())
    }
}

impl StealthAccountsView {
    pub(super) fn open_public_account(
        &mut self,
        operation: ExecutorOperationId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.job.is_some() || !self.session_is_current(cx) {
            return;
        }
        let Some(record) = self
            .records
            .iter()
            .find(|record| record.operation() == operation)
        else {
            return;
        };
        if record.address().is_none() {
            return;
        }
        let existing = record.public_account_uuid().and_then(|id| {
            self.root.upgrade().and_then(|root| {
                root.read(cx)
                    .public_accounts
                    .iter()
                    .find(|account| {
                        account.public_account_uuid == id
                            && account.status == PublicAccountStatus::Active
                    })
                    .cloned()
            })
        });
        if let Some(account) = existing {
            self.select_public_account(&account, window, cx);
            return;
        }
        self.request_public_registration(operation, None, window, cx);
    }

    /// Request Add to Public's authorization for the stealth account `operation`. `refund`
    /// names the blocked Shield whose refund dialog asked, which gets the result in place of
    /// this view.
    fn request_public_registration(
        &mut self,
        operation: ExecutorOperationId,
        refund: Option<BlockedShieldRescueUtxoId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.job.is_some() || !self.session_is_current(cx) {
            return;
        }
        let Some((record, address)) = self
            .records
            .iter()
            .find(|record| record.operation() == operation)
            .and_then(|record| Some((record, record.address()?)))
        else {
            return;
        };
        let mut summary = SpendAuthorizationSummary::new(
            "Add to Public",
            "This address becomes available for normal Public actions and balance refreshes on this chain. Adding it moves no funds and does not cancel pending operations or give sites access.",
            vec![
                SpendAuthorizationSummaryRow::new("Account", format!("#{}", record.index())),
                SpendAuthorizationSummaryRow::new("Address", address.to_checksum(None))
                    .with_shortened_copyable(),
                SpendAuthorizationSummaryRow::new(
                    "Chain",
                    railgun_ui::chain_name(self.session.chain_id)
                        .map_or_else(|| self.session.chain_id.to_string(), str::to_owned),
                ),
            ],
        );
        if refund.is_some()
            && let Some(chain) = unconfirmed_bridge_source(record)
        {
            let network = crate::root::ui_helpers::network_name(chain);
            summary = summary.with_warnings(vec![format!(
                "Delivery from {network} is unconfirmed. Adding this account to Public stops further signing for this swap on both networks. Already signed orders can still fill."
            ).into()]);
        }
        self.request_authorization(
            StealthAction::AddToPublic { operation, refund },
            summary,
            window,
            cx,
        );
    }

    pub(super) fn continue_public_registration(
        &mut self,
        operation: ExecutorOperationId,
        refund: Option<BlockedShieldRescueUtxoId>,
        authorization: DesktopPrivateSpendAuthorization,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.job.is_some() {
            return;
        }
        if let Some(utxo_id) = refund {
            let _ = self.root.update(cx, |root, cx| {
                root.begin_blocked_shield_refund_registration(utxo_id, cx);
            });
        }
        self.error = None;
        self.job_revision = self.job_revision.wrapping_add(1);
        let revision = self.job_revision;
        let owner = self.owner.clone();
        let join = self.runtime.spawn(async move {
            owner
                .register_public_account(operation, &authorization)
                .await
        });
        self.job = Some(join.abort_handle());
        cx.spawn_in(window, async move |this, cx| {
            let result = join.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.job_revision != revision || !this.session_is_current(cx) {
                    return;
                }
                this.job = None;
                this.reload_records();
                let result = match result {
                    Ok(Ok(account)) => Ok(account),
                    Ok(Err(error)) => Err(Some(error.to_string())),
                    Err(error) if !error.is_cancelled() => Err(Some(
                        "Adding this account stopped. Retry Add to Public.".to_owned(),
                    )),
                    Err(_) => Err(None),
                };
                match (refund, result) {
                    (None, Ok(account)) => this.select_public_account(&account, window, cx),
                    (None, Err(error)) => this.error = error,
                    // The refund dialog stays, and its In Public step shows the result.
                    (Some(utxo_id), result) => {
                        let _ = this.root.update(cx, |root, cx| {
                            root.finish_blocked_shield_refund_registration(
                                utxo_id,
                                result.map(drop),
                                window,
                                cx,
                            );
                        });
                    }
                }
                this.refresh_visible(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn select_public_account(
        &self,
        account: &PublicAccountMetadata,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.close_sheet(cx);
        let _ = self.root.update(cx, |root, cx| {
            if !root.stealth_session_is_current(&self.session) {
                return;
            }
            root.reload_public_accounts(window, cx);
            root.set_public_selected_balance(
                account.public_account_uuid.clone().into(),
                wallet_ops::PublicAssetId::Native,
                window,
                cx,
            );
            if let Some(panel) = &mut root.stealth_accounts {
                panel.open = false;
            }
            root.focus_public_account_search_on_render = true;
            cx.notify();
        });
    }
}

/// Only the active use can be interrupted by registering this destination in Public.
fn unconfirmed_bridge_source(record: &ExecutorRecord) -> Option<u64> {
    let swap_use = record.swap_use(record.active_swap_use()?)?;
    if swap_use.is_stopped() {
        return None;
    }
    match swap_use.role() {
        SwapUseRole::Destination {
            origin_chain,
            outcome: None | Some(SwapDestinationOutcome::Unfilled),
            ..
        } => Some(*origin_chain),
        _ => None,
    }
}
