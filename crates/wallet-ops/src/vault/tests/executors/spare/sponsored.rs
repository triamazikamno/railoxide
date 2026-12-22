//! The sponsored session's executor route against a real owner: which outer request it signs,
//! what each relay attempt records, what it never locks, and what signing again after a
//! restart requires.

use super::*;
use crate::desktop::executors::IssueRetry;
use crate::desktop::{
    SponsoredInputHold, self_broadcast_transaction_request, sponsored_executor_identity,
    sponsored_outcome_with_executor_state,
};
use alloy::consensus::{Transaction as _, TxEnvelope};
use alloy::network::{EthereumWallet, NetworkTransactionBuilder, TransactionBuilder};
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;

fn password() -> crate::DesktopPrivateSpendAuthorization {
    crate::DesktopPrivateSpendAuthorization::VaultPassword(Zeroizing::new(TEST_PASSWORD.into()))
}

fn sponsored_input(view: &DesktopViewSession) -> (Utxo, B256) {
    let input = Utxo::new(
        broadcaster_core::notes::Note::new_change(
            view.scan_keys().master_public_key,
            Address::repeat_byte(2),
            U256::from(9),
            [7; 16],
        ),
        0,
        0,
        UtxoSource {
            tx_hash: B256::ZERO,
            block_number: 0,
            block_timestamp: 0,
        },
        UtxoCommitmentKind::Shield,
    );
    let nullifier = B256::from(input.nullifier(view.scan_keys().nullifying_key));
    (input, nullifier)
}

/// An `execute` on `prepared`'s executor that spends `nullifier`. `round` varies the payload.
fn execute_call(
    prepared: &crate::PreparedExecutorOperation,
    nullifier: B256,
    round: usize,
) -> railgun_wallet::TransactionCall {
    let executor = prepared.context().executor;
    railgun_wallet::TransactionCall {
        to: executor,
        data: RelayAdapt7702::executeCall {
            _transactions: vec![Transaction {
                proof: SnarkProof::default(),
                merkleRoot: B256::ZERO,
                nullifiers: vec![nullifier],
                commitments: vec![B256::repeat_byte(8); round],
                boundParams: BoundParams::new_transact(0, 0, 1, Vec::new(), executor, B256::ZERO),
                unshieldPreimage: CommitmentPreimage::empty(),
            }],
            _actionData: RelayAdapt7702ActionData {
                requireSuccess: true,
                minGasLimit: U256::ZERO,
                calls: Vec::new(),
            },
            _nonce: prepared.context().execution_nonce,
            _signature: Bytes::new(),
        }
        .abi_encode()
        .into(),
    }
}

/// `transaction` as the sponsored session signs it for a software `payer`.
async fn sign_as(payer: &PrivateKeySigner, transaction: TransactionRequest) -> TxEnvelope {
    self_broadcast_transaction_request(1, payer.address(), transaction, 2, 1, 0)
        .unwrap()
        .with_gas_limit(1_000_000)
        .build(&EthereumWallet::from(payer.clone()))
        .await
        .unwrap()
}

