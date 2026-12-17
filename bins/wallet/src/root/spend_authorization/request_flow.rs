use super::private_terms::PrivateTerms;
#[allow(clippy::wildcard_imports)]
use super::*;
use gpui::App;
use wallet_ops::vault::{DesktopViewSession, PublicAccountMetadata};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VaultRole {
    Wallet,
    GasPayer,
    ExecutorPayer,
    SwapSource,
}

#[derive(PartialEq, Eq)]
struct SignerIdentity {
    uuid: String,
    address: alloy::primitives::Address,
    source: PublicAccountSource,
    hardware: Option<wallet_ops::hardware::HardwarePublicAccountDescriptor>,
}

impl From<&PublicAccountMetadata> for SignerIdentity {
    fn from(account: &PublicAccountMetadata) -> Self {
        Self {
            uuid: account.public_account_uuid.clone(),
            address: account.address,
            source: account.source,
            hardware: account.hardware_descriptor.clone(),
        }
    }
}

#[derive(PartialEq, Eq)]
struct Requirements {
    vault: Option<VaultRole>,
    account: Option<SignerIdentity>,
    #[cfg(feature = "hardware")]
    device: Option<hardware::HardwareSpendRequirements>,
}

impl SpendAuthorizationIntent {
    fn required_account<'a>(
        &'a self,
        root: &'a WalletRoot,
        terms: Option<&PrivateTerms>,
    ) -> Result<Option<&'a PublicAccountMetadata>, String> {
        let account = match self {
            Self::PublicSwap(_, command) => return command.reviewed_source(root).map(Some),
            Self::PublicShield(draft) if draft.native_operation.is_some() => root
                .public_accounts
                .iter()
                .find(|a| a.public_account_uuid == draft.public_account_uuid.as_ref())
                .ok_or("The native Shield payer is unavailable.")?,
            Self::BlockedShieldRefund(id) => root
                .blocked_shield_refund_origin(*id)
                .ok_or("The refund origin is unavailable. Review the Shield again.")?,
            Self::PrivateSend(..)
            | Self::PrivateUnshield(..)
            | Self::PrepareExecutorUnshield(..)
            | Self::ExecutorUnshield(..) => {
                let Some(uuid) = terms.and_then(PrivateTerms::payer) else {
                    return Ok(None);
                };
                root.selected_self_broadcast_gas_payer_account(Some(uuid))
                    .ok_or("The selected gas payer is unavailable. Select it again.")?
            }
            Self::PublicSend(_)
            | Self::PublicShield(_)
            | Self::PrivateSwap(..)
            | Self::StealthAccounts(..)
            | Self::Governance(_)
            | Self::TronSend(_)
            | Self::WalletConnectRequest { .. } => return Ok(None),
        };
        if !matches!(self, Self::PublicShield(_))
            && !account.is_active_for_wallet(root.selected_wallet_id.as_deref().unwrap_or_default())
        {
            return Err("The selected account is no longer active for this wallet.".into());
        }
        Ok(Some(account))
    }

    fn check_action(&self, root: &WalletRoot, cx: &App) -> Result<(), String> {
        self.check_public_terms(root, cx)?;
        if let Some(message) = self.private_fee_change(root) {
            return Err(message);
        }
        if !self.private_review_current(root) {
            return Err("The reviewed action changed. Review it again.".into());
        }
        if self
            .gateway_execution()
            .is_some_and(|execution| !root.gateway_review_current(execution))
        {
            return Err("The extension request is no longer current.".into());
        }
        Ok(())
    }

    fn hardware_vault_role(
        &self,
        account: Option<&PublicAccountMetadata>,
        executor: Option<&wallet_ops::HardwareExecutorAction>,
    ) -> Result<Option<VaultRole>, String> {
        let Some(account) = account else {
            return Ok(None);
        };
        let software = matches!(
            account.source,
            PublicAccountSource::Derived | PublicAccountSource::Imported
        );
        if matches!(self, Self::PublicSwap(..)) {
            return Ok(software.then_some(VaultRole::SwapSource));
        }
        if matches!(
            executor,
            Some(wallet_ops::HardwareExecutorAction::Execute(_))
        ) {
            if !software {
                return Err("Select a software or imported gas payer, or a broadcaster, for this executor action.".into());
            }
            return Ok(Some(VaultRole::ExecutorPayer));
        }
        Ok(software.then_some(VaultRole::GasPayer))
    }

    fn requirements(
        &self,
        root: &WalletRoot,
        terms: Option<&PrivateTerms>,
        cx: &App,
    ) -> Result<Requirements, String> {
        let account = self.required_account(root, terms)?;
        self.check_action(root, cx)?;
        let executor = self.hardware_executor_action(root);
        let hardware = root.selected_wallet_source().is_hardware_derived()
            && (self.uses_private_wallet() || executor.is_some());
        #[cfg(not(feature = "hardware"))]
        if hardware
            || account.is_some_and(|a| matches!(a.source, PublicAccountSource::HardwareDerived))
        {
            return Err("Hardware wallet support is not enabled in this build.".into());
        }
        let vault = if hardware {
            self.hardware_vault_role(account, executor.as_ref())?
        } else {
            Some(VaultRole::Wallet)
        };
        Ok(Requirements {
            vault,
            account: account.map(SignerIdentity::from),
            #[cfg(feature = "hardware")]
            device: hardware
                .then(|| root.hardware_spend_requirements(self))
                .transpose()?,
        })
    }

    fn requires_fresh_review(&self) -> bool {
        self.gateway_execution().is_some()
            || matches!(
                self,
                Self::PublicSwap(..)
                    | Self::Governance(_)
                    | Self::WalletConnectRequest { .. }
                    | Self::PrivateSend(_, Some(_), ..)
                    | Self::PrivateUnshield(_, Some(_), ..)
            )
    }
}

