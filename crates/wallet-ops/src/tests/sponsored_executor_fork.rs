//! Opt-in mainnet-fork checks of the sponsored executor route, for a Send and for an Unshield
//! with unwrap. A signer with no balance and no code gets the feeless delegated estimate of the
//! issued type-4 request, is then funded by a plain 21,000-gas transfer, as the builder's
//! bundle does, and sends the outer transaction, which pays the builder through the coinbase
//! payer. Executor reconciliation then records the outcome:
//!
//! `ETH_FORK_RPC_URL=<mainnet RPC> cargo test -p wallet-ops sponsored_executor_fork -- --ignored --nocapture`
//!
//! The signer is Railgun's bypass origin, `0x…dEaD`, so Railgun accepts the synthetic proofs.
//! It is impersonated, so anvil names the outer hash only once the transaction is in its pool.
//! The hash is recorded then, with automine off, before the transaction is mined.

use std::sync::Arc;

use alloy::eips::BlockNumberOrTag;
use alloy::eips::eip7702::constants::EIP7702_DELEGATION_DESIGNATOR;
use alloy::network::TransactionBuilder;
use alloy::primitives::{Address, B256, Bytes, FixedBytes, U256};
use alloy::providers::{DynProvider, Provider, ProviderBuilder};
use alloy::rpc::types::TransactionRequest;
use alloy::sol_types::SolCall;
use broadcaster_core::contracts::railgun::{RelayAdapt7702, RelayAdapt7702ActionData};
use local_db::{DbConfig, DbStore};
use railgun_wallet::{Utxo, UtxoCommitmentKind, UtxoSource};
use zeroize::Zeroizing;

use super::cow_fork::{
    ForkChain, MULTICALL3, VERIFICATION_BYPASS, synthetic_transaction, unshield_to,
};
use super::helpers::{TEST_MNEMONIC, TEST_PASSWORD, temp_db_root};
use crate::desktop::executors::{IssueRetry, estimate_delegated_gas};
use crate::desktop::{self_broadcast_transaction_request, sponsored_executor_identity};
use crate::vault::{
    DesktopVaultStore, ExecutorOperationId, ExecutorPayloadState, KdfParams, WalletSource,
};
use crate::{
    CompositeRelayAction, CompositeRelayActionToken, CompositeRelayActions,
    DesktopPrivateSpendAuthorization, ExecutorAsset, ExecutorOwner, HttpContext, RpcChainRoute,
    SponsoredActionKind, gross_up_sponsorship_payment,
};

/// The first build's builder payment, 0.001 ETH. The second build pays twice that.
const FIRST_PAYMENT: u64 = 1_000_000_000_000_000;

async fn anvil(
    provider: &DynProvider,
    method: &'static str,
    params: impl alloy::rpc::json_rpc::RpcSend,
) {
    let _: serde_json::Value = provider
        .raw_request(method.into(), params)
        .await
        .unwrap_or_else(|error| panic!("{method}: {error}"));
}

async fn unfunded_fork_payer(
    store: &DesktopVaultStore,
    fork: &ForkChain,
    provider: &DynProvider,
) -> crate::vault::PublicAccountMetadata {
    let signer = VERIFICATION_BYPASS;
    let payer =
        super::helpers::public_account("fork", signer, crate::vault::PublicAccountStatus::Active);
    store.store_impersonated_account_for_test(TEST_PASSWORD, &payer);
    anvil(provider, "anvil_setBalance", (signer, U256::ZERO)).await;
    assert!(fork.code(signer).await.is_empty(), "the signer has no code");
    payer
}

