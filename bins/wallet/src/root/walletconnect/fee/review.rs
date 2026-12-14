#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    fn walletconnect_fee_state_for_review(
        &self,
        request: &WalletConnectRequestUi,
        fingerprint: B256,
    ) -> Result<&WalletConnectFeeState, String> {
        let gas = WalletConnectGas::for_request(request, &self.effective_chain_configs);
        self.walletconnect
            .walletconnect_fee_state
            .as_ref()
            .filter(|state| state.matches_request(request, fingerprint) && state.gas == gas)
            .ok_or_else(|| "WalletConnect fee review is no longer current.".to_owned())
    }

    pub(in crate::root::walletconnect) fn capture_walletconnect_reviewed_fee(
        &self,
        request: &WalletConnectRequestUi,
        cx: &Context<'_, Self>,
    ) -> Result<WalletConnectReviewedFeeProjection, String> {
        if !request.is_current() {
            return Err("Dapp approval is no longer current".to_owned());
        }
        let payload_fingerprint = walletconnect_request_payload_fingerprint(request)?;
        let selection = self.walletconnect.walletconnect_gas_fee.selection(cx)?;
        let state = self.walletconnect_fee_state_for_review(request, payload_fingerprint)?;
        Ok(WalletConnectReviewedFeeProjection {
            request_key: Arc::from(request.key.as_str()),
            review_token: request.review_token,
            payload_fingerprint,
            editor_generation: state.editor_generation,
            selection,
            review: state.review.authorization_terms(),
        })
    }

    pub(in crate::root::walletconnect) fn validate_walletconnect_reviewed_fee(
        &self,
        request: &WalletConnectRequestUi,
        reviewed: &WalletConnectReviewedFeeProjection,
        cx: &Context<'_, Self>,
    ) -> Result<(), String> {
        if reviewed.request_key.as_ref() != request.key
            || reviewed.review_token != request.review_token
            || !self.walletconnect.request_dialog_open
            || self.walletconnect.request_dialog_key.as_deref() != Some(request.key.as_str())
            || !request.approval_admitted(current_unix_seconds())
        {
            return Err(
                "WalletConnect fee review is stale; review the current request again.".to_owned(),
            );
        }
        let fingerprint = walletconnect_request_payload_fingerprint(request)?;
        if !walletconnect_reviewed_fee_request_context_matches(
            reviewed,
            request.key.as_str(),
            request.review_token,
            fingerprint,
        ) {
            return Err(
                "WalletConnect transaction changed after fee review; review it again.".to_owned(),
            );
        }
        let selection = self.walletconnect.walletconnect_gas_fee.selection(cx)?;
        if !walletconnect_reviewed_fee_editor_is_current(
            reviewed,
            self.walletconnect.walletconnect_gas_fee.refresh_id,
            selection,
        ) {
            return Err(
                "WalletConnect fee selection changed after review; review it again.".to_owned(),
            );
        }
        let state = self.walletconnect_fee_state_for_review(request, fingerprint)?;
        if state.editor_generation != self.walletconnect.walletconnect_gas_fee.refresh_id {
            return Err("WalletConnect fee review is no longer current.".to_owned());
        }
        if state.review.authorization_terms() != reviewed.review {
            return Err(
                "WalletConnect fee estimate or simulation changed after review. Review it again."
                    .to_owned(),
            );
        }
        Ok(())
    }

    pub(in crate::root::walletconnect) fn discard_walletconnect_fee_for_request_replacement(
        &mut self,
    ) {
        self.walletconnect.walletconnect_fee_quote_task = None;
        self.walletconnect.walletconnect_fee_state = None;
        self.walletconnect.walletconnect_gas_fee.refresh_id = self
            .walletconnect
            .walletconnect_gas_fee
            .refresh_id
            .wrapping_add(1);
        self.walletconnect.walletconnect_gas_fee.quote = None;
        self.walletconnect.walletconnect_gas_fee.refreshing = false;
        self.walletconnect.walletconnect_gas_fee.quote_error = None;
        self.walletconnect.walletconnect_fee_request_generation = self
            .walletconnect
            .walletconnect_fee_request_generation
            .wrapping_add(1);
    }

    pub(in crate::root::walletconnect) fn attach_walletconnect_fee_state(
        &mut self,
        request_key: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(request) = self
            .walletconnect
            .pending_requests
            .get(request_key)
            .cloned()
        else {
            self.discard_walletconnect_fee_state(window, cx);
            return;
        };
        if !walletconnect_request_fee_eligible(&request.parsed) {
            self.discard_walletconnect_fee_state(window, cx);
            return;
        }
        let Ok(payload_fingerprint) = walletconnect_request_payload_fingerprint(&request) else {
            self.discard_walletconnect_fee_state(window, cx);
            return;
        };
        let chain_id = parse_chain_id(&request.item.chain_id).ok();
        // The debug fixture uses a canned quote and never activates its chain.
        #[cfg(debug_assertions)]
        let chain_id = chain_id
            .filter(|_| !crate::root::walletconnect::ui_fixture::is_fixture_request(&request));
        if let Some(chain_id) = chain_id {
            self.activate_chain_background(chain_id);
        }
        if self
            .walletconnect
            .walletconnect_fee_state
            .as_ref()
            .is_some_and(|state| state.matches_request(&request, payload_fingerprint))
        {
            return;
        }

        self.walletconnect_fee_lifecycle_reset(window, cx);
        self.walletconnect.walletconnect_fee_request_generation = self
            .walletconnect
            .walletconnect_fee_request_generation
            .wrapping_add(1);
        let request_generation = self.walletconnect.walletconnect_fee_request_generation;
        let request_key_arc = Arc::<str>::from(request_key);
        let editor_generation = self.walletconnect.walletconnect_gas_fee.refresh_id;
        self.walletconnect.walletconnect_fee_state = Some(WalletConnectFeeState::new(
            &request,
            payload_fingerprint,
            WalletConnectGas::for_request(&request, &self.effective_chain_configs),
            request_generation,
            editor_generation,
        ));
        self.refresh_walletconnect_gas_fee_quote(request_key_arc, cx);
    }

    /// Debug UI fixture: apply the canned request's fixed quote as a successful refresh does,
    /// without asking the network.
    #[cfg(debug_assertions)]
    pub(super) fn install_ui_fixture_walletconnect_fee(&mut self, cx: &Context<'_, Self>) {
        let gas_fee = &mut self.walletconnect.walletconnect_gas_fee;
        gas_fee.refresh_id = gas_fee.refresh_id.wrapping_add(1);
        gas_fee.quote = Some(crate::root::walletconnect::ui_fixture::FEE_QUOTE);
        gas_fee.quote_error = None;
        self.walletconnect_fee_state_changed_by_editor(cx);
    }

    pub(in crate::root::walletconnect) fn discard_walletconnect_fee_state(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.walletconnect_fee_lifecycle_reset(window, cx);
        self.walletconnect.walletconnect_fee_state = None;
        self.walletconnect.walletconnect_fee_request_generation = self
            .walletconnect
            .walletconnect_fee_request_generation
            .wrapping_add(1);
    }

    fn walletconnect_fee_lifecycle_reset(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.walletconnect.walletconnect_fee_quote_task = None;
        self.walletconnect
            .walletconnect_gas_fee
            .reset_for_request(window, cx);
        if let Some(state) = self.walletconnect.walletconnect_fee_state.as_mut() {
            state.invalidate();
        }
    }
}
