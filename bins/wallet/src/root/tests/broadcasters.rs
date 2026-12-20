use broadcaster_monitor_waku::RelayNetworkMode;

use super::*;
use crate::root::settings::PROXY_WAKU_DISCLAIMER;

#[test]
fn fee_token_options_use_poi_spendable_balances_and_broadcaster_counts() {
    let token_a = Address::from([0x11; 20]);
    let token_b = Address::from([0x22; 20]);
    let token_c = Address::from([0x33; 20]);
    let snapshot = ListUtxosOutput {
        chain_id: 1,
        cache_key: "cache".to_string(),
        utxo_count: 2,
        unspent_count: 2,
        spent_count: 0,
        local_pending_spent_count: 0,
        utxos: vec![
            unshield_utxo_output(token_a, 5, 0, 1),
            unshield_utxo_output(token_b, 7, 0, 2),
        ],
        totals: vec![
            wallet_ops::TokenTotal {
                token: token_a.to_checksum(None),
                total: "5".to_string(),
                poi_verified_total: "5".to_string(),
            },
            wallet_ops::TokenTotal {
                token: token_b.to_checksum(None),
                total: "7".to_string(),
                poi_verified_total: "7".to_string(),
            },
            wallet_ops::TokenTotal {
                token: token_c.to_checksum(None),
                total: "9".to_string(),
                poi_verified_total: "0".to_string(),
            },
        ],
    };
    let fee_rows = vec![fee_row(1, token_a, "token-a")];

    let options = public_broadcaster_fee_token_options_from_snapshot(
        &snapshot,
        &fee_rows,
        None,
        BroadcasterFeePolicy::default(),
        &wallet_ops::PublicBroadcasterTrustFilter::default(),
        None,
        |_| None,
    );

    assert_eq!(options.len(), 2);
    let option_a = options
        .iter()
        .find(|option| option.token == token_a)
        .expect("token a option");
    assert_eq!(option_a.max_spendable, uint!(5_U256));
    assert_eq!(option_a.eligible_broadcaster_count, 1);
    let option_b = options
        .iter()
        .find(|option| option.token == token_b)
        .expect("token b option");
    assert_eq!(option_b.max_spendable, uint!(7_U256));
    assert_eq!(option_b.eligible_broadcaster_count, 0);
    assert!(!options.iter().any(|option| option.token == token_c));
}

#[test]
fn fee_token_options_use_fee_only_transaction_spend_limit() {
    let token = Address::from([0x34; 20]);
    let snapshot = ListUtxosOutput {
        chain_id: 1,
        cache_key: "cache".to_string(),
        utxo_count: 20,
        unspent_count: 20,
        spent_count: 0,
        local_pending_spent_count: 0,
        utxos: (0..20)
            .map(|position| unshield_utxo_output(token, 1, 0, position))
            .collect(),
        totals: vec![wallet_ops::TokenTotal {
            token: token.to_checksum(None),
            total: "20".to_string(),
            poi_verified_total: "20".to_string(),
        }],
    };
    let fee_rows = vec![fee_row(1, token, "token")];

    let options = public_broadcaster_fee_token_options_from_snapshot(
        &snapshot,
        &fee_rows,
        None,
        BroadcasterFeePolicy::default(),
        &wallet_ops::PublicBroadcasterTrustFilter::default(),
        None,
        |_| None,
    );

    assert_eq!(options.len(), 1);
    assert_eq!(options[0].max_spendable, uint!(13_U256));
}

#[test]
fn fee_token_options_include_known_token_icons() {
    let token = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"
        .parse::<Address>()
        .expect("usdc address");
    let snapshot = ListUtxosOutput {
        chain_id: 1,
        cache_key: "cache".to_string(),
        utxo_count: 1,
        unspent_count: 1,
        spent_count: 0,
        local_pending_spent_count: 0,
        utxos: vec![unshield_utxo_output(token, 1, 0, 1)],
        totals: vec![wallet_ops::TokenTotal {
            token: token.to_checksum(None),
            total: "1".to_string(),
            poi_verified_total: "1".to_string(),
        }],
    };
    let fee_rows = vec![fee_row(1, token, "usdc")];

    let options = public_broadcaster_fee_token_options_from_snapshot(
        &snapshot,
        &fee_rows,
        None,
        BroadcasterFeePolicy::default(),
        &wallet_ops::PublicBroadcasterTrustFilter::default(),
        None,
        |_| None,
    );

    assert_eq!(options.len(), 1);
    assert!(options[0].icon_path.is_some());
}