/// A sponsored `action` from a software wallet's executor owner on a mainnet fork. An Unshield
/// with unwrap delivers `delivered`'s native amount to its recipient.
async fn sponsored_executor_completes(
    label: &str,
    action: SponsoredActionKind,
    delivered: Option<(Address, U256)>,
) {
    let fork = ForkChain::start().await;
    let provider = ProviderBuilder::new().connect_http(fork.url()).erased();
    let root = temp_db_root();
    let db = Arc::new(
        DbStore::open(DbConfig {
            root_dir: root.clone(),
        })
        .expect("open db"),
    );
    let store = DesktopVaultStore::from_db(Arc::clone(&db));
    store
        .create_vault_with_params(TEST_PASSWORD, KdfParams::new(1024, 1, 1))
        .expect("create vault");
    let wallet_id = "sponsored-executor-fork";
    let metadata = store
        .new_wallet_metadata(TEST_PASSWORD, wallet_id, 0, WalletSource::Imported, "Fork")
        .expect("wallet metadata");
    store
        .import_wallet_mnemonic_with_metadata(
            TEST_PASSWORD,
            wallet_id,
            0,
            "english",
            TEST_MNEMONIC,
            &metadata,
        )
        .expect("import wallet");
    let view = Arc::new(
        store
            .load_view_session(TEST_PASSWORD, wallet_id)
            .expect("view session"),
    );
    let mut chain =
        crate::settings::build_effective_chain_configs(&crate::settings::WalletSettings::default())
            .unwrap()
            .get(1)
            .cloned()
            .unwrap();
    chain.rpc_route = RpcChainRoute::new(1, vec![fork.url()]).with_multicall(MULTICALL3);
    let owner = ExecutorOwner::new(
        0,
        Arc::clone(&db),
        Arc::clone(&view),
        chain.clone(),
        HttpContext::direct_for_tests(),
    )
    .expect("executor owner");
    let client = crate::OperationHttpClient::direct_for_tests();
    let authorization =
        DesktopPrivateSpendAuthorization::VaultPassword(Zeroizing::new(TEST_PASSWORD.into()));
    let wrapped = crate::amounts::wrapped_native_token_for_chain(1).unwrap();
    let coinbase_payer = chain
        .require_railgun()
        .unwrap()
        .coinbase_payer
        .expect("mainnet coinbase payer");

    let payer = unfunded_fork_payer(&store, &fork, &provider).await;
    let signer = payer.address;
    let operation = ExecutorOperationId::random().unwrap();
    let prepared = owner
        .prepare_sponsored_operation(
            operation,
            action,
            &payer,
            &authorization,
            &[ExecutorAsset::Native, ExecutorAsset::Erc20(wrapped)],
            Some("Sponsored fork"),
            client,
        )
        .await
        .expect("reserve the sponsored executor");
    let executor = prepared.context().executor;

    // Synthetic notes at the current root. Leaf positions past a tree's capacity have never
    // been nullified on chain. A Send's private part is a change-only transaction of its own.
    let tree = fork.railgun_tree().await;
    let note = |position: u64| {
        Utxo::new(
            broadcaster_core::notes::Note::new_change(
                view.scan_keys().master_public_key,
                wrapped,
                U256::from(FIRST_PAYMENT) * U256::from(100),
                [7; 16],
            ),
            u32::from(tree.number),
            position,
            UtxoSource {
                tx_hash: B256::ZERO,
                block_number: 0,
                block_timestamp: 0,
            },
            UtxoCommitmentKind::Shield,
        )
    };
    let nullifier = |note: &Utxo| B256::from(note.nullifier(view.scan_keys().nullifying_key));
    let inputs = if delivered.is_some() {
        vec![note(1 << 20)]
    } else {
        vec![note(1 << 20), note((1 << 20) + 1)]
    };
    // The calls a sponsored plan routes through the executor, as production builds them.
    let call = |builder_payment: U256| {
        let mut calls = vec![
            CompositeRelayAction::UnwrapBase {
                amount: builder_payment,
            },
            CompositeRelayAction::Transfer {
                token: CompositeRelayActionToken::BaseNative,
                recipient: coinbase_payer,
                amount: builder_payment,
            },
        ];
        let mut unshielded = builder_payment;
        if let Some((recipient, amount)) = delivered {
            calls.extend([
                CompositeRelayAction::UnwrapBase { amount },
                CompositeRelayAction::Transfer {
                    token: CompositeRelayActionToken::BaseNative,
                    recipient,
                    amount,
                },
            ]);
            unshielded += amount;
        }
        let actions = CompositeRelayActions {
            min_gas_limit: U256::ZERO,
            calls,
        }
        .action_data(executor, FixedBytes::ZERO)
        .unwrap();
        let mut transactions = inputs[..inputs.len() - 1]
            .iter()
            .map(|input| synthetic_transaction(tree, nullifier(input), executor, None))
            .collect::<Vec<_>>();
        // Railgun keeps its unshield fee from the wrapped native it sends the executor.
        transactions.push(synthetic_transaction(
            tree,
            nullifier(&inputs[inputs.len() - 1]),
            executor,
            Some(unshield_to(
                executor,
                wrapped,
                gross_up_sponsorship_payment(unshielded).unwrap(),
            )),
        ));
        railgun_wallet::TransactionCall {
            to: executor,
            data: RelayAdapt7702::executeCall {
                _transactions: transactions,
                _actionData: RelayAdapt7702ActionData {
                    requireSuccess: true,
                    minGasLimit: actions.minGasLimit,
                    calls: actions.calls,
                },
                _nonce: prepared.context().execution_nonce,
                _signature: Bytes::new(),
            }
            .abi_encode()
            .into(),
        }
    };

    // A larger payment is issued again at the same execution nonce, with the same inputs.
    let mut retry = IssueRetry::default();
    let first = owner
        .issue_operation_retrying(
            &prepared,
            &call(U256::from(FIRST_PAYMENT)),
            &inputs,
            &authorization,
            &mut retry,
            client,
        )
        .await
        .expect("issue the first build");
    let builder_payment = U256::from(FIRST_PAYMENT) * U256::from(2);
    let issued = owner
        .issue_operation_retrying(
            &prepared,
            &call(builder_payment),
            &inputs,
            &authorization,
            &mut retry,
            client,
        )
        .await
        .expect("issue the larger payment");
    let decoded = |transaction: &TransactionRequest| {
        RelayAdapt7702::executeCall::abi_decode(transaction.input.input().unwrap()).unwrap()
    };
    let nullifiers = |call: &RelayAdapt7702::executeCall| {
        call._transactions
            .iter()
            .flat_map(|transaction| transaction.nullifiers.clone())
            .collect::<Vec<_>>()
    };
    let (first_call, issued_call) = (decoded(first.transaction()), decoded(issued.transaction()));
    assert_eq!(issued.operation(), first.operation());
    assert_eq!(issued.transaction().to, Some(executor.into()));
    assert_eq!(first.transaction().to, Some(executor.into()));
    assert_eq!(issued_call._nonce, first_call._nonce);
    assert_eq!(issued_call._nonce, prepared.context().execution_nonce);
    assert_eq!(nullifiers(&issued_call), nullifiers(&first_call));
    assert_ne!(issued.payload_hash(), first.payload_hash());

    // The feeless delegated estimate runs while the signer still holds nothing.
    assert_eq!(issued.transaction().transaction_type, Some(4));
    assert_eq!(
        issued
            .transaction()
            .authorization_list
            .as_ref()
            .map(Vec::len),
        Some(1)
    );
    assert!(fork.native_balance(signer).await.is_zero());
    let estimated = estimate_delegated_gas(&provider, issued.transaction())
        .await
        .expect("estimate the issued request before funding");
    let gas_limit = estimated + estimated / 5;

    // Zero tips on both transactions leave the builder payment as the coinbase's only income.
    let base_fee = provider
        .get_block_by_number(BlockNumberOrTag::Latest)
        .await
        .unwrap()
        .expect("latest block")
        .header
        .base_fee_per_gas
        .expect("base fee");
    let max_fee = u128::from(base_fee) * 4;
    let coinbase = Address::repeat_byte(0xc0);
    anvil(&provider, "anvil_setCoinbase", (coinbase,)).await;
    let coinbase_before = fork.native_balance(coinbase).await;
    let delivered_before = match delivered {
        Some((recipient, _)) => fork.native_balance(recipient).await,
        None => U256::ZERO,
    };
    let funder = Address::repeat_byte(0x5f);
    fork.impersonate(funder).await;
    let funding = fork
        .send(
            TransactionRequest::default()
                .from(funder)
                .to(signer)
                .value(U256::from(gas_limit) * U256::from(max_fee))
                .gas_limit(21_000)
                .max_fee_per_gas(max_fee)
                .max_priority_fee_per_gas(0),
        )
        .await;
    assert!(funding.status(), "the funding transfer succeeds");
    assert_eq!(funding.gas_used, 21_000);

    // The session signs the issued request as is and records its hash before it is mined.
    let outer = self_broadcast_transaction_request(
        1,
        signer,
        issued.transaction().clone(),
        max_fee,
        0,
        fork.transaction_count(signer).await,
    )
    .unwrap()
    .with_gas_limit(gas_limit);
    let identity =
        sponsored_executor_identity(&owner, &outer, (operation, issued.payload_hash())).unwrap();
    anvil(&provider, "evm_setAutomine", (false,)).await;
    let outer_hash = *provider
        .send_transaction(outer)
        .await
        .expect("send the sponsored transaction")
        .tx_hash();
    owner.record_submission(identity, outer_hash).unwrap();
    fork.mine(1).await;
    anvil(&provider, "evm_setAutomine", (true,)).await;
    let receipt = fork.receipt(outer_hash).await;
    assert!(receipt.status(), "the sponsored transaction succeeds");
    eprintln!(
        "sponsored {label} executor transaction: {} gas used, {gas_limit} signed limit, {estimated} estimated",
        receipt.gas_used
    );
    assert_eq!(
        fork.native_balance(coinbase).await - coinbase_before,
        builder_payment,
        "the coinbase payer forwards the exact builder payment"
    );
    assert_eq!(
        fork.code(executor).await,
        Bytes::from(
            [
                EIP7702_DELEGATION_DESIGNATOR.as_slice(),
                prepared.context().delegate.as_slice(),
            ]
            .concat()
        )
    );
    if let Some((recipient, amount)) = delivered {
        assert_eq!(
            fork.native_balance(recipient).await - delivered_before,
            amount
        );
    }

    // Reconciliation at the confirmed tip resolves the payload sent under that hash.
    fork.mine(chain.finality_depth).await;
    owner
        .reconcile_account(operation, client)
        .await
        .expect("reconcile the executor");
    let record = owner
        .records()
        .unwrap()
        .into_iter()
        .find(|record| record.operation() == operation)
        .unwrap();
    assert_eq!(
        record.payload_state(issued.payload_hash()),
        Some(ExecutorPayloadState::Resolved)
    );
    let payload = record
        .issued()
        .iter()
        .find(|payload| payload.hash() == issued.payload_hash())
        .unwrap();
    assert_eq!(payload.transaction_hashes(), [outer_hash]);
    owner.shutdown().await;
    drop(owner);
    drop(view);
    drop(store);
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
#[ignore = "needs ETH_FORK_RPC_URL and anvil"]
async fn sponsored_executor_fork_send_funds_a_zero_balance_signer_and_pays_the_builder() {
    sponsored_executor_completes("Send", SponsoredActionKind::Send, None).await;
}

#[tokio::test]
#[ignore = "needs ETH_FORK_RPC_URL and anvil"]
async fn sponsored_executor_fork_unshield_with_unwrap_delivers_native_and_pays_the_builder() {
    sponsored_executor_completes(
        "Unshield",
        SponsoredActionKind::Unshield,
        Some((
            Address::repeat_byte(0x7e),
            U256::from(FIRST_PAYMENT) * U256::from(10),
        )),
    )
    .await;
}
