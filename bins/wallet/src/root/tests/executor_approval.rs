use super::*;
use crate::root::private_action::ExecutorUnshieldQuote;
use wallet_ops::{
    DesktopSelfBroadcastCostEstimate, SelfBroadcastGasFeeQuote, SelfBroadcastGasFeeSelection,
};

#[test]
fn executor_broadcaster_approval_only_continues_within_the_displayed_terms() {
    let token = Address::repeat_byte(1);
    let candidate = wallet_ops::public_broadcaster_candidates(
        &[fee_row(1, token, "quote")],
        1,
        token,
        SystemTime::now(),
        wallet_ops::BroadcasterFeePolicy::default(),
        None,
    )
    .pop()
    .unwrap();
    let mut quote = public_broadcaster_cost_estimate(candidate);
    quote.action_token = token;
    quote.fee_token = token;
    quote.fee_mode = FeeHandlingMode::DeductFromAmount;
    quote.protocol_fee_bps = U256::ZERO;
    quote.entered_amount = U256::from(1_000);
    quote.receiver_amount = U256::from(900);
    quote.fee_amount = U256::from(100);
    quote.recipient_amount = U256::from(900);
    quote.total_private_spend = U256::from(1_000);
    let approved = ExecutorUnshieldQuote::Broadcaster(Box::new(quote.clone()));
    let exact = approved.approval_bounds(Some(quote.fee_amount)).unwrap();
    let covered =
        |quote| approved.covers(&ExecutorUnshieldQuote::Broadcaster(Box::new(quote)), exact);
    assert!(covered(quote.clone()));

    let mut cheaper = quote.clone();
    cheaper.fee_amount -= U256::from(1);
    cheaper.recipient_amount += U256::from(1);
    assert!(covered(cheaper));

    let mut higher_fee = quote.clone();
    higher_fee.fee_amount += U256::from(1);
    assert!(!covered(higher_fee));
    let mut lower_received = quote.clone();
    lower_received.recipient_amount -= U256::from(1);
    assert!(!covered(lower_received));
    let mut higher_spend = quote.clone();
    higher_spend.total_private_spend += U256::from(1);
    assert!(!covered(higher_spend));
    let mut another_broadcaster = quote.clone();
    another_broadcaster.broadcaster.railgun_address = "another broadcaster".into();
    assert!(!covered(another_broadcaster));
    let allowance = approved.approval_bounds(None).unwrap();
    let mut increased = quote.clone();
    increased.fee_amount = U256::from(125);
    increased.recipient_amount = U256::from(875);
    assert!(approved.covers(
        &ExecutorUnshieldQuote::Broadcaster(Box::new(increased.clone())),
        allowance
    ));
    assert!(!covered(increased.clone())); // An explicit custom fee has no allowance.
    increased.fee_amount += U256::ONE;
    increased.recipient_amount -= U256::ONE;
    assert!(!approved.covers(
        &ExecutorUnshieldQuote::Broadcaster(Box::new(increased)),
        allowance
    ));
    let mut changed_broadcaster = quote.clone();
    changed_broadcaster.broadcaster.railgun_address = "another broadcaster".into();
    assert!(!approved.covers(
        &ExecutorUnshieldQuote::Broadcaster(Box::new(changed_broadcaster)),
        allowance
    ));
    let mut another_fee_token = quote;
    another_fee_token.fee_token = Address::repeat_byte(3);
    assert!(!covered(another_fee_token));
}