#[test]
fn ethereum_weth_public_broadcaster_count_filters_available_broadcasters() {
    let weth = "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"
        .parse::<Address>()
        .expect("weth address");
    let other_token = Address::from([0x77; 20]);
    let mut unavailable = fee_row(1, weth, "unavailable");
    unavailable.available_wallets = 0;
    let mut expired = fee_row(1, weth, "expired");
    expired.fee_expiration = SystemTime::now() - Duration::from_secs(1);
    let rows = vec![
        fee_row(1, weth, "available-weth"),
        fee_row(42161, weth, "wrong-chain"),
        fee_row(1, other_token, "wrong-token"),
        unavailable,
        expired,
    ];

    assert_eq!(ethereum_weth_public_broadcaster_count(&rows), 1);
}

#[test]
fn ethereum_weth_public_broadcaster_count_is_zero_without_available_broadcasters() {
    let weth = "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"
        .parse::<Address>()
        .expect("weth address");
    let mut unavailable = fee_row(1, weth, "unavailable");
    unavailable.available_wallets = 0;

    assert_eq!(ethereum_weth_public_broadcaster_count(&[]), 0);
    assert_eq!(ethereum_weth_public_broadcaster_count(&[unavailable]), 0);
}

#[test]
fn fee_token_options_and_selection_follow_execution_route() {
    let token = Address::from([0x39; 20]);
    let other_relay = Address::from([0x41; 20]);
    let snapshot = ListUtxosOutput {
        chain_id: 1,
        cache_key: "cache".to_string(),
        utxo_count: 20,
        unspent_count: 20,
        spent_count: 0,
        local_pending_spent_count: 0,
        utxos: (0..20)
            .map(|position| unshield_utxo_output(token, 1, 0, position))
            .collect(),
        totals: vec![wallet_ops::TokenTotal {
            token: token.to_checksum(None),
            total: "20".to_string(),
            poi_verified_total: "20".to_string(),
        }],
    };
    let mut row = fee_row(1, token, "custom-relay");

    let profile = build_effective_chain_configs(&WalletSettings::default())
        .unwrap()
        .get(1)
        .unwrap()
        .accepted_executor_profile()
        .unwrap();
    // A broadcaster still advertising the earlier listed delegate stays eligible.
    let earlier = broadcaster_core::deployment::RailgunDeployment::for_chain(1)
        .unwrap()
        .relay_adapt_7702_delegates[0]
        .address;
    let trust = wallet_ops::PublicBroadcasterTrustFilter::default();
    for (version, delegate, expected_count) in [
        ("8.2.3", Some(profile.delegate()), 1),
        ("8.2.3", Some(earlier), 1),
        ("8.4.0", Some(profile.delegate()), 1),
        ("9.0.0", Some(profile.delegate()), 0),
        ("8.2.3", None, 0),
        ("8.2.3", Some(other_relay), 0),
    ] {
        row.version = Arc::from(version);
        row.relay_adapt_7702 = delegate;
        let rows = [row.clone()];
        let policy = BroadcasterFeePolicy::default();
        let options = public_broadcaster_fee_token_options_from_snapshot(
            &snapshot,
            &rows,
            Some(profile),
            policy,
            &trust,
            None,
            |_| None,
        );
        let candidates = super::super::public_broadcaster::public_broadcaster_candidates_for_route(
            &rows,
            1,
            token,
            Some(profile),
            policy,
            None,
            &trust,
        );
        assert_eq!(options[0].eligible_broadcaster_count, expected_count);
        assert_eq!(candidates.len(), expected_count);
        assert_eq!(
            public_broadcaster_submit_disabled_for_fee_token_options(&options, token),
            expected_count == 0,
        );
    }
}

