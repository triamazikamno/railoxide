//! Wallet and chain binding for paired browser drafts.
use super::{
    Arc, DesktopViewSession, DraftRecord, GatewayDraftInput, GatewayDraftKind, GatewayDraftPayload,
    PublicAccountMetadata, WalletRoot,
};

impl WalletRoot {
    pub(super) fn gateway_draft_allowed(&self, input: &GatewayDraftPayload) -> bool {
        match input {
            GatewayDraftPayload::Public(input) if input.kind == GatewayDraftKind::Send => true,
            GatewayDraftPayload::Public(input) => {
                self.gateway_private_actions_available() && input.chain_id == self.last_evm_chain
            }
            GatewayDraftPayload::Private(input) => {
                self.gateway_private_actions_available()
                    && input.chain_id == self.last_evm_chain
                    && self.selected_wallet_id.as_deref() == Some(input.wallet.as_str())
            }
        }
    }

    pub(super) fn gateway_draft_account(
        &self,
        input: &GatewayDraftInput,
    ) -> Result<(Arc<DesktopViewSession>, PublicAccountMetadata), String> {
        let wallet = match input.kind {
            GatewayDraftKind::Send => self
                .view_session
                .as_ref()
                .ok_or("Unlock the desktop wallet")?,
            GatewayDraftKind::Shield => self.shield_session_on_chain(Some(input.chain_id))?,
        };
        if self.last_evm_chain != input.chain_id
            || self.public_form.selected_account_uuid.as_deref() != Some(input.account.as_str())
        {
            return Err("Account or network changed. Open a new draft.".into());
        }
        let account = self
            .public_accounts
            .iter()
            .find(|account| {
                account.public_account_uuid == input.account
                    && account.is_active_for_wallet(wallet.wallet_id())
                    && account.is_available_on_chain(input.chain_id)
            })
            .cloned()
            .ok_or("This public account is unavailable")?;
        Ok((wallet.clone(), account))
    }
}

impl DraftRecord {
    pub(super) fn matches_session(
        &self,
        wallet: &Arc<DesktopViewSession>,
        generation: u64,
    ) -> bool {
        self.wallet_generation == generation && Arc::ptr_eq(wallet, &self.wallet)
    }

    pub(super) fn matches_wallet(&self, root: &WalletRoot) -> bool {
        root.view_session
            .as_ref()
            .is_some_and(|wallet| self.matches_session(wallet, root.active_wallet_generation))
    }

    pub(super) fn accepts_action(&self, root: &WalletRoot) -> bool {
        self.matches_wallet(root) && root.gateway_draft_allowed(&self.view.input)
    }
}
