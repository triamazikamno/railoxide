#[allow(clippy::wildcard_imports)]
use super::*;
use crate::root::DeliveryFormKind;
use crate::root::private_action::SponsoredApproval;

impl WalletRoot {
    pub(in crate::root) fn request_spend_authorization(
        &mut self,
        intent: SpendAuthorizationIntent,
        summary: SpendAuthorizationSummary,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let summary = if self.selected_wallet_source().is_hardware_derived()
            && intent.hardware_executor_action(self).is_some()
        {
            summary.requiring_explicit_review()
        } else {
            summary
        };
        let summary = if intent.gateway_execution().is_some()
            || matches!(
                &intent,
                SpendAuthorizationIntent::PublicSwap(..)
                    | SpendAuthorizationIntent::PublicSwapSource { .. }
            ) {
            summary.requiring_explicit_review()
        } else {
            summary
        };
        if self.selected_wallet_source().is_hardware_derived()
            && (intent.uses_private_wallet() || intent.hardware_executor_action(self).is_some())
        {
            intent.private_attention(
                "Approve on your hardware wallet",
                "Use the desktop app to approve this private spend on your device.",
            );
            self.clear_spend_authorization(cx);
            let Ok(payer) = self.hardware_spend_gas_payer(&intent, cx) else {
                return;
            };
            if let Some(payer) = payer {
                self.open_spend_authorization_dialog(
                    SpendAuthorizationIntent::ExecutorGasPassword {
                        intent: Box::new(intent),
                        summary: Box::new(summary.clone()),
                        payer,
                    },
                    summary.requiring_explicit_review(),
                    window,
                    cx,
                );
                return;
            }
            self.open_hardware_spend_authorization_dialog(
                HardwareSpendAuthorizationCompletion::Continue(intent),
                summary,
                window,
                cx,
            );
            return;
        }
        if spend_authorization_can_use_cached_password(&summary)
            && let Some(password) = self.valid_spend_authorization_password(cx)
        {
            match self.desktop_spend_authorization(password) {
                Ok(authorization) => {
                    if !intent.approve_gateway_review(self) {
                        return;
                    }
                    self.continue_authorized_spend(intent, authorization, window, cx);
                }
                Err(message) => self.set_vault_error(message, cx),
            }
            return;
        }

        intent.private_attention(
            "Authorize in the desktop app",
            "Enter your vault password in the desktop app to continue.",
        );
        self.open_spend_authorization_dialog(intent, summary, window, cx);
    }

    /// The software or imported payer that signs a hardware spend's outer transaction, if it
    /// has one. `Err` stops the request, with any error shown on its form.
    fn hardware_spend_gas_payer(
        &mut self,
        intent: &SpendAuthorizationIntent,
        cx: &mut Context<'_, Self>,
    ) -> Result<Option<String>, ()> {
        if let SpendAuthorizationIntent::PublicShield(draft) = intent
            && draft.native_operation.is_some()
        {
            // A stealth-route native shield's payer sends the stealth account's execution,
            // as a gas payer does. The draft admits only a software or imported payer here.
            return Ok(Some(draft.public_account_uuid.to_string()));
        }
        // An executor-route sponsorship signs from its form's payer, as an executor
        // Unshield does.
        let (kind, key) = match intent {
            SpendAuthorizationIntent::PrepareExecutorUnshield(key, ..)
            | SpendAuthorizationIntent::ExecutorUnshield(key, ..)
            | SpendAuthorizationIntent::PrivateUnshield(
                key,
                Some(SponsoredApproval {
                    executor_operation: Some(_),
                    ..
                }),
                ..,
            ) => (DeliveryFormKind::Unshield, *key),
            SpendAuthorizationIntent::PrivateSend(
                key,
                Some(SponsoredApproval {
                    executor_operation: Some(_),
                    ..
                }),
                ..,
            ) => (DeliveryFormKind::Send, *key),
            _ => return Ok(None),
        };
        let draft = match kind {
            DeliveryFormKind::Send => self.send_spend_draft(key, cx).map(|draft| {
                (
                    draft.delivery_mode,
                    draft.self_broadcast_public_account_uuid,
                )
            }),
            DeliveryFormKind::Unshield => self.unshield_spend_draft(key, cx).map(|draft| {
                (
                    draft.delivery_mode,
                    draft.self_broadcast_public_account_uuid,
                )
            }),
        };
        let Some((DeliveryMode::SelfBroadcast, uuid)) = draft else {
            return Ok(None);
        };
        let Some(payer) = self.selected_self_broadcast_gas_payer_account(uuid.as_deref()) else {
            return Err(());
        };
        if !matches!(
            payer.source,
            PublicAccountSource::Derived | PublicAccountSource::Imported
        ) {
            let message = "Select a software or imported gas payer, or a broadcaster, for this executor action.";
            match kind {
                DeliveryFormKind::Send => self.set_send_form_error(key, message, cx),
                DeliveryFormKind::Unshield => self.set_unshield_form_error(key, message, cx),
            }
            return Err(());
        }
        Ok(Some(payer.public_account_uuid.clone()))
    }
}
