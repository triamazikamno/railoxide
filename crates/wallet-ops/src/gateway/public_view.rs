//! Privileged frontend operations reuse the provider's permission and document owners.
use super::{
    DappProvider, GatewayError, GatewayProviderOutcome, GatewayServerMessage, Instant, PeerId,
    Value,
};
use crate::gateway::{
    GatewayDraftCommand, GatewayDraftKind, GatewayDraftPayload, GatewayPrivateCommand,
    GatewayPublicCommand,
};

impl DappProvider {
    pub(in crate::gateway) fn attach_ui_peer(&mut self, session: u64, peer: PeerId) {
        self.ui_peers.insert(session, peer);
        self.push_ui(session);
    }

    pub(in crate::gateway) fn public_command(
        &mut self,
        session: u64,
        peer: PeerId,
        generation: u64,
        command: GatewayPublicCommand,
    ) -> Option<GatewayPublicCommand> {
        if generation != self.generation
            || self.wallet.view.is_none()
            || !self.authority.borrow().same_authority(&self.wallet)
        {
            return None;
        }
        self.ui_errors.remove(&session);
        let result = match &command {
            GatewayPublicCommand::SelectAccount {
                public_account_uuid,
            } => {
                if self.wallet.public_accounts.iter().any(|account| {
                    account.public_account_uuid == *public_account_uuid
                        && account.is_active_for_wallet(
                            self.wallet.view.as_ref().expect("unlocked").wallet_id(),
                        )
                }) {
                    return Some(command);
                }
                Err(GatewayError::Unavailable)
            }
            GatewayPublicCommand::SelectChain { chain_id } => {
                if self.wallet.chain_ids.contains(chain_id) {
                    return Some(command);
                }
                Err(GatewayError::Unavailable)
            }
            GatewayPublicCommand::Draft { command: draft } => {
                return self.accept_draft(session, peer, draft).then_some(command);
            }
            GatewayPublicCommand::RefreshBalances { .. } => {
                return Some(command);
            }
            GatewayPublicCommand::RevokePermission { permission_id }
            | GatewayPublicCommand::ReissuePermission { permission_id, .. } => {
                self.edit_peer_permission(peer, permission_id, &command)
            }
            GatewayPublicCommand::ConnectTab { document } => {
                let peer_id = alloy::hex::encode(peer.to_bytes());
                if self
                    .documents
                    .get(&(session, document.clone()))
                    .is_some_and(|doc| doc.origin.paired_peer_id() == Some(peer_id.as_str()))
                {
                    self.connect_tab(session, document)
                } else {
                    Err(GatewayError::Unavailable)
                }
            }
        };
        if result.is_err() {
            self.ui_errors.insert(
                session,
                "Could not update site access. Refresh and try again.".to_owned(),
            );
        }
        self.push_pending_ui();
        self.push_ui(session);
        None
    }

    fn accept_draft(&mut self, session: u64, peer: PeerId, draft: &GatewayDraftCommand) -> bool {
        let self_broadcast = match draft {
            GatewayDraftCommand::Create { input, .. }
            | GatewayDraftCommand::Update { input, .. } => {
                if input
                    .public()
                    .is_some_and(|input| input.kind == GatewayDraftKind::Send)
                {
                    return true;
                }
                if let Some(view) = &self.wallet.view
                    && let Err(error) = view.require_spending_wallet()
                {
                    let reason = match input {
                        GatewayDraftPayload::Public(_) => {
                            railgun_ui::VIEW_ONLY_SHIELD_UNAVAILABLE.to_owned()
                        }
                        GatewayDraftPayload::Private(_) => error.to_string(),
                    };
                    self.ui_errors.insert(session, reason);
                    self.push_ui(session);
                    return false;
                }
                matches!(input, GatewayDraftPayload::Private(input) if input.delivery.broadcaster().is_none())
            }
            GatewayDraftCommand::PrivateControl { .. }
            | GatewayDraftCommand::PrivatePicker { .. } => false,
            // Submission uses the desktop's wallet-bound draft, not client-supplied inputs.
            _ => return true,
        };
        let authority = self.authority.borrow();
        self.wallet.private_actions_supported
            && authority.private_actions_supported
            && self.ui_peers.get(&session) == Some(&peer)
            && (!self_broadcast
                || self.wallet.private_self_broadcast_supported
                    && authority.private_self_broadcast_supported)
    }