#[tokio::test]
async fn builder_sponsorship_is_refused_outside_send_and_unshield_before_reserving() {
    let rpc = Rpc::start().await;
    let (root, db, vault) = desktop_store_with_vault();
    let view = Arc::new(import_wallet_with_metadata(
        &vault,
        TEST_WALLET_ID,
        "Wallet",
    ));
    let owner = ExecutorOwner::new(
        0,
        db.clone(),
        view.clone(),
        chain(&rpc),
        HttpContext::direct_for_tests(),
    )
    .unwrap();
    let store = ExecutorStore::new(db.clone(), view.clone(), 1).unwrap();
    let client = crate::OperationHttpClient::direct_for_tests();
    let payer = vault
        .add_derived_public_account(TEST_PASSWORD, &view, None)
        .unwrap();

    // Swaps, recovery and native shield reserve through entries that refuse sponsorship.
    assert!(
        owner
            .prepare_operation(
                ExecutorOperationId::random().unwrap(),
                ExecutorDelivery::SelfBroadcast {
                    payer: Box::new(payer.clone()),
                    sponsored: true,
                },
                &password(),
                &[],
                None,
                client,
            )
            .await
            .is_err()
    );
    for action in [
        crate::SponsoredActionKind::BlockedShield,
        crate::SponsoredActionKind::PublicAction,
    ] {
        assert!(
            owner
                .prepare_sponsored_operation(
                    ExecutorOperationId::random().unwrap(),
                    action,
                    &payer,
                    &password(),
                    &[],
                    None,
                    client,
                )
                .await
                .is_err()
        );
    }
    assert_eq!(store.records().unwrap(), [] as [ExecutorRecord; 0]);
    owner.shutdown().await;
    drop(owner);
    drop(store);
    drop(view);
    drop(vault);
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn sponsored_executor_attempts_record_their_hash_and_leave_inputs_to_the_owner() {
    let rpc = Rpc::start().await;
    let (root, db, vault) = desktop_store_with_vault();
    let view = Arc::new(import_wallet_with_metadata(
        &vault,
        TEST_WALLET_ID,
        "Wallet",
    ));
    let owner = Arc::new(
        ExecutorOwner::new(
            0,
            db.clone(),
            view.clone(),
            chain(&rpc),
            HttpContext::direct_for_tests(),
        )
        .unwrap(),
    );
    let store = ExecutorStore::new(db.clone(), view.clone(), 1).unwrap();
    let client = crate::OperationHttpClient::direct_for_tests();
    let authorization = password();
    let payer = IMPORT_PRIVATE_KEY_ONE.parse::<PrivateKeySigner>().unwrap();
    let signer_account = vault
        .import_public_account(TEST_PASSWORD, &view, IMPORT_PRIVATE_KEY_ONE, None, false)
        .unwrap();
    let operation = ExecutorOperationId::random().unwrap();
    let prepared = owner
        .prepare_sponsored_operation(
            operation,
            crate::SponsoredActionKind::Send,
            &signer_account,
            &authorization,
            &[ExecutorAsset::Native],
            Some("Sponsored Send"),
            client,
        )
        .await
        .unwrap();
    let (input, nullifier) = sponsored_input(&view);
    let mut retry = IssueRetry::default();
    let first = owner
        .issue_operation_retrying(
            &prepared,
            &execute_call(&prepared, nullifier, 0),
            std::slice::from_ref(&input),
            &authorization,
            &mut retry,
            client,
        )
        .await
        .unwrap();
    let issued = owner
        .issue_operation_retrying(
            &prepared,
            &execute_call(&prepared, nullifier, 1),
            std::slice::from_ref(&input),
            &authorization,
            &mut retry,
            client,
        )
        .await
        .unwrap();
    assert_eq!(issued.transaction().from, Some(payer.address()));
    // Revalidation keeps admitting the issued preparation.
    owner.validate_preparation(&prepared).unwrap();
    // The operation's own reservation stays spendable by it and by nothing else.
    assert_eq!(
        owner
            .inputs_for_preparation(vec![input.clone()], &prepared)
            .unwrap()
            .len(),
        1
    );
    assert!(
        owner
            .available_inputs(vec![input.clone()])
            .unwrap()
            .is_empty()
    );
    let payload = (operation, issued.payload_hash());
    let record = || {
        store
            .records()
            .unwrap()
            .into_iter()
            .find(|record| record.operation() == operation)
            .unwrap()
    };
    let sent = || {
        record()
            .issued()
            .iter()
            .find(|sent| sent.hash() == issued.payload_hash())
            .unwrap()
            .transaction_hashes()
            .to_vec()
    };
    let reserved = || {
        record()
            .reserved_inputs()
            .iter()
            .any(|reserved| reserved.matches(&input))
    };

    // Only the final build's payload is signed; anything else is refused before a relay sees it.
    let identity = sponsored_executor_identity(&owner, issued.transaction(), payload).unwrap();
    assert!(sponsored_executor_identity(&owner, first.transaction(), payload).is_err());
    assert!(
        sponsored_executor_identity(
            &owner,
            issued.transaction(),
            (
                ExecutorOperationId::random().unwrap(),
                issued.payload_hash()
            ),
        )
        .is_err()
    );
    let unrelated = TransactionRequest::default()
        .to(Address::repeat_byte(9))
        .input(Bytes::from_static(&[1]).into());
    assert!(owner.transaction_identity(&unrelated).unwrap().is_none());
    assert!(sponsored_executor_identity(&owner, &unrelated, payload).is_err());

    // Signed as is, the issued request keeps the executor's delegation in an EIP-7702 envelope.
    // A request without an authorization signs as EIP-1559.
    let delegating = sign_as(&payer, issued.transaction().clone()).await;
    assert!(delegating.is_eip7702());
    assert_eq!(
        delegating.authorization_list(),
        issued.transaction().authorization_list.as_deref()
    );
    assert!(sign_as(&payer, unrelated).await.is_eip1559());

    // The direct route locks its inputs at relay acceptance and renewal; the executor route
    // takes neither lock.
    let inputs = [input.clone()];
    assert_eq!(
        SponsoredInputHold::PendingSpent(&inputs)
            .pending_spent_inputs()
            .map(<[Utxo]>::len),
        Some(1)
    );
    let hold = SponsoredInputHold::Executor {
        owner: Arc::clone(&owner),
        identity,
    };
    assert!(hold.pending_spent_inputs().is_none());

    // Before the first handoff the issued payload already reserves the inputs.
    assert!(reserved());
    assert_eq!(sent(), [] as [B256; 0]);
    let outer = B256::repeat_byte(0x51);
    hold.before_attempt(outer).unwrap();
    assert_eq!(sent(), [outer]);
    // A retry of the recorded hash neither rewrites the record nor wakes observers.
    let mut changes = owner.subscribe();
    changes.borrow_and_update();
    let stored = || {
        db.list_desktop_wallet_vault_records(&crate::vault::executors::executor_operation_prefix(
            view.wallet_id(),
            1,
        ))
        .unwrap()
    };
    let before = stored();
    hold.before_attempt(outer).unwrap();
    assert!(!changes.has_changed().unwrap());
    assert_eq!(stored(), before);
    // A release between attempts is undone by the next attempt, before its fan-out.
    owner.release_input_lock(operation).unwrap();
    assert!(!reserved());
    changes.borrow_and_update();
    hold.before_attempt(outer).unwrap();
    assert!(changes.has_changed().unwrap());
    assert_eq!(sent(), [outer]);
    assert!(reserved());
    assert_eq!(record().issued().len(), 2);

    // The receipt of an unresolved payload carries it, still finalizing.
    let canonical = crate::SponsoredSelfBroadcastSessionOutcome::CanonicalReceipt(
        crate::SelfBroadcastReceipt {
            receipt: crate::TxReceiptOutput {
                tx_hash: outer.to_string(),
                status: true,
                block_number: 10,
                gas_used: 21_000,
                contract_address: None,
            },
            executor: None,
        },
    );
    let outcome = sponsored_outcome_with_executor_state(canonical.clone(), &hold);
    assert_eq!(
        outcome.receipt().and_then(|receipt| receipt.executor),
        Some(crate::SelfBroadcastExecution {
            identity,
            state: crate::vault::ExecutorPayloadState::Pending,
        })
    );
    assert_eq!(
        outcome
            .receipt()
            .and_then(crate::SelfBroadcastReceipt::finalization),
        Some(crate::Finalization::Finalizing)
    );
    drop(hold);

    // An attempt whose hash can't be recorded makes no relay submission.
    owner.shutdown().await;
    let hold = SponsoredInputHold::Executor {
        owner: Arc::clone(&owner),
        identity,
    };
    assert!(hold.before_attempt(B256::repeat_byte(0x52)).is_err());
    assert_eq!(sent(), [outer]);
    drop(hold);
    drop(owner);

    // After a restart the payload has executed. Signing again reads the account first, resolves
    // the payload and signs nothing more.
    rpc.set_delegated_account(
        prepared.context().executor,
        prepared.context().delegate,
        U256::ONE,
    );
    let restarted = Arc::new(
        ExecutorOwner::new(
            1,
            db.clone(),
            view.clone(),
            chain(&rpc),
            HttpContext::direct_for_tests(),
        )
        .unwrap(),
    );
    let again = restarted
        .prepare_sponsored_operation(
            operation,
            crate::SponsoredActionKind::Send,
            &signer_account,
            &authorization,
            &[ExecutorAsset::Native],
            Some("Sponsored Send"),
            client,
        )
        .await
        .unwrap();
    let error = restarted
        .issue_operation(
            &again,
            &execute_call(&again, nullifier, 2),
            std::slice::from_ref(&input),
            &authorization,
            client,
        )
        .await
        .err()
        .expect("an executed payload is not signed again");
    assert!(
        format!("{error:#}").contains("already completed"),
        "{error:#}"
    );
    assert_eq!(
        record().payload_state(issued.payload_hash()),
        Some(crate::vault::ExecutorPayloadState::Resolved)
    );
    assert_eq!(record().issued().len(), 2);
    restarted.shutdown().await;
    drop(restarted);
    // The resolution is persisted: a fresh owner that reads no account reports it.
    let reopened = Arc::new(
        ExecutorOwner::new(
            2,
            db.clone(),
            view.clone(),
            chain(&rpc),
            HttpContext::direct_for_tests(),
        )
        .unwrap(),
    );
    assert_eq!(
        reopened.payload_state(identity),
        crate::vault::ExecutorPayloadState::Resolved
    );
    let hold = SponsoredInputHold::Executor {
        owner: Arc::clone(&reopened),
        identity,
    };
    let outcome = sponsored_outcome_with_executor_state(canonical, &hold);
    assert_eq!(
        outcome
            .receipt()
            .and_then(crate::SelfBroadcastReceipt::finalization),
        Some(crate::Finalization::Confirmed)
    );
    drop(hold);
    reopened.shutdown().await;
    drop(reopened);
    drop(store);
    drop(view);
    drop(vault);
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn hardware_sponsored_executor_route_keeps_one_approval_for_proofs_issuance_and_its_payer() {
    use super::hardware::{authorize, hardware_view};
    use crate::HardwareExecutorAction;
    let descriptor = test_hardware_descriptor(1);
    let rpc = Rpc::start().await;
    let (root, db, vault) = desktop_store_with_vault();
    let vault = Arc::new(vault);
    let view = hardware_view(&vault, &descriptor);
    let chain = chain(&rpc);
    let owner = Arc::new(
        ExecutorOwner::new(
            0,
            db.clone(),
            view.clone(),
            chain.clone(),
            HttpContext::direct_for_tests(),
        )
        .unwrap(),
    );
    let store = ExecutorStore::new(db.clone(), view.clone(), 1).unwrap();
    let client = crate::OperationHttpClient::direct_for_tests();
    let (payer, native) = super::hardware::overlapping_payers(&vault, &view, &descriptor);
    assert!(
        crate::desktop::validate_sponsored_payer(&vault, &view, &native, 1, None, native.address)
            .is_err()
    );
    crate::desktop::validate_sponsored_payer(&vault, &view, &payer, 1, None, payer.address)
        .unwrap();
    let operation = ExecutorOperationId::random().unwrap();
    let assets = [ExecutorAsset::Native];

    // An executor approval without its payer reserves nothing.
    let without_payer = authorize(
        &owner,
        &view,
        &descriptor,
        HardwareExecutorAction::Execute(operation),
    );
    let error = owner
        .prepare_sponsored_operation(
            operation,
            crate::SponsoredActionKind::Unshield,
            &payer,
            &without_payer,
            &assets,
            None,
            client,
        )
        .await
        .err()
        .expect("the outer signer needs its own approval");
    assert!(
        format!("{error:#}").contains("Authorize the reviewed software or imported gas payer"),
        "{error:#}"
    );
    assert_eq!(store.records().unwrap(), [] as [ExecutorRecord; 0]);
    drop(without_payer);

    let authorization =
        super::hardware::authorize_with_payer(&owner, &view, &descriptor, operation, &payer);
    assert!(
        owner
            .prepare_sponsored_operation(
                operation,
                crate::SponsoredActionKind::Unshield,
                &native,
                &authorization,
                &assets,
                None,
                client,
            )
            .await
            .is_err()
    );
    assert_eq!(store.records().unwrap(), [] as [ExecutorRecord; 0]);
    let prepared = owner
        .prepare_sponsored_operation(
            operation,
            crate::SponsoredActionKind::Unshield,
            &payer,
            &authorization,
            &assets,
            Some("Sponsored Unshield"),
            client,
        )
        .await
        .unwrap();

    // Proofs borrow the private signer, which leaves the approval for both builds' issuance.
    assert!(
        authorization
            .signer(&vault, &view, "sponsored private action")
            .is_ok()
    );
    let (input, nullifier) = sponsored_input(&view);
    let mut retry = IssueRetry::default();
    for round in 0..2 {
        let issued = owner
            .issue_operation_retrying(
                &prepared,
                &execute_call(&prepared, nullifier, round),
                std::slice::from_ref(&input),
                &authorization,
                &mut retry,
                client,
            )
            .await
            .unwrap();
        assert_eq!(issued.transaction().from, Some(payer.address));
    }

    // The same approval admits its reviewed payer as the outer signer.
    let signer = crate::public_wallet::admitted_gas_payer_signer(
        &vault,
        &view,
        &authorization,
        &payer,
        Some(&owner),
        chain.chain_id,
        client,
    )
    .await
    .unwrap();
    assert_eq!(signer.address(), payer.address);

    drop(signer);
    drop(authorization);
    owner.shutdown().await;
    drop(owner);
    drop(store);
    drop(view);
    drop(vault);
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}
