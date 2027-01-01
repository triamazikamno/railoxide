use super::super::{
    BTreeSet, DesktopVaultStore, LoadedWalletMetadata, VaultError, ViewUnlock,
    WalletMetadataBundle, WalletSoftwareContext, WalletSource, WalletStatus,
    assign_missing_display_orders, default_wallet_label_for_metadata, sort_wallet_metadata,
    wallet_metadata_record_entry, wallet_metadata_record_key, wallet_spend_record_key,
    wallet_view_record_key,
};
use crate::{DesktopWalletVaultDbExt as _, vault::DecodedWalletMetadata};

impl DesktopVaultStore {
    /// Only a same-UUID spend record distinguishes a legacy base profile
    /// from a view record whose custody metadata is unavailable.
    pub(super) fn available_wallet_metadata(
        &self,
        view: &ViewUnlock,
        wallet_uuid: &str,
    ) -> Result<Option<DecodedWalletMetadata>, VaultError> {
        let decoded = self
            .encrypted_record_optional(&wallet_metadata_record_key(wallet_uuid))?
            .map(|record| view.decrypt_wallet_metadata_record(wallet_uuid, &record))
            .transpose()?;
        if decoded
            .as_ref()
            .is_none_or(|record| record.missing_software_context)
            && self
                .encrypted_record_optional(&wallet_spend_record_key(wallet_uuid))?
                .is_none()
        {
            return Err(VaultError::WalletNotFound);
        }
        Ok(decoded)
    }

    pub(super) fn collect_wallet_metadata(
        &self,
        view: &ViewUnlock,
    ) -> Result<(Vec<WalletMetadataBundle>, bool), VaultError> {
        let mut wallet_ids = self.list_wallet_ids()?;
        wallet_ids.sort();

        let mut loaded = Vec::with_capacity(wallet_ids.len());
        let mut missing_wallets = Vec::new();
        let mut unavailable = false;
        for wallet_id in wallet_ids {
            match self.available_wallet_metadata(view, &wallet_id) {
                Err(VaultError::WalletNotFound) => {
                    unavailable = true;
                }
                Err(error) => return Err(error),
                Ok(None) => missing_wallets.push(wallet_id),
                Ok(Some(decoded)) => loaded.push(normalize_wallet_metadata(wallet_id, decoded)),
            }
        }

        // Allocate labels only after loading all the existing ones.
        for wallet_id in missing_wallets {
            loaded.push(self.restore_missing_metadata(view, wallet_id, &loaded)?);
        }

        assign_missing_display_orders(&mut loaded)?;
        let records = loaded
            .iter()
            .filter(|wallet| wallet.needs_persist)
            .map(|wallet| wallet_metadata_record_entry(view, &wallet.metadata))
            .collect::<Result<Vec<_>, _>>()?;
        if !records.is_empty() {
            self.db.put_desktop_wallet_vault_records(&records)?;
        }

        let mut metadata = loaded
            .into_iter()
            .map(|loaded| loaded.metadata)
            .collect::<Vec<_>>();
        sort_wallet_metadata(&mut metadata);
        Ok((metadata, unavailable))
    }

    fn restore_missing_metadata(
        &self,
        view: &ViewUnlock,
        wallet_id: String,
        loaded: &[LoadedWalletMetadata],
    ) -> Result<LoadedWalletMetadata, VaultError> {
        let view_record = self.encrypted_record(&wallet_view_record_key(&wallet_id))?;
        let view_bundle = view.decrypt_view_bundle(&wallet_id, &view_record)?;
        let existing = loaded
            .iter()
            .map(|wallet| wallet.metadata.clone())
            .collect::<Vec<_>>();
        let label = default_wallet_label_for_metadata(&existing);
        Ok(LoadedWalletMetadata {
            metadata: WalletMetadataBundle {
                wallet_uuid: wallet_id.clone(),
                label,
                derivation_index: view_bundle.derivation_index,
                source: WalletSource::Imported,
                status: WalletStatus::Active,
                display_order: 0,
                hardware_descriptor: None,
                hardware_account: None,
                pending_create_new_chain_ids: BTreeSet::new(),
                software_context: Some(WalletSoftwareContext::standard(wallet_id)),
                proof_maintenance: false,
            },
            needs_persist: true,
            missing_display_order: true,
        })
    }
}

fn normalize_wallet_metadata(
    wallet_id: String,
    mut decoded: DecodedWalletMetadata,
) -> LoadedWalletMetadata {
    if decoded.metadata.wallet_uuid != wallet_id {
        decoded.metadata.wallet_uuid.clone_from(&wallet_id);
        decoded.missing_lifecycle_fields = true;
    }
    if decoded.missing_software_context {
        decoded.metadata.software_context = Some(WalletSoftwareContext::standard(wallet_id));
    }
    LoadedWalletMetadata {
        metadata: decoded.metadata,
        needs_persist: decoded.missing_lifecycle_fields || decoded.missing_software_context,
        missing_display_order: decoded.missing_display_order,
    }
}
