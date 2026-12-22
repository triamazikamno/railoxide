use super::{
    Arc, BTreeSet, DesktopVaultStore, DesktopViewSession, PublicAccountMetadata,
    PublicAccountScope, PublicAccountSource, PublicAccountStatus, VaultError, WalletMetadataBundle,
    WalletSoftwareContextKind, WalletSource, WalletStatus, public_account_metadata_record_key,
};

/// Pass the spender's visible accounts first, and the vault's additional accounts only for
/// an opted-in desktop Send or Unshield. A record unsuitable for this route cannot shadow
/// a later eligible record at the same address.
#[must_use]
pub fn self_broadcast_accounts(
    local: &[PublicAccountMetadata],
    additional: &[PublicAccountMetadata],
    chain_id: u64,
    sponsored: bool,
    executor_wallet: Option<WalletSource>,
) -> Vec<PublicAccountMetadata> {
    let mut seen = BTreeSet::new();
    local
        .iter()
        .chain(additional)
        .filter(|account| {
            account.eligible_self_broadcast_payer(chain_id, sponsored, executor_wallet)
        })
        .filter(|account| seen.insert(account.address))
        .cloned()
        .collect()
}

impl PublicAccountMetadata {
    fn active_on_chain(&self, chain_id: u64) -> bool {
        self.status == PublicAccountStatus::Active && self.is_available_on_chain(chain_id)
    }

    #[must_use]
    pub const fn is_software_signer(&self) -> bool {
        matches!(
            self.source,
            PublicAccountSource::Derived | PublicAccountSource::Imported
        )
    }

    /// Chain and delivery filters for a record already admitted to the form's owner scope.
    #[must_use]
    pub fn eligible_self_broadcast_payer(
        &self,
        chain_id: u64,
        sponsored: bool,
        executor_wallet: Option<WalletSource>,
    ) -> bool {
        // A hardware executor approval can unlock a software payer, but cannot
        // also authorize a separate stealth-account gas payment.
        let route_eligible = match executor_wallet {
            None => true,
            Some(wallet) if wallet.is_hardware_derived() => self.is_software_signer(),
            Some(_) => self.source != PublicAccountSource::HardwareDerived,
        };
        route_eligible
            && self.active_on_chain(chain_id)
            && (!sponsored || crate::sponsored_signer_eligible(&self.source))
    }

    /// Labels and display order may change without changing the approved signer.
    #[must_use]
    pub fn same_signer(&self, other: &Self) -> bool {
        self.public_account_uuid == other.public_account_uuid
            && self.scope == other.scope
            && self.address == other.address
            && self.source == other.source
            && self.derivation_index == other.derivation_index
            && self.hardware_descriptor == other.hardware_descriptor
            && self.status == other.status
    }

    fn additional_signer_owner(&self) -> Option<&str> {
        let PublicAccountScope::PrivateWallet { wallet_uuid } = &self.scope else {
            return None;
        };
        (self.status == PublicAccountStatus::Active && self.is_software_signer())
            .then_some(wallet_uuid)
    }
}

fn eligible_owner(wallet: &WalletMetadataBundle) -> bool {
    wallet.status == WalletStatus::Active
        && wallet
            .software_context
            .as_ref()
            .is_some_and(|context| context.kind == WalletSoftwareContextKind::Standard)
}

impl DesktopVaultStore {
    /// Metadata for desktop self-broadcast only. Keep the active Public list unchanged.
    pub fn additional_self_broadcast_accounts(
        &self,
        spender: &DesktopViewSession,
    ) -> Result<Vec<PublicAccountMetadata>, VaultError> {
        let owners: BTreeSet<_> = self
            .list_wallet_metadata_for_session(spender, false)?
            .into_iter()
            .filter(|wallet| wallet.wallet_uuid != spender.wallet_id() && eligible_owner(wallet))
            .map(|wallet| wallet.wallet_uuid)
            .collect();
        if owners.is_empty() {
            return Ok(Vec::new());
        }
        let mut accounts = self.list_all_public_accounts(spender)?;
        accounts.retain(|account| {
            account
                .additional_signer_owner()
                .is_some_and(|owner| owners.contains(owner))
        });
        Ok(accounts)
    }

    /// Recheck the reviewed record against the vault before approval and signing. The caller
    /// applies the action's funding and route constraints and supplies only a payer from its
    /// allowed scope.
    pub fn validate_self_broadcast_payer(
        &self,
        spender: &DesktopViewSession,
        payer: &PublicAccountMetadata,
        chain_id: u64,
    ) -> Result<(), VaultError> {
        let uuid = &payer.public_account_uuid;
        let record = self
            .encrypted_record_optional(&public_account_metadata_record_key(uuid))?
            .ok_or(VaultError::PublicAccountNotFound)?;
        let current = spender
            .view
            .decrypt_public_account_metadata(uuid, &record)?;
        if !current.same_signer(payer) || !current.active_on_chain(chain_id) {
            return Err(VaultError::InvalidPublicAccountOperation);
        }
        if current.is_scoped_to_wallet(spender.wallet_id()) {
            return Ok(());
        }
        let owner = current
            .additional_signer_owner()
            .ok_or(VaultError::InvalidPublicAccountOperation)?;
        let metadata = self.load_wallet_metadata_with_view(&spender.view, owner)?;
        if metadata.wallet_uuid != owner || !eligible_owner(&metadata) {
            return Err(VaultError::InvalidPublicAccountOperation);
        }
        Ok(())
    }

    /// Use the spender's existing session (and any protected seed) only for local and
    /// global signers. Opening another owner's view does not change the active wallet.
    pub fn self_broadcast_payer_view(
        &self,
        spender: &Arc<DesktopViewSession>,
        payer: &PublicAccountMetadata,
        chain_id: u64,
    ) -> Result<Arc<DesktopViewSession>, VaultError> {
        self.validate_self_broadcast_payer(spender, payer, chain_id)?;
        match &payer.scope {
            PublicAccountScope::PrivateWallet { wallet_uuid }
                if wallet_uuid != spender.wallet_id() =>
            {
                self.load_view_session_with_view_session(spender, wallet_uuid)
                    .map(Arc::new)
            }
            _ => Ok(Arc::clone(spender)),
        }
    }
}
