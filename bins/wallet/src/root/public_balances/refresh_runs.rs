#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    /// Timer, view, chain, settings and reload triggers: only with automatic refresh on.
    pub(in crate::root) fn schedule_automatic_public_balance_refresh(
        &self,
        cx: &mut Context<'_, Self>,
    ) {
        if self.ui_state.public_auto_refresh {
            self.schedule_global_public_balance_refresh(PublicAccountStatus::Active, cx);
        }
    }

    /// The section's included accounts on the selected network, whatever the toggle says. With
    /// Tron selected these are Tron accounts; EVM accounts are read again on an EVM chain.
    pub(in crate::root) fn schedule_global_public_balance_refresh(
        &self,
        status: PublicAccountStatus,
        cx: &mut Context<'_, Self>,
    ) {
        let accounts = self.public_global_refresh_ids(status);
        if self.tron_selected() {
            self.schedule_tron_balance_refresh(accounts, cx);
        } else {
            self.schedule_account_public_balance_refresh(self.last_evm_chain, accounts, None, cx);
        }
    }

    /// Exactly the named accounts, ignoring the toggle and exclusions.
    pub(in crate::root) fn schedule_account_public_balance_refresh<I, S>(
        &self,
        chain_id: u64,
        accounts: I,
        window: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<'_, Self>,
    ) where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let accounts = accounts
            .into_iter()
            .map(Into::into)
            .collect::<Vec<String>>();
        if accounts.is_empty() {
            return;
        }
        self.publish_gateway_desktop_state();
        let Some(scope) = self.current_public_balance_scope(chain_id) else {
            return;
        };
        if let Some(ticket) = self.public_balance_cache.begin_refresh(&scope, accounts) {
            self.run_public_balance_refresh(ticket, window, cx);
        }
        self.publish_gateway_desktop_state();
        cx.notify();
    }

    pub(in crate::root) fn run_public_balance_refresh(
        &self,
        ticket: PublicBalanceRefreshTicket,
        window: Option<gpui::AnyWindowHandle>,
        cx: &Context<'_, Self>,
    ) {
        let Some(cache) = self.refresh_cache(ticket.scope()) else {
            return;
        };
        // The active wallet owns the spacing even when another wallet owns the payer.
        let Some(active_scope) = self.current_public_balance_scope(ticket.scope().chain_id())
        else {
            self.publish_gateway_desktop_state();
            return;
        };
        let reads = self.balance_reads.chain(active_scope);
        cx.spawn(async move |this, cx| {
            let _guard = reads.lock().await;
            let Some((ticket, join)) =
                Self::apply_balance_ticket(&this, cx, &cache, ticket, |root, ticket, cx| {
                    if let Some(join) = root.start_public_balance_read(&cache, &ticket) {
                        return Some((ticket, join));
                    }
                    if let Some(next) = cache.finish_refresh(ticket, None).follow_up {
                        root.run_public_balance_refresh(next, window, cx);
                    }
                    None
                })
            else {
                return;
            };
            let result = join.await;
            let focus_window =
                Self::apply_balance_ticket(&this, cx, &cache, ticket, |root, ticket, cx| {
                    let restore_focus =
                        root.apply_public_balance_refresh_result(ticket, result, window, cx);
                    window
                        .or_else(|| cx.windows().first().copied())
                        .filter(|_| restore_focus)
                });
            if let Some(window) = focus_window {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |root, cx| {
                        root.public_form.list_focus.focus(window, cx);
                    });
                });
            }
            cx.background_executor().timer(isolated_read_jitter()).await;
        })
        .detach();
    }

    fn start_public_balance_read(
        &self,
        cache: &PublicBalanceCache,
        ticket: &PublicBalanceRefreshTicket,
    ) -> Option<tokio::task::JoinHandle<eyre::Result<PublicBalanceSnapshot>>> {
        // A form, wallet or network may have changed while another owner was reading.
        self.publish_gateway_desktop_state();
        if !cache.is_current_refresh(ticket) {
            return None;
        }
        let chain_id = ticket.scope().chain_id();
        let account = self.refresh_account(ticket)?;
        let effective_chain = self.effective_chain_configs.enabled(chain_id).ok()?.clone();
        let http = self.http.clone();
        let effective_token_registry = self.effective_token_registry.clone();
        let minimum = ticket.minimum_block();
        let is_current = cache.refresh_check(ticket);
        Some(self.runtime.spawn(async move {
            refresh_public_balances_at_least(
                chain_id,
                &account,
                &effective_chain,
                Some(&effective_token_registry),
                &http,
                minimum,
                is_current,
            )
            .await
        }))
    }
}
