#[cfg(not(feature = "hardware"))]
use super::HardwareWalletSyncIntent;
use super::{
    Arc, Context, DesktopViewSession, Entity, Focusable, HardwareDeviceKind, InputState,
    PRIMARY_WALLET_LABEL, PendingSoftwareProfileOpen, RememberedWalletKind, SpendUnlock,
    VaultError, VaultSessionId, VaultState, ViewUnlock, WalletRoot, WalletSetupMode, WalletSource,
    Window, Zeroizing, default_hardware_wallet_setup_intent, generate_opaque_id,
    generate_seed_material, passphrase_open_action_is_eligible, remembered_wallet_id_for_restore,
};
#[cfg(feature = "hardware")]
use super::{HardwareProfileUnlockPurpose, parse_hardware_wallet_restore_account_index};

struct VaultUnlockResult {
    has_unavailable_wallets: bool,
    session: Option<DesktopViewSession>,
    metadata: Vec<wallet_ops::vault::WalletMetadataBundle>,
    vault_view_unlock: Arc<ViewUnlock>,
    setup_password: Option<Zeroizing<String>>,
    pending_software_profile_open: Option<PendingSoftwareProfileOpen>,
    #[cfg(feature = "hardware")]
    remembered_hardware_wallet_id: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum SoftwareProfileRestoreAction {
    Standard,
    Pending,
}

pub(in crate::root) const fn software_profile_restore_action(
    auto_open_standard_context: bool,
) -> SoftwareProfileRestoreAction {
    if auto_open_standard_context {
        SoftwareProfileRestoreAction::Standard
    } else {
        SoftwareProfileRestoreAction::Pending
    }
}

fn new_pending_software_profile_open(
    vault_view_unlock: &Arc<ViewUnlock>,
    metadata: Vec<wallet_ops::vault::WalletMetadataBundle>,
    base_metadata: wallet_ops::vault::WalletMetadataBundle,
    spend_unlock: SpendUnlock,
) -> Result<PendingSoftwareProfileOpen, VaultError> {
    let vault_session_id = VaultSessionId::random()?;
    PendingSoftwareProfileOpen::new(
        base_metadata,
        metadata,
        Arc::clone(vault_view_unlock),
        spend_unlock,
        vault_session_id,
        0,
    )
    .ok_or(VaultError::InvalidWalletMetadata)
}

fn load_password_unlock_target(
    store: &wallet_ops::vault::DesktopVaultStore,
    view: ViewUnlock,
    password: Zeroizing<String>,
    remembered_wallet_id: Option<&str>,
    remembered_wallet_kind: RememberedWalletKind,
) -> Result<VaultUnlockResult, VaultError> {
    let (metadata, has_unavailable_wallets) = store.wallet_metadata_for_unlock(&view)?;
    let remembered =
        remembered_wallet_id_for_restore(&metadata, remembered_wallet_id, remembered_wallet_kind);
    let mut result = VaultUnlockResult {
        has_unavailable_wallets,
        session: None,
        metadata,
        vault_view_unlock: Arc::new(view),
        setup_password: None,
        pending_software_profile_open: None,
        #[cfg(feature = "hardware")]
        remembered_hardware_wallet_id: None,
    };
    let mut candidates = result
        .metadata
        .iter()
        .filter(|wallet| wallet.status == wallet_ops::vault::WalletStatus::Active)
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        result.setup_password = Some(password);
        return Ok(result);
    }
    // Preserve display order among fallback candidates.
    candidates.sort_by_key(|wallet| Some(wallet.wallet_uuid.as_str()) != remembered.as_deref());
    for wallet in candidates {
        if wallet.source.is_hardware_derived() {
            #[cfg(feature = "hardware")]
            if wallet
                .hardware_account
                .as_ref()
                .is_some_and(|account| account.custody_backend.is_supported())
            {
                result.remembered_hardware_wallet_id = Some(Arc::from(wallet.wallet_uuid.as_str()));
                break;
            }
            continue;
        }
        if !wallet.source.is_view_only() && !passphrase_open_action_is_eligible(Some(wallet)) {
            continue;
        }
        let session = match store
            .load_view_session_with_view_unlock(&result.vault_view_unlock, &wallet.wallet_uuid)
        {
            Ok(session) => session,
            Err(error) => {
                tracing::warn!(
                    error_kind = super::vault_error_kind(&error),
                    "wallet could not be restored; falling back"
                );
                continue;
            }
        };
        if session.source().is_view_only() {
            result.session = Some(session);
            break;
        }
        let auto_open = wallet
            .software_context
            .as_ref()
            .is_some_and(|context| context.auto_open_standard_context);
        let mut grant = store.create_spend_grant(password.as_str())?;
        let spend_unlock = grant.take_spend_unlock()?;
        if software_profile_restore_action(auto_open) == SoftwareProfileRestoreAction::Standard {
            result.session = Some(session);
        } else {
            result.pending_software_profile_open = Some(new_pending_software_profile_open(
                &result.vault_view_unlock,
                result.metadata.clone(),
                wallet.clone(),
                spend_unlock,
            )?);
        }
        break;
    }
    Ok(result)
}

