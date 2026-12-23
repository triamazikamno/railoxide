use super::*;
use crate::root::spend_authorization::{SpendAuthorizationIntent, tests::mixed::hardware_wallet};
use crate::root::tests::pool;
use wallet_ops::hardware::{
    ConfirmedHardwarePublicAccount, HardwareDerivationDescriptor, HardwarePublicAccountDescriptor,
};
use wallet_ops::vault::{ExecutorOperationId, ExecutorStore};
use wallet_ops::{DesktopPrivateSpendAuthorization as Authorization, HardwareExecutorAction};

const STEALTH_ORIGIN: BlockedShieldRescueUtxoId = utxo_id(1);
const SOFTWARE_ORIGIN: BlockedShieldRescueUtxoId = utxo_id(2);
const DEVICE_ORIGIN: BlockedShieldRescueUtxoId = utxo_id(3);

#[gpui::test]
fn hardware_blocked_shield_refund_requires_the_matched_origin_signer(
    cx: &mut gpui::TestAppContext,
) {
    let path = temp_wallet_db_root("blocked-shield-refund-route");
    let runtime = pool::test_runtime();
    let entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let (descriptor, entropy) = root.update(cx, |root, _| {
        let mut chain = root.effective_chain_configs.get(1).unwrap().clone();
        chain.rpc_route = wallet_ops::RpcChainRoute::new(
            1,
            vec![reqwest::Url::parse("http://127.0.0.1:1").unwrap()],
        );
        root.effective_chain_configs = std::iter::once(chain).collect();
        hardware_wallet(root)
    });
    let (sessions, session) = pool::start_ready_session(&root, &path, &runtime, cx);
    root.update(cx, |root, _| {
        let (native, operation) = install_origins(root, &descriptor);
        check_stealth_approval(root, &session, &descriptor, &entropy, operation);
        check_public_signers(root, &descriptor, &entropy, native);
    });
    #[cfg(feature = "hardware")]
    crate::root::spend_authorization::tests::mixed::review::assert_refund_credential_steps(
        &root,
        cx,
        [DEVICE_ORIGIN, STEALTH_ORIGIN],
        SOFTWARE_ORIGIN,
    );
    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        session.stop().await.unwrap();
        sessions.shutdown().await;
    });
    drop((root, session, sessions));
    cx.run_until_parked();
    drop(entered);
    drop(runtime);
    std::fs::remove_dir_all(path).unwrap();
}

const fn utxo_id(position: u64) -> BlockedShieldRescueUtxoId {
    BlockedShieldRescueUtxoId {
        tree: 0,
        position,
        commitment: alloy::primitives::FixedBytes::repeat_byte(1),
        blinded_commitment: alloy::primitives::FixedBytes::repeat_byte(2),
    }
}

fn install_origins(
    root: &mut WalletRoot,
    descriptor: &HardwareDerivationDescriptor,
) -> (HardwarePublicAccountDescriptor, ExecutorOperationId) {
    let store = root.vault_store.as_ref().unwrap();
    let view = root.view_session.as_ref().unwrap();
    let native_descriptor = HardwarePublicAccountDescriptor::for_wallet_public_index(
        descriptor.device_kind,
        descriptor.account_index,
        0,
    )
    .unwrap();
    let native = store
        .add_hardware_public_account(
            view,
            &ConfirmedHardwarePublicAccount::new_for_tests(
                native_descriptor.clone(),
                Address::repeat_byte(0xaa),
            ),
            None,
        )
        .unwrap();
    let mut stealth = root.public_accounts[1].clone();
    let delegate = root
        .effective_chain_configs
        .get(1)
        .unwrap()
        .accepted_executor_profile()
        .unwrap()
        .delegate();
    let operation = ExecutorStore::new(store.db(), view.clone(), 1)
        .unwrap()
        .restore_index(5, stealth.address, delegate, &[])
        .unwrap()
        .operation();
    stealth.source = PublicAccountSource::ExecutorDerived(
        serde_json::from_value(serde_json::json!({
            "chain_id": 1,
            "index": 5,
            "operation": operation,
        }))
        .unwrap(),
    );
    root.public_accounts[1] = stealth;
    root.public_accounts.push(native.clone());
    for (utxo_id, account) in [
        (STEALTH_ORIGIN, &root.public_accounts[1]),
        (SOFTWARE_ORIGIN, &root.public_accounts[0]),
        (DEVICE_ORIGIN, &native),
    ] {
        root.blocked_shield_rescue_rows.insert(
            utxo_id,
            BlockedShieldRescueRowState::from_info(BlockedShieldRescueInfo {
                eligible: true,
                disabled_reason: None,
                origin_address: Some(account.address.to_checksum(None)),
                public_account_uuid: Some(account.public_account_uuid.clone()),
                public_account_label: None,
            }),
        );
        root.blocked_shield_refund_gas
            .insert(utxo_id, checked_gas());
    }
    (native_descriptor, operation)
}

