use super::*;

#[tokio::test]
async fn public_swap_signer_uses_the_refreshed_trezor_session_but_rejects_a_reopened_wallet() {
    let rpc = Rpc::start().await;
    let (root, db, vault) = desktop_store_with_vault();
    let descriptor = test_trezor_hardware_descriptor(1);
    let view = super::super::hardware::hardware_view(&vault, &descriptor);
    let owner = ExecutorOwner::new(
        0,
        db.clone(),
        view.clone(),
        destination_chain_config(&rpc).await,
        HttpContext::direct_for_tests(),
    )
    .unwrap();
    let native = crate::hardware::ConfirmedHardwarePublicAccount::new_for_tests(
        HardwarePublicAccountDescriptor::for_wallet_public_index(
            descriptor.device_kind,
            descriptor.account_index,
            0,
        )
        .unwrap(),
        Address::repeat_byte(0x44),
    );
    let account = vault
        .add_hardware_public_account(&view, &native, None)
        .unwrap();
    let reopened = load_test_hardware_view_session(&vault, TEST_WALLET_ID, &descriptor);
    let mut profile = view.hardware_profile_session().unwrap().clone();
    profile.trezor_session_id = Some(vec![5; 32]);
    let refreshed = view.clone_with_hardware_profile_session(profile.clone());
    let source = || crate::PublicSwapSource {
        public_account_uuid: &account.public_account_uuid,
        authorization: Some(&crate::DesktopPrivateSpendAuthorization::HardwarePublic),
        trezor_app_passphrase: None,
        trezor_pin_matrix_provider: None,
    };
    let client = crate::OperationHttpClient::direct_for_tests();
    let origin = chain(&rpc);
    let admitted = owner
        .authorize_public_swap_source_for_session(&refreshed, &origin, source(), client)
        .await
        .unwrap();
    let same_session =
        admitted.hardware_session_for_test().trezor_session_id == profile.trezor_session_id;
    assert!(same_session);
    assert!(
        owner
            .authorize_public_swap_source_for_session(&reopened, &origin, source(), client)
            .await
            .is_err()
    );
    owner.shutdown().await;
    drop((owner, vault, db));
    std::fs::remove_dir_all(root).unwrap();
}
