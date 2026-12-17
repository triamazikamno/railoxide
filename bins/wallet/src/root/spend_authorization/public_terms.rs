use gpui::{App, Context};

use super::{SpendAuthorizationIntent, WalletRoot};
use crate::root::public_account::TronSendIntent;

impl SpendAuthorizationIntent {
    pub(super) fn check_public_terms(&self, root: &WalletRoot, cx: &App) -> Result<(), String> {
        match self {
            Self::PublicSend(draft) => root.check_public_send_review(draft, cx),
            Self::PublicShield(draft) => root.check_public_shield_review(draft, cx),
            Self::TronSend(intent) => root.check_tron_send_review(intent),
            Self::Governance(draft) => {
                if !root.governance_authorization_identity_matches(draft)
                    || !root
                        .view_session
                        .as_ref()
                        .is_some_and(|view| view.is_same_wallet_session(&draft.view_session))
                {
                    return Err("The Governance action or signer changed. Review it again.".into());
                }
                Ok(())
            }
            Self::WalletConnectRequest {
                request_key,
                review_token,
                reviewed_fee,
            } => root.check_walletconnect_spend_review(
                request_key,
                *review_token,
                reviewed_fee.as_ref(),
                cx,
            ),
            _ => Ok(()),
        }
    }
}

impl WalletRoot {
    fn check_tron_send_review(&self, intent: &TronSendIntent) -> Result<(), String> {
        if !self.tron_selected() {
            return Err("The network changed. Review the Tron send again.".into());
        }
        let account = self
            .tron_public
            .accounts
            .iter()
            .find(|account| account.tron_account_uuid == intent.account_uuid.as_ref())
            .ok_or("The Tron account is unavailable. Review the send again.")?;
        let in_scope = self
            .selected_wallet_id
            .as_ref()
            .is_some_and(|id| account.scope.includes_wallet(id));
        if !in_scope
            || (account.address, account.source) != (intent.review.transfer.sender, intent.source)
        {
            return Err("The Tron account changed. Review the send again.".into());
        }
        // Edits invalidate the form's review. A fee increase installs its new review before
        // asking for fresh authorization.
        if self.public_action_in_flight() || !self.tron_review_current(intent) {
            return Err("The Tron send changed. Review it again.".into());
        }
        Ok(())
    }

    pub(super) fn reject_tron_send_review(
        &mut self,
        intent: &TronSendIntent,
        reason: String,
        cx: &mut Context<'_, Self>,
    ) {
        if self.tron_review_current(intent)
            && let Some(form) = self.tron_public.send.form.as_mut()
        {
            form.error = Some(reason.into());
            cx.notify();
        }
    }

    fn tron_review_current(&self, intent: &TronSendIntent) -> bool {
        self.tron_public.send.form.as_ref().is_some_and(|form| {
            form.account_uuid == intent.account_uuid && form.review == Some(intent.review)
        })
    }
}