#[test]
fn effective_chain_overrides_drive_unwrap_ui_filters() {
    let wrapped = Address::from([0x43; 20]);
    let other = Address::from([0x44; 20]);
    let mut settings = WalletSettings::default();
    let chain = settings.chains.per_chain.entry(1).or_default();
    chain.contracts.wrapped_native_token = Some(wrapped.to_string());
    let configs = build_effective_chain_configs(&settings).expect("effective chains");

    assert!(is_effective_wrapped_native_token(&configs, 1, wrapped));
    assert!(!is_effective_wrapped_native_token(&configs, 1, other));
}

#[test]
fn fee_token_resolution_prefers_current_then_action_then_first_eligible() {
    let action = Address::from([0x44; 20]);
    let current = Address::from([0x45; 20]);
    let fallback = Address::from([0x46; 20]);
    let option = |token, count| PublicBroadcasterFeeTokenOption {
        token,
        label: format!("token-{count}"),
        decimals: None,
        max_spendable: U256::from(1),
        eligible_broadcaster_count: count,
        icon_path: None,
    };

    assert_eq!(
        resolve_selected_public_broadcaster_fee_token(
            current,
            action,
            &[option(current, 1), option(action, 1)],
        ),
        current
    );
    assert_eq!(
        resolve_selected_public_broadcaster_fee_token(
            current,
            action,
            &[option(current, 0), option(action, 1), option(fallback, 1)],
        ),
        action
    );
    assert_eq!(
        resolve_selected_public_broadcaster_fee_token(
            current,
            action,
            &[option(current, 0), option(action, 0), option(fallback, 1)],
        ),
        fallback
    );
}

#[test]
fn default_fee_token_is_highest_usd_value_then_wrapped_native() {
    let wrapped = Address::from([0x47; 20]);
    let small = Address::from([0x48; 20]);
    let unbroadcast = Address::from([0x49; 20]);
    let option = |token, count| PublicBroadcasterFeeTokenOption {
        token,
        label: String::new(),
        decimals: None,
        max_spendable: U256::from(1),
        eligible_broadcaster_count: count,
        icon_path: None,
    };
    let options = [option(small, 1), option(wrapped, 1), option(unbroadcast, 0)];
    let priced = |option: &PublicBroadcasterFeeTokenOption| {
        Some(U256::from(match option.token {
            token if token == unbroadcast => 9,
            token if token == wrapped => 5,
            _ => 1,
        }))
    };

    // The largest balance with no broadcaster can't pay a fee.
    assert_eq!(
        highest_value_public_broadcaster_fee_token(&options, None, priced),
        Some(wrapped)
    );
    assert_eq!(
        highest_value_public_broadcaster_fee_token(&options, Some(wrapped), |_| None),
        Some(wrapped)
    );
    // Held wrapped native is the fallback before any broadcaster makes an offer.
    assert_eq!(
        highest_value_public_broadcaster_fee_token(&options, Some(unbroadcast), |_| None),
        Some(unbroadcast)
    );
    assert_eq!(
        highest_value_public_broadcaster_fee_token(&options[..1], Some(wrapped), |_| None),
        None
    );
}

#[test]
fn fee_token_submit_state_requires_selected_token_broadcaster_count() {
    let selected = Address::from([0x51; 20]);
    let other = Address::from([0x52; 20]);
    let options = vec![
        PublicBroadcasterFeeTokenOption {
            token: selected,
            label: "selected".to_string(),
            decimals: None,
            max_spendable: U256::from(1),
            eligible_broadcaster_count: 0,
            icon_path: None,
        },
        PublicBroadcasterFeeTokenOption {
            token: other,
            label: "other".to_string(),
            decimals: None,
            max_spendable: U256::from(1),
            eligible_broadcaster_count: 1,
            icon_path: None,
        },
    ];

    assert!(!fee_token_option_has_eligible_broadcaster(
        &options, selected
    ));
    assert!(fee_token_option_has_eligible_broadcaster(&options, other));
    assert!(public_broadcaster_submit_disabled_for_fee_token_options(
        &options, selected
    ));
    assert!(!public_broadcaster_submit_disabled_for_fee_token_options(
        &options, other
    ));
}

