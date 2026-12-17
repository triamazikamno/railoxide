use super::{
    DesktopVaultStore, DesktopViewSession, PublicAccountMetadata, PublicAccountSecret,
    PublicAccountSource, PublicAccountStatus, SpendUnlock, TronAccountSource, VaultError,
    Zeroizing, public_account_metadata_record_key, public_account_secret_record_key,
    public_evm_address_from_private_key, tron_account_metadata_record_key,
    tron_account_secret_record_key, unlock_spend,
};

/// All EVM chains share one account namespace. Tron has its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicAccountFamily {
    Evm,
    Tron,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicKeyExportError {
    WrongPassword,
    Unavailable,
    Unreadable,
    AddressMismatch,
    Vault,
}

impl PublicKeyExportError {
    const fn reading_secret(error: &VaultError) -> Self {
        match error {
            VaultError::VaultNotFound
            | VaultError::Decode(_)
            | VaultError::Decrypt
            | VaultError::InvalidPublicEvmPrivateKey => Self::Unreadable,
            _ => Self::Vault,
        }
    }
}

impl DesktopVaultStore {
    /// Check the original row against its current record. A label change preserves identity.
    pub fn validate_imported_account(
        &self,
        session: &DesktopViewSession,
        family: PublicAccountFamily,
        account: &PublicAccountMetadata,
    ) -> Result<(), PublicKeyExportError> {
        match self.matches_imported_account(session, family, account) {
            Ok(true) => Ok(()),
            Ok(false) | Err(VaultError::VaultNotFound) => Err(PublicKeyExportError::Unavailable),
            Err(_) => Err(PublicKeyExportError::Vault),
        }
    }

    fn matches_imported_account(
        &self,
        session: &DesktopViewSession,
        family: PublicAccountFamily,
        account: &PublicAccountMetadata,
    ) -> Result<bool, VaultError> {
        let wallet_id = session.wallet_id();
        if account.source != PublicAccountSource::Imported
            || !account.is_active_for_wallet(wallet_id)
        {
            return Ok(false);
        }
        let view = &session.view;
        let wallet = self.load_wallet_metadata_with_view(view, wallet_id)?;
        // A hidden wallet can still be open, for example during hardware wallet deletion.
        if wallet.wallet_uuid != wallet_id {
            return Ok(false);
        }
        let id = &account.public_account_uuid;
        let expected = (
            id,
            account.address,
            &account.scope,
            PublicAccountStatus::Active,
        );
        match family {
            PublicAccountFamily::Evm => {
                let record = self.encrypted_record(&public_account_metadata_record_key(id))?;
                let current = view.decrypt_public_account_metadata(id, &record)?;
                Ok(current.source == PublicAccountSource::Imported
                    && (
                        &current.public_account_uuid,
                        current.address,
                        &current.scope,
                        current.status,
                    ) == expected)
            }
            PublicAccountFamily::Tron => {
                let record = self.encrypted_record(&tron_account_metadata_record_key(id))?;
                let current = view.decrypt_tron_account_metadata(id, &record)?;
                Ok(current.source == TronAccountSource::Imported
                    && (
                        &current.tron_account_uuid,
                        current.address,
                        &current.scope,
                        current.status,
                    ) == expected)
            }
        }
    }

    /// Authenticate this reveal independently of any remembered signing approval.
    pub fn export_imported_account_key(
        &self,
        password: &str,
        session: &DesktopViewSession,
        family: PublicAccountFamily,
        account: &PublicAccountMetadata,
    ) -> Result<Zeroizing<String>, PublicKeyExportError> {
        let metadata = self.metadata().map_err(|_| PublicKeyExportError::Vault)?;
        let spend = unlock_spend(&metadata, password).map_err(|error| match error {
            VaultError::UnlockFailed => PublicKeyExportError::WrongPassword,
            _ => PublicKeyExportError::Vault,
        })?;
        self.validate_imported_account(session, family, account)?;
        let secret = self
            .imported_account_secret(&spend, family, &account.public_account_uuid)
            .map_err(|error| PublicKeyExportError::reading_secret(&error))?;
        let address = public_evm_address_from_private_key(&secret.private_key)
            .map_err(|error| PublicKeyExportError::reading_secret(&error))?;
        if address != account.address {
            return Err(PublicKeyExportError::AddressMismatch);
        }
        Ok(Zeroizing::new(alloy::hex::encode(
            secret.private_key.as_slice(),
        )))
    }

    pub(super) fn imported_account_secret(
        &self,
        spend: &SpendUnlock,
        family: PublicAccountFamily,
        id: &str,
    ) -> Result<PublicAccountSecret, VaultError> {
        match family {
            PublicAccountFamily::Evm => {
                let record = self.encrypted_record(&public_account_secret_record_key(id))?;
                spend.decrypt_public_account_secret(id, &record)
            }
            PublicAccountFamily::Tron => {
                let record = self.encrypted_record(&tron_account_secret_record_key(id))?;
                spend.decrypt_tron_account_secret(id, &record)
            }
        }
    }
}
