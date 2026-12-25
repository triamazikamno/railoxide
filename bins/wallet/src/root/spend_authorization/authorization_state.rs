#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    pub(super) fn valid_spend_authorization_password(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) -> Option<Zeroizing<String>> {
        let now = AutoLockTimestamp::now();
        let scope = self.current_spend_authorization_scope();
        if self
            .spend_authorization_cache
            .as_ref()
            .is_some_and(|authorization| authorization.is_valid_at(&scope, now))
        {
            return self
                .spend_authorization_cache
                .as_ref()
                .map(|authorization| authorization.password.clone());
        }
        if self.spend_authorization_cache.take().is_some() {
            cx.notify();
        }
        None
    }

    pub(super) fn cancel_spend_authorization(
        &mut self,
        intent: &SpendAuthorizationIntent,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(execution) = intent.gateway_execution() {
            execution.cancel_authorization();
            self.release_gateway_private_form(execution, cx);
        }
        if let SpendAuthorizationIntent::Governance(draft) = intent {
            self.close_governance_authorization(draft, cx);
        }
        if let SpendAuthorizationIntent::StealthAccounts(view, command) = intent {
            let view = view.clone();
            let command = command.clone();
            cx.defer(move |cx| {
                view.update(cx, |view, cx| view.cancel_authorization(&command, cx));
            });
        }
        if let SpendAuthorizationIntent::PrivateSwap(view, command) = intent {
            let view = view.clone();
            let command = command.clone();
            cx.defer(move |cx| {
                view.update(cx, |view, cx| view.cancel_authorization(&command, cx));
            });
        }
        if let SpendAuthorizationIntent::PublicSwap(view, command) = intent {
            crate::root::private_swap::PrivateSwapsView::defer_public_authorization_cancel(
                view, command, None, cx,
            );
        }
    }

    // The form setters would also discard the current or refreshing estimate.
    pub(super) fn set_private_review_error(
        &mut self,
        intent: &SpendAuthorizationIntent,
        message: String,
        cx: &mut Context<'_, Self>,
    ) {
        if !intent.private_review_current(self) {
            return;
        }
        let error = match intent {
            SpendAuthorizationIntent::PrivateSend(key, ..) => {
                self.send_forms.get_mut(key).map(|form| &mut form.error)
            }
            SpendAuthorizationIntent::PrivateUnshield(key, ..)
            | SpendAuthorizationIntent::PrepareExecutorUnshield(key, ..)
            | SpendAuthorizationIntent::ExecutorUnshield(key, ..) => {
                self.unshield_forms.get_mut(key).map(|form| &mut form.error)
            }
            _ => None,
        };
        if let Some(error) = error {
            *error = Some(message.into());
            cx.notify();
        }
    }

    pub(super) fn invalidate_spend_authorization(
        &mut self,
        intent: &SpendAuthorizationIntent,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(message) = intent.private_fee_change(self) {
            self.set_private_review_error(intent, message, cx);
        }
        if let Some(execution) = intent.gateway_execution()
            && execution.snapshot().private.is_some()
        {
            self.reject_gateway_private_authorization(execution, cx);
            return;
        }
        self.cancel_spend_authorization(intent, cx);
    }

    pub(super) fn publish_spend_grant(
        &mut self,
        lifetime: SpendAuthorizationLifetime,
        grant: Option<SpendAuthorizationCache>,
        cx: &mut Context<'_, Self>,
    ) {
        self.spend_authorization_lifetime = lifetime;
        self.spend_authorization_cache = grant.filter(|grant| {
            grant.is_valid_at(
                &self.current_spend_authorization_scope(),
                AutoLockTimestamp::now(),
            )
        });
        cx.notify();
    }

    pub(in crate::root) fn clear_spend_authorization(&mut self, cx: &mut Context<'_, Self>) {
        if self.spend_authorization_cache.take().is_some() {
            cx.notify();
        }
    }

    /// Drops an expired remembered authorization, so its password doesn't wait in memory for
    /// the next spend.
    pub(in crate::root) fn expire_spend_authorization(&mut self, cx: &mut Context<'_, Self>) {
        let now = AutoLockTimestamp::now();
        if self
            .spend_authorization_cache
            .as_ref()
            .is_some_and(|authorization| authorization.is_expired_at(now))
        {
            self.clear_spend_authorization(cx);
        }
    }

    pub(in crate::root) fn clear_protected_software_seed_session(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) {
        if self.protected_software_seed_session.is_some() {
            // A passphrase context's address preview was authorized with this session.
            self.public_form.derive_preview.reset();
        }
        if clear_protected_software_seed_session_state(
            &mut self.protected_software_seed_session,
            &mut self.spend_authorization_cache,
        ) {
            cx.notify();
        }
    }

    pub(super) fn current_spend_authorization_scope(&self) -> SpendAuthorizationScope {
        let wallet_uuid = self.selected_wallet_id.as_deref().unwrap_or("");
        let base_profile_uuid = self
            .wallet_metadata
            .iter()
            .find(|metadata| metadata.wallet_uuid == wallet_uuid)
            .and_then(|metadata| metadata.software_context.as_ref())
            .map_or(wallet_uuid, |context| context.base_profile_uuid.as_str());
        SpendAuthorizationScope::new(
            base_profile_uuid,
            wallet_uuid,
            self.protected_software_seed_session
                .as_ref()
                .map(|session| session.binding().clone()),
        )
    }

    pub(super) fn desktop_spend_authorization(
        &self,
        password: Zeroizing<String>,
    ) -> Result<DesktopPrivateSpendAuthorization, Arc<str>> {
        Ok(match self.spend_seed_session()? {
            Some(session) => {
                DesktopPrivateSpendAuthorization::ProtectedSoftwareSeed { password, session }
            }
            None => DesktopPrivateSpendAuthorization::VaultPassword(password),
        })
    }

    pub(in crate::root) fn spend_seed_session(
        &self,
    ) -> Result<Option<Arc<wallet_ops::vault::ProtectedSoftwareSeedSession>>, Arc<str>> {
        let wallet_uuid = self
            .selected_wallet_id
            .as_deref()
            .ok_or_else(|| Arc::from("Select a wallet before authorizing a spend"))?;
        let metadata = self
            .wallet_metadata
            .iter()
            .find(|metadata| metadata.wallet_uuid == wallet_uuid)
            .ok_or_else(|| Arc::from("Selected wallet metadata is unavailable"))?;
        let Some(context) = metadata.software_context.as_ref() else {
            return Ok(None);
        };
        if context.kind != WalletSoftwareContextKind::Passphrase {
            return Ok(None);
        }
        let session = self
            .protected_software_seed_session
            .as_ref()
            .ok_or_else(|| {
                Arc::from("Open the selected passphrase wallet again before spending")
            })?;
        if session.binding().base_profile_uuid() != context.base_profile_uuid
            || session.binding().context_wallet_uuid() != wallet_uuid
        {
            return Err(Arc::from(
                "The selected passphrase wallet session is stale; open it again before spending",
            ));
        }
        Ok(Some(Arc::clone(session)))
    }
}