#[test]
fn fee_token_warning_distinguishes_empty_broadcaster_monitor() {
    let selected = Address::from([0x51; 20]);
    let options = vec![PublicBroadcasterFeeTokenOption {
        token: selected,
        label: "selected".to_string(),
        decimals: None,
        max_spendable: U256::from(1),
        eligible_broadcaster_count: 0,
        icon_path: None,
    }];
    let trust_filter = wallet_ops::PublicBroadcasterTrustFilter::default();

    assert_eq!(
        public_broadcaster_fee_token_warning(
            &[],
            1,
            &options,
            selected,
            &trust_filter,
            RelayNetworkMode::Direct,
        ),
        Some("Searching for public broadcasters")
    );
    assert_eq!(
        public_broadcaster_fee_token_warning(
            &[],
            1,
            &options,
            selected,
            &trust_filter,
            RelayNetworkMode::Proxy,
        ),
        Some(PROXY_WAKU_DISCLAIMER)
    );
}

#[test]
fn fee_token_warning_reports_no_supporting_broadcaster() {
    let selected = Address::from([0x51; 20]);
    let unsupported = Address::from([0x52; 20]);
    let row = fee_row(1, unsupported, "unsupported");
    let options = vec![PublicBroadcasterFeeTokenOption {
        token: selected,
        label: "selected".to_string(),
        decimals: None,
        max_spendable: U256::from(1),
        eligible_broadcaster_count: 0,
        icon_path: None,
    }];
    let trust_filter = wallet_ops::PublicBroadcasterTrustFilter::default();

    assert_eq!(
        public_broadcaster_fee_token_warning(
            &[row],
            1,
            &options,
            selected,
            &trust_filter,
            RelayNetworkMode::Direct,
        ),
        Some("No detected public broadcaster supports your spendable fee tokens")
    );
}

#[test]
fn fee_token_warning_reports_selected_token_without_broadcaster() {
    let selected = Address::from([0x51; 20]);
    let other = Address::from([0x52; 20]);
    let row = fee_row(1, other, "supported-other");
    let options = vec![
        PublicBroadcasterFeeTokenOption {
            token: selected,
            label: "selected".to_string(),
            decimals: None,
            max_spendable: U256::from(1),
            eligible_broadcaster_count: 0,
            icon_path: None,
        },
        PublicBroadcasterFeeTokenOption {
            token: other,
            label: "other".to_string(),
            decimals: None,
            max_spendable: U256::from(1),
            eligible_broadcaster_count: 1,
            icon_path: None,
        },
    ];
    let trust_filter = wallet_ops::PublicBroadcasterTrustFilter::default();

    assert_eq!(
        public_broadcaster_fee_token_warning(
            &[row],
            1,
            &options,
            selected,
            &trust_filter,
            RelayNetworkMode::Direct,
        ),
        Some("Choose a fee token with at least one eligible public broadcaster before submitting.")
    );
    assert_eq!(
        public_broadcaster_fee_token_warning(
            &[],
            1,
            &options,
            other,
            &trust_filter,
            RelayNetworkMode::Direct,
        ),
        None
    );
}

#[test]
fn unsupported_specific_broadcaster_is_detected_for_fee_token_change() {
    let token = Address::from([0x61; 20]);
    let other = Address::from([0x62; 20]);
    let policy = BroadcasterFeePolicy::default();
    let row = fee_row(1, token, "supported");
    let candidates = public_broadcaster_candidates_for_asset(&[row], 1, token, policy, None)
        .expect("candidates");
    let choice = BroadcasterChoice::Specific {
        railgun_address: candidates[0].railgun_address.clone(),
    };
    let unsupported = public_broadcaster_candidates_for_asset(&[], 1, other, policy, None)
        .expect("empty candidates");

    assert!(broadcaster_choice_supported_by_candidates(
        &choice,
        &candidates,
        policy
    ));
    assert!(!broadcaster_choice_supported_by_candidates(
        &choice,
        &unsupported,
        policy
    ));
    assert!(should_preserve_estimate_after_broadcaster_policy_change(
        &choice,
        None,
        false,
        &candidates,
        policy
    ));
    assert!(should_preserve_estimate_after_broadcaster_policy_change(
        &BroadcasterChoice::Random,
        Some(&candidates[0].railgun_address),
        false,
        &candidates,
        policy
    ));
    assert!(!should_preserve_estimate_after_broadcaster_policy_change(
        &BroadcasterChoice::Random,
        Some(&candidates[0].railgun_address),
        true,
        &candidates,
        policy
    ));
    assert!(!should_preserve_estimate_after_broadcaster_policy_change(
        &BroadcasterChoice::Random,
        None,
        false,
        &candidates,
        policy
    ));
    assert!(!should_preserve_estimate_after_broadcaster_policy_change(
        &BroadcasterChoice::Random,
        Some(&candidates[0].railgun_address),
        false,
        &unsupported,
        policy
    ));
    assert!(!should_preserve_estimate_after_broadcaster_policy_change(
        &choice,
        None,
        false,
        &unsupported,
        policy
    ));
}

