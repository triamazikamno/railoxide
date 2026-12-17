#[allow(clippy::wildcard_imports)]
use super::*;
use crate::root::private_swap::PrivateSwapsView;
use gpui_component::{WindowExt as _, notification::Notification};

impl WalletRoot {
    /// Before a review opens, the initiating UI still owns any refusal. Keep this
    /// exhaustive alongside `dispatch_spend` so new intents must choose both paths.
    pub(super) fn reject_spend(
        &mut self,
        intent: &SpendAuthorizationIntent,
        reason: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(execution) = intent.gateway_execution() {
            // Only the desktop sees the detailed reason. The extension gets the
            // existing draft result and any safe fee feedback.
            if self.gateway_review_current(execution) {
                window.push_notification(Notification::error(reason), cx);
            }
            self.invalidate_spend_authorization(intent, cx);
            return;
        }
        self.reject_desktop_spend(intent, reason, window, cx);
    }

    fn reject_desktop_spend(
        &mut self,
        intent: &SpendAuthorizationIntent,
        reason: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match intent {
            SpendAuthorizationIntent::StealthAccounts(view, command) => {
                let view = view.clone();
                let command = command.clone();
                window.defer(cx, move |window, cx| {
                    view.update(cx, |view, cx| {
                        view.reject_authorization(&command, reason, window, cx);
                    });
                });
            }
            SpendAuthorizationIntent::PrivateSwap(view, command) => {
                let view = view.clone();
                let command = command.clone();
                cx.defer(move |cx| {
                    view.update(cx, |view, cx| {
                        view.reject_authorization(&command, reason, cx);
                    });
                });
            }
            SpendAuthorizationIntent::PublicSwap(view, command) => {
                PrivateSwapsView::defer_public_authorization_cancel(
                    view,
                    command,
                    Some(reason),
                    cx,
                );
            }
            SpendAuthorizationIntent::PrivateSend(..)
            | SpendAuthorizationIntent::PrivateUnshield(..)
            | SpendAuthorizationIntent::PrepareExecutorUnshield(..)
            | SpendAuthorizationIntent::ExecutorUnshield(..) => {
                self.set_private_review_error(intent, reason, cx);
            }
            SpendAuthorizationIntent::BlockedShieldRefund(id) => {
                self.reject_blocked_shield_refund(*id, reason, window, cx);
            }
            SpendAuthorizationIntent::PublicSend(_) => {
                self.public_form.send_error = Some(reason.into());
                cx.notify();
            }
            SpendAuthorizationIntent::PublicShield(_) => {
                self.public_form.shield_error = Some(reason.into());
                cx.notify();
            }
            SpendAuthorizationIntent::TronSend(send) => {
                self.reject_tron_send_review(send, reason, cx);
            }
            SpendAuthorizationIntent::Governance(draft) => {
                // Governance closes its action dialog before requesting approval.
                if self.close_governance_authorization(draft, cx) {
                    window.push_notification(Notification::error(reason), cx);
                }
            }
            SpendAuthorizationIntent::WalletConnectRequest {
                request_key,
                review_token,
                ..
            } => self.reject_walletconnect_spend(request_key, *review_token, reason, cx),
        }
    }
}
