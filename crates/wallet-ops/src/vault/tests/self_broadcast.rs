use super::super::*;
use super::helpers::*;
use std::fs;

#[test]
fn self_broadcast_prefers_local_then_display_order_and_rechecks_the_retained_owner() {
    let (root, db, store) = desktop_store_with_vault();
    // The test wallets share a mnemonic, so their initial derived accounts collide.
    let spender = Arc::new(import_wallet_with_metadata(&store, "a", "Spender"));
    let first = import_wallet_with_metadata(&store, "b", "First");
    let second = import_wallet_with_metadata(&store, "c", "Second");
    let global = store
        .import_public_account(TEST_PASSWORD, &first, IMPORT_PRIVATE_KEY_ONE, None, true)
        .unwrap();
    let payer = store
        .import_public_account(TEST_PASSWORD, &first, IMPORT_PRIVATE_KEY_TWO, None, false)
        .unwrap();
    let duplicate = store
        .import_public_account(TEST_PASSWORD, &second, IMPORT_PRIVATE_KEY_TWO, None, false)
        .unwrap();
    let derived = store
        .add_derived_public_account(TEST_PASSWORD, &second, None)
        .unwrap();
    let local = store
        .list_active_public_accounts_for_session(&spender)
        .unwrap();
    let additional = store.additional_self_broadcast_accounts(&spender).unwrap();
    assert!(!additional.contains(&global));
    let choices = self_broadcast_accounts(&local, &additional, 1, false, None);
    assert_eq!(choices[..local.len()], local);
    assert_eq!(choices[local.len()..], [payer.clone(), derived.clone()]);
    let resolve =
        |payer: &PublicAccountMetadata| store.self_broadcast_payer_view(&spender, payer, 1);
    assert!(Arc::ptr_eq(&spender, &resolve(&global).unwrap()));
    assert_eq!(resolve(&derived).unwrap().wallet_id(), second.wallet_id());
    let mut substituted = payer.clone();
    substituted.scope.clone_from(&duplicate.scope);
    assert!(resolve(&substituted).is_err());
    store
        .deactivate_wallet(TEST_PASSWORD, first.wallet_id())
        .unwrap();
    store
        .deactivate_derived_public_account(&second, &derived.public_account_uuid)
        .unwrap();
    let additional = store.additional_self_broadcast_accounts(&spender).unwrap();
    assert_eq!(
        self_broadcast_accounts(&local, &additional, 1, false, None)[local.len()..],
        [duplicate]
    );
    assert!(resolve(&payer).is_err());
    assert!(resolve(&derived).is_err());
    drop(store);
    drop(db);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn self_broadcast_filters_the_route_before_resolving_duplicate_addresses() {
    let (root, db, store) = desktop_store_with_vault();
    let owner = Arc::new(import_wallet_with_metadata(&store, "owner", "Owner"));
    let payer = store
        .import_public_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_ONE, None, false)
        .unwrap();
    let (spender, hardware) = hardware_wallet_with_account(&store, payer.address);
    let imported = store
        .import_public_account(TEST_PASSWORD, &spender, IMPORT_PRIVATE_KEY_TWO, None, false)
        .unwrap();
    assert_eq!(
        store.additional_self_broadcast_accounts(&owner).unwrap(),
        [] as [PublicAccountMetadata; 0]
    );
    assert!(
        store
            .self_broadcast_payer_view(&owner, &imported, 1)
            .is_err()
    );
    let additional = store.additional_self_broadcast_accounts(&spender).unwrap();
    let retained = |local, sponsored, executor| {
        self_broadcast_accounts(&[local], &additional, 1, sponsored, executor)
            .into_iter()
            .find(|account| account.address == payer.address)
            .unwrap()
    };
    assert_eq!(retained(hardware.clone(), false, None), hardware);
    assert_eq!(
        retained(hardware.clone(), false, Some(WalletSource::LedgerDerived)),
        payer
    );
    assert_eq!(retained(hardware.clone(), true, None), payer);
    let stealth = |chain_id| PublicAccountMetadata {
        source: PublicAccountSource::ExecutorDerived(ExecutorPublicAccountSource {
            chain_id,
            index: 0,
            operation: ExecutorOperationId::random().unwrap(),
        }),
        hardware_descriptor: None,
        ..hardware.clone()
    };
    let on_chain = stealth(1);
    assert_eq!(retained(on_chain.clone(), false, None), on_chain);
    assert_eq!(
        retained(on_chain.clone(), false, Some(WalletSource::Imported)),
        on_chain
    );
    assert_eq!(
        retained(on_chain, false, Some(WalletSource::TrezorDerived)),
        payer
    );
    assert_eq!(retained(stealth(137), false, None), payer);
    drop(store);
    drop(db);
    fs::remove_dir_all(root).unwrap();
}