    /// Connects the popup's tab. The request has no page to receive its response, so a failure
    /// `request` queued for it becomes the popup's error.
    fn connect_tab(&mut self, session: u64, document: &str) -> Result<(), GatewayError> {
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|_| GatewayError::Unavailable)?;
        let request_id = format!("ui-{}", alloy::hex::encode(id));
        self.request(
            session,
            document.to_owned(),
            request_id.clone(),
            "eth_requestAccounts",
            serde_json::json!([]),
            Instant::now(),
        )?;
        let Some(code) =
            self.outbox
                .iter()
                .rev()
                .find_map(|(owner, delivery)| match &delivery.message {
                    GatewayServerMessage::ProviderResponse {
                        request_id: queued,
                        outcome: GatewayProviderOutcome::Failure { error },
                        ..
                    } if *owner == session && *queued == request_id => {
                        Some(error.expose_value().get("code").and_then(Value::as_i64))
                    }
                    _ => None,
                })
        else {
            return Ok(());
        };
        if code != Some(-32005) {
            return Err(GatewayError::Unavailable);
        }
        self.ui_errors.insert(
            session,
            "Too many requests are pending. Try again in a few minutes.".to_owned(),
        );
        Ok(())
    }

    fn edit_peer_permission(
        &mut self,
        peer: PeerId,
        permission_id: &str,
        command: &GatewayPublicCommand,
    ) -> Result<(), GatewayError> {
        self.reload_permissions();
        let peer_id = alloy::hex::encode(peer.to_bytes());
        let permission = self
            .permissions
            .iter()
            .find(|permission| {
                permission.permission_id == permission_id
                    && permission.origin.paired_peer_id() == Some(peer_id.as_str())
            })
            .ok_or(GatewayError::Unavailable)?
            .clone();
        if let GatewayPublicCommand::ReissuePermission {
            public_account_uuid,
            ..
        } = command
        {
            if !self.wallet.chain_ids.contains(&permission.chain_id) {
                return Err(GatewayError::Unavailable);
            }
            self.store
                .grant_gateway_permission(
                    self.wallet.view.as_ref().ok_or(GatewayError::Unavailable)?,
                    &permission.origin,
                    public_account_uuid,
                    permission.chain_id,
                )
                .map_err(|_| GatewayError::Storage)?;
            self.reload_permissions();
            self.refresh_documents(false);
            self.refresh_approvals(Instant::now());
            self.invalidate_reads(Instant::now());
            Ok(())
        } else {
            self.revoke(permission_id)
        }
    }
}

impl DappProvider {
    pub(in crate::gateway) fn private_command(
        &mut self,
        session: u64,
        peer: PeerId,
        generation: u64,
        command: GatewayPrivateCommand,
    ) -> Option<GatewayPrivateCommand> {
        if generation != self.generation
            || self.ui_peers.get(&session) != Some(&peer)
            || self.wallet.view.is_none()
            || !self.wallet.private_view_supported
            || self.authority.borrow().wallet_selection_generation
                != self.wallet.wallet_selection_generation
            || !self.authority.borrow().same_authority(&self.wallet)
        {
            return None;
        }
        self.ui_errors.remove(&session);
        let GatewayPrivateCommand::SelectWallet { wallet_id } = &command;
        let eligible = |wallet: &super::GatewayWalletState| {
            wallet.private_view.as_ref().is_some_and(|view| {
                view.wallets
                    .iter()
                    .any(|wallet| &wallet.wallet_id == wallet_id)
            })
        };
        if eligible(&self.wallet) && eligible(&self.authority.borrow()) {
            return Some(command);
        }
        self.ui_errors.insert(
            session,
            "Wallet selection is unavailable. Open the desktop app to continue.".to_owned(),
        );
        self.push_ui(session);
        None
    }
}