pub(super) struct ReviewTerms {
    scope: SpendAuthorizationScope,
    generation: u64,
    view: Arc<DesktopViewSession>,
    network: crate::root::SelectedNetwork,
    private: Option<PrivateTerms>,
    required: Requirements,
}

impl ReviewTerms {
    pub(super) fn capture(
        root: &WalletRoot,
        intent: &SpendAuthorizationIntent,
        cx: &App,
    ) -> Result<Self, String> {
        let view = root
            .view_session
            .as_ref()
            .ok_or("Unlock the wallet before authorizing a spend.")?;
        if root.selected_wallet_id.as_deref() != Some(view.wallet_id()) {
            return Err("Unlock the selected wallet before authorizing a spend.".into());
        }
        if root.vault_store.is_none() {
            return Err("Wallet vault storage is unavailable.".into());
        }
        root.spend_seed_session()
            .map_err(|message| message.to_string())?;
        let private = PrivateTerms::capture(intent, root, cx)?;
        let required = intent.requirements(root, private.as_ref(), cx)?;
        Ok(Self {
            scope: root.current_spend_authorization_scope(),
            generation: root.active_wallet_generation,
            view: view.clone(),
            network: root.selected_network,
            private,
            required,
        })
    }

    fn session_current(&self, root: &WalletRoot) -> bool {
        root.active_wallet_generation == self.generation
            && root.current_spend_authorization_scope() == self.scope
            && root
                .view_session
                .as_ref()
                .is_some_and(|view| view.is_same_wallet_session(&self.view))
    }