impl WalletRoot {
    pub(in crate::root) fn submit_wallet_setup_from_input(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match self.wallet_setup_mode {
            WalletSetupMode::Import => self.store_imported_wallet(window, cx),
            WalletSetupMode::ViewOnly if input == &self.vault_inputs.add_wallet_password_input => {
                self.confirm_viewing_key_import(window, cx);
            }
            WalletSetupMode::ViewOnly => self.preview_viewing_key(window, cx),
            WalletSetupMode::Hardware(_) => self.submit_default_hardware_wallet_setup(window, cx),
            WalletSetupMode::Choose | WalletSetupMode::GeneratedReview => {}
        }
    }

    pub(in crate::root) fn create_vault_from_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(store) = self.vault_store.as_ref() else {
            self.set_vault_error("Wallet vault storage is unavailable", cx);
            return;
        };
        let password =
            Self::read_and_clear_input(&self.vault_inputs.new_password_input, window, cx);
        let confirm =
            Self::read_and_clear_input(&self.vault_inputs.confirm_password_input, window, cx);

        if password.trim().is_empty() {
            self.set_vault_error("Enter a vault password to continue", cx);
            return;
        }
        if password.as_str() != confirm.as_str() {
            self.set_vault_error("Vault passwords do not match", cx);
            return;
        }

