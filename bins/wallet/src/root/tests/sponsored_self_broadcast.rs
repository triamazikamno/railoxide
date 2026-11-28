use super::*;
use crate::root::private_action::{
    BLOCK_BUILDER_SPONSORSHIP_LABEL, DeliveryMode, SelfBroadcastFundingMode, SponsoredAssetFee,
    SponsoredAuthorizationDisplay, SponsoredFundingEstimate, SponsoredFundingEstimateState,
    append_sponsorship_authorization_rows, apply_sponsored_authorization_review,
    effective_delivery_funding_mode, effective_self_broadcast_funding_mode,
    sponsored_authorization_display, sponsored_estimate_allows_submission,
    sponsored_estimate_failure_state, sponsored_funding_choice_visible,
    sponsored_incentive_from_text, sponsored_self_broadcast_availability_reason,
    sponsored_signer_balance_snapshot_changed,
};
use crate::root::spend_authorization::SpendAuthorizationSummaryRow;
use alloy::primitives::FixedBytes;
use wallet_ops::{
    SponsoredActionKind, SponsoredIncentive, SponsoredRoute, SponsorshipError,
    settings::{build_effective_chain_configs, build_effective_token_registry},
    sponsored_authorization_limit, sponsorship_payment,
};

#[test]
fn sponsored_funding_choice_requires_a_configured_relay() {
    assert!(!sponsored_funding_choice_visible(None));
    assert_eq!(
        effective_self_broadcast_funding_mode(None, SelfBroadcastFundingMode::PrivateSponsorship),
        SelfBroadcastFundingMode::PublicBalance,
    );

    let settings = WalletSettings::default();
    let mut chain = build_effective_chain_configs(&settings)
        .expect("effective settings")
        .get(1)
        .cloned()
        .expect("Ethereum config");
    assert!(sponsored_funding_choice_visible(Some(&chain)));
    assert_eq!(
        effective_self_broadcast_funding_mode(
            Some(&chain),
            SelfBroadcastFundingMode::PrivateSponsorship,
        ),
        SelfBroadcastFundingMode::PrivateSponsorship,
    );

    chain
        .railgun
        .as_mut()
        .unwrap()
        .sponsored_bundle_relays
        .clear();
    assert!(!sponsored_funding_choice_visible(Some(&chain)));
    assert_eq!(
        effective_self_broadcast_funding_mode(
            Some(&chain),
            SelfBroadcastFundingMode::PrivateSponsorship,
        ),
        SelfBroadcastFundingMode::PublicBalance,
    );
}

#[test]
fn sepolia_sponsorship_overrides_cannot_enable_or_retain_private_funding() {
    let chains = build_effective_chain_configs(&WalletSettings::default()).unwrap();
    let mainnet = chains.get(1).unwrap().clone();
    assert!(mainnet.has_sponsorship_prerequisites());
    let mainnet_private = mainnet.railgun.unwrap();
    let mut chain = chains.get(11_155_111).unwrap().clone();
    chain.enabled = true;
    let private = chain.railgun.as_mut().unwrap();
    private.sponsored_bundle_relays = mainnet_private.sponsored_bundle_relays;
    private.coinbase_payer = mainnet_private.coinbase_payer;
    private.deployment.relay_adapt_contract = mainnet_private.deployment.relay_adapt_contract;
    assert!(chain.wrapped_native_token.is_some());

    assert!(!chain.has_sponsorship_prerequisites());
    assert!(sponsored_self_broadcast_availability_reason(Some(&chain), true, None).is_some());
    assert!(!sponsored_funding_choice_visible(Some(&chain)));
    assert_eq!(
        effective_delivery_funding_mode(
            DeliveryMode::SelfBroadcast,
            Some(&chain),
            SelfBroadcastFundingMode::PrivateSponsorship,
        ),
        SelfBroadcastFundingMode::PublicBalance,
    );
}