#[test]
fn random_submission_selection_uses_estimated_broadcaster() {
    let token = Address::from([0x63; 20]);
    let policy = BroadcasterFeePolicy::default();
    let candidates = public_broadcaster_candidates_for_asset(
        &[fee_row(1, token, "estimated")],
        1,
        token,
        policy,
        None,
    )
    .expect("candidates");
    let candidate = candidates[0].clone();
    let estimate = public_broadcaster_cost_estimate(candidate.clone());

    assert_eq!(
        WalletRoot::public_broadcaster_submission_selection(
            &BroadcasterChoice::Random,
            Some(&estimate),
        ),
        PublicBroadcasterSelection::Specific {
            railgun_address: candidate.railgun_address
        }
    );
}

#[test]
fn picker_estimated_fee_uses_exact_estimate_fee_for_matching_broadcaster() {
    let token = Address::from([0x65; 20]);
    let policy = BroadcasterFeePolicy::default();
    let candidates = public_broadcaster_candidates_for_asset(
        &[fee_row(1, token, "estimated")],
        1,
        token,
        policy,
        None,
    )
    .expect("candidates");
    let candidate = candidates[0].clone();
    let mut estimate = public_broadcaster_cost_estimate(candidate.clone());
    estimate.fee_amount = uint!(12345_U256);

    assert_eq!(
        broadcaster_candidate_estimated_fee_amount_for_estimate(&candidate, &estimate),
        Some(estimate.fee_amount)
    );
}

#[test]
fn random_submission_selection_remains_random_without_estimate() {
    assert_eq!(
        WalletRoot::public_broadcaster_submission_selection(&BroadcasterChoice::Random, None),
        PublicBroadcasterSelection::Random
    );
}

#[test]
fn specific_submission_selection_ignores_estimate() {
    let token = Address::from([0x64; 20]);
    let policy = BroadcasterFeePolicy::default();
    let candidates = public_broadcaster_candidates_for_asset(
        &[fee_row(1, token, "estimated")],
        1,
        token,
        policy,
        None,
    )
    .expect("candidates");
    let estimate = public_broadcaster_cost_estimate(candidates[0].clone());
    let choice = BroadcasterChoice::Specific {
        railgun_address: "0zk-specific".to_string(),
    };

    assert_eq!(
        WalletRoot::public_broadcaster_submission_selection(&choice, Some(&estimate)),
        PublicBroadcasterSelection::Specific {
            railgun_address: "0zk-specific".to_string()
        }
    );
}