#[test]
fn executor_self_funded_approval_bounds_gas_and_protocol_fees() {
    let quote = SelfBroadcastGasFeeQuote::from_rpc_gas_price(100);
    let gas_fee = SelfBroadcastGasFeeSelection::Custom {
        max_fee_per_gas: 120,
        max_priority_fee_per_gas: 2,
    };
    let cost = DesktopSelfBroadcastCostEstimate {
        gas_limit: 500_000,
        gas_cost: wallet_ops::eip1559_gas_cost_projection(500_000, quote, 120, 2),
        protocol_fees: vec![wallet_ops::DesktopSelfBroadcastProtocolFee {
            token: Address::repeat_byte(1),
            amount: U256::from(25),
        }],
    };
    let approved = ExecutorUnshieldQuote::SelfBroadcast {
        cost: cost.clone(),
        gas_fee,
    };
    let covered = |cost, gas_fee| {
        approved.covers(
            &ExecutorUnshieldQuote::SelfBroadcast { cost, gas_fee },
            None,
        )
    };
    assert!(covered(cost.clone(), gas_fee));
    let mut cheaper = cost.clone();
    cheaper.gas_limit -= 1;
    cheaper.gas_cost.maximum_cost -= U256::from(120);
    assert!(covered(cheaper, gas_fee));

    let mut higher_cost = cost.clone();
    higher_cost.gas_cost.maximum_cost += U256::from(1);
    assert!(!covered(higher_cost, gas_fee));
    let mut higher_limit = cost.clone();
    higher_limit.gas_limit += 1;
    assert!(!covered(higher_limit, gas_fee));
    let mut higher_protocol_fee = cost.clone();
    higher_protocol_fee.protocol_fees[0].amount += U256::from(1);
    assert!(!covered(higher_protocol_fee, gas_fee));
    assert!(!covered(
        cost.clone(),
        SelfBroadcastGasFeeSelection::Custom {
            max_fee_per_gas: 121,
            max_priority_fee_per_gas: 2,
        }
    ));
    assert!(!covered(
        cost,
        SelfBroadcastGasFeeSelection::Custom {
            max_fee_per_gas: 120,
            max_priority_fee_per_gas: 3,
        }
    ));
}

fn install_review_unshield(
    root: &mut WalletRoot,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<'_, WalletRoot>,
) -> UnshieldAssetKey {
    let token = root
        .effective_chain_configs
        .get(1)
        .unwrap()
        .wrapped_native_token
        .unwrap();
    let key = UnshieldAssetKey::new(1, token);
    let asset = UnshieldAsset {
        chain_id: key.chain_id,
        token: key.token,
        label: "TEST".into(),
        decimals: Some(0),
        total: U256::from(1_000),
        poi_verified_total: U256::from(1_000),
        max_batched: U256::from(1_000),
        icon_path: None,
    };
    root.initialize_unshield_form(asset, window, cx);
    root.unshield_forms.get_mut(&key).unwrap().delivery_mode = DeliveryMode::ManualCalldata;
    let kind = DeliveryFormKind::Unshield;
    root.set_private_action_recipient(kind, key, &Address::repeat_byte(2).to_string(), window, cx);
    root.set_programmatic_amount_input(kind, key, U256::from(100), window, cx);
    key
}

#[gpui::test]
fn executor_payers_follow_the_spender_and_explain_sponsorship_exclusions(
    cx: &mut gpui::TestAppContext,
) {
    use crate::root::private_action::SelfBroadcastFundingMode;
    use crate::root::spend_authorization::tests::mixed::hardware_wallet;
    use wallet_ops::vault::PublicAccountSource;

    let directory = tempfile::tempdir().unwrap();
    let runtime = pool::test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
    root.update_in(cx, |root, window, cx| {
        hardware_wallet(root);
        public_accounts::use_offline_payer_chain(root);
        root.public_accounts.truncate(2);
        for account in &mut root.public_accounts {
            account.scope = wallet_ops::vault::PublicAccountScope::PrivateWallet {
                wallet_uuid: root.selected_wallet_id.as_ref().unwrap().to_string(),
            };
        }
        let stealth = PublicAccountSource::ExecutorDerived(public_actions::stealth_source());
        root.public_accounts[0].source = PublicAccountSource::HardwareDerived;
        root.public_accounts[1].source = stealth;
        let key = install_review_unshield(root, window, cx);
        let kind = DeliveryFormKind::Unshield;
        root.open_private_action_dialog(kind, key, window, cx);
        let form = root.unshield_forms.get_mut(&key).unwrap();
        form.unwrap = true;
        form.delivery_mode = DeliveryMode::SelfBroadcast;
        root.sync_payer_choices(kind, key, cx);
        let form = &root.unshield_forms[&key];
        assert!(form.gas_payer.selected_uuid.is_none());
        assert_eq!(
            form.gas_payer.choices.accounts,
            [] as [PublicAccountMetadata; 0]
        );
        assert!(root.public_refreshing_accounts().is_empty());

        root.public_accounts[1].source = PublicAccountSource::Imported;
        root.unshield_forms
            .get_mut(&key)
            .unwrap()
            .self_broadcast_funding = SelfBroadcastFundingMode::PrivateSponsorship;
        root.sync_payer_choices(kind, key, cx);
        assert!(
            root.unshield_forms[&key]
                .gas_payer
                .choices
                .hidden_for_sponsorship
        );
        assert_eq!(
            root.form_gas_payer_account(kind, key),
            Some(&root.public_accounts[1])
        );
        assert!(
            root.public_refreshing_accounts()
                .contains(&root.public_accounts[1].public_account_uuid)
        );
        root.close_unshield_form(key, cx);
    });
    public_accounts::drain_payer_estimates(&runtime, cx);
}

