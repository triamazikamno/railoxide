#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    /// Runs `apply` with `ticket` on the root. If the root has gone, `cache` finishes the
    /// ticket instead, and the result is `R::default()`.
    pub(in crate::root) fn apply_balance_ticket<R: Default>(
        this: &gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncApp,
        cache: &PublicBalanceCache,
        ticket: PublicBalanceRefreshTicket,
        apply: impl FnOnce(&mut Self, PublicBalanceRefreshTicket, &mut Context<'_, Self>) -> R,
    ) -> R {
        let mut ticket = Some(ticket);
        let applied = this.update(cx, |root, cx| {
            apply(root, ticket.take().expect("balance ticket available"), cx)
        });
        if let Some(ticket) = ticket {
            let _ = cache.finish_refresh(ticket, None);
            // The owner has gone away; discard any admitted follow-up as well.
            cache.clear();
        }
        applied.unwrap_or_default()
    }

    pub(in crate::root) fn apply_public_balance_refresh_result(
        &mut self,
        ticket: PublicBalanceRefreshTicket,
        result: Result<Result<PublicBalanceSnapshot, eyre::Report>, tokio::task::JoinError>,
        window: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.reconcile_payer_balances();
        let scope = ticket.scope().clone();
        if !self.public_balance_cache.is_current_scope(&scope) {
            self.finish_payer_refresh(ticket, result.ok().and_then(Result::ok), window, cx);
            return false;
        }
        let covers = |status| {
            self.public_accounts.iter().any(|account| {
                account.status == status && ticket.includes_account(&account.public_account_uuid)
            })
        };
        let active = covers(PublicAccountStatus::Active);
        let inactive = covers(PublicAccountStatus::Inactive);
        let (snapshot, error, join_failed) = match result {
            Ok(Ok(snapshot)) => (Some(snapshot), None, false),
            Ok(Err(error)) => (None, Some(format_report_chain(&error)), false),
            Err(error) => (None, Some(error.to_string()), true),
        };
        let succeeded = snapshot.is_some();
        let completion = self.public_balance_cache.finish_refresh(ticket, snapshot);
        let selected = scope.chain_id() == self.last_evm_chain;
        let mut restore_focus = false;
        if completion.accepted && selected {
            let previous = self.public_balance_snapshot.clone();
            restore_focus = self.show_cached_public_balances(&scope);
            // A success clears the section's reason, even another account's: rows still stale
            // then show the general text instead of a failure that may be over.
            let stored_error = |failed: &str| -> Option<Arc<str>> {
                error.as_ref().map(|error| {
                    Arc::from(if join_failed {
                        format!("{failed}: {error}")
                    } else {
                        error.clone()
                    })
                })
            };
            if active {
                self.public_balance_error = stored_error("Public balance refresh failed");
            }
            if inactive {
                self.public_inactive_balance_error =
                    stored_error("Inactive public balance refresh failed");
            }
            if active
                && succeeded
                && let Some(snapshot) = self.public_balance_snapshot.clone()
            {
                self.revalidate_sponsored_estimates_for_public_balance_change(
                    previous.as_deref(),
                    &snapshot,
                    cx,
                );
            }
        }
        if let Some(follow_up) = completion.follow_up {
            self.run_public_balance_refresh(follow_up, window, cx);
        }
        self.publish_gateway_desktop_state();
        cx.notify();
        restore_focus
    }

    /// Whether the caller must move the focus of a closed asset menu back to the list.
    fn show_cached_public_balances(&mut self, scope: &wallet_ops::PublicBalanceScope) -> bool {
        // Keep the focused tile and any open asset menu across a background
        // refresh; dropping a focused menu would strand keyboard focus.
        let focused_asset = self.public_focused_asset();
        self.public_balance_snapshot = self.public_balance_cache.snapshot(scope).map(Arc::new);
        self.revalidate_public_asset_focus(focused_asset)
    }

    /// Adds `payouts` to the balances of `accounts` on the selected EVM chain without reading
    /// them. The section error messages stay, because nothing was read.
    pub(in crate::root) fn predict_public_payout(
        &mut self,
        accounts: &[PublicAccountMetadata],
        payouts: &[(PublicAssetId, U256)],
        receipt_block: Option<u64>,
        cx: &mut Context<'_, Self>,
    ) {
        self.publish_gateway_desktop_state();
        let Some(scope) = self.current_public_balance_scope(self.last_evm_chain) else {
            return;
        };
        let Some(chain) = self.effective_chain_configs.get(self.last_evm_chain) else {
            return;
        };
        // A token outside the chain's balance list has no entry after a read either.
        let assets = public_balance_assets_for_chain_with_registry(
            chain,
            Some(&self.effective_token_registry),
        );
        let payouts: Vec<_> = payouts
            .iter()
            .filter_map(|(id, amount)| {
                let asset = assets.iter().find(|asset| asset.id == *id)?;
                Some((asset.clone(), *amount))
            })
            .collect();
        let next =
            self.public_balance_cache
                .predict_payout(&scope, accounts, &payouts, receipt_block);
        let previous = self.public_balance_snapshot.clone();
        // No open asset menu closes here, because a prediction only adds to balances.
        let _ = self.show_cached_public_balances(&scope);
        if let Some(snapshot) = self.public_balance_snapshot.clone() {
            self.revalidate_sponsored_estimates_for_public_balance_change(
                previous.as_deref(),
                &snapshot,
                cx,
            );
        }
        if let Some(ticket) = next {
            self.run_public_balance_refresh(ticket, None, cx);
        }
        self.publish_gateway_desktop_state();
        cx.notify();
    }

    fn finish_payer_refresh(
        &mut self,
        ticket: PublicBalanceRefreshTicket,
        snapshot: Option<PublicBalanceSnapshot>,
        window: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<'_, Self>,
    ) {
        let scope = ticket.scope().clone();
        let Some(cache) = self.refresh_cache(&scope) else {
            return;
        };
        let previous = cache.snapshot(&scope);
        let snapshot = snapshot.filter(|_| self.refresh_account(&ticket).is_some());
        let completion = cache.finish_refresh(ticket, snapshot);
        if completion.accepted
            && let Some(current) = cache.snapshot(&scope)
        {
            self.revalidate_sponsored_estimates_for_public_balance_change(
                previous.as_ref(),
                &current,
                cx,
            );
        }
        if let Some(follow_up) = completion.follow_up {
            self.run_public_balance_refresh(follow_up, window, cx);
        }
        cx.notify();
    }
}