        match store.create_vault(password.as_str()) {
            Ok(created) => {
                self.enable_device_auth_after_vault_creation(&password, window, cx);
                Self::defer_wallet_name_input(PRIMARY_WALLET_LABEL.to_owned(), window, cx);
                self.install_vault_view_unlock(Arc::new(created.view));
                self.setup_password = Some(password);
                self.vault_error = None;
                self.vault_state = VaultState::SetupWallet;
                self.wallet_setup_mode = WalletSetupMode::Choose;
                self.ensure_waku_started(cx);
                cx.notify();
            }
            Err(VaultError::VaultAlreadyExists) => {
                self.vault_state = VaultState::UnlockVault;
                self.focus_vault_input_on_render = true;
                self.set_vault_error("A wallet vault already exists. Unlock it to continue.", cx);
            }
            Err(error) => self.handle_vault_error(&error, cx),
        }
    }

    pub(in crate::root) fn unlock_vault_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let password =
            Self::read_and_clear_input(&self.vault_inputs.unlock_password_input, window, cx);
        self.unlock_vault_with_password(password, None, window, cx);
    }

    pub(in crate::root) fn unlock_vault_with_password(
        &mut self,
        password: Zeroizing<String>,
        remote: Option<wallet_ops::gateway::GatewayUnlockGuard>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.unlock_in_progress {
            return;
        }
        let Some(store) = self.vault_store.as_ref() else {
            self.set_vault_error("Wallet vault storage is unavailable", cx);
            return;
        };
        if password.trim().is_empty() {
            self.set_vault_error("Enter the vault password to continue", cx);
            return;
        }

        let store = Arc::clone(store);
        let gateway_unlock = self.begin_gateway_unlock();
        self.set_remote_unlock_attempt(
            remote
                .as_ref()
                .map(wallet_ops::gateway::GatewayUnlockGuard::attempt),
        );
        let remembered_wallet_id = self.ui_state.last_wallet_id.clone();
        let remembered_wallet_kind = self.ui_state.last_wallet_kind;
        let active_wallet_generation = self.active_wallet_generation;
        self.unlock_in_progress = true;
        self.vault_error = None;
        cx.notify();

        let join = self.runtime.spawn_blocking(move || {
            let view = store.unlock_view(password.as_str())?;
            Self::renew_device_auth(&store, password.as_str());
            load_password_unlock_target(
                &store,
                view,
                password,
                remembered_wallet_id.as_deref(),
                remembered_wallet_kind,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = join.await;
            let _ = this.update_in(cx, |root, window, cx| {
                root.unlock_in_progress = false;
                root.refresh_device_auth_status();
                if remote.as_ref().is_some_and(|guard| !guard.is_current())
                    || root.active_wallet_generation != active_wallet_generation
                {
                    return;
                }
                match result {
                    Ok(Ok(unlock)) if unlock.session.is_some() => {
                        root.clear_unlock_password(window, cx);
                        if let Some(guard) = &remote {
                            guard.finish(wallet_ops::gateway::GatewayUnlockPhase::Opening);
                        }
                        if remote.is_none() {
                            root.install_vault_view_unlock(unlock.vault_view_unlock);
                        }
                        root.has_unavailable_wallets = unlock.has_unavailable_wallets;
                        root.install_view_session_for_gateway_unlock(
                            unlock.session.expect("checked above"),
                            &unlock.metadata,
                            gateway_unlock,
                            window,
                            cx,
                        );
                    }
                    Ok(Ok(unlock)) => {
                        root.clear_unlock_password(window, cx);
                        if let Some(guard) = &remote {
                            if unlock.pending_software_profile_open.is_some() {
                                guard.finish(wallet_ops::gateway::GatewayUnlockPhase::Passphrase);
                            } else {
                                if !guard.attempt().finish_if_current(
                                    wallet_ops::gateway::GatewayUnlockPhase::Desktop,
                                ) {
                                    return;
                                }
                                root.set_remote_unlock_attempt(None);
                            }
                        }
                        root.has_unavailable_wallets = unlock.has_unavailable_wallets;
                        root.enter_password_metadata_unlocked(
                            &unlock.metadata,
                            unlock.vault_view_unlock,
                            unlock.setup_password,
                            unlock.pending_software_profile_open,
                            gateway_unlock,
                            window,
                            cx,
                        );
                        #[cfg(feature = "hardware")]
                        if let Some(wallet_id) = unlock.remembered_hardware_wallet_id {
                            root.vault_error = None;
                            root.open_hardware_profile_unlock_dialog_for_wallet_continuing(
                                wallet_id,
                                gateway_unlock,
                                window,
                                cx,
                            );
                        }
                    }
                    Ok(Err(error)) => {
                        if let Some(guard) = &remote {
                            guard.finish(wallet_ops::gateway::GatewayUnlockPhase::Failed);
                        }
                        if root.gateway_unlock_is_current(gateway_unlock) {
                            root.retire_gateway_unlock();
                        }
                        root.focus_vault_input_on_render = true;
                        root.handle_vault_error(&error, cx);
                    }
                    Err(error) => {
                        if let Some(guard) = &remote {
                            guard.finish(wallet_ops::gateway::GatewayUnlockPhase::Failed);
                        }
                        if root.gateway_unlock_is_current(gateway_unlock) {
                            root.retire_gateway_unlock();
                        }
                        tracing::warn!(%error, "desktop wallet vault unlock task failed");
                        root.focus_vault_input_on_render = true;
                        root.set_vault_error(
                            "Unlock failed. Check the password and try again.",
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(in crate::root) fn choose_generated_wallet(&mut self, cx: &mut Context<'_, Self>) {
        match generate_seed_material() {
            Ok(seed) => {
                self.generated_seed = Some(seed);
                self.generated_seed_revealed = false;
                self.vault_error = None;
                self.wallet_setup_mode = WalletSetupMode::GeneratedReview;
                cx.notify();
            }
            Err(error) => self.handle_vault_error(&error, cx),
        }
    }

    pub(in crate::root) fn choose_import_wallet(
        &mut self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.generated_seed = None;
        self.vault_error = None;
        self.wallet_setup_mode = WalletSetupMode::Import;
        cx.notify();
        cx.defer_in(window, move |root, window, cx| {
            if root.wallet_setup_mode == WalletSetupMode::Import {
                root.vault_inputs
                    .import_mnemonic_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
        });
    }

    #[cfg(feature = "hardware")]
    pub(in crate::root) fn choose_hardware_wallet(
        &mut self,
        device_kind: HardwareDeviceKind,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_hardware_profile_unlock_dialog_for_device(
            device_kind,
            HardwareProfileUnlockPurpose::Add,
            window,
            cx,
        );
    }

    #[cfg(not(feature = "hardware"))]
    pub(in crate::root) fn choose_hardware_wallet(
        &mut self,
        device_kind: HardwareDeviceKind,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.generated_seed = None;
        self.vault_error = None;
        self.wallet_setup_mode = WalletSetupMode::Hardware(device_kind);
        self.hardware_wallet_creation.intent = None;
        self.clear_hardware_wallet_restore_account_index(window, cx);
        cx.notify();
        cx.defer_in(window, move |root, window, cx| {
            if matches!(root.vault_state, VaultState::ViewUnlocked)
                && root.wallet_setup_mode == WalletSetupMode::Hardware(device_kind)
            {
                root.vault_inputs
                    .add_wallet_password_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
        });
    }

    pub(in crate::root) fn submit_default_hardware_wallet_setup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let WalletSetupMode::Hardware(device_kind) = self.wallet_setup_mode else {
            return;
        };
        self.store_hardware_derived_wallet(
            device_kind,
            default_hardware_wallet_setup_intent(
                self.hardware_wallet_creation.intent,
                self.hardware_wallet_creation.restore_account_index_set,
            ),
            window,
            cx,
        );
    }

    pub(in crate::root) fn back_to_wallet_setup_choice(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_wallet_setup_form(window, cx);
        self.vault_error = None;
        self.wallet_setup_mode = WalletSetupMode::Choose;
        self.hardware_wallet_creation.intent = None;
        self.clear_hardware_wallet_restore_account_index(window, cx);
        cx.notify();
    }

    pub(super) fn check_wallet_creation_allowed(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if self.root_replacement_is_allowed() {
            return true;
        }
        self.set_vault_error("Wait for the current wallet update to finish.", cx);
        false
    }

    pub(super) fn wallet_creation_password(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Zeroizing<String>> {
        if matches!(self.vault_state, VaultState::ViewUnlocked) {
            if let Some(password) = self.add_wallet_device_auth_password.take() {
                return Some(password);
            }
            let password = Self::read_and_clear_input(
                &self.vault_inputs.add_wallet_password_input,
                window,
                cx,
            );
            if password.trim().is_empty() {
                self.set_vault_error("Enter the vault password to add a wallet", cx);
                return None;
            }
            return Some(password);
        }
        let Some(password) = self.setup_password.as_ref() else {
            self.set_vault_error("Unlock the wallet vault before adding a wallet", cx);
            return None;
        };
        Some(Zeroizing::new(password.to_string()))
    }

    #[cfg(feature = "hardware")]
    pub(super) fn hardware_wallet_creation_password(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) -> Option<Zeroizing<String>> {
        if matches!(self.vault_state, VaultState::ViewUnlocked) {
            // Kept like the typed field so a retry after a device error works.
            if let Some(password) = self.add_wallet_device_auth_password.clone() {
                return Some(password);
            }
            let password = Zeroizing::new(
                self.vault_inputs
                    .add_wallet_password_input
                    .read(cx)
                    .value()
                    .to_string(),
            );
            if password.trim().is_empty() {
                self.set_vault_error("Enter the vault password to add a wallet", cx);
                return None;
            }
            return Some(password);
        }
        let Some(password) = self.setup_password.as_ref() else {
            self.set_vault_error("Unlock the wallet vault before adding a wallet", cx);
            return None;
        };
        Some(Zeroizing::new(password.to_string()))
    }

    #[cfg(feature = "hardware")]
    #[allow(clippy::option_option)]
    pub(super) fn hardware_wallet_restore_account_index(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) -> Option<Option<u32>> {
        let value = self
            .hardware_wallet_creation
            .restore_account_index_input
            .read(cx)
            .value()
            .to_string();
        match parse_hardware_wallet_restore_account_index(&value) {
            Ok(index) => Some(index),
            Err(message) => {
                self.set_vault_error(message, cx);
                None
            }
        }
    }

    pub(super) fn wallet_name_from_input(&self, cx: &Context<'_, Self>) -> String {
        self.vault_inputs
            .wallet_name_input
            .read(cx)
            .value()
            .to_string()
    }

    pub(in crate::root) fn store_generated_wallet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.check_wallet_creation_allowed(cx) {
            return;
        }
        let wallet_id = match generate_opaque_id() {
            Ok(wallet_id) => wallet_id,
            Err(error) => {
                self.handle_vault_error(&error, cx);
                return;
            }
        };
        let label = self.wallet_name_from_input(cx);
        let pending_create_new_chain_ids = self.enabled_chain_ids_for_created_wallet();
        let Some(password) = self.wallet_creation_password(window, cx) else {
            return;
        };
        let result = {
            let Some(store) = self.vault_store.as_ref() else {
                self.set_vault_error("Wallet vault storage is unavailable", cx);
                return;
            };
            let Some(seed) = self.generated_seed.as_ref() else {
                self.set_vault_error("Generate a recovery phrase before creating the wallet", cx);
                return;
            };
            let metadata = store.new_wallet_metadata_with_pending_create_new_chain_ids(
                password.as_str(),
                &wallet_id,
                0,
                WalletSource::Generated,
                &label,
                pending_create_new_chain_ids,
            );
            let metadata = match metadata {
                Ok(metadata) => metadata,
                Err(error) => return self.handle_vault_error(&error, cx),
            };
            store
                .store_generated_wallet_with_metadata(
                    password.as_str(),
                    &wallet_id,
                    0,
                    "english",
                    seed,
                    &metadata,
                )
                .and_then(|_| {
                    let metadata = store.list_wallet_metadata(password.as_str())?;
                    let session = store.load_view_session(password.as_str(), &wallet_id)?;
                    Ok((session, metadata))
                })
        };

        match result {
            Ok((session, metadata)) => {
                self.enter_new_wallet_view_unlocked(session, &metadata, window, cx);
            }
            Err(error) => self.handle_vault_error(&error, cx),
        }
    }

    pub(in crate::root) fn store_imported_wallet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.check_wallet_creation_allowed(cx) {
            return;
        }
        let mnemonic = Zeroizing::new(
            self.vault_inputs
                .import_mnemonic_input
                .read(cx)
                .value()
                .to_string(),
        );
        self.vault_inputs
            .import_mnemonic_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if mnemonic.trim().is_empty() {
            self.set_vault_error("Paste a recovery phrase to import", cx);
            return;
        }
        let wallet_id = match generate_opaque_id() {
            Ok(wallet_id) => wallet_id,
            Err(error) => {
                self.handle_vault_error(&error, cx);
                return;
            }
        };
        let label = self.wallet_name_from_input(cx);
        let Some(password) = self.wallet_creation_password(window, cx) else {
            return;
        };

        let result = {
            let Some(store) = self.vault_store.as_ref() else {
                self.set_vault_error("Wallet vault storage is unavailable", cx);
                return;
            };
            let metadata = store.new_wallet_metadata(
                password.as_str(),
                &wallet_id,
                0,
                WalletSource::Imported,
                &label,
            );
            let metadata = match metadata {
                Ok(metadata) => metadata,
                Err(error) => return self.handle_vault_error(&error, cx),
            };
            store
                .import_wallet_mnemonic_with_metadata(
                    password.as_str(),
                    &wallet_id,
                    0,
                    "english",
                    mnemonic.as_str(),
                    &metadata,
                )
                .and_then(|_| {
                    let metadata = store.list_wallet_metadata(password.as_str())?;
                    let session = store.load_view_session(password.as_str(), &wallet_id)?;
                    Ok((session, metadata))
                })
        };

        match result {
            Ok((session, metadata)) => self.enter_view_unlocked(session, &metadata, window, cx),
            Err(error) => self.handle_vault_error(&error, cx),
        }
    }

    #[cfg(not(feature = "hardware"))]
    pub(in crate::root) fn store_hardware_derived_wallet(
        &mut self,
        _device_kind: HardwareDeviceKind,
        sync_intent: HardwareWalletSyncIntent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.hardware_wallet_creation.intent = Some(sync_intent);
        self.set_vault_error(
            "Hardware wallet support is not enabled in this build. Rebuild the wallet with the hardware feature to use Ledger-derived or Trezor-derived wallets.",
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallet_ops::DesktopWalletVaultDbExt;
    use wallet_ops::vault::{DesktopVaultStore, KdfParams};

    #[test]
    fn password_restore_prefers_the_remembered_view_only_copy_without_a_spend_grant() {
        const PASSWORD: &str = "test vault password";
        let directory = tempfile::tempdir().unwrap();
        let store = DesktopVaultStore::open(directory.path().to_owned()).unwrap();
        store
            .create_vault_with_params(PASSWORD, KdfParams::new(1024, 1, 1))
            .unwrap();
        store
            .store_generated_wallet(
                PASSWORD,
                "base",
                0,
                "english",
                &generate_seed_material().unwrap(),
            )
            .unwrap();
        let key = store
            .export_wallet_shareable_viewing_key(PASSWORD, "base")
            .unwrap();
        store
            .import_viewing_key(PASSWORD, "viewer", "Monitor", &key, true)
            .unwrap();

        // The view is already unlocked. A wrong password would fail any spend grant.
        let restore = |id, kind, password: &str| {
            load_password_unlock_target(
                &store,
                store.unlock_view(PASSWORD).unwrap(),
                Zeroizing::new(password.to_owned()),
                id,
                kind,
            )
            .unwrap()
        };
        let viewer = RememberedWalletKind::ViewOnlyWallet;
        let result = restore(Some("viewer"), viewer, "unusable");
        assert!(result.pending_software_profile_open.is_none());
        let session = result.session.unwrap();
        assert_eq!(session.wallet_id(), "viewer");
        assert!(session.source().is_view_only() && session.proof_maintenance_enabled());

        // A stale type or hidden UUID must fall back to the earlier software profile's chooser.
        let stale = restore(
            Some("viewer"),
            RememberedWalletKind::SoftwareProfile,
            PASSWORD,
        );
        assert!(stale.pending_software_profile_open.is_some());
        store.deactivate_wallet(PASSWORD, "viewer").unwrap();
        let hidden = restore(Some("viewer"), viewer, PASSWORD);
        assert!(hidden.pending_software_profile_open.is_some());

        let view = store.unlock_view(PASSWORD).unwrap();
        store
            .set_wallet_active_with_view_unlock(&view, "viewer", true)
            .unwrap();
        store.delete_wallet_with_view_unlock(&view, "base").unwrap();
        let sole = restore(
            Some("base"),
            RememberedWalletKind::SoftwareProfile,
            "unusable",
        );
        assert_eq!(sole.session.unwrap().wallet_id(), "viewer");

        store
            .db()
            .delete_desktop_wallet_vault_record("wallet-meta|viewer")
            .unwrap();
        let unavailable = restore(Some("viewer"), viewer, PASSWORD);
        assert!(unavailable.has_unavailable_wallets);
        assert!(unavailable.session.is_none() && unavailable.setup_password.is_some());
    }
}