#[test]
fn different_fee_token_fee_handling_depends_on_action_kind() {
    let action = Address::from([0x71; 20]);
    let fee = Address::from([0x72; 20]);

    assert_eq!(
        effective_fee_handling_mode(
            DeliveryFormKind::Send,
            action,
            fee,
            FeeHandlingMode::DeductFromAmount,
        ),
        FeeHandlingMode::AddToAmount
    );
    assert_eq!(
        effective_fee_handling_mode(
            DeliveryFormKind::Unshield,
            action,
            fee,
            FeeHandlingMode::DeductFromAmount,
        ),
        FeeHandlingMode::DeductFromAmount
    );
    assert_eq!(
        effective_fee_handling_mode(
            DeliveryFormKind::Send,
            action,
            action,
            FeeHandlingMode::DeductFromAmount,
        ),
        FeeHandlingMode::DeductFromAmount
    );
    assert!(!should_show_fee_mode_toggle(
        DeliveryFormKind::Send,
        action,
        fee
    ));
    assert!(should_show_fee_mode_toggle(
        DeliveryFormKind::Send,
        action,
        action
    ));
    assert!(should_show_fee_mode_toggle(
        DeliveryFormKind::Unshield,
        action,
        fee
    ));
    assert!(should_show_fee_mode_toggle(
        DeliveryFormKind::Unshield,
        action,
        action
    ));
}

#[test]
fn unshield_max_entered_amount_depends_on_fee_handling() {
    let max_receiver = uint!(2_000_000_U256);
    let add_on_top_max = super::super::public_broadcaster::unshield_max_entered_amount_for_mode(
        max_receiver,
        FeeHandlingMode::AddToAmount,
    );

    assert_eq!(
        super::super::public_broadcaster::unshield_max_entered_amount_for_mode(
            max_receiver,
            FeeHandlingMode::DeductFromAmount,
        ),
        max_receiver
    );
    assert_eq!(add_on_top_max, uint!(1_995_000_U256),);
    assert_eq!(
        format_unshield_amount_input(add_on_top_max, Some(6)),
        "1.995"
    );
}

#[test]
fn max_label_keeps_the_latest_estimate_for_the_same_token() {
    use super::super::public_broadcaster::latest_max_label;
    let token = Address::from([0x41; 20]);
    let candidate = public_broadcaster_candidates_for_asset(
        &[fee_row(1, token, "latest")],
        1,
        token,
        BroadcasterFeePolicy::default(),
        None,
    )
    .expect("candidates")
    .remove(0);
    let mut latest = public_broadcaster_cost_estimate(candidate);
    latest.max_receiver_amount = uint!(7_U256);
    let fallback = uint!(9_U256);
    let label = |latest, token| {
        latest_max_label(latest, token, FeeHandlingMode::DeductFromAmount, fallback)
    };

    // While the form re-estimates, Max keeps the latest exact maximum.
    assert_eq!(label(Some(&latest), token), (uint!(7_U256), false));
    // Another token's estimate does not apply, so Max falls back to an upper bound.
    assert_eq!(
        label(Some(&latest), Address::from([0x43; 20])),
        (fallback, true)
    );
    assert_eq!(label(None, token), (fallback, true));
}

#[test]
fn amount_adjustment_clamps_or_raises_only_at_mode_max() {
    assert_eq!(
        adjusted_amount_for_max_change(uint!(120_U256), Some(uint!(120_U256)), uint!(100_U256),),
        Some(uint!(100_U256))
    );
    assert_eq!(
        adjusted_amount_for_max_change(uint!(100_U256), Some(uint!(100_U256)), uint!(120_U256),),
        Some(uint!(120_U256))
    );
    assert_eq!(
        adjusted_amount_for_max_change(uint!(90_U256), Some(uint!(100_U256)), uint!(120_U256),),
        None
    );
}

