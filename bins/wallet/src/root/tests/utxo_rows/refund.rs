use super::*;
use crate::root::spend_authorization::{SpendAuthorizationIntent, tests::mixed::hardware_wallet};
use crate::root::tests::{pool, public_accounts};
use wallet_ops::hardware::{
    ConfirmedHardwarePublicAccount, HardwareDerivationDescriptor, HardwarePublicAccountDescriptor,
};
use wallet_ops::vault::{ExecutorOperationId, ExecutorStore};
use wallet_ops::{DesktopPrivateSpendAuthorization as Authorization, HardwareExecutorAction};

const STEALTH_ORIGIN: BlockedShieldRescueUtxoId = utxo_id(1);
const SOFTWARE_ORIGIN: BlockedShieldRescueUtxoId = utxo_id(2);
const DEVICE_ORIGIN: BlockedShieldRescueUtxoId = utxo_id(3);

#[gpui::test]
fn observer_can_receive_but_cannot_spend_or_refund_even_from_a_global_origin(
    cx: &mut gpui::TestAppContext,
) {
    let path = tempfile::tempdir().unwrap();
    let runtime = pool::test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    cx.simulate_resize(gpui::size(px(1320.), px(900.)));
    let sender = root.update(cx, |root, _| public_accounts::add_payer_wallet(root).0);
    root.update_in(cx, public_accounts::select_observer);
    let (store, session) = pool::start_ready_session(&root, path.path(), &runtime, cx);
    let address = root.update_in(cx, |root, window, cx| {
        let row = install_global_origin_and_private_balance(root);
        assert!(blocked_shield_refund_action_available(&row));
        let id = row.utxo_id.unwrap();
        root.blocked_shield_rescue_rows.insert(
            id,
            BlockedShieldRescueRowState::from_info(row.blocked_shield_rescue.clone().unwrap()),
        );
        root.sync_utxo_table(cx);
        root.select_wallet_tab(WalletTab::Private, cx);
        root.begin_blocked_shield_refund(&row, window, cx);
        assert!(root.blocked_shield_refund_gas.is_empty());
        assert!(root.blocked_shield_refund_return.is_none());
        root.blocked_shield_refund_gas.insert(id, checked_gas());
        let authorization = Authorization::VaultPassword(zeroize::Zeroizing::new(String::new()));
        assert!(
            root.blocked_shield_refund_request(id, authorization, None)
                .is_err()
        );
        cx.notify();
        root.view_session
            .as_ref()
            .unwrap()
            .receive_address()
            .unwrap()
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(!cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(cx.debug_bounds("wallet-private-asset-row-0").is_some());
    assert!(cx.debug_bounds("wallet-private-actions-0").is_none());
    assert!(cx.debug_bounds("wallet-private-hero-send").is_none());
    let receive = cx.debug_bounds("wallet-private-hero-receive").unwrap();
    cx.simulate_click(receive.center(), gpui::Modifiers::none());
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    root.update(cx, |root, _| {
        assert_ne!(sender.receive_address().unwrap(), address);
        root.selected_wallet_id = Some(Arc::from(sender.wallet_id()));
        root.view_session = Some(Arc::new(sender));
        assert!(root.private_send_recipient_options().iter().any(|option| {
            option.label.as_ref() == "Observer" && option.address.as_ref() == address
        }));
    });
    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        session.stop().await.unwrap();
        store.shutdown().await;
    });
}

fn install_global_origin_and_private_balance(root: &mut WalletRoot) -> UtxoDisplayRow {
    root.effective_token_registry =
        build_effective_token_registry(&WalletSettings::default()).unwrap();
    let origin = &root.public_accounts[0];
    let Some(ChainUtxoState::Ready { snapshot, .. }) = root.chain_states.get_mut(&1) else {
        panic!("test session ready");
    };
    let snapshot = Arc::make_mut(snapshot);
    let token = "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2";
    let value = "500000000000000000";
    let mut blocked = utxo_output(token, "42", false);
    blocked.commitment_kind = "Shield".into();
    blocked.activity_classification = "Blocked Shield".into();
    blocked.ppoi_state = UtxoPpoiState::ShieldBlocked;
    blocked.poi_statuses = BTreeMap::from([("d".repeat(64), "ShieldBlocked".into())]);
    blocked.poi_spendable = false;
    blocked.blocked_shield_rescue = Some(BlockedShieldRescueInfo {
        eligible: true,
        disabled_reason: None,
        origin_address: Some(origin.address.to_checksum(None)),
        public_account_uuid: Some(origin.public_account_uuid.clone()),
        public_account_label: None,
    });
    let mut valid = utxo_output(token, value, false);
    valid.position += 1;
    snapshot.utxos = vec![valid, blocked];
    snapshot.utxo_count = 2;
    snapshot.unspent_count = 2;
    snapshot.totals.push(wallet_ops::TokenTotal {
        token: token.into(),
        total: value.into(),
        poi_verified_total: value.into(),
    });
    display_rows_from_output(snapshot, "", false).remove(0)
}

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
