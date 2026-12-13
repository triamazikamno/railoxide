#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    pub(in crate::root) fn set_walletconnect_gas_fee_mode(
        &mut self,
        request_key: &Arc<str>,
        mode: crate::root::gas_fee::Eip1559GasFeeMode,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let owns_dialog = self.walletconnect.request_dialog_open
            && self.walletconnect.request_dialog_key.as_deref() == Some(request_key.as_ref());
        if !owns_dialog {
            return;
        }
        let owns_fee_state = self
            .walletconnect
            .walletconnect_fee_state
            .as_ref()
            .is_some_and(|state| state.request_key.as_ref() == request_key.as_ref());
        if !owns_fee_state {
            return;
        }
        if self.walletconnect.walletconnect_gas_fee.mode == mode {
            return;
        }
        if mode == crate::root::gas_fee::Eip1559GasFeeMode::Custom {
            self.walletconnect
                .walletconnect_gas_fee
                .seed_custom_from_auto_if_empty(window, cx);
        }
        self.walletconnect.walletconnect_gas_fee.mode = mode;
        self.walletconnect.walletconnect_gas_fee.refresh_id = self
            .walletconnect
            .walletconnect_gas_fee
            .refresh_id
            .wrapping_add(1);
        self.walletconnect_fee_state_changed_by_editor(cx);
        cx.notify();
    }

    pub(in crate::root) fn customize_walletconnect_gas_fee_from_auto(
        &mut self,
        request_key: &Arc<str>,
        target: crate::root::gas_fee::Eip1559GasFeeEditTarget,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .walletconnect
            .walletconnect_fee_state
            .as_ref()
            .is_none_or(|state| state.request_key.as_ref() != request_key.as_ref())
        {
            return;
        }
        if !self
            .walletconnect
            .walletconnect_gas_fee
            .overwrite_custom_from_auto(window, cx)
        {
            return;
        }
        self.walletconnect.walletconnect_gas_fee.mode =
            crate::root::gas_fee::Eip1559GasFeeMode::Custom;
        self.walletconnect.walletconnect_gas_fee.refresh_id = self
            .walletconnect
            .walletconnect_gas_fee
            .refresh_id
            .wrapping_add(1);
        let input = match target {
            crate::root::gas_fee::Eip1559GasFeeEditTarget::MaxFee => self
                .walletconnect
                .walletconnect_gas_fee
                .max_fee_input
                .clone(),
            crate::root::gas_fee::Eip1559GasFeeEditTarget::MaxTip => self
                .walletconnect
                .walletconnect_gas_fee
                .max_priority_fee_input
                .clone(),
        };
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.walletconnect_fee_state_changed_by_editor(cx);
        cx.notify();
    }

    pub(in crate::root::walletconnect) fn walletconnect_fee_editor_changed(
        &mut self,
        cx: &Context<'_, Self>,
    ) {
        self.walletconnect.walletconnect_gas_fee.refreshing = false;
        self.walletconnect.walletconnect_gas_fee.refresh_id = self
            .walletconnect
            .walletconnect_gas_fee
            .refresh_id
            .wrapping_add(1);
        self.walletconnect_fee_state_changed_by_editor(cx);
    }

    pub(in crate::root) fn reconcile_walletconnect_fees(
        &mut self,
        route_changes: &[u64],
        cx: &Context<'_, Self>,
    ) {
        let Some(state) = self.walletconnect.walletconnect_fee_state.as_mut() else {
            return;
        };
        let Some(request) = self
            .walletconnect
            .pending_requests
            .get(state.request_key.as_ref())
        else {
            return;
        };
        let current = WalletConnectGas::for_request(request, &self.effective_chain_configs);
        let route_changed = parse_caip2_chain_id(&request.item.chain_id)
            .is_some_and(|id| route_changes.contains(&id));
        if !route_changed && state.gas == current {
            self.refresh_walletconnect_fee_usd_values();
            return;
        }
        state.gas = current;
        // Invalidate outstanding reviews and simulations just as a fee edit would.
        let key = Arc::clone(&state.request_key);
        let editor = &mut self.walletconnect.walletconnect_gas_fee;
        let refresh = route_changed || editor.refreshing;
        if route_changed {
            editor.quote = None;
        }
        self.walletconnect_fee_editor_changed(cx);
        if refresh {
            self.refresh_walletconnect_gas_fee_quote(key, cx);
        }
    }

    pub(in crate::root) fn refresh_walletconnect_fee_usd_values(&mut self) {
        let Some(state) = self.walletconnect.walletconnect_fee_state.as_mut() else {
            return;
        };
        let chain_id = self
            .walletconnect
            .pending_requests
            .get(state.request_key.as_ref())
            .and_then(|request| parse_chain_id(&request.item.chain_id).ok());
        let revalue = |projection: &mut PublicActionFeeProjection| {
            projection.expected_native_usd_micro_value = chain_id.and_then(|id| {
                self.public_broadcaster_anchor_cache
                    .cached_native_usd_micro_value(id, projection.expected_gas_cost)
            });
            projection.maximum_native_usd_micro_value = chain_id.and_then(|id| {
                self.public_broadcaster_anchor_cache
                    .cached_native_usd_micro_value(id, projection.maximum_gas_cost)
            });
        };
        if let WalletConnectFeeReview::Estimated(projection) = &mut state.review {
            revalue(projection);
        }
    }

    pub(super) fn walletconnect_fee_state_changed_by_editor(&mut self, cx: &Context<'_, Self>) {
        self.walletconnect.walletconnect_fee_quote_task = None;
        self.walletconnect.walletconnect_gas_fee.refreshing = false;
        let Some(state) = self.walletconnect.walletconnect_fee_state.as_mut() else {
            return;
        };
        state.invalidate();
        state.editor_generation = self.walletconnect.walletconnect_gas_fee.refresh_id;
        let editor = &mut self.walletconnect.walletconnect_gas_fee;
        editor.error = None;
        editor.quote_error = None;
        let Some(raw_gas) = state.gas.operation_raw_gas else {
            return;
        };
        let Some(request) = self
            .walletconnect
            .pending_requests
            .get(state.request_key.as_ref())
        else {
            return;
        };
        let Ok(chain_id) = parse_chain_id(&request.item.chain_id) else {
            return;
        };
        let Ok(selection) = editor.selection(cx) else {
            return;
        };
        match walletconnect_fee_projection(
            chain_id,
            raw_gas,
            state.gas.buffer,
            editor.quote,
            selection,
            self.public_broadcaster_anchor_cache
                .cached_native_usd_rate(chain_id),
            self.effective_chain_configs
                .get(chain_id)
                .map_or(18, |chain| chain.native_currency.decimals),
        ) {
            Ok((projection, _)) => {
                state.review = WalletConnectFeeReview::Estimated(Box::new(projection));
            }
            Err(error) => editor.quote_error = Some(Arc::from(error)),
        }
    }
}
