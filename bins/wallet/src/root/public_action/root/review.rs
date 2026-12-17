#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    fn check_public_context(
        &self,
        wallet: &DesktopViewSession,
        chain_id: u64,
    ) -> Result<(), String> {
        if self.last_evm_chain != chain_id
            || self.effective_chain_configs.enabled(chain_id).is_err()
        {
            return Err("The network changed. Review the transaction again.".into());
        }
        self.view_session
            .as_ref()
            .filter(|view| view.is_same_wallet_session(wallet))
            .ok_or("The wallet session changed. Review the transaction again.")?;
        if self.public_action_in_flight() {
            return Err(
                "Another Public transaction has started. Review this transaction again.".into(),
            );
        }
        Ok(())
    }

    fn check_public_signer(
        &self,
        wallet: &DesktopViewSession,
        chain_id: u64,
        uuid: &str,
        address: Address,
        source: PublicAccountSource,
        gateway: bool,
    ) -> Result<(), String> {
        self.check_public_context(wallet, chain_id)?;
        let account = self
            .selected_public_account()
            .ok_or("The selected Public account is unavailable. Review the transaction again.")?;
        let current = (
            account.public_account_uuid.as_str(),
            account.address,
            account.source,
        );
        if current != (uuid, address, source) {
            return Err(
                "The selected Public account changed. Review the transaction again.".into(),
            );
        }
        if !account.is_scoped_to_wallet(wallet.wallet_id()) {
            return Err(
                "The selected Public account is unavailable. Review the transaction again.".into(),
            );
        }
        // Desktop Send and Shield allow spending an inactive account's balance. Extension
        // drafts and executor-derived accounts require an active signer.
        let requires_active = gateway || matches!(source, PublicAccountSource::ExecutorDerived(_));
        if requires_active && account.status != wallet_ops::vault::PublicAccountStatus::Active {
            return Err("This Public account is inactive. Activate it before continuing.".into());
        }
        Ok(())
    }

    pub(in crate::root) fn check_public_send_review(
        &self,
        draft: &PublicSendDraft,
        cx: &App,
    ) -> Result<(), String> {
        self.check_public_signer(
            &draft.view_session,
            draft.chain_id,
            &draft.public_account_uuid,
            draft.public_account_address,
            draft.public_account_source,
            draft.gateway_execution.is_some(),
        )?;
        // The extension's immutable command owns its inputs. No desktop form was populated.
        if draft.gateway_execution.is_some() {
            return Ok(());
        }
        let form = &self.public_form;
        let mode = form.action_mode;
        if form.selected_asset != Some(draft.asset) || !self.send_inputs_match(draft, cx) {
            return Err("The Public transaction changed. Review it again.".into());
        }
        if !self.send_estimate_matches(draft) {
            return Err("The transaction estimate changed. Review it again.".into());
        }
        self.check_public_fee(mode, draft.selected_gas_fee, cx)
    }

    fn send_estimate_matches(&self, draft: &PublicSendDraft) -> bool {
        if matches!(draft.intent, PublicTransactionIntent::Raw { .. }) {
            return draft.advanced_estimate.as_ref().is_some_and(|estimate| {
                self.public_form.advanced_send_estimate.as_ref() == Some(estimate)
            });
        }
        self.public_form_reviewed_gas_limits(self.public_form.action_mode, draft.asset)
            .map(|(_, _, gas)| gas)
            == draft.reviewed_gas_limit
    }

    fn send_inputs_match(&self, draft: &PublicSendDraft, cx: &App) -> bool {
        let form = &self.public_form;
        if matches!(draft.intent, PublicTransactionIntent::Raw { .. }) {
            return form.action_mode == PublicActionMode::Send
                && self
                    .advanced_public_send_intent(draft.asset_decimals, cx)
                    .is_ok_and(|intent| intent == draft.intent);
        }
        if parse_send_amount(
            &form.send_amount_input.read(cx).value(),
            draft.asset_decimals,
        )
        .ok()
            != Some(draft.amount)
        {
            return false;
        }
        match (&draft.intent, form.action_mode) {
            (PublicTransactionIntent::Transfer { recipient, .. }, PublicActionMode::Send) => {
                !form.public_send_kind.is_advanced()
                    && parse_address(&form.send_recipient_input.read(cx).value())
                        == Some(*recipient)
            }
            (PublicTransactionIntent::WrapNative { wrapped, .. }, PublicActionMode::Wrap)
            | (PublicTransactionIntent::UnwrapNative { wrapped, .. }, PublicActionMode::Unwrap) => {
                self.effective_chain_configs
                    .get(draft.chain_id)
                    .and_then(|chain| chain.wrapped_native_token)
                    == Some(*wrapped)
            }
            _ => false,
        }
    }

    pub(in crate::root) fn check_public_shield_review(
        &self,
        draft: &PublicShieldDraft,
        cx: &App,
    ) -> Result<(), String> {
        self.check_public_signer(
            &draft.view_session,
            draft.chain_id,
            &draft.public_account_uuid,
            draft.public_account_address,
            draft.public_account_source,
            draft.gateway_execution.is_some(),
        )?;
        self.check_native_shield_operation(draft)?;
        if draft.gateway_execution.is_some() {
            return Ok(());
        }
        self.check_shield_inputs(draft, cx)?;
        self.check_shield_route(draft, cx)?;
        let selection = match draft.gas_fee_mode {
            PublicActionGasFeeMode::Auto => PublicActionGasFeeSelection::Auto,
            PublicActionGasFeeMode::Custom => draft.gas_fee,
        };
        self.check_public_fee(PublicActionMode::Shield, selection, cx)
    }

    fn check_native_shield_operation(&self, draft: &PublicShieldDraft) -> Result<(), String> {
        if let Some(operation) = draft.native_operation {
            let key = NativeShieldKey {
                wallet_id: self.selected_wallet_id.clone(),
                chain_id: draft.chain_id,
                public_account_uuid: Arc::clone(&draft.public_account_uuid),
                profile: draft.profile,
                amount: draft.amount,
            };
            if self.public_form.native_shield_operation.as_ref() != Some(&(key, operation)) {
                return Err("The native Shield operation changed. Review it again.".into());
            }
        }
        Ok(())
    }

    fn check_shield_inputs(&self, draft: &PublicShieldDraft, cx: &App) -> Result<(), String> {
        let form = &self.public_form;
        let amount = parse_send_amount(
            &form.shield_amount_input.read(cx).value(),
            draft.asset_decimals,
        )
        .ok();
        let inputs = (form.action_mode, form.selected_asset, amount);
        if inputs
            != (
                PublicActionMode::Shield,
                Some(draft.asset),
                Some(draft.amount),
            )
        {
            return Err("The Shield asset or amount changed. Review it again.".into());
        }
        let profile = self.public_shield_profile();
        if (profile, profile.approval_mode(form.shield_approval_mode))
            != (draft.profile, draft.approval_mode)
        {
            return Err("The Shield profile or approval changed. Review it again.".into());
        }
        Ok(())
    }

    fn check_shield_route(&self, draft: &PublicShieldDraft, cx: &App) -> Result<(), String> {
        match (self.native_shield_route(), &draft.native_preparation) {
            (Some(Ok(NativeShieldRoute::Stealth(_))), Some(reviewed)) => {
                if !self
                    .current_native_shield_preparation(cx)
                    .is_some_and(|current| Arc::ptr_eq(&current, reviewed))
                {
                    return Err("The native Shield preparation changed. Review it again.".into());
                }
            }
            (None | Some(Ok(NativeShieldRoute::WrapFallback { .. })), None) => {
                if self.public_form_reviewed_gas_limits(PublicActionMode::Shield, draft.asset)
                    != draft.reviewed_gas_limits
                {
                    return Err("The Shield gas limits changed. Review it again.".into());
                }
            }
            _ => return Err("The Shield route changed. Review it again.".into()),
        }
        Ok(())
    }

    // Submission keeps the draft's caps. A new Auto quote need not match the previous one.
    fn check_public_fee(
        &self,
        mode: PublicActionMode,
        reviewed_fee: PublicActionGasFeeSelection,
        cx: &App,
    ) -> Result<(), String> {
        if self.public_form.gas_fee(mode).selection(cx)? != reviewed_fee {
            return Err("The transaction fee selection changed. Review it again.".into());
        }
        Ok(())
    }
}