#[cfg(feature = "hardware")]
#[gpui::test]
fn unwrap_with_a_hardware_payer_explains_the_refusal_on_the_form(cx: &mut gpui::TestAppContext) {
    use crate::root::private_action::{
        PublicBalanceFundingEstimate, SelfBroadcastFundingMode, SponsoredFundingEstimateState,
    };
    use crate::root::spend_authorization::tests::mixed::hardware_wallet;
    use gpui_component::WindowExt as _;

    let directory = tempfile::tempdir().unwrap();
    let runtime = pool::test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
    root.update(cx, |root, _| {
        hardware_wallet(root);
        root.public_accounts[1].source = wallet_ops::vault::PublicAccountSource::HardwareDerived;
    });
    let (sessions, session) = start_ready_session(&root, directory.path(), &runtime, cx);
    root.update_in(cx, |root, window, cx| {
        let key = install_review_unshield(root, window, cx);
        let form = root.unshield_forms.get_mut(&key).unwrap();
        form.unwrap = true;
        form.delivery_mode = DeliveryMode::SelfBroadcast;
        form.self_broadcast_funding = SelfBroadcastFundingMode::PublicBalance;
        form.gas_payer.selected_uuid = Some("account-1".into());
        let quote = SelfBroadcastGasFeeQuote::from_rpc_gas_price(100);
        form.self_broadcast_gas_fee.quote = Some(quote);
        form.sponsored_estimate_pending = false;
        form.sponsored_funding_estimate = Some(SponsoredFundingEstimateState::PublicBalanceReady(
            Box::new(PublicBalanceFundingEstimate {
                chain_id: 1,
                cost: DesktopSelfBroadcastCostEstimate {
                    gas_limit: 500_000,
                    gas_cost: wallet_ops::eip1559_gas_cost_projection(500_000, quote, 120, 2),
                    protocol_fees: Vec::new(),
                },
            }),
        ));
        root.generate_unshield_calldata_from_form(key, window, cx);
        let form = &root.unshield_forms[&key];
        assert!(!window.has_active_dialog(cx) && !form.generating);
        assert!(
            form.error
                .as_deref()
                .is_some_and(|error| error.contains("software or imported gas payer")),
            "{:?}",
            form.error
        );
        root.close_unshield_form(key, cx);
    });
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    runtime.block_on(async {
        session.stop().await.unwrap();
        sessions.shutdown().await;
        // Drain the form's debounced privacy preview before dropping the Tokio clock.
        tokio::time::pause();
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
    });
    cx.run_until_parked();
}

#[gpui::test]
fn prepared_review_requires_deliberate_confirmation_after_a_fee_increase(
    cx: &mut gpui::TestAppContext,
) {
    use crate::root::spend_authorization::{
        SpendAuthorizationIntent, SpendAuthorizationSummaryRow,
    };
    use gpui_component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;
    use wallet_ops::DesktopPrivateSpendAuthorization;

    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
    let fee = SpendAuthorizationSummaryRow::new("Maximum fee", "126").with_amount_change(
        Some(U256::from(125)),
        U256::from(126),
        true,
        |amount| amount.to_string(),
    );
    root.update_in(cx, |root, window, cx| {
        let key = install_review_unshield(root, window, cx);
        root.open_prepared_spend_review(
            SpendAuthorizationIntent::PrivateUnshield(key, None, None, None, None, None),
            SpendAuthorizationSummary::new("Updated unshield", "", vec![fee]),
            DesktopPrivateSpendAuthorization::VaultPassword(zeroize::Zeroizing::default()),
            window,
            cx,
        );
    });
    cx.update(gpui_kit::test::TestWindowExt::render_frame);
    // X11 also delivers repeated presses without the held flag.
    for is_held in [true, false] {
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
        cx.update(|window, cx| assert!(window.has_active_dialog(cx)));
    }
    cx.update(|window, cx| {
        for _ in 0..6 {
            window.press("tab", cx);
            if window.find("wallet-spend-auth-submit").focused() == Some(true) {
                break;
            }
        }
        assert_eq!(
            window.find("wallet-spend-auth-submit").focused(),
            Some(true)
        );
        window.press("enter", cx);
        assert!(!window.has_active_dialog(cx));
        window.remove_window();
    });
}