#[test]
fn delivery_mode_isolates_sponsorship_funding() {
    let settings = WalletSettings::default();
    let chain = build_effective_chain_configs(&settings)
        .expect("effective settings")
        .get(1)
        .cloned()
        .expect("Ethereum config");

    assert_eq!(
        effective_delivery_funding_mode(
            DeliveryMode::SelfBroadcast,
            Some(&chain),
            SelfBroadcastFundingMode::PrivateSponsorship,
        ),
        SelfBroadcastFundingMode::PrivateSponsorship,
    );
    for delivery_mode in [
        DeliveryMode::PublicBroadcaster,
        DeliveryMode::ManualCalldata,
    ] {
        assert_eq!(
            effective_delivery_funding_mode(
                delivery_mode,
                Some(&chain),
                SelfBroadcastFundingMode::PrivateSponsorship,
            ),
            SelfBroadcastFundingMode::PublicBalance,
        );
    }
}

#[test]
fn sponsored_funding_reports_each_static_prerequisite() {
    assert!(sponsored_self_broadcast_availability_reason(None, true, None).is_some());

    let settings = WalletSettings::default();
    let mut chain = build_effective_chain_configs(&settings)
        .expect("effective settings")
        .get(1)
        .cloned()
        .expect("Ethereum config");
    assert_eq!(
        sponsored_self_broadcast_availability_reason(Some(&chain), true, None),
        None
    );

    chain
        .railgun
        .as_mut()
        .unwrap()
        .sponsored_bundle_relays
        .clear();
    assert!(sponsored_self_broadcast_availability_reason(Some(&chain), true, None).is_some());
    chain = build_effective_chain_configs(&settings)
        .expect("effective settings")
        .get(1)
        .cloned()
        .expect("Ethereum config");
    chain.wrapped_native_token = None;
    assert!(sponsored_self_broadcast_availability_reason(Some(&chain), true, None).is_some());
    chain.wrapped_native_token = Some(
        "0x0000000000000000000000000000000000000001"
            .parse()
            .unwrap(),
    );
    chain.railgun.as_mut().unwrap().coinbase_payer = None;
    assert!(sponsored_self_broadcast_availability_reason(Some(&chain), true, None).is_some());

    // The legacy RelayAdapt is no longer a prerequisite; the executor route is.
    chain = build_effective_chain_configs(&settings)
        .expect("effective settings")
        .get(1)
        .cloned()
        .expect("Ethereum config");
    chain
        .railgun
        .as_mut()
        .unwrap()
        .deployment
        .relay_adapt_contract = None;
    assert!(chain.has_sponsorship_prerequisites());
    assert_eq!(
        sponsored_self_broadcast_availability_reason(
            Some(&chain),
            true,
            Some(&PublicAccountSource::Imported)
        ),
        None
    );
    assert_eq!(
        sponsored_self_broadcast_availability_reason(Some(&chain), false, None),
        Some(
            "Sponsored self-broadcast needs this wallet's stealth account, which this session doesn't have."
        )
    );
    assert_eq!(
        sponsored_self_broadcast_availability_reason(
            Some(&chain),
            true,
            Some(&PublicAccountSource::HardwareDerived)
        ),
        Some(
            "Ledger, Trezor and stealth accounts can't sign sponsored transactions. Select a seed-derived or imported account."
        )
    );
    chain
        .railgun
        .as_mut()
        .unwrap()
        .deployment
        .relay_adapt_7702_contract = Address::repeat_byte(7);
    assert!(!chain.has_sponsorship_prerequisites());
    assert_eq!(
        sponsored_self_broadcast_availability_reason(Some(&chain), true, None),
        Some(
            "Sponsored self-broadcast needs the accepted RelayAdapt7702 contract on this network."
        )
    );
}

#[test]
fn custom_incentive_control_accepts_only_integer_percent_bounds() {
    assert_eq!(
        sponsored_incentive_from_text(SponsoredIncentive::Standard, "invalid"),
        Ok(SponsoredIncentive::Standard)
    );
    assert_eq!(
        sponsored_incentive_from_text(SponsoredIncentive::Custom(25), "1"),
        Ok(SponsoredIncentive::Custom(1))
    );
    assert_eq!(
        sponsored_incentive_from_text(SponsoredIncentive::Custom(25), "100"),
        Ok(SponsoredIncentive::Custom(100))
    );
    assert!(sponsored_incentive_from_text(SponsoredIncentive::Custom(25), "0").is_err());
    assert!(sponsored_incentive_from_text(SponsoredIncentive::Custom(25), "101").is_err());
    assert!(sponsored_incentive_from_text(SponsoredIncentive::Custom(25), "1.5").is_err());
}

