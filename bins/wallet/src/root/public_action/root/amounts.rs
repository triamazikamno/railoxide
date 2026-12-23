#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    pub(in crate::root) fn set_public_action_amount_to_max(
        &mut self,
        mode: PublicActionMode,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.public_max_balance_entry() else {
            return;
        };
        let Some(amount) = entry.amount.amount() else {
            return;
        };
        let decimals = entry.asset.decimals;
        if entry.asset.id != PublicAssetId::Native {
            self.set_public_action_amount_input(mode, amount, decimals, window, cx);
            self.set_public_action_error(mode, None);
            cx.notify();
            return;
        }
        if self.native_shield_stealth_applies(mode) {
            self.set_native_shield_amount_to_max(amount, decimals, window, cx);
            return;
        }

        let chain_id = self.last_evm_chain;
        let symbol = entry.asset.symbol;
        let http = self.http.clone();
        // Outside the stealth route a native shield wraps; reserve its approval too.
        let steps = public_action_progress_steps_for_source(
            mode,
            PublicAssetId::Native,
            PublicAccountSource::Derived,
            true,
        );
        let profile = if mode == PublicActionMode::Shield && self.mimic_railway_shield_effective() {
            PublicShieldTransactionProfile::Railway
        } else {
            PublicShieldTransactionProfile::Railoxide
        };
        let Ok(effective_chain) = self.effective_chain_configs.enabled(chain_id).cloned() else {
            return;
        };
        let gas_fee = match self.public_max_fee(mode, cx) {
            Ok(PublicMaxFee::Wrap(selection)) => selection,
            Ok(PublicMaxFee::Stealth { .. }) => return,
            Err(error) => {
                self.set_public_action_error(mode, Some(Arc::from(error)));
                cx.notify();
                return;
            }
        };
        let join = self.runtime.spawn(async move {
            estimate_public_native_action_gas_reserve_with_profile_and_ceiling(
                chain_id,
                &steps,
                profile,
                &effective_chain,
                gas_fee,
                &http,
                None,
            )
            .await
        });
        self.set_public_action_error(mode, None);
        self.await_public_max(join, None, window, cx, move |root, result, window, cx| {
            let Some(result) = result else {
                return;
            };
            match result {
                Ok(Ok(reserve)) => match public_action_max_amount_after_reserve(amount, reserve) {
                    Some(max_amount) => {
                        root.set_public_action_amount_input(mode, max_amount, decimals, window, cx);
                        root.set_public_action_error(mode, None);
                    }
                    None => root.set_public_action_error(
                        mode,
                        Some(Arc::from(format!(
                            "Not enough {symbol} balance after estimated gas"
                        ))),
                    ),
                },
                Ok(Err(error)) => root.set_public_action_error(
                    mode,
                    Some(Arc::from(format!(
                        "Could not estimate gas reserve for Max: {}",
                        format_report_chain(&error)
                    ))),
                ),
                Err(error) => root.set_public_action_error(
                    mode,
                    Some(Arc::from(format!(
                        "Could not estimate gas reserve for Max: {error}"
                    ))),
                ),
            }
        });
    }

    /// The fee a native Max for `mode` is requested with.
    pub(in crate::root) fn public_max_fee(
        &self,
        mode: PublicActionMode,
        cx: &App,
    ) -> Result<PublicMaxFee, String> {
        if !self.native_shield_stealth_applies(mode) {
            return Ok(PublicMaxFee::Wrap(
                self.public_form.gas_fee(mode).selection(cx)?,
            ));
        }
        match self.public_action_authorized_gas_fee_selection(
            mode,
            self.public_shield_profile(),
            PublicAssetId::Native,
            cx,
        )? {
            PublicActionGasFeeSelection::Custom {
                max_fee_per_gas, ..
            } => Ok(PublicMaxFee::Stealth { max_fee_per_gas }),
            PublicActionGasFeeSelection::Auto => Err("Wait for the gas fee quote".to_string()),
        }
    }

    /// The inputs a native Max started now would be bound to.
    fn public_max_key(&self, cx: &App) -> Option<PublicMaxKey> {
        if self.public_form.selected_asset != Some(PublicAssetId::Native) {
            return None;
        }
        let mode = self.public_form.action_mode;
        Some(PublicMaxKey {
            wallet_id: self.selected_wallet_id.clone(),
            chain_id: self.last_evm_chain,
            mode,
            public_account_uuid: self.public_form.selected_account_uuid.clone()?,
            profile: self.public_action_quote_route(mode).1,
            fee: self.public_max_fee(mode, cx).ok()?,
            balance: self.public_max_balance_entry()?.amount.amount()?,
        })
    }

    /// The balance Max may offer: none while it includes a payout no read has confirmed.
    pub(in crate::root) fn public_max_balance_entry(&self) -> Option<PublicBalanceEntry> {
        self.selected_public_balance_entry()
            .filter(|_| !self.selected_public_account_predicted())
    }

    /// The Max button spins only while its request's result would still apply.
    pub(in crate::root) fn public_max_spinning(&self, cx: &App) -> bool {
        let form = &self.public_form;
        form.max_key.is_some()
            && form.max_key == self.public_max_key(cx)
            && form
                .max_preparation
                .is_none_or(|generation| generation == form.native_shield_preparation.generation)
    }

    /// Awaits a native Max estimate with the Max button spinning, then hands its result to
    /// `finish`, or `None` when it no longer applies: its inputs changed, its stealth
    /// `preparation` generation moved, or a newer Max started.
    pub(in crate::root) fn await_public_max<T: 'static>(
        &mut self,
        join: tokio::task::JoinHandle<T>,
        preparation: Option<u64>,
        window: &Window,
        cx: &mut Context<'_, Self>,
        finish: impl FnOnce(
            &mut Self,
            Option<Result<T, tokio::task::JoinError>>,
            &mut Window,
            &mut Context<'_, Self>,
        ) + 'static,
    ) {
        self.public_form.max_generation = self.public_form.max_generation.wrapping_add(1);
        let generation = self.public_form.max_generation;
        self.public_form.max_preparation = preparation;
        self.public_form.max_key = self.public_max_key(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = join.await;
            let _ = this.update_in(cx, |root, window, cx| {
                let latest = root.public_form.max_generation == generation;
                let current = latest && root.public_max_spinning(cx);
                if latest {
                    root.public_form.max_key = None;
                }
                finish(root, current.then_some(result), window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::root) fn set_public_action_amount_input(
        &self,
        mode: PublicActionMode,
        amount: U256,
        decimals: u8,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let value = format_send_amount_input(amount, Some(decimals));
        let input = match mode {
            PublicActionMode::Shield => &self.public_form.shield_amount_input,
            PublicActionMode::Send | PublicActionMode::Wrap | PublicActionMode::Unwrap => {
                &self.public_form.send_amount_input
            }
        };
        input.update(cx, |input, cx| input.set_value(value, window, cx));
    }

    pub(in crate::root) fn set_public_action_error(
        &mut self,
        mode: PublicActionMode,
        message: Option<Arc<str>>,
    ) {
        match mode {
            PublicActionMode::Shield => self.public_form.shield_error = message,
            PublicActionMode::Send | PublicActionMode::Wrap | PublicActionMode::Unwrap => {
                self.public_form.send_error = message;
            }
        }
    }
}
