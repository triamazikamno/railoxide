use gpui_component::WindowExt as _;
use wallet_ops::DesktopPrivateSpendAuthorization;

use super::{
    ReviewTerms, SpendAuthorizationIntent, remember_spend, switch_to_view_only_copy,
    with_payer_session,
};

#[gpui::test]
fn private_spending_requires_the_selected_session_even_with_a_cached_password(
    cx: &mut gpui::TestAppContext,
) {
    const PASSWORD: &str = "public list test password";
    with_payer_session(cx, |root, window, cx| {
        let key = root.install_test_send("account-0", window, cx);
        root.send_forms.get_mut(&key).unwrap().delivery_mode =
            crate::root::DeliveryMode::ManualCalldata;
        assert!(root.send_spend_draft(key, cx).is_some());
        let intent = SpendAuthorizationIntent::PrivateSend(key, None, None, None, None, None);
        let review = ReviewTerms::capture(root, &intent, cx).unwrap();
        let asset = root.send_forms[&key].asset.clone();
        let original_view = root.view_session.take();
        assert!(root.send_spend_draft(key, cx).is_none());
        assert!(ReviewTerms::capture(root, &intent, cx).is_err());
        root.view_session = original_view;
        root.selected_wallet_id = Some("another-wallet".into());
        assert!(root.send_spend_draft(key, cx).is_none());
        assert!(ReviewTerms::capture(root, &intent, cx).is_err());

        switch_to_view_only_copy(root, PASSWORD);
        let grant_unchanged = remember_spend(root, PASSWORD);
        assert!(review.check(root, &intent, cx).is_err());
        assert!(root.send_spend_draft(key, cx).is_none());
        assert!(root.admit_spend(&intent, window, cx).is_none());
        root.generate_send_calldata_from_form(key, window, cx);
        assert!(!root.send_forms[&key].generating);
        assert!(grant_unchanged(root));
        root.close_send_form(key, cx);
        root.open_send_form(asset.clone(), window, cx);
        root.open_unshield_form(asset, window, cx);
        assert!(root.send_forms.is_empty() && root.unshield_forms.is_empty());
        assert!(!window.has_active_dialog(cx));
    });
}

#[gpui::test]
fn view_only_send_is_rejected_before_private_planning_with_a_preauthorized_signer(
    cx: &mut gpui::TestAppContext,
) {
    use futures_util::FutureExt as _;
    use wallet_ops::{DesktopSendCalldataRequest, prepare_desktop_send_calldata};

    const PASSWORD: &str = "public list test password";
    with_payer_session(cx, |root, window, cx| {
        let key = root.install_test_send("account-1", window, cx);
        let draft = root.send_spend_draft(key, cx).unwrap();
        let mut grant = draft.vault_store.create_spend_grant(PASSWORD).unwrap();
        let signer = draft
            .vault_store
            .railgun_spend_signer_for_session(&mut grant, &draft.view_session, None)
            .unwrap();
        switch_to_view_only_copy(root, PASSWORD);
        let request = DesktopSendCalldataRequest {
            chain_id: key.chain_id,
            effective_chain: root
                .effective_chain_configs
                .get(key.chain_id)
                .unwrap()
                .clone(),
            view_session: root.view_session.clone().unwrap(),
            session: draft.session,
            vault_store: draft.vault_store,
            spend_authorization: DesktopPrivateSpendAuthorization::PreauthorizedSigner(signer),
            token: key.token,
            fee_token: draft.fee_token,
            amount: draft.amount,
            recipient: draft.recipient,
            verify_proof: true,
            progress_tx: None,
        };
        let result = prepare_desktop_send_calldata(request, &root.http)
            .now_or_never()
            .unwrap();
        assert!(
            matches!(result, Err(error) if matches!(error.downcast_ref::<wallet_ops::vault::VaultError>(), Some(wallet_ops::vault::VaultError::ViewOnly)))
        );
    });
}