#[test]
fn sponsorship_summary_requires_fresh_explicit_review_without_warning_notes() {
    let summary = apply_sponsored_authorization_review(
        SpendAuthorizationSummary::new("Provisional", "Review sponsorship", Vec::new()),
        SelfBroadcastFundingMode::PrivateSponsorship,
    );

    assert_eq!(summary.warnings_for_test(), [] as [String; 0]);
    assert!(!spend_authorization_can_use_cached_password(&summary));
}

fn sponsored_balance_snapshot(amount: PublicBalanceAmount) -> PublicBalanceSnapshot {
    PublicBalanceSnapshot {
        chain_id: 1,
        refreshed_at: SystemTime::UNIX_EPOCH,
        accounts: vec![PublicAccountBalance {
            observed_at: None,
            observed_block: None,
            account: PublicAccountMetadata {
                public_account_uuid: "sponsored-signer".to_string(),
                address: Address::from([0x44; 20]),
                label: None,
                source: PublicAccountSource::Imported,
                scope: PublicAccountScope::Global,
                derivation_index: None,
                hardware_descriptor: None,
                status: PublicAccountStatus::Active,
                display_order: 0,
            },
            balances: vec![PublicBalanceEntry {
                asset: PublicBalanceAsset {
                    id: PublicAssetId::Native,
                    symbol: "ETH".to_string(),
                    decimals: 18,
                },
                amount,
            }],
        }],
    }
}

#[test]
fn sponsored_balance_dependency_changes_only_when_snapshot_value_changes() {
    let five = sponsored_balance_snapshot(PublicBalanceAmount::Available(U256::from(5_u8)));
    let same = sponsored_balance_snapshot(PublicBalanceAmount::Available(U256::from(5_u8)));
    let six = sponsored_balance_snapshot(PublicBalanceAmount::Available(U256::from(6_u8)));
    let unavailable = sponsored_balance_snapshot(PublicBalanceAmount::Unavailable);

    assert!(!sponsored_signer_balance_snapshot_changed(
        Some(&five),
        &same,
        1,
        "sponsored-signer",
    ));
    assert!(sponsored_signer_balance_snapshot_changed(
        Some(&five),
        &six,
        1,
        "sponsored-signer",
    ));
    assert!(sponsored_signer_balance_snapshot_changed(
        Some(&five),
        &unavailable,
        1,
        "sponsored-signer",
    ));
}

#[test]
fn sponsored_estimate_redacts_unclassified_quote_failures() {
    let error = eyre::eyre!("planner internals");

    assert_eq!(
        sponsored_estimate_failure_state(1, None, &error),
        SponsoredFundingEstimateState::Unavailable
    );
}

/// A Direct-route Send limit for estimates whose limit a test doesn't inspect.
fn test_sponsored_authorization_limit() -> wallet_ops::SponsoredAuthorizationLimit {
    sponsored_authorization_limit(
        FixedBytes::from([0x30; 32]),
        1_000_000,
        SponsoredActionKind::Send,
        Address::from([0x31; 20]),
        Address::from([0x32; 20]),
        SponsoredRoute::Direct,
        1_250_000_000,
        100_000_000,
        U256::ZERO,
        SponsoredIncentive::Standard,
        Address::from([0x33; 20]),
        U256::ZERO,
    )
    .expect("authorization limit")
}