#[test]
fn private_spend_review_accepts_quotes_within_the_reviewed_maximum() {
    use crate::root::spend_authorization::{PrivateFeeReview, private_fee_review_change};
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
    let mut reviewed = public_broadcaster_cost_estimate(candidate);
    reviewed.fee_amount = U256::from(100);
    let review = PrivateFeeReview::new(reviewed.clone(), None).unwrap();
    let maximum = review.bounds.maximum_fee();
    let change = |estimate: Option<&wallet_ops::PublicBroadcasterCostEstimate>| {
        private_fee_review_change(None, None, Some(&review), estimate, |_, amount: U256| {
            amount.to_string()
        })
    };
    assert_eq!(change(Some(&reviewed)), None);
    let mut quote = reviewed.clone();
    quote.fee_amount += U256::from(1);
    // A re-estimate within the approved maximum keeps the review.
    assert_eq!(change(Some(&quote)), None);
    let mut quote = reviewed.clone();
    quote.broadcaster.fees_id = "refreshed".into();
    assert_eq!(change(Some(&quote)), None);
    let mut quote = reviewed.clone();
    quote.fee_amount = maximum + U256::from(1);
    let message = change(Some(&quote)).unwrap();
    for amount in [reviewed.fee_amount, quote.fee_amount, maximum] {
        assert!(message.contains(&amount.to_string()), "{message}");
    }
    assert!(change(None).is_some());
    let mut quote = reviewed.clone();
    quote.broadcaster.railgun_address = "0zkother".into();
    assert!(change(Some(&quote)).is_some());
    // A custom fee pins the reviewed broadcaster as well.
    let custom = Some((reviewed.fee_token, reviewed.fee_amount));
    let custom_review = PrivateFeeReview::new(reviewed.clone(), Some(reviewed.fee_amount)).unwrap();
    let custom_change = |estimate: &wallet_ops::PublicBroadcasterCostEstimate| {
        private_fee_review_change(
            custom,
            custom,
            Some(&custom_review),
            Some(estimate),
            |_, amount: U256| amount.to_string(),
        )
    };
    assert_eq!(custom_change(&reviewed), None);
    assert!(custom_change(&quote).is_some());
}

#[test]
fn broadcaster_submission_accepts_a_shown_estimate_during_background_refresh() {
    use crate::root::private_action::{
        broadcaster_estimate_allows_submission, broadcaster_input_pin_conflict_awaits_choice,
    };
    let token = Address::repeat_byte(1);
    let estimate = test_broadcaster_estimate(token);

    assert!(!broadcaster_estimate_allows_submission(None, false));
    assert!(broadcaster_estimate_allows_submission(
        Some(&estimate),
        false
    ));
    // A retained background refresh keeps the shown estimate.
    assert!(broadcaster_estimate_allows_submission(
        Some(&estimate),
        true
    ));
    // An invalidating refresh has already cleared it.
    assert!(!broadcaster_estimate_allows_submission(None, true));

    // An unresolved pin conflict keeps Submit reachable so the user can choose to override.
    let pin = |overridden| wallet_ops::PublicBroadcasterInputPin {
        inputs: Vec::new(),
        overridden,
    };
    assert!(broadcaster_input_pin_conflict_awaits_choice(
        Some(&pin(false)),
        true,
        false
    ));
    assert!(!broadcaster_input_pin_conflict_awaits_choice(
        Some(&pin(false)),
        true,
        true
    ));
    assert!(!broadcaster_input_pin_conflict_awaits_choice(
        Some(&pin(true)),
        true,
        false
    ));
    assert!(!broadcaster_input_pin_conflict_awaits_choice(
        None, true, false
    ));
    assert!(!broadcaster_input_pin_conflict_awaits_choice(
        Some(&pin(false)),
        false,
        false
    ));
}

