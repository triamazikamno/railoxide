use broadcaster_core::crypto::railgun::ShareableViewingKey;

use super::{
    BTreeSet, DesktopVaultStore, VaultError, WalletMetadataBundle, WalletSource, WalletStatus,
    WalletViewBundle, next_wallet_display_order, validate_wallet_label,
    wallet_chain_index_complete_record_entry, wallet_metadata::wallet_metadata_update_guard,
    wallet_metadata_record_entry, wallet_spend_record_key, wallet_view_record_key,
};
use crate::DESKTOP_WALLET_VAULT_TABLE;

/// Preview the same private address that will be installed on confirmation.
pub fn viewing_key_address(key: &str) -> Result<String, VaultError> {
    decode_viewing_key(key).map(|(_, address)| address)
}

fn decode_viewing_key(key: &str) -> Result<(WalletViewBundle, String), VaultError> {
    let (viewing, spending_public_key) =
        ShareableViewingKey::import_hex(key).map_err(|_| VaultError::InvalidViewingKey)?;
    let address = viewing
        .derive_address(None)
        .map_err(|_| VaultError::InvalidViewingKey)?;
    // The exported key has no derivation index. Zero only fills the storage field.
    let bundle = WalletViewBundle::from_viewing_keys(0, &viewing, spending_public_key);
    Ok((bundle, address.to_string()))
}

impl DesktopVaultStore {
    pub fn import_viewing_key(
        &self,
        password: &str,
        wallet_id: &str,
        label: &str,
        key: &str,
        proof_maintenance: bool,
    ) -> Result<(), VaultError> {
        let (bundle, _) = decode_viewing_key(key)?;
        let view = self.unlock_view(password)?;
        let _guard = wallet_metadata_update_guard();
        let existing = self.list_wallet_metadata_with_view_unlocked(&view)?;
        let metadata = WalletMetadataBundle {
            wallet_uuid: wallet_id.to_owned(),
            label: validate_wallet_label(label, &existing, None)?,
            derivation_index: bundle.derivation_index,
            source: WalletSource::ViewOnly,
            status: WalletStatus::Active,
            display_order: next_wallet_display_order(&existing)?,
            hardware_descriptor: None,
            hardware_account: None,
            pending_create_new_chain_ids: BTreeSet::new(),
            software_context: None,
            proof_maintenance,
        };
        let records = [
            view.encrypt_view_bundle(wallet_id, &bundle)?
                .to_record_entry(wallet_view_record_key(wallet_id))?,
            wallet_metadata_record_entry(&view, &metadata)?,
            wallet_chain_index_complete_record_entry(wallet_id)?,
        ];

        // Even a UUID missing from the list can own orphaned keys. Check and insert
        // in one transaction so a collision never replaces any of those records.
        self.db.write_app_tables(|tables| {
            let table = DESKTOP_WALLET_VAULT_TABLE;
            if tables
                .get(table, &wallet_spend_record_key(wallet_id))?
                .is_some()
            {
                return Err(VaultError::DuplicateWalletUuid);
            }
            for (key, payload) in &records {
                if tables.get(table, key)?.is_some() {
                    return Err(VaultError::DuplicateWalletUuid);
                }
                tables.insert(table, key, payload)?;
            }
            Ok(())
        })
    }
}