#[test]
fn sponsored_submission_accepts_a_ready_estimate_during_background_refresh() {
    let payment =
        sponsorship_payment(100, 2, U256::ZERO, SponsoredIncentive::Standard).expect("payment");
    let ready = SponsoredFundingEstimateState::Ready(Box::new(SponsoredFundingEstimate {
        chain_id: 1,
        wrapped_native_token: Address::ZERO,
        expected_payment: payment,
        maximum_payment: payment,
        primary_unshield_protocol_fee: None,
        limit: test_sponsored_authorization_limit(),
    }));

    assert!(sponsored_estimate_allows_submission(
        SelfBroadcastFundingMode::PublicBalance,
        None,
        false,
    ));
    assert!(!sponsored_estimate_allows_submission(
        SelfBroadcastFundingMode::PrivateSponsorship,
        None,
        false,
    ));
    assert!(sponsored_estimate_allows_submission(
        SelfBroadcastFundingMode::PrivateSponsorship,
        Some(&ready),
        false,
    ));
    assert!(sponsored_estimate_allows_submission(
        SelfBroadcastFundingMode::PrivateSponsorship,
        Some(&ready),
        true,
    ));
    assert!(!sponsored_estimate_allows_submission(
        SelfBroadcastFundingMode::PrivateSponsorship,
        Some(&SponsoredFundingEstimateState::Unavailable),
        false,
    ));
}

