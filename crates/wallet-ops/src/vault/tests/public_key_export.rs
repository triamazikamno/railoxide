use super::super::*;
use super::helpers::*;
use crate::DesktopWalletVaultDbExt as _;
use PublicAccountFamily::{Evm, Tron};
use PublicKeyExportError::{AddressMismatch, Unavailable, Unreadable, Vault, WrongPassword};
use std::fs;

fn add_hardware_wallet(store: &DesktopVaultStore) -> DesktopViewSession {
    let descriptor = test_hardware_descriptor(0);
    let metadata = store
        .new_hardware_wallet_metadata(TEST_PASSWORD, "ledger", "Ledger", descriptor.clone())
        .unwrap();
    store
        .store_hardware_derived_wallet_with_metadata(
            TEST_PASSWORD,
            "ledger",
            0,
            &test_hardware_wallet(0),
            &metadata,
            &test_hardware_view_access_key(0),
        )
        .unwrap();
    load_test_hardware_view_session(store, "ledger", &descriptor)
}

#[test]
fn scoped_and_global_exports_round_trip_in_another_vault() {
    let (dir, db, store) = desktop_store_with_vault();
    let owner = import_wallet_with_metadata(&store, TEST_WALLET_ID, "Owner");
    let evm = store
        .import_public_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_ONE, None, false)
        .unwrap();
    let tron = store
        .import_tron_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_TWO, None, true)
        .unwrap();
    let tron_row = PublicAccountMetadata {
        public_account_uuid: tron.tron_account_uuid,
        address: tron.address,
        scope: tron.scope,
        ..evm.clone()
    };

    // The global import also works from a hardware wallet after a session refresh.
    let view = add_hardware_wallet(&store);
    store
        .set_wallet_active_for_session(&owner, "ledger", false)
        .unwrap();
    let refreshed =
        view.clone_with_hardware_profile_session(view.hardware_profile_session().unwrap().clone());
    let evm_key = store
        .export_imported_account_key(TEST_PASSWORD, &owner, Evm, &evm)
        .unwrap();
    let tron_key = store
        .export_imported_account_key(TEST_PASSWORD, &refreshed, Tron, &tron_row)
        .unwrap();
    for key in [&evm_key, &tron_key] {
        assert_eq!(key.len(), 64);
        assert!(
            key.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }

    let (other_dir, other_db, other) = desktop_store_with_vault();
    let receiver = import_wallet_with_metadata(&other, "receiver", "Receiver");
    let restored_evm = other
        .import_public_account(TEST_PASSWORD, &receiver, &evm_key, None, false)
        .unwrap();
    let restored_tron = other
        .import_tron_account(TEST_PASSWORD, &receiver, &tron_key, None, false)
        .unwrap();
    assert_eq!(restored_evm.address, evm.address);
    assert_eq!(restored_tron.address, tron.address);

    store
        .delete_wallet_for_session(&refreshed, "ledger")
        .unwrap();
    assert_eq!(
        store
            .export_imported_account_key(TEST_PASSWORD, &refreshed, Tron, &tron_row)
            .err(),
        Some(Unavailable)
    );
    store
        .validate_imported_account(&owner, Tron, &tron_row)
        .unwrap();

    drop((store, db, other, other_db));
    fs::remove_dir_all(dir).unwrap();
    fs::remove_dir_all(other_dir).unwrap();
}

#[test]
fn export_requires_the_original_active_import_and_fresh_password() {
    let (dir, db, store) = desktop_store_with_vault();
    let owner = import_wallet_with_metadata(&store, "owner", "Owner");
    let other = import_wallet_with_metadata(&store, "other", "Other");
    let account = store
        .import_public_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_ONE, None, false)
        .unwrap();
    store
        .import_tron_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_ONE, None, false)
        .unwrap();
    let export =
        |password: &str, session: &DesktopViewSession, family, row: &PublicAccountMetadata| {
            store
                .export_imported_account_key(password, session, family, row)
                .err()
        };
    assert_eq!(export("wrong", &owner, Evm, &account), Some(WrongPassword));
    assert_eq!(
        export(TEST_PASSWORD, &other, Evm, &account),
        Some(Unavailable)
    );
    assert_eq!(
        export(TEST_PASSWORD, &owner, Tron, &account),
        Some(Unavailable)
    );
    let mut stale = account.clone();
    stale.scope = PublicAccountScope::Global;
    assert_eq!(
        export(TEST_PASSWORD, &owner, Evm, &stale),
        Some(Unavailable)
    );
    stale = account.clone();
    stale.address = Address::ZERO;
    assert_eq!(
        export(TEST_PASSWORD, &owner, Evm, &stale),
        Some(Unavailable)
    );

    // Even if the original secret still exists, its record is no longer an active import.
    for source in [
        PublicAccountSource::Derived,
        PublicAccountSource::HardwareDerived,
        PublicAccountSource::ExecutorDerived(ExecutorPublicAccountSource {
            chain_id: 1,
            index: 0,
            operation: ExecutorOperationId::random().unwrap(),
        }),
    ] {
        let changed = PublicAccountMetadata {
            source,
            ..account.clone()
        };
        let entry = public_account_metadata_record_entry(&owner.view, &changed).unwrap();
        db.put_desktop_wallet_vault_records(&[entry]).unwrap();
        assert_eq!(
            export(TEST_PASSWORD, &owner, Evm, &account),
            Some(Unavailable)
        );
    }

    drop((store, db));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn export_distinguishes_unreadable_secrets_mismatches_and_metadata_failures() {
    let (dir, db, store) = desktop_store_with_vault();
    let owner = import_wallet_with_metadata(&store, TEST_WALLET_ID, "Owner");
    let account = store
        .import_public_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_ONE, None, false)
        .unwrap();
    let second = store
        .import_public_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_TWO, None, false)
        .unwrap();
    let export = || {
        store
            .export_imported_account_key(TEST_PASSWORD, &owner, Evm, &account)
            .err()
    };
    let key = public_account_secret_record_key(&account.public_account_uuid);
    db.delete_desktop_wallet_vault_record(&key).unwrap();
    assert_eq!(export(), Some(Unreadable));
    db.put_desktop_wallet_vault_record(&key, &[0xc1]).unwrap();
    assert_eq!(export(), Some(Unreadable));

    let other_record = db
        .get_desktop_wallet_vault_record(&public_account_secret_record_key(
            &second.public_account_uuid,
        ))
        .unwrap()
        .unwrap();
    db.put_desktop_wallet_vault_record(&key, &other_record)
        .unwrap();
    assert_eq!(export(), Some(Unreadable));

    let spend = unlock_spend(&store.metadata().unwrap(), TEST_PASSWORD).unwrap();
    for (private_key, expected) in [([0; KEY_LEN], Unreadable), ([1; KEY_LEN], AddressMismatch)] {
        let secret = PublicAccountSecret { private_key };
        let entry = public_account_secret_record_entry(&spend, &account, &secret).unwrap();
        db.put_desktop_wallet_vault_records(&[entry]).unwrap();
        assert_eq!(export(), Some(expected));
    }
    let metadata_key = public_account_metadata_record_key(&account.public_account_uuid);
    db.put_desktop_wallet_vault_record(&metadata_key, &[0xc1])
        .unwrap();
    assert_eq!(export(), Some(Vault));

    drop((store, db));
    fs::remove_dir_all(dir).unwrap();
}
