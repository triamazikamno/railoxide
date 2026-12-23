#[allow(clippy::wildcard_imports)]
use super::*;

pub(super) struct AuthorizedSpend {
    pub(super) authorization: DesktopPrivateSpendAuthorization,
    pub(super) destination: Option<DesktopPrivateSpendAuthorization>,
    pub(super) software: Option<DesktopPrivateSpendAuthorization>,
    pub(super) passphrase: Option<Zeroizing<String>>,
}
impl AuthorizedSpend {
    fn gas_password(
        software: Option<DesktopPrivateSpendAuthorization>,
    ) -> Option<Zeroizing<String>> {
        match software {
            Some(
                DesktopPrivateSpendAuthorization::VaultPassword(password)
                | DesktopPrivateSpendAuthorization::ProtectedSoftwareSeed { password, .. },
            ) => Some(password),
            _ => None,
        }
    }

    pub(super) const fn new(authorization: DesktopPrivateSpendAuthorization) -> Self {
        Self {
            authorization,
            destination: None,
            software: None,
            passphrase: None,
        }
    }
}
impl WalletRoot {
    pub(in crate::root) fn continue_authorized_spend(
        &mut self,
        intent: SpendAuthorizationIntent,
        authorization: DesktopPrivateSpendAuthorization,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.dispatch_spend(intent, AuthorizedSpend::new(authorization), window, cx);
    }

    pub(super) fn dispatch_spend(
        &mut self,
        intent: SpendAuthorizationIntent,
        approved: AuthorizedSpend,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match intent {
            SpendAuthorizationIntent::StealthAccounts(view, command) => {
                // The panel reads WalletRoot to validate its session. Release this update first.
                window.defer(cx, move |window, cx| {
                    view.update(cx, |view, cx| {
                        view.continue_authorized(command, approved.authorization, window, cx);
                    });
                });
            }
            SpendAuthorizationIntent::PrivateSwap(view, command) => {
                // The swap view reads WalletRoot to validate its session. Release this update first.
                window.defer(cx, move |window, cx| {
                    view.update(cx, |view, cx| {
                        view.continue_authorized(
                            &command,
                            approved.authorization,
                            approved.destination,
                            window,
                            cx,
                        );
                    });
                });
            }
            SpendAuthorizationIntent::PublicSwap(view, command) => {
                self.continue_public_swap(view, command, approved, window, cx);
            }
            SpendAuthorizationIntent::PrepareExecutorUnshield(key, approval, execution) => {
                self.prepare_executor_unshield_review(
                    key,
                    approval,
                    approved.authorization,
                    window,
                    cx,
                );
                if !self
                    .unshield_forms
                    .get(&key)
                    .is_some_and(|form| form.generating)
                    && let Some(execution) = execution
                {
                    self.reject_gateway_private_authorization(&execution, cx);
                }
            }
            SpendAuthorizationIntent::ExecutorUnshield(key, review, execution) => {
                let current = self.unshield_spend_draft(key, cx);
                if current.as_ref().is_some_and(|draft| review.matches(draft)) {
                    self.generate_unshield_calldata_authorized(
                        key,
                        approved.authorization,
                        None,
                        None,
                        window,
                        cx,
                    );
                } else {
                    self.set_unshield_form_error(
                        key,
                        "The prepared action changed. Refresh and review it again.",
                        cx,
                    );
                }
                if let Some(execution) = execution {
                    self.reject_gateway_private_authorization(&execution, cx);
                }
            }
            SpendAuthorizationIntent::PrivateSend(
                key,
                authorization_limit,
                execution,
                _,
                fee_review,
                shown_gas_fee,
            ) => {
                self.generate_send_calldata_authorized_with_gas_password(
                    key,
                    approved.authorization,
                    AuthorizedSpend::gas_password(approved.software),
                    authorization_limit.as_ref(),
                    fee_review.as_deref(),
                    shown_gas_fee,
                    window,
                    cx,
                );
                if let Some(execution) = execution {
                    self.reject_gateway_private_authorization(&execution, cx);
                }
            }
            SpendAuthorizationIntent::PrivateUnshield(
                key,
                authorization_limit,
                execution,
                _,
                fee_review,
                shown_gas_fee,
            ) => {
                self.generate_unshield_calldata_authorized_with_gas_password(
                    key,
                    approved.authorization,
                    AuthorizedSpend::gas_password(approved.software),
                    authorization_limit.as_ref(),
                    fee_review.as_deref(),
                    shown_gas_fee,
                    window,
                    cx,
                );
                if let Some(execution) = execution {
                    self.reject_gateway_private_authorization(&execution, cx);
                }
            }
            SpendAuthorizationIntent::BlockedShieldRefund(utxo_id) => {
                self.submit_blocked_shield_refund_authorized(
                    utxo_id,
                    approved.authorization,
                    AuthorizedSpend::gas_password(approved.software),
                    window,
                    cx,
                );
            }
            SpendAuthorizationIntent::PublicSend(draft) => {
                let execution = draft.gateway_execution.clone();
                self.submit_public_send_authorized(*draft, approved.authorization, window, cx);
                if let Some(execution) = execution
                    && execution.generation().is_none()
                    && execution.snapshot().status
                        == wallet_ops::gateway::GatewayDraftStatus::Attention
                {
                    execution.cancel_authorization();
                }
            }
            SpendAuthorizationIntent::PublicShield(draft) => {
                let execution = draft.gateway_execution.clone();
                self.submit_public_shield_authorized(*draft, approved.authorization, window, cx);
                if let Some(execution) = execution
                    && execution.generation().is_none()
                    && execution.snapshot().status
                        == wallet_ops::gateway::GatewayDraftStatus::Attention
                {
                    execution.cancel_authorization();
                }
            }
            SpendAuthorizationIntent::TronSend(intent) => {
                self.submit_tron_send_authorized(*intent, approved.authorization, window, cx);
            }
            SpendAuthorizationIntent::Governance(draft) => {
                self.revalidate_governance_authorized(&draft, approved.authorization, window, cx);
            }
            SpendAuthorizationIntent::WalletConnectRequest {
                request_key,
                review_token,
                reviewed_fee,
            } => {
                self.submit_walletconnect_request_authorized(
                    &request_key,
                    review_token,
                    reviewed_fee,
                    approved.authorization,
                    window,
                    cx,
                );
            }
        }
    }
}