fn checked_gas() -> BlockedShieldRefundGasState {
    BlockedShieldRefundGasState::Checked(crate::root::utxo::BlockedShieldRefundGasCheck {
        readiness: wallet_ops::BlockedShieldRefundGasReadiness {
            balance: U256::from(1_000_000),
            estimate: U256::from(1_000_000),
            quote: wallet_ops::SelfBroadcastGasFeeQuote::from_rpc_gas_price(100),
        },
        checked_at: std::time::SystemTime::UNIX_EPOCH,
    })
}

fn check_public_signers(
    root: &mut WalletRoot,
    descriptor: &HardwareDerivationDescriptor,
    entropy: &[u8],
    native_descriptor: HardwarePublicAccountDescriptor,
) {
    let store = root.vault_store.as_ref().unwrap();
    let view = root.view_session.as_ref().unwrap();
    let private = || {
        Authorization::PreauthorizedSigner(
            store
                .hardware_railgun_spend_signer_from_entropy(view, descriptor, entropy)
                .unwrap(),
        )
    };
    let request = root
        .blocked_shield_refund_request(DEVICE_ORIGIN, private(), None)
        .unwrap();
    assert!(request.vault_password.is_none());
    assert!(matches!(
        request.spend_authorization,
        Authorization::PreauthorizedSigner(_)
    ));
    // The Public signer looks up this UUID in the request's view before signing.
    let signer = request
        .vault_store
        .list_public_accounts_for_session(&request.view_session, false)
        .unwrap()
        .into_iter()
        .find(|account| {
            Some(&account.public_account_uuid) == request.requested_public_account_uuid.as_ref()
        })
        .unwrap();
    assert_eq!(signer.source, PublicAccountSource::HardwareDerived);
    assert_eq!(signer.hardware_descriptor, Some(native_descriptor));
    assert!(
        root.blocked_shield_refund_request(DEVICE_ORIGIN, Authorization::HardwarePublic, None)
            .is_err()
    );
    assert!(
        root.blocked_shield_refund_request(SOFTWARE_ORIGIN, private(), None)
            .is_err()
    );
    let password = zeroize::Zeroizing::new("public list test password".to_owned());
    assert!(
        root.blocked_shield_refund_request(SOFTWARE_ORIGIN, private(), Some(password))
            .unwrap()
            .vault_password
            .is_some()
    );
    root.public_accounts.last_mut().unwrap().address = Address::repeat_byte(0xbb);
    assert!(
        root.blocked_shield_refund_request(DEVICE_ORIGIN, private(), None)
            .is_err()
    );
    root.public_accounts.last_mut().unwrap().address = signer.address;
}

fn check_stealth_approval(
    root: &WalletRoot,
    session: &wallet_ops::WalletSession,
    descriptor: &HardwareDerivationDescriptor,
    entropy: &[u8],
    operation: ExecutorOperationId,
) {
    let view = root.view_session.as_ref().unwrap();
    let authorize = |action| {
        Authorization::HardwareExecutor(Box::new(
            session
                .executor_owner()
                .unwrap()
                .hardware_authorization_request(view.clone(), action)
                .unwrap()
                .complete(descriptor, entropy)
                .unwrap(),
        ))
    };
    let action = SpendAuthorizationIntent::BlockedShieldRefund(STEALTH_ORIGIN)
        .hardware_executor_action(root)
        .unwrap();
    assert!(
        root.blocked_shield_refund_request(STEALTH_ORIGIN, authorize(action), None)
            .unwrap()
            .vault_password
            .is_none()
    );
    let other = HardwareExecutorAction::GasPayment {
        account: "another-account".to_owned(),
        operation,
    };
    assert!(
        root.blocked_shield_refund_request(STEALTH_ORIGIN, authorize(other), None)
            .is_err()
    );
}