    pub(super) fn check(
        &self,
        root: &WalletRoot,
        intent: &SpendAuthorizationIntent,
        cx: &App,
    ) -> Result<(), String> {
        if !self.session_current(root) {
            return Err(
                "The wallet session changed. Close this dialog and authorize the action again."
                    .into(),
            );
        }
        if root.selected_network != self.network {
            return Err("The selected network changed. Review the action again.".into());
        }
        if let SpendAuthorizationIntent::StealthAccounts(view, command) = intent
            && !view.read(cx).awaiting_authorization(command)
        {
            return Err("The Stealth account action changed. Review it again.".into());
        }
        if !intent.swap_review_current(cx) {
            return Err("The swap changed. Review it again.".into());
        }
        if let Some(private) = &self.private {
            private.check(intent, root, cx)?;
        }
        if intent.requirements(root, self.private.as_ref(), cx)? != self.required {
            return Err("The signer or gas payer changed. Review the action again.".into());
        }
        Ok(())
    }

    pub(super) const fn vault_role(&self) -> Option<VaultRole> {
        self.required.vault
    }

    #[cfg(feature = "hardware")]
    pub(super) const fn device(&self) -> Option<&hardware::HardwareSpendRequirements> {
        self.required.device.as_ref()
    }

    #[cfg(feature = "hardware")]
    pub(super) fn executor_payer(&self) -> Option<&str> {
        if self.required.vault != Some(VaultRole::ExecutorPayer) {
            return None;
        }
        self.required.account.as_ref().map(|a| a.uuid.as_str())
    }

    #[cfg_attr(not(feature = "hardware"), allow(clippy::unused_self))]
    pub(super) const fn device_label(&self) -> Option<&'static str> {
        #[cfg(feature = "hardware")]
        if let Some(device) = self.device() {
            return Some(device.device_label());
        }
        None
    }
}

pub(super) enum ReviewStart {
    Review {
        terms: Box<ReviewTerms>,
        cached: Option<Box<DesktopPrivateSpendAuthorization>>,
        prepared: Option<Box<DesktopPrivateSpendAuthorization>>,
    },
    #[cfg(all(debug_assertions, feature = "hardware"))]
    Fixture(fixture::Fixture),
}

impl WalletRoot {
    pub(in crate::root) fn request_spend_authorization(
        &mut self,
        intent: SpendAuthorizationIntent,
        summary: SpendAuthorizationSummary,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.request_spend_authorization_with_dialog(intent, summary, window, cx);
    }

    pub(super) fn request_spend_authorization_with_dialog(
        &mut self,
        intent: SpendAuthorizationIntent,
        summary: SpendAuthorizationSummary,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Entity<SpendAuthorizationDialogContent>> {
        let terms = self.admit_spend(&intent, window, cx)?;
        let eligible = matches!(
            terms.vault_role(),
            Some(VaultRole::Wallet | VaultRole::GasPayer)
        );
        if !eligible {
            self.clear_spend_authorization(cx);
        }
        let explicit = intent.requires_fresh_review()
            || !spend_authorization_can_use_cached_password(&summary);
        let cached = if eligible && !explicit {
            self.valid_spend_authorization_password(cx)
                .map(|password| self.desktop_spend_authorization(password))
                .transpose()
        } else {
            Ok(None)
        };
        let cached = match cached {
            Ok(authorization) => authorization,
            Err(error) => {
                self.reject_spend(&intent, error.to_string(), window, cx);
                return None;
            }
        };
        if terms.device_label().is_none()
            && let Some(authorization) = cached
        {
            if intent.approve_gateway_review(self) {
                self.continue_authorized_spend(intent, authorization, window, cx);
            } else {
                self.reject_spend(
                    &intent,
                    "The transaction is no longer awaiting approval.".into(),
                    window,
                    cx,
                );
            }
            return None;
        }
        Some(self.open_review_dialog(
            intent,
            summary,
            ReviewStart::Review {
                terms,
                cached: cached.map(Box::new),
                prepared: None,
            },
            window,
            cx,
        ))
    }

    pub(super) fn admit_spend(
        &mut self,
        intent: &SpendAuthorizationIntent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Box<ReviewTerms>> {
        match ReviewTerms::capture(self, intent, cx) {
            Ok(terms) => Some(Box::new(terms)),
            Err(error) => {
                self.reject_spend(intent, error, window, cx);
                None
            }
        }
    }
}