fn hardware_wallet_with_account(
    store: &DesktopVaultStore,
    address: Address,
) -> (DesktopViewSession, PublicAccountMetadata) {
    let descriptor = test_hardware_descriptor(0);
    let metadata = store
        .new_hardware_wallet_metadata(TEST_PASSWORD, "device", "Device", descriptor.clone())
        .unwrap();
    store
        .store_hardware_derived_wallet_with_metadata(
            TEST_PASSWORD,
            "device",
            0,
            &test_hardware_wallet(0),
            &metadata,
            &test_hardware_view_access_key(0),
        )
        .unwrap();
    let spender = load_test_hardware_view_session(store, "device", &descriptor);
    let hardware = store
        .add_hardware_public_account(
            &spender,
            &crate::hardware::ConfirmedHardwarePublicAccount::new_for_tests(
                HardwarePublicAccountDescriptor::for_device_index(HardwareDeviceKind::Ledger, 0)
                    .unwrap(),
                address,
            ),
            None,
        )
        .unwrap();
    (spender, hardware)
}

fn self_broadcast_attempt(payer: Address, fee: u128) -> alloy::rpc::types::TransactionRequest {
    crate::desktop::self_broadcast_transaction_request(
        1,
        payer,
        alloy::rpc::types::TransactionRequest::default()
            .to(Address::ZERO)
            .gas_limit(21_000),
        fee,
        1,
        0,
    )
    .unwrap()
}

#[tokio::test]
async fn self_broadcast_signs_under_the_payer_owner_and_rechecks_it_for_replacements() {
    use crate::desktop::SelfBroadcastPayer;
    use alloy::consensus::{TxEnvelope, transaction::SignerRecoverable};
    use alloy::eips::Decodable2718;

    let (root, db, store) = desktop_store_with_vault();
    let spender = Arc::new(import_wallet_with_metadata(&store, "spender", "Spender"));
    let owner = import_wallet_with_metadata(&store, "owner", "Owner");
    let payer = store
        .import_public_account(TEST_PASSWORD, &owner, IMPORT_PRIVATE_KEY_ONE, None, false)
        .unwrap();
    let for_action = |origin| SelfBroadcastPayer::for_action(&store, &spender, &payer, 1, origin);
    assert!(for_action(Some("https://example.org")).is_err());
    assert!(
        crate::desktop::blocked_shield_refund_payer(
            &store,
            &spender,
            &payer.public_account_uuid,
            payer.address,
        )
        .is_err()
    );
    let signer = for_action(None)
        .unwrap()
        .admit(
            Some(TEST_PASSWORD),
            None,
            None,
            None,
            None,
            crate::OperationHttpClient::direct_for_tests(),
        )
        .await
        .unwrap();
    let attempt = |fee| self_broadcast_attempt(payer.address, fee);
    let signed = signer
        .sign_transaction_request(attempt(2), "test")
        .await
        .unwrap();
    let transaction = TxEnvelope::decode_2718(&mut signed.as_slice()).unwrap();
    assert_eq!(transaction.recover_signer().unwrap(), payer.address);

    store
        .deactivate_wallet(TEST_PASSWORD, owner.wallet_id())
        .unwrap();
    assert!(
        signer
            .sign_transaction_request(attempt(4), "test")
            .await
            .is_err()
    );

    drop(signer);
    drop(store);
    drop(db);
    fs::remove_dir_all(root).unwrap();
}
