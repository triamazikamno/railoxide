use super::super::*;
use super::helpers::*;
use super::software_context::add_passphrase_context;
use crate::DesktopWalletVaultDbExt as _;
use std::fs;

fn check_incoming_transfer(sender: &DesktopViewSession, observer: &DesktopViewSession) {
    use alloy::primitives::{Address, FixedBytes, U256};
    use railgun_wallet::{
        Note, NoteCiphertext, NoteOutputType, UtxoSource, WalletLogDelta, WalletUtxo,
        scan::{IndexedTransactCommitmentInput, WalletScanInputRows},
    };

    let sender = sender.scan_keys();
    let recipient = crate::parse_railgun_recipient(&observer.receive_address().unwrap()).unwrap();
    let token = Address::repeat_byte(7);
    let note = Note::new_change(recipient.master_public_key, token, U256::from(125), [1; 16]);
    let encrypted = NoteCiphertext::try_from_note(
        &note,
        &sender.address_data(),
        &recipient,
        &sender.viewing_private_key,
        NoteOutputType::Transfer,
    )
    .unwrap();
    let rows = WalletScanInputRows {
        transact_commitments: vec![IndexedTransactCommitmentInput {
            tree_number: 0,
            tree_position: 3,
            hash: note.commitment(),
            ciphertext: encrypted.ciphertext,
            blinded_sender_viewing_key: encrypted.blinded_sender_viewing_key,
            blinded_receiver_viewing_key: encrypted.blinded_receiver_viewing_key,
            annotation_data: encrypted.annotation_data,
            memo: encrypted.memo,
            source: UtxoSource {
                tx_hash: FixedBytes::repeat_byte(2),
                block_number: 100,
                block_timestamp: 1_700_000_000,
            },
        }],
        ..WalletScanInputRows::default()
    };
    assert!(WalletLogDelta::from_rows(&rows, &sender).utxos.is_empty());
    let incoming = WalletLogDelta::from_rows(&rows, &observer.scan_keys());
    let (_, totals) = crate::utxos::utxo_outputs_from_utxos(
        incoming.utxos.into_iter().map(WalletUtxo::new).collect(),
    );
    assert_eq!(totals.len(), 1);
    assert_eq!(totals[0].token, token.to_checksum(None));
    assert_eq!(totals[0].total, note.value.to_string());
}

#[test]
fn passphrase_viewing_key_round_trips_into_an_independent_vault() {
    let (source_dir, source_db, source) = desktop_store_with_vault();
    let base = import_wallet_with_metadata(&source, TEST_WALLET_ID, "Base");
    let child = add_passphrase_context(&source, &source_db, base.wallet_id());
    let address = source
        .load_view_session(TEST_PASSWORD, &child.wallet_uuid)
        .unwrap()
        .receive_address()
        .unwrap();
    let key = source
        .export_wallet_shareable_viewing_key_for_context(TEST_PASSWORD, &child.wallet_uuid)
        .unwrap();
    drop((source, source_db));
    fs::remove_dir_all(source_dir).unwrap();

    let (root, db, store) = desktop_store_with_vault();
    assert_eq!(viewing_key_address(&key).unwrap(), address);
    store
        .import_viewing_key(TEST_PASSWORD, "observer", "First", &key, false)
        .unwrap();
    let first = store
        .unlock_first_view_session(TEST_PASSWORD)
        .unwrap()
        .unwrap();
    assert_eq!(first.receive_address().unwrap(), address);
    check_incoming_transfer(&base, &first);
    assert_eq!(store.list_all_public_accounts(&first).unwrap().len(), 0);
    assert!(
        db.get_desktop_wallet_vault_record(&wallet_spend_record_key(first.wallet_id()))
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        store.export_wallet_mnemonic_for_context(TEST_PASSWORD, first.wallet_id()),
        Err(VaultError::WalletMnemonicUnavailable)
    ));
    assert!(matches!(
        store.export_hardware_wallet_shareable_viewing_key(
            TEST_PASSWORD,
            first.wallet_id(),
            Some(&first)
        ),
        Err(VaultError::HardwareWalletViewRequiresDevice)
    ));

    // The session remains open, but an old password must no longer authorize export.
    let current = "rotated password";
    store.reencrypt_vault(TEST_PASSWORD, current).unwrap();
    assert!(matches!(
        store.export_wallet_shareable_viewing_key(TEST_PASSWORD, first.wallet_id()),
        Err(VaultError::UnlockFailed)
    ));
    let exported = store
        .export_wallet_shareable_viewing_key(current, first.wallet_id())
        .unwrap();
    store
        .import_viewing_key(current, "second", "Second", &exported, true)
        .unwrap();
    let second = store.load_view_session(current, "second").unwrap();
    assert_eq!(second.receive_address().unwrap(), address);
    assert!(second.proof_maintenance_enabled());
    assert!(
        !store
            .load_view_session(current, first.wallet_id())
            .unwrap()
            .proof_maintenance_enabled()
    );

    drop((store, db));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_viewing_import_never_replaces_or_partially_installs_a_wallet() {
    let (root, db, store) = desktop_store_with_vault();
    let original = import_wallet_with_metadata(&store, TEST_WALLET_ID, "Original");
    let key = store
        .export_wallet_shareable_viewing_key(TEST_PASSWORD, original.wallet_id())
        .unwrap();
    // The last insert collides after both encrypted records have been staged.
    db.put_desktop_wallet_vault_records(&[
        wallet_chain_index_complete_record_entry("collision").unwrap()
    ])
    .unwrap();
    let before = db.list_desktop_wallet_vault_records("").unwrap();
    let invalid = store
        .import_viewing_key(TEST_PASSWORD, "new", "New", "invalid input", false)
        .unwrap_err();
    assert_eq!(invalid.to_string(), "Invalid RAILGUN viewing key");
    assert!(std::error::Error::source(&invalid).is_none());
    assert!(matches!(
        store.import_viewing_key("wrong", "new", "New", &key, false),
        Err(VaultError::UnlockFailed)
    ));
    assert!(matches!(
        store.import_viewing_key(TEST_PASSWORD, "new", " original ", &key, false),
        Err(VaultError::DuplicateWalletLabel)
    ));
    for existing in [original.wallet_id(), "collision"] {
        assert!(matches!(
            store.import_viewing_key(TEST_PASSWORD, existing, "New", &key, false),
            Err(VaultError::DuplicateWalletUuid)
        ));
    }
    // Avoid dumping vault records on failure.
    assert!(before.eq(&db.list_desktop_wallet_vault_records("").unwrap()));
    assert!(store.load_view_session(TEST_PASSWORD, "collision").is_err());
    drop((store, db));
    fs::remove_dir_all(root).unwrap();
}