/// A Send form filled in before any broadcaster published fees is left idle, with no estimate,
/// error or Retry. The first fee row for its chain must start the estimate Submit needs.
#[gpui::test]
fn first_fee_row_starts_an_idle_public_broadcaster_estimate(cx: &mut gpui::TestAppContext) {
    use super::pool::{start_ready_session, test_runtime};

    let token = Address::repeat_byte(0x55);
    let path = temp_wallet_db_root("broadcaster-estimate-retry");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let (store, session) = start_ready_session(&root, &path, &runtime, cx);
    let key = UnshieldAssetKey::new(1, token);
    root.update_in(cx, |root, window, cx| {
        let one = uint!(1_000_000_000_000_000_000_U256);
        let asset = UnshieldAsset {
            chain_id: 1,
            token,
            label: "TEST".into(),
            decimals: Some(18),
            total: one,
            poi_verified_total: one,
            max_batched: one,
            icon_path: None,
        };
        let view = root.view_session.as_ref().unwrap();
        let recipient = view.receive_address().unwrap();
        root.initialize_send_form(asset, window, cx);
        let form = &root.send_forms[&key];
        let (recipient_input, amount_input) =
            (form.recipient_input.clone(), form.amount_input.clone());
        recipient_input.update(cx, |input, cx| input.set_value(recipient, window, cx));
        amount_input.update(cx, |input, cx| input.set_value("0.5", window, cx));
        root.schedule_public_broadcaster_cost_estimate(DeliveryFormKind::Send, key, cx);
    });
    cx.run_until_parked();
    root.read_with(cx, |root, _| {
        let form = &root.send_forms[&key];
        assert!(form.cost_estimate.is_none(), "no broadcaster, no estimate");
        assert_eq!(form.error, None);
        assert!(!form.estimating_cost && !form.cost_estimate_pending);
    });

    root.update(cx, |root, _| {
        let rev = root
            .monitor_state
            .write()
            .upsert_fee(fee_row(1, token, "late-fees"));
        broadcaster_monitor::publish_revision(&root.monitor_event_tx, rev);
    });
    // Only GPUI runs here. The started estimate waits on the Tokio runtime, which nothing drives.
    cx.run_until_parked();
    root.read_with(cx, |root, _| {
        let form = &root.send_forms[&key];
        assert!(
            form.estimating_cost,
            "the new fee row retries the estimate: {:?}",
            form.error
        );
        assert_eq!(
            root.sidebar_public_broadcaster_count, 0,
            "not Ethereum WETH"
        );
    });

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    runtime.block_on(async {
        session.stop().await.unwrap();
        store.shutdown().await;
    });
    drop(session);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

type FilterEvents =
    std::rc::Rc<std::cell::RefCell<Vec<(usize, ui::private_action::BroadcasterSettingsEvent)>>>;

/// Two `broadcaster_settings` in one window, each recording its own events.
struct TwoBroadcasterSettings {
    fee_token_focus: [gpui::FocusHandle; 2],
    events: FilterEvents,
}

impl gpui::Render for TwoBroadcasterSettings {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<'_, Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
        use gpui_kit::TestSupportExt as _;
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .children((0..2).map(|index| {
                let events = self.events.clone();
                ui::private_action::broadcaster_settings(
                    ["first-settings", "second-settings"][index],
                    ui::private_action::BroadcasterSettings {
                        allow_out_of_range: false,
                        favorites_only: false,
                        random_selected: true,
                        specific_label: String::new(),
                        candidate_count: 1,
                        disabled: false,
                    },
                    gpui::div()
                        .id("fee-token")
                        .test_support()
                        .track_focus(&self.fee_token_focus[index])
                        .h_8(),
                    move |event, _, _| events.borrow_mut().push((index, event)),
                )
            }))
    }
}

/// The swap setup popover shows an Origin and a Destination `broadcaster_settings` side by side.
/// A row of one's filter menu must toggle that one's filter even after focus moved into the
/// other, since Tab can leave an open menu.
#[gpui_kit::test]
fn filter_menu_row_toggles_its_own_broadcaster_settings(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    use ui::private_action::BroadcasterSettingsEvent;

    cx.update(gpui_kit::init);
    let events = FilterEvents::default();
    let mut focus = None;
    let (_root, cx) = cx.add_window_view(|window, cx| {
        let probe = cx.new(|cx| TwoBroadcasterSettings {
            fee_token_focus: [cx.focus_handle(), cx.focus_handle()],
            events: events.clone(),
        });
        focus = Some(probe.read(cx).fee_token_focus[1].clone());
        gpui_component::Root::new(probe, window, cx)
    });
    let second_fee_token = focus.unwrap();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window
            .within("first-settings")
            .click("broadcaster-filters", cx);
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_some(), "the menu opened");
        second_fee_token.focus(window, cx);
        window.render_frame(cx);
        assert_eq!(
            window.within("second-settings").find("fee-token").focused(),
            Some(true),
            "focus is inside the second instance"
        );
        assert!(
            window.try_find("popup-menu").is_some(),
            "the menu stays open"
        );
        window.within("popup-menu").click(0_usize, cx);
    });
    let events = events.borrow();
    assert!(
        matches!(
            events[..],
            [(0, BroadcasterSettingsEvent::FavoritesOnly(true))]
        ),
        "only the first instance turns Favorites only on; instances fired: {:?}",
        events.iter().map(|(index, _)| index).collect::<Vec<_>>()
    );
}
