#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    fn walletconnect_fee_review_active(&self, key: &str) -> bool {
        let wallet = &self.walletconnect;
        wallet.request_dialog_open
            && wallet.request_dialog_key.as_deref() == Some(key)
            && !wallet.request_actions.contains(key)
    }

    fn walletconnect_fee_completion_current(
        &self,
        request: &WalletConnectRequestUi,
        fingerprint: alloy::primitives::B256,
        guard: WalletConnectFeeCompletionGuard,
    ) -> bool {
        let wallet = &self.walletconnect;
        let key = request.key.as_str();
        let Some(state) = wallet.walletconnect_fee_state.as_ref() else {
            return false;
        };
        let Some(current) = wallet.pending_requests.get(key) else {
            return false;
        };
        current.is_current()
            && current.review_token == request.review_token
            && current.timeout_timestamp() == state.expiry_timestamp
            && walletconnect_request_payload_fingerprint(current)
                .is_ok_and(|value| value == fingerprint)
            && wallet.walletconnect_fee_request_generation == guard.request_generation
            && wallet.walletconnect_gas_fee.refresh_id == guard.editor_generation
            && state.is_completion_current(
                key,
                request.review_token,
                fingerprint,
                guard,
                self.walletconnect_fee_review_active(key),
                current_unix_seconds(),
            )
    }

    pub(in crate::root::walletconnect) fn recover_walletconnect_quote_after_reject(
        &mut self,
        request_key: &str,
        review_token: u64,
        cx: &Context<'_, Self>,
    ) {
        let wallet = &self.walletconnect;
        let editor = &wallet.walletconnect_gas_fee;
        let Some(state) = wallet
            .walletconnect_fee_state
            .as_ref()
            .filter(|state| state.matches_review(request_key, review_token))
        else {
            return;
        };
        // A refresh would discard a completed simulation or a failure awaiting Retry.
        if editor.quote.is_none() && state.retry(editor).is_none() {
            self.refresh_walletconnect_gas_fee_quote(Arc::clone(&state.request_key), cx);
        }
    }

    pub(in crate::root) fn refresh_walletconnect_gas_fee_quote(
        &mut self,
        request_key: Arc<str>,
        cx: &Context<'_, Self>,
    ) {
        let wallet = &self.walletconnect;
        if wallet.walletconnect_gas_fee.mode != crate::root::gas_fee::Eip1559GasFeeMode::Auto
            || !self.walletconnect_fee_review_active(&request_key)
        {
            return;
        }
        let Some(request) = wallet.pending_requests.get(request_key.as_ref()).cloned() else {
            return;
        };
        if !request.approval_admitted(current_unix_seconds())
            || wallet
                .walletconnect_fee_state
                .as_ref()
                .is_none_or(|state| !state.matches_review(&request_key, request.review_token))
        {
            return;
        }
        // Debug UI fixture: Refresh shows the canned request's fixed estimate again.
        #[cfg(debug_assertions)]
        if crate::root::walletconnect::ui_fixture::is_fixture_request(&request) {
            self.install_ui_fixture_walletconnect_fee(cx);
            return;
        }
        let Ok(chain_id) = parse_chain_id(&request.item.chain_id) else {
            return;
        };
        if self.walletconnect.walletconnect_gas_fee.refreshing {
            return;
        }
        let Ok(effective_chain) = self.effective_chain_configs.enabled(chain_id).cloned() else {
            return;
        };
        let expiry_timestamp = request.timeout_timestamp();
        let http = self.http.clone();
        let network_mode = http.network_mode();
        let refresh_id = self
            .walletconnect
            .walletconnect_gas_fee
            .refresh_id
            .wrapping_add(1);
        self.walletconnect.walletconnect_gas_fee.refresh_id = refresh_id;
        self.walletconnect.walletconnect_gas_fee.refreshing = true;
        self.walletconnect.walletconnect_gas_fee.quote_error = None;
        let Some(state) = self.walletconnect.walletconnect_fee_state.as_mut() else {
            return;
        };
        let guard = state.begin_quote(refresh_id);
        let payload_fingerprint = state.payload_fingerprint;
        let retry_attempt = state.retry_attempt;
        self.walletconnect.walletconnect_fee_quote_task = Some(cx.spawn(async move |this, cx| {
            let result = quote_walletconnect_fee_with_retry(
                chain_id,
                effective_chain,
                http,
                expiry_timestamp,
                request.rpc_reads.clone(),
                request.request_control.clone(),
            )
            .await;
            let _ = this.update(cx, |root, cx| {
                if !root.walletconnect_fee_completion_current(&request, payload_fingerprint, guard)
                {
                    tracing::debug!(target: LOG_TARGET,
                        chain_id,
                        network_mode = %network_mode,
                        attempt = retry_attempt,
                        "WalletConnect fee quote completion discarded as stale"
                    );
                    return;
                }
                root.walletconnect.walletconnect_gas_fee.refreshing = false;
                match result {
                    Ok(quote) => {
                        root.walletconnect.walletconnect_gas_fee.quote = Some(quote);
                        root.walletconnect.walletconnect_gas_fee.quote_error = None;
                        let simulate_after_quote = root
                            .walletconnect
                            .walletconnect_fee_state
                            .as_ref()
                            .is_some_and(|state| {
                                matches!(state.simulation, WalletConnectSimulation::WaitingForQuote)
                            });
                        root.walletconnect_fee_state_changed_by_editor(cx);
                        if simulate_after_quote {
                            root.simulate_current_walletconnect_transaction(
                                request_key.as_ref(),
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        let editor = &mut root.walletconnect.walletconnect_gas_fee;
                        editor.quote_error = Some(Arc::from(error.as_str()));
                        if let Some(state) = root.walletconnect.walletconnect_fee_state.as_mut()
                            && matches!(state.simulation, WalletConnectSimulation::WaitingForQuote)
                        {
                            state.simulation = WalletConnectSimulation::Failed(Arc::from(error));
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::root::walletconnect) fn retry_walletconnect_fee(
        &mut self,
        request_key: &str,
        cx: &Context<'_, Self>,
    ) {
        let Some(state) = self
            .walletconnect
            .walletconnect_fee_state
            .as_mut()
            .filter(|state| state.request_key.as_ref() == request_key)
        else {
            return;
        };
        let editor = &self.walletconnect.walletconnect_gas_fee;
        let Some(retry) = state.retry(editor) else {
            return;
        };
        state.retry_attempt = state.retry_attempt.saturating_add(1);
        match retry {
            FeeRetry::Simulation => {
                self.simulate_current_walletconnect_transaction(request_key, cx);
            }
            FeeRetry::Quote => self.refresh_walletconnect_gas_fee_quote(Arc::from(request_key), cx),
        }
    }

    pub(in crate::root::walletconnect) fn simulate_current_walletconnect_transaction(
        &mut self,
        request_key: &str,
        cx: &Context<'_, Self>,
    ) {
        if !self.walletconnect_fee_review_active(request_key) {
            return;
        }
        let Some((request, operation)) = self.walletconnect_request_with_operation(request_key)
        else {
            return;
        };
        if !walletconnect_request_fee_eligible(&request.parsed)
            || !request.approval_admitted(current_unix_seconds())
        {
            return;
        }
        let Some(state) = self.walletconnect.walletconnect_fee_state.as_mut() else {
            return;
        };
        if state.request_key.as_ref() != request_key
            || state.gas.operation_raw_gas.is_some()
            || state.simulation_pending()
        {
            return;
        }
        let editor = &self.walletconnect.walletconnect_gas_fee;
        let selection = match editor.selection(cx) {
            Ok(selection) => selection,
            Err(error) => {
                state.simulation = WalletConnectSimulation::Failed(Arc::from(error));
                return;
            }
        };
        let quote = editor
            .quote
            .filter(|_| !editor.refreshing && editor.quote_error.is_none());
        if matches!(selection, PublicActionGasFeeSelection::Auto) && quote.is_none() {
            // Join an active quote without invalidating the guard that will resume this request.
            if !editor.refreshing {
                self.refresh_walletconnect_gas_fee_quote(Arc::from(request_key), cx);
            }
            if self.walletconnect.walletconnect_gas_fee.refreshing
                && let Some(state) = self.walletconnect.walletconnect_fee_state.as_mut()
            {
                state.simulation = WalletConnectSimulation::WaitingForQuote;
            }
            return;
        }
        let Ok(chain_id) = parse_chain_id(&request.item.chain_id) else {
            return;
        };
        let Ok(effective_chain) = self.effective_chain_configs.enabled(chain_id).cloned() else {
            return;
        };
        let estimate_request = match walletconnect_transaction_estimate_request(
            &request,
            effective_chain,
            selection,
        ) {
            Ok(request) => request,
            Err(error) => {
                state.simulation = WalletConnectSimulation::Failed(Arc::from(error));
                return;
            }
        };
        state.review = WalletConnectFeeReview::Unresolved;
        let guard = state.begin_attempt(editor.refresh_id);
        let payload_fingerprint = state.payload_fingerprint;
        let http = self.http.clone();
        let network_mode = http.network_mode();
        let retry_attempt = state.retry_attempt;
        let task = cx.spawn(async move |this, cx| {
            let result = Box::pin(walletconnect_await_before_request_expiry(
                request.timeout_timestamp(),
                async {
                    if !request.is_current() {
                        return Err(WalletConnectSimulationError::Unavailable(Arc::from("Dapp approval is no longer current")));
                    }
                    let simulation = simulate_walletconnect_transaction(estimate_request, quote, &http, &operation, request.rpc_reads.as_ref());
                    if let Some(control) = &request.request_control {
                        tokio::select! {
                            result = simulation => result,
                            () = control.cancelled() => Err(WalletConnectSimulationError::Unavailable(Arc::from("Dapp approval is no longer current"))),
                        }
                    } else { simulation.await }
                },
            ))
            .await
            .unwrap_or_else(|_| {
                Err(WalletConnectSimulationError::Unavailable(
                    Arc::from("WalletConnect request expired before simulation completed"),
                ))
            });
            let _ = this.update(cx, |root, cx| {
                if !root.walletconnect_fee_completion_current(&request, payload_fingerprint, guard) {
                    tracing::debug!(target: LOG_TARGET,
                        chain_id,
                        network_mode = %network_mode,
                        attempt = retry_attempt,
                        "WalletConnect simulation completion discarded as stale"
                    );
                    return;
                }
                let native_usd_micro_rate = root
                    .public_broadcaster_anchor_cache
                    .cached_native_usd_rate(chain_id);
                let Some(state) = root.walletconnect.walletconnect_fee_state.as_mut() else {
                    return;
                };
                let decimals = root.effective_chain_configs.get(chain_id).map_or(18, |chain| chain.native_currency.decimals);
                state.finish_simulation(result, native_usd_micro_rate, decimals);
                cx.notify();
            });
        });
        state.simulation = WalletConnectSimulation::Running { _task: task };
    }
}