#[test]
fn sponsored_estimate_preserves_insufficient_wrapped_native_amounts() {
    let token = address!("0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
    let error: eyre::Report = SponsorshipError::InsufficientWrappedNative {
        available: U256::from(5_u64),
        required: U256::from(8_u64),
    }
    .into();

    assert_eq!(
        sponsored_estimate_failure_state(1, Some(token), &error),
        SponsoredFundingEstimateState::InsufficientWrappedNative {
            chain_id: 1,
            token: Some(token),
            available: U256::from(5_u64),
            required: U256::from(8_u64),
        }
    );
}

#[test]
fn sponsored_estimate_does_not_present_an_intermediate_required_amount() {
    let token = address!("0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
    let error: eyre::Report = SponsorshipError::InsufficientWrappedNativeForQuote {
        available: U256::from(5_u64),
    }
    .into();

    assert_eq!(
        sponsored_estimate_failure_state(1, Some(token), &error),
        SponsoredFundingEstimateState::InsufficientWrappedNativeForQuote {
            chain_id: 1,
            token: Some(token),
            available: U256::from(5_u64),
        }
    );
}

#[test]
fn sponsored_display_accounting_reconciles_expected_cost() {
    let expected_payment = sponsorship_payment(100, 1, U256::ZERO, SponsoredIncentive::Standard)
        .expect("expected payment");
    let maximum_payment = sponsorship_payment(100, 2, U256::ZERO, SponsoredIncentive::Standard)
        .expect("maximum payment");
    let estimate = SponsoredFundingEstimate {
        chain_id: 1,
        wrapped_native_token: Address::ZERO,
        expected_payment,
        maximum_payment,
        primary_unshield_protocol_fee: Some(SponsoredAssetFee {
            token: Address::from([0x11; 20]),
            amount: U256::from(7_500_u64),
        }),
        limit: test_sponsored_authorization_limit(),
    };

    assert_eq!(
        maximum_payment.reimbursement_base,
        maximum_payment.outer_gas_cap + maximum_payment.funding_gas_cap
    );
    assert_eq!(
        estimate.builder_premium(),
        maximum_payment.gross_wrapped_native_spend - maximum_payment.reimbursement_base
    );
    assert_eq!(
        estimate.expected_excess_deposit(),
        maximum_payment.funding_principal - expected_payment.outer_gas_cap
    );
    assert_eq!(
        estimate.expected_network_gas_cost(),
        expected_payment.outer_gas_cap + maximum_payment.funding_gas_cap
    );
    assert_eq!(
        estimate.expected_sponsorship_cost(),
        maximum_payment.gross_wrapped_native_spend - estimate.expected_excess_deposit()
    );
    assert_eq!(
        estimate.expected_sponsorship_cost(),
        estimate.expected_network_gas_cost() + estimate.builder_premium()
    );
}

#[test]
fn sponsorship_summary_contains_only_user_relevant_formatted_maxima() {
    let display = SponsoredAuthorizationDisplay {
        gross_wrapped_native_spend: "Up to 0.0386 WETH · $100.00".to_owned(),
        max_fee_per_gas: "1.02677161 gwei".to_owned(),
        max_priority_fee_per_gas: "0.831059755 gwei".to_owned(),
    };
    let mut rows = Vec::new();

    append_sponsorship_authorization_rows(
        &mut rows,
        SelfBroadcastFundingMode::PrivateSponsorship,
        SponsoredIncentive::Standard,
        Some(&display),
        Some("Account #6"),
    );
    let rows = rows
        .iter()
        .map(SpendAuthorizationSummaryRow::values_for_test)
        .collect::<Vec<_>>();

    assert_eq!(
        rows,
        vec![
            (
                "Gas funding".to_owned(),
                BLOCK_BUILDER_SPONSORSHIP_LABEL.to_owned()
            ),
            ("Builder incentive".to_owned(), "5%".to_owned()),
            ("Transaction signer".to_owned(), "Account #6".to_owned()),
            (
                "Gross sponsorship spend".to_owned(),
                display.gross_wrapped_native_spend,
            ),
            ("Maximum fee per gas".to_owned(), display.max_fee_per_gas),
            (
                "Maximum priority fee per gas".to_owned(),
                display.max_priority_fee_per_gas,
            ),
        ]
    );
}

#[test]
fn sponsorship_display_scales_token_usd_and_gwei_values() {
    let settings = WalletSettings::default();
    let registry = build_effective_token_registry(&settings).expect("effective token registry");
    let cache = TokenAnchorRateCache::new();
    cache.store_native_usd_rate(1, U256::from(3_000_000_000_u64), 18);
    let weth: Address = "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"
        .parse()
        .expect("WETH address");
    let limit = sponsored_authorization_limit(
        FixedBytes::from([0x30; 32]),
        1_000_000,
        SponsoredActionKind::Send,
        weth,
        Address::from([0x32; 20]),
        SponsoredRoute::Direct,
        1_250_000_000,
        100_000_000,
        U256::ZERO,
        SponsoredIncentive::Standard,
        Address::from([0x33; 20]),
        U256::ZERO,
    )
    .expect("authorization limit");

    let display = sponsored_authorization_display(1, limit, &registry, &cache);

    assert_eq!(
        display.gross_wrapped_native_spend,
        "Up to 0.001344 WETH · $4.03"
    );
    assert_eq!(display.max_fee_per_gas, "1.25 gwei");
    assert_eq!(display.max_priority_fee_per_gas, "0.1 gwei");
}

#[gpui::test]
fn executor_route_sponsorship_binds_its_reservation_to_the_hardware_approval(
    cx: &mut gpui::TestAppContext,
) {
    use crate::root::private_action::{SponsoredApproval, UnshieldAssetKey};
    use crate::root::spend_authorization::SpendAuthorizationIntent;

    let weth = Address::from([0x31; 20]);
    let limit = |route| {
        sponsored_authorization_limit(
            FixedBytes::from([0x30; 32]),
            1_000_000,
            SponsoredActionKind::Send,
            weth,
            Address::from([0x32; 20]),
            route,
            1_250_000_000,
            100_000_000,
            U256::ZERO,
            SponsoredIncentive::Standard,
            Address::from([0x33; 20]),
            U256::ZERO,
        )
        .expect("authorization limit")
    };
    // Only the executor route reserves, so only it binds an operation at review.
    assert!(
        SponsoredApproval::new(limit(SponsoredRoute::Direct))
            .unwrap()
            .executor_operation
            .is_none()
    );
    let approval = SponsoredApproval::new(limit(SponsoredRoute::Executor {
        delegate: Address::from([0x34; 20]),
    }))
    .unwrap();
    let operation = approval
        .executor_operation
        .expect("the executor route binds an operation");

    let path = temp_wallet_db_root("sponsored-executor-approval");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut root = None;
    let (host, cx) = cx.add_window_view(|window, cx| {
        let wallet = super::public_accounts::fixture_root(&path, &runtime, window, cx);
        root = Some(wallet.clone());
        gpui_component::Root::new(wallet, window, cx)
    });
    let root = root.unwrap();
    root.update(cx, |root, _| {
        // A hardware wallet approves the operation the request will reserve, not a gas payment.
        let key = UnshieldAssetKey::new(1, weth);
        for intent in [
            SpendAuthorizationIntent::PrivateSend(key, Some(approval), None, None, None),
            SpendAuthorizationIntent::PrivateUnshield(key, Some(approval), None, None, None),
        ] {
            assert!(matches!(
                intent.hardware_executor_action(root),
                Some(wallet_ops::HardwareExecutorAction::Execute(approved)) if approved == operation
            ));
        }
    });
    cx.update(|window, _| window.remove_window());
    drop(host);
    drop(root);
    cx.run_until_parked();
    drop(entered);
    drop(runtime);
    std::fs::remove_dir_all(path).unwrap();
}

/// A sponsored Send result with `outcome`.
fn sponsored_result(
    outcome: wallet_ops::SponsoredSelfBroadcastSessionOutcome,
) -> wallet_ops::DesktopSponsoredSelfBroadcastResult {
    let payment = sponsorship_payment(100, 1, U256::ZERO, SponsoredIncentive::Standard)
        .expect("sponsorship payment");
    wallet_ops::DesktopSponsoredSelfBroadcastResult {
        prepared: wallet_ops::PreparedSponsoredCall {
            chain_id: 1,
            action: SponsoredActionKind::Send,
            authorization: wallet_ops::sponsored_authorization(
                SponsoredActionKind::Send,
                Address::ZERO,
                Address::ZERO,
                SponsoredRoute::Direct,
                payment,
                1,
                1,
                Address::ZERO,
            ),
            transaction_count: 1,
            input_count: 1,
            private_output_count: 1,
            public_output_count: 0,
            relay_call_count: 0,
            uses_relay_adapt: false,
            selected_inputs: Vec::new(),
            native_top_up: None,
            total_wrapped_native_spend: U256::ZERO,
            transaction: alloy::rpc::types::TransactionRequest::default(),
            executor_payload: None,
        },
        outcome,
    }
}

/// A sponsored result submits its form once the outer receipt succeeds, also while the
/// executor payload is pending, and a stopped session leaves the form open.
#[gpui::test]
fn sponsored_form_is_submitted_by_a_successful_outer_receipt(cx: &mut gpui::TestAppContext) {
    use crate::root::private_action::{
        SendResult, UnshieldResult, send_form_submitted, unshield_form_submitted,
    };
    use wallet_ops::{
        SelfBroadcastReceipt, SponsoredSelfBroadcastSessionOutcome,
        SponsoredSelfBroadcastStopReason, TxReceiptOutput,
    };
    let outcomes = [
        (
            SponsoredSelfBroadcastSessionOutcome::CanonicalReceipt(SelfBroadcastReceipt {
                receipt: TxReceiptOutput {
                    tx_hash: "0xabc".to_owned(),
                    status: true,
                    block_number: 10,
                    gas_used: 21_000,
                    contract_address: None,
                },
                executor: Some(test_self_broadcast_execution(
                    wallet_ops::vault::ExecutorPayloadState::Pending,
                )),
            }),
            true,
        ),
        (
            SponsoredSelfBroadcastSessionOutcome::Stopped {
                reason: SponsoredSelfBroadcastStopReason::Cancelled,
                bundle_was_accepted: true,
            },
            false,
        ),
    ];
    let path = temp_wallet_db_root("sponsored-form-submitted");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let asset = UnshieldAsset {
        chain_id: 1,
        token: Address::from([0x31; 20]),
        label: "WETH".to_string(),
        decimals: Some(18),
        total: U256::from(10),
        poi_verified_total: U256::from(10),
        max_batched: U256::from(10),
        icon_path: None,
    };
    let key = UnshieldAssetKey::from_asset(&asset);
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            // Each form opens alone, so Send is checked before Unshield replaces it.
            root.initialize_send_form(asset.clone(), window, cx);
            for (outcome, submitted) in outcomes.clone() {
                let form = root.send_forms.get_mut(&key).expect("send form");
                form.result = Some(SendResult::Sponsored(Box::new(sponsored_result(outcome))));
                assert_eq!(send_form_submitted(form), submitted);
            }
            root.initialize_unshield_form(asset, window, cx);
            for (outcome, submitted) in outcomes {
                let form = root.unshield_forms.get_mut(&key).expect("unshield form");
                form.result = Some(UnshieldResult::Sponsored(Box::new(sponsored_result(
                    outcome,
                ))));
                assert_eq!(unshield_form_submitted(form), submitted);
            }
        });
    });

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}
