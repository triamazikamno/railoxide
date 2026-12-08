#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    /// Check the gas of the blocked Shield `utxo_id`'s origin again, unless a check runs.
    pub(super) fn refresh_blocked_shield_refund_gas(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .blocked_shield_refund_gas
            .get(&utxo_id)
            .is_some_and(BlockedShieldRefundGasState::is_checking)
        {
            return;
        }
        self.start_blocked_shield_refund_gas_check(utxo_id, cx);
    }

    /// Read the native balance of the blocked Shield `utxo_id`'s origin and price its refund,
    /// on an operation client of its own. The result goes to the Shield's gas state and feeds
    /// nothing else, such as Stealth accounts observations.
    pub(super) fn start_blocked_shield_refund_gas_check(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(origin) = self
            .blocked_shield_rescue_rows
            .get(&utxo_id)
            .and_then(|state| state.info().origin_address.as_deref())
            .and_then(|address| address.parse::<alloy::primitives::Address>().ok())
        else {
            return;
        };
        let Ok(effective_chain) = self
            .effective_chain_configs
            .enabled(self.last_evm_chain)
            .cloned()
        else {
            return;
        };
        self.blocked_shield_refund_gas_generation =
            self.blocked_shield_refund_gas_generation.wrapping_add(1);
        let generation = self.blocked_shield_refund_gas_generation;
        let last = self
            .blocked_shield_refund_gas
            .get(&utxo_id)
            .and_then(BlockedShieldRefundGasState::last_check)
            .cloned();
        self.blocked_shield_refund_gas.insert(
            utxo_id,
            BlockedShieldRefundGasState::Checking { generation, last },
        );
        let http = self.http.clone();
        let check = self.runtime.spawn(async move {
            let client = http.operation_http_client().await?;
            wallet_ops::check_blocked_shield_refund_gas(&http, &effective_chain, origin, &client)
                .await
        });
        cx.spawn(async move |this, cx| {
            let readiness = check.await.ok().and_then(Result::ok);
            let _ = this.update(cx, |root, cx| {
                if !root
                    .blocked_shield_refund_gas
                    .get(&utxo_id)
                    .is_some_and(|state| state.accepts_result(generation))
                {
                    return;
                }
                let state = readiness.map_or_else(
                    || {
                        // The error may name an endpoint, so only the failure is logged.
                        tracing::warn!(target: LOG_TARGET, "blocked Shield refund gas check failed");
                        BlockedShieldRefundGasState::Failed
                    },
                    |readiness| {
                        BlockedShieldRefundGasState::Checked(BlockedShieldRefundGasCheck {
                            readiness,
                            checked_at: SystemTime::now(),
                        })
                    },
                );
                root.blocked_shield_refund_gas.insert(utxo_id, state);
                root.store_blocked_shield_refund_funding(utxo_id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Forget the refund flow of the blocked Shield `utxo_id`, so its dialog doesn't return.
    pub(super) fn forget_blocked_shield_refund_return(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) {
        if self.blocked_shield_refund_return == Some(utxo_id) {
            self.blocked_shield_refund_return = None;
            self.blocked_shield_refund_origin_retry = None;
        }
    }

    /// Called when Stealth accounts changes. Restore from the open refund dialog can save the
    /// origin's stealth account after the origin lookup read the records, so the lookup may
    /// answer that the wallet has no account for it. Such an origin with a record at it is
    /// looked up once more, once per Shield and session. A lookup still running is checked
    /// again when it answers.
    pub(in crate::root) fn recheck_blocked_shield_refund_origin(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(utxo_id) = self.blocked_shield_refund_return else {
            return;
        };
        if self
            .blocked_shield_refund_origin_restored
            .contains(&utxo_id)
        {
            return;
        }
        let Some(state) = self.blocked_shield_rescue_rows.get(&utxo_id) else {
            return;
        };
        if state.is_resolving() {
            self.blocked_shield_refund_origin_retry = Some(utxo_id);
            return;
        }
        let restored = matches!(
            state.blocker,
            Some(BlockedShieldRescueBlocker::OriginUnknown)
        ) && state
            .info
            .origin_address
            .as_deref()
            .and_then(|address| address.parse::<alloy::primitives::Address>().ok())
            .is_some_and(|address| self.stealth_accounts_hold_address(address, cx));
        if restored {
            self.blocked_shield_refund_origin_restored.insert(utxo_id);
            self.resolve_blocked_shield_refund_authorization(utxo_id, cx);
        }
    }

    /// The origin lookup of `utxo_id` answered. When Stealth accounts changed while it ran,
    /// its answer may predate a restored record, so the origin is checked again once.
    pub(super) fn retry_blocked_shield_refund_origin_lookup(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        cx: &mut Context<'_, Self>,
    ) {
        if self.blocked_shield_refund_origin_retry == Some(utxo_id) {
            self.blocked_shield_refund_origin_retry = None;
            self.recheck_blocked_shield_refund_origin(cx);
        }
    }

    /// Whether the row of the blocked Shield `utxo_id` still offers its refund dialog.
    fn blocked_shield_refund_row_qualifies(&self, utxo_id: BlockedShieldRescueUtxoId) -> bool {
        self.active_blocked_shield_rescue_display_row(utxo_id)
            .is_some_and(|row| {
                blocked_shield_refund_action_available(&row)
                    || blocked_shield_refund_origin_resolving(&row)
            })
    }

    /// Called on every frame of the unlocked wallet. Once the dialog stack is empty while a
    /// refund flow is open, a deferred check reopens its dialog if no dialog opened by then.
    /// A dialog that closes and another that opens within one update, as the swap dialog's
    /// view changes and Refund… do, leave the stack active, so nothing reopens. Reopening
    /// starts no gas check. A submitted or ended refund reopens its dialog, which shows its
    /// progress, although its row may no longer offer a refund.
    pub(in crate::root) fn return_to_blocked_shield_refund(
        &self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.blocked_shield_refund_return.is_none() || window.has_active_dialog(cx) {
            return;
        }
        cx.defer_in(window, |root, window, cx| {
            let Some(utxo_id) = root.blocked_shield_refund_return else {
                return;
            };
            if window.has_active_dialog(cx) {
                return;
            }
            if root
                .blocked_shield_refund_closings
                .get(&utxo_id)
                .is_some_and(|record| record.progress.is_submitted())
            {
                Self::open_blocked_shield_refund_dialog(utxo_id, window, cx);
            } else if root.blocked_shield_refund_row_qualifies(utxo_id) {
                // The command left may have added the origin's account; look for it once per
                // return.
                if root.blocked_shield_refund_origin_unmatched(utxo_id) {
                    root.resolve_blocked_shield_refund_authorization(utxo_id, cx);
                }
                // A funding form may have spent or reserved private notes meanwhile.
                root.store_blocked_shield_refund_funding(utxo_id);
                Self::open_blocked_shield_refund_dialog(utxo_id, window, cx);
            } else {
                root.forget_blocked_shield_refund_return(utxo_id);
            }
        });
    }
}
