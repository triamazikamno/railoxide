use super::*;

fn store_view(db: &DbStore, view: &ViewUnlock, wallet_id: &str) {
    let bundle = WalletViewBundle::from_wallet_keys(0, &test_hardware_wallet(0));
    let record = view.encrypt_view_bundle(wallet_id, &bundle).unwrap();
    let entry = record
        .to_record_entry(wallet_view_record_key(wallet_id))
        .unwrap();
    db.put_desktop_wallet_vault_records(&[entry]).unwrap();
}

fn write_metadata(db: &DbStore, view: &ViewUnlock, wallet_id: &str, metadata: &impl Serialize) {
    let record = encrypt_serialized(
        view.view_dek(),
        RecordKind::WalletMetadata,
        wallet_id,
        metadata,
    )
    .unwrap();
    let entry = record
        .to_record_entry(wallet_metadata_record_key(wallet_id))
        .unwrap();
    db.put_desktop_wallet_vault_records(&[entry]).unwrap();
}

#[test]
fn unavailable_views_are_preserved_and_skipped_even_when_a_usable_wallet_exists() {
    for legacy in [false, true] {
        let (root_dir, db, store) = desktop_store_with_vault();
        let view = store.unlock_view(TEST_PASSWORD).unwrap();
        let id = "unavailable";
        store_view(&db, &view, id);
        if legacy {
            write_metadata(
                &db,
                &view,
                id,
                &LegacyWalletMetadataBundle {
                    wallet_uuid: id.to_owned(),
                    label: "Legacy".to_owned(),
                    derivation_index: 0,
                },
            );
        }
        let snapshot = || {
            [wallet_view_record_key(id), wallet_metadata_record_key(id)]
                .map(|key| db.get_desktop_wallet_vault_record(&key).unwrap())
        };
        let before = snapshot();
        let (wallets, unavailable) = store.wallet_metadata_for_unlock(&view).unwrap();
        assert!(unavailable && wallets.is_empty());
        assert!(
            store
                .unlock_first_view_session(TEST_PASSWORD)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            store.load_view_bundle(TEST_PASSWORD, id),
            Err(VaultError::WalletNotFound)
        ));

        let session = import_wallet_with_metadata(&store, "valid", "Other");
        let (wallets, unavailable) = store.wallet_metadata_for_unlock(&view).unwrap();
        assert!(unavailable);
        assert_eq!(wallets.len(), 1);
        assert_eq!(wallets[0].wallet_uuid, session.wallet_id());
        assert!(matches!(
            store.load_view_session_with_view_session(&session, id),
            Err(VaultError::WalletNotFound)
        ));
        let first = store
            .unlock_first_view_session(TEST_PASSWORD)
            .unwrap()
            .unwrap();
        assert_eq!(first.wallet_id(), session.wallet_id());
        assert!(first.proof_maintenance_enabled());
        // Avoid dumping vault records on failure.
        assert!(before.eq(&snapshot()));

        db.put_desktop_wallet_vault_record(&wallet_metadata_record_key(id), &[0xc1])
            .unwrap();
        assert!(store.wallet_metadata_for_unlock(&view).is_err());
        drop(store);
        drop(db);
        fs::remove_dir_all(root_dir).unwrap();
    }
}

#[test]
fn view_only_repair_preserves_authority_and_defaults_to_passive_monitoring() {
    let (root_dir, db, store) = desktop_store_with_vault();
    let view = store.unlock_view(TEST_PASSWORD).unwrap();
    let id = "observer";
    store_view(&db, &view, id);
    write_metadata(
        &db,
        &view,
        id,
        &serde_json::json!({
            "wallet_uuid": id,
            "label": "Observer",
            "source": WalletSource::ViewOnly,
            "derivation_index": 0,
        }),
    );
    let (wallets, unavailable) = store.wallet_metadata_for_unlock(&view).unwrap();
    assert!(!unavailable);
    assert_eq!(wallets.len(), 1);
    let metadata = store.load_wallet_metadata(TEST_PASSWORD, id).unwrap();
    assert!(metadata.software_context.is_none());
    let session = store
        .unlock_first_view_session(TEST_PASSWORD)
        .unwrap()
        .unwrap();
    assert!(matches!(
        session.require_spending_wallet(),
        Err(VaultError::ViewOnly)
    ));
    assert!(!session.proof_maintenance_enabled());
    store
        .set_view_only_proof_maintenance(&session, true)
        .unwrap();
    assert!(session.proof_maintenance_enabled());
    let reopened = store.load_view_session(TEST_PASSWORD, id).unwrap();
    assert!(!session.is_same_wallet_session(&reopened));
    assert!(reopened.proof_maintenance_enabled());
    assert!(matches!(
        reopened.require_spending_wallet(),
        Err(VaultError::ViewOnly)
    ));

    let mut software = metadata.clone();
    software.software_context = Some(WalletSoftwareContext::standard(id));
    let mut hardware = metadata;
    hardware.hardware_descriptor = Some(test_hardware_descriptor(0));
    for conflicting in [software, hardware] {
        write_metadata(&db, &view, id, &conflicting);
        assert!(matches!(
            store.wallet_metadata_for_unlock(&view),
            Err(VaultError::InvalidWalletMetadata)
        ));
        assert!(matches!(
            store.load_view_session_with_view_unlock(&view, id),
            Err(VaultError::InvalidWalletMetadata)
        ));
    }
    drop(store);
    drop(db);
    fs::remove_dir_all(root_dir).unwrap();
}
