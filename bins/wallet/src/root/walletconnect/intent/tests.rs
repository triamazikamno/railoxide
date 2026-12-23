mod community;
mod typed_descriptions;

use super::*;
use crate::root::dapp_request::{DappRequestBinding, DappSessionIdentity};
use crate::root::spend_authorization::spend_authorization_can_use_cached_password;
use serde_json::json;
use std::collections::BTreeMap;
use wallet_ops::dapp_request::PendingTransactionDescription;
use wallet_ops::settings::EffectiveTokenInfo;
use wallet_ops::vault::{
    PublicAccountScope, PublicAccountSource, PublicAccountStatus, WalletConnectPeerMetadata,
};

#[test]
fn approval_uses_spender_only_and_keeps_token_contract_out_of_primary_parties() {
    let account = Address::from([0x11; 20]);
    let token = Address::from([0x22; 20]);
    let spender = Address::from([0x33; 20]);
    let chain = chain(None);
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let request = request_with(
        WalletConnectParsedRequest::EthSendTransaction {
            transaction: transaction(account, Some(token), U256::ZERO),
        },
        Some(WalletConnectDecodedTransaction {
            target: Some(token),
            native_value: U256::ZERO,
            kind: WalletConnectDecodedCallKind::Erc20Approve {
                spender,
                amount: U256::from(1),
            },
        }),
    );
    let intent = build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[]));
    assert_eq!(intent.action, WalletConnectIntentAction::Approve);
    assert_eq!(intent.parties.len(), 1);
    assert_eq!(intent.parties[0].role, WalletConnectPartyRole::Spender);
    assert!(!walletconnect_should_render_token_contract(intent.action));
    let summary =
        super::super::requests::walletconnect_request_authorization_summary(&request, &intent);
    let authorization = summary
        .rows_for_test()
        .into_iter()
        .find(|(label, _)| label == "Intent")
        .expect("intent authorization row")
        .1;
    assert!(authorization.starts_with("Allow spending up to "));
    assert!(authorization.contains("USDC"));
    assert!(
        summary
            .rows_for_test()
            .contains(&("Spender".to_owned(), spender.to_checksum(None),))
    );
    assert!(
        summary
            .rows_for_test()
            .contains(&("Effect".to_owned(), intent.hero.approval_effect.unwrap()))
    );
}

#[test]
fn authorization_summary_promotes_walletconnect_risks_to_warnings() {
    let account = Address::from([0x11; 20]);
    let token = Address::from([0x22; 20]);
    let spender = Address::from([0x33; 20]);
    let chain = chain(None);
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let request = request_with(
        WalletConnectParsedRequest::EthSendTransaction {
            transaction: transaction(account, Some(token), U256::ZERO),
        },
        Some(WalletConnectDecodedTransaction {
            target: Some(token),
            native_value: U256::ZERO,
            kind: WalletConnectDecodedCallKind::Erc20Approve {
                spender,
                amount: U256::MAX,
            },
        }),
    );
    let intent = build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[]));
    let summary =
        super::super::requests::walletconnect_request_authorization_summary(&request, &intent);

    assert!(
        summary
            .warnings_for_test()
            .iter()
            .any(|warning| warning.starts_with("Unlimited allowance:"))
    );

    // A listed site's request warns first and is otherwise authorized as the unlisted one is.
    let lists = site_lists(&[("MetaMask", "app.aave.com")]);
    let mut listed_context = context(&chain, &registry, &rates, &[], &[]);
    listed_context.site_lists = &lists;
    let listed_intent = build_walletconnect_intent(&request, listed_context);
    assert!(matches!(
        listed_intent.risks.as_slice(),
        [
            WalletConnectRisk::ListedSite { .. },
            WalletConnectRisk::Allowance {
                warning: AllowanceWarning::Unlimited,
                ..
            }
        ]
    ));
    assert_eq!(
        listed_intent.amount.allowance_warning(),
        intent.amount.allowance_warning()
    );
    let listed = super::super::requests::walletconnect_request_authorization_summary(
        &request,
        &listed_intent,
    );
    assert_eq!(
        listed.warnings_for_test(),
        [
            vec!["On the MetaMask phishing list".to_owned()],
            summary.warnings_for_test()
        ]
        .concat()
    );
    assert_eq!(listed.rows_for_test(), summary.rows_for_test());
    assert_eq!(listed.steps_for_test(), summary.steps_for_test());
    assert_eq!(
        spend_authorization_can_use_cached_password(&listed),
        spend_authorization_can_use_cached_password(&summary)
    );
}

#[test]
fn site_list_warning_names_one_two_or_three_providers() {
    let account = Address::from([0x11; 20]);
    let chain = chain(None);
    let registry = registry(Address::from([0x22; 20]));
    let rates = TokenAnchorRateCache::new();
    let request = request_with(
        WalletConnectParsedRequest::PersonalSign {
            message: "0x68656c6c6f".to_owned(),
            account,
        },
        None,
    );
    for (providers, review, label) in [
        (
            &[("MetaMask", "app.aave.com")][..],
            "This site is on the MetaMask phishing list. Reject the request unless you know the \
             listing is wrong.",
            "On the MetaMask phishing list",
        ),
        (
            &[("MetaMask", "app.aave.com"), ("Example", "aave.com")][..],
            "This site is on the MetaMask and Example phishing lists. Reject the request unless \
             you know the listing is wrong.",
            "On the MetaMask and Example phishing lists",
        ),
        (
            &[
                ("MetaMask", "app.aave.com"),
                ("Example", "aave.com"),
                ("Other", "app.aave.com"),
            ][..],
            "This site is on the MetaMask, Example and Other phishing lists. Reject the request \
             unless you know the listing is wrong.",
            "On the MetaMask, Example and Other phishing lists",
        ),
    ] {
        let lists = site_lists(providers);
        let mut context = context(&chain, &registry, &rates, &[], &[]);
        context.site_lists = &lists;
        let intent = build_walletconnect_intent(&request, context);
        let [WalletConnectRisk::ListedSite { providers: names }] = intent.risks.as_slice() else {
            panic!("only the site-list risk: {:?}", intent.risks);
        };
        assert_eq!(walletconnect_site_list_warning(names), review);
        assert_eq!(intent.risks[0].authorization_label(), label);
    }
}

#[test]
fn site_list_warning_needs_a_held_list_that_names_the_sites_host() {
    let account = Address::from([0x11; 20]);
    let chain = chain(None);
    let registry = registry(Address::from([0x22; 20]));
    let rates = TokenAnchorRateCache::new();
    let lists = site_lists(&[("MetaMask", "app.aave.com")]);
    let mut request = request_with(
        WalletConnectParsedRequest::PersonalSign {
            message: "0x68656c6c6f".to_owned(),
            account,
        },
        None,
    );
    // A WalletConnect dapp that declares no URL, or one without a host, is not checked; an
    // unlisted site gets nothing.
    for peer_url in [
        "",
        "not a url",
        "mailto:app.aave.com",
        "https://unlisted.example",
    ] {
        request.binding.peer_url = peer_url.to_owned();
        let mut context = context(&chain, &registry, &rates, &[], &[]);
        context.site_lists = &lists;
        assert_eq!(
            build_walletconnect_intent(&request, context).risks,
            [] as [WalletConnectRisk; 0]
        );
    }
    // No list held.
    request.binding.peer_url = "https://app.aave.com".to_owned();
    assert_eq!(
        build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[])).risks,
        [] as [WalletConnectRisk; 0]
    );
}

#[test]
fn approval_effect_distinguishes_known_and_unresolved_allowances() {
    let known = WalletConnectAmount::KnownToken {
        token: Address::ZERO,
        raw: U256::from(5),
        decimals: 6,
        symbol: "USDC".to_owned(),
        display: "0.000005 USDC".to_owned(),
        usd: None,
    };
    assert_eq!(
        walletconnect_approval_effect(WalletConnectIntentAction::Approve, &known),
        Some("Spender can withdraw up to 0.000005 USDC across one or more transactions until the allowance is used or revoked.".to_owned())
    );
    let unlimited = WalletConnectAmount::Unlimited {
        token: Address::ZERO,
        raw: U256::MAX,
        decimals: Some(6),
        symbol: Some("USDC".to_owned()),
        display: "Unlimited USDC".to_owned(),
        unrecognised_contract: false,
    };
    assert_eq!(
        walletconnect_approval_effect(WalletConnectIntentAction::Approve, &unlimited),
        Some("No fixed limit in USDC until the allowance is revoked.".to_owned())
    );
    let unresolved = WalletConnectAmount::RawToken {
        token: Address::ZERO,
        raw: U256::from(123),
        display: "123 raw token units".to_owned(),
        unrecognised_contract: true,
        decimals_unknown: true,
    };
    let unresolved_effect =
        walletconnect_approval_effect(WalletConnectIntentAction::Approve, &unresolved)
            .expect("unresolved finite effect");
    assert!(unresolved_effect.contains("123 raw token units"));
    assert!(unresolved_effect.contains("ERC-20-shaped"));
    assert!(unresolved_effect.contains("unknown contract"));
    assert!(unresolved_effect.contains("not verified"));
    let unresolved_unlimited = WalletConnectAmount::Unlimited {
        token: Address::ZERO,
        raw: U256::MAX,
        decimals: None,
        symbol: None,
        display: "Unlimited raw token units".to_owned(),
        unrecognised_contract: true,
    };
    let unresolved_unlimited_effect =
        walletconnect_approval_effect(WalletConnectIntentAction::Approve, &unresolved_unlimited)
            .expect("unresolved unlimited effect");
    assert!(unresolved_unlimited_effect.contains("No fixed limit"));
    assert!(unresolved_unlimited_effect.contains("unknown contract"));
    assert!(
        walletconnect_approval_effect(WalletConnectIntentAction::TokenTransfer, &known,).is_none()
    );
}

#[test]
fn authorization_summary_merges_projected_site_and_dapp_name() {
    let account = Address::from([0x11; 20]);
    let chain = chain(None);
    let registry = EffectiveTokenRegistry {
        tokens: BTreeMap::new(),
    };
    let rates = TokenAnchorRateCache::new();
    let request = request_with(
        WalletConnectParsedRequest::EthSignTypedDataV4 {
            account,
            typed_data: serde_json::json!({}),
            domain_chain_id: Some(U256::from(1)),
        },
        None,
    );
    let intent = build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[]));
    let summary =
        super::super::requests::walletconnect_request_authorization_summary(&request, &intent);
    let rows = summary.rows_for_test();
    assert!(rows.contains(&("Requested by".to_owned(), "app.aave.com (Aave)".to_owned())));
    assert!(!rows.iter().any(|(label, _)| label == "Site"));
    assert!(!rows.iter().any(|(label, _)| label == "Dapp"));
    assert!(
        !rows
            .iter()
            .any(|(label, _)| label == "Maximum network cost")
    );
}

#[test]
fn walletconnect_authorization_summary_includes_reviewed_maximum_cost() {
    let account = Address::from([0x11; 20]);
    let target = Address::from([0x22; 20]);
    let chain = chain(None);
    let registry = EffectiveTokenRegistry {
        tokens: BTreeMap::new(),
    };
    let rates = TokenAnchorRateCache::new();
    let request = request_with(
        WalletConnectParsedRequest::EthSendTransaction {
            transaction: transaction(account, Some(target), U256::from(1)),
        },
        Some(WalletConnectDecodedTransaction {
            target: Some(target),
            native_value: U256::from(1),
            kind: WalletConnectDecodedCallKind::NativeTransfer,
        }),
    );
    let intent = build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[]));
    let mut reviewed = super::super::fee::WalletConnectReviewedFeeProjection::unresolved(
        request.key.as_str(),
        request.review_token,
    );
    let (projection, _) = super::super::fee::walletconnect_fee_projection(
        1,
        21_000,
        10_000,
        None,
        wallet_ops::PublicActionGasFeeSelection::Custom {
            max_fee_per_gas: 20,
            max_priority_fee_per_gas: 2,
        },
        None,
        18,
    )
    .unwrap();
    reviewed.review = WalletConnectFeeReview::Estimated(Box::new(projection));
    let rows = super::super::requests::walletconnect_request_authorization_summary_with_fee(
        &request,
        &intent,
        Some(&reviewed),
    )
    .rows_for_test();
    assert!(
        rows.iter()
            .any(|(label, value)| label == "Maximum network cost" && !value.is_empty())
    );
    assert!(rows.contains(&("To".to_owned(), target.to_checksum(None))));
}

#[test]
fn critical_party_address_projection_is_single_and_responsive() {
    let address = Address::from_slice(
        &alloy::hex::decode("1234567890abcdef1234567890abcdef12345678").expect("address"),
    );
    let full = address.to_checksum(None);
    let short = walletconnect_checksummed_address_label(&address);
    assert_eq!(
        walletconnect_party_address_label(
            WalletConnectPartyRole::Spender,
            &address,
            WALLETCONNECT_CRITICAL_PARTY_FULL_ADDRESS_MIN_WIDTH,
        ),
        full
    );
    assert_eq!(
        walletconnect_party_address_label(WalletConnectPartyRole::Recipient, &address, px(499.0),),
        short
    );
    assert_eq!(
        walletconnect_party_address_label(WalletConnectPartyRole::Caller, &address, px(620.0),),
        short
    );
}

#[test]
fn peer_provenance_normalizes_host_and_sanitizes_capped_name() {
    let metadata = WalletConnectPeerMetadata {
        name: format!("  Evil\u{202e} dapp\n{}", "x".repeat(100)),
        description: String::new(),
        url: "HTTPS://Example.COM:443/path".to_owned(),
        icons: Vec::new(),
    };
    let projection = walletconnect_peer_provenance(&metadata.name, &metadata.url);
    assert_eq!(projection.site, "example.com");
    let dapp_name = projection.dapp_name.expect("sanitized dapp name");
    assert!(!dapp_name.contains('\u{202e}'));
    assert_eq!(dapp_name.chars().count(), 80);

    let empty = WalletConnectPeerMetadata {
        name: "\u{200f}\u{0000} \t".to_owned(),
        description: String::new(),
        url: "not a url".to_owned(),
        icons: Vec::new(),
    };
    let projection = walletconnect_peer_provenance(&empty.name, &empty.url);
    assert_eq!(projection.site, "Unknown peer site");
    assert_eq!(projection.dapp_name, None);
}

use wallet_ops::{WalletConnectEvmTransaction, WalletConnectPendingRequest};

fn chain(wrapped_native_token: Option<&str>) -> EffectiveChainConfig {
    let mut chain = wallet_ops::settings::build_effective_chain_configs(
        &wallet_ops::settings::WalletSettings::default(),
    )
    .unwrap()
    .get(1)
    .cloned()
    .unwrap();
    chain.wrapped_native_token = wrapped_native_token.map(|value| value.parse().unwrap());
    chain
}

fn context<'a>(
    chain: &'a EffectiveChainConfig,
    registry: &'a EffectiveTokenRegistry,
    rates: &'a TokenAnchorRateCache,
    accounts: &'a [PublicAccountMetadata],
    address_book: &'a [PublicAddressBookEntry],
) -> WalletConnectIntentContext<'a> {
    static NO_CHAINS: std::sync::LazyLock<EffectiveChainRegistry> =
        std::sync::LazyLock::new(|| std::iter::empty().collect());
    WalletConnectIntentContext {
        chain,
        chains: &NO_CHAINS,
        description: None,
        selected_chain_id: chain.chain_id,
        token_registry: registry,
        anchor_rates: rates,
        public_accounts: accounts,
        public_address_book: address_book,
        site_lists: &NO_SITE_LISTS,
    }
}

static NO_SITE_LISTS: std::sync::LazyLock<HeldSiteLists> =
    std::sync::LazyLock::new(HeldSiteLists::default);

/// Held lists in which each `(name, blocked host)` provider lists its host. Their ids keep the
/// given order.
fn site_lists(providers: &[(&str, &str)]) -> HeldSiteLists {
    HeldSiteLists::new(providers.iter().enumerate().map(|(index, (name, host))| {
        (
            wallet_ops::SiteListProvider {
                id: format!("provider-{index}"),
                name: (*name).to_owned(),
            },
            wallet_ops::PhishingHostsSnapshot {
                encoding_version: 1,
                blocked: vec![(*host).to_owned()],
                allowed: Vec::new(),
            },
        )
    }))
}

fn request_with(
    parsed: WalletConnectParsedRequest,
    decoded_transaction: Option<WalletConnectDecodedTransaction>,
) -> WalletConnectRequestUi {
    let account = Address::from([0x11; 20]);
    let method = parsed.method();
    WalletConnectRequestUi {
        request_control: None,
        rpc_reads: None,
        operation: None,
        key: "session-topic:7".to_owned(),
        review_token: 1,
        admission_error: None,
        binding: DappRequestBinding {
            account: Some(super::super::DappRequestAccount {
                public_account_uuid: "public-account".to_owned(),
                public_account_scope: PublicAccountScope::Global,
                owning_private_wallet_uuid: None,
            }),
            peer_name: "Aave".to_owned(),
            peer_url: "https://app.aave.com".to_owned(),
        },
        session_identity: DappSessionIdentity::walletconnect("session-uuid".to_owned()),
        parsed,
        description: PendingTransactionDescription::default(),
        item: WalletConnectPendingRequest {
            id: 7,
            topic: "session-topic".to_owned(),
            dapp_name: "Aave".to_owned(),
            chain_id: "eip155:1".to_owned(),
            method,
            account: Some(account),
            decoded_transaction,
            raw_details: json!({}),
            expiry_timestamp: Some(1_700_000_300),
        },
        account_source: Some(PublicAccountSource::Imported),
    }
}

#[test]
fn chain_switch_intent_shows_destination_and_network_transition() {
    let registry = EffectiveTokenRegistry {
        tokens: BTreeMap::new(),
    };
    let rates = TokenAnchorRateCache::default();
    for (website_chain_id, selected_chain_id) in [(1, 42161), (42161, 42161), (42161, 1)] {
        let mut chain = chain(None);
        chain.chain_id = website_chain_id;
        let mut request = request_with(
            WalletConnectParsedRequest::WalletSwitchEthereumChain { chain_id: 1 },
            None,
        );
        request.item.chain_id = format!("eip155:{website_chain_id}");
        let mut context = context(&chain, &registry, &rates, &[], &[]);
        context.selected_chain_id = selected_chain_id;
        let intent = build_walletconnect_intent(&request, context);

        assert_eq!(intent.chain_id, 1);
        assert_eq!(
            intent.hero.summary,
            WalletConnectHeroSummary::ChainSwitch {
                from_chain_id: 42161,
                to_chain_id: 1,
            }
        );
    }
}

fn transaction(from: Address, to: Option<Address>, value: U256) -> WalletConnectEvmTransaction {
    WalletConnectEvmTransaction {
        from,
        to,
        value: Some(value),
        data: None,
        access_list: None,
        gas: None,
        gas_price: None,
        max_fee_per_gas: None,
        max_priority_fee_per_gas: None,
        chain_id: Some(1),
        nonce: None,
        transaction_type: None,
        raw: json!({}),
    }
}

fn registry(token: Address) -> EffectiveTokenRegistry {
    registry_on_chain(1, token)
}

fn registry_on_chain(chain_id: u64, token: Address) -> EffectiveTokenRegistry {
    let info = EffectiveTokenInfo {
        chain_id,
        token_address: token.to_string(),
        symbol: "USDC".to_owned(),
        decimals: 6,
        icon_path: None,
        price_anchor: None,
        built_in: false,
    };
    EffectiveTokenRegistry {
        tokens: BTreeMap::from([((chain_id, token.to_string().to_ascii_lowercase()), info)]),
    }
}

fn account(
    address: Address,
    label: Option<&str>,
    status: PublicAccountStatus,
) -> PublicAccountMetadata {
    PublicAccountMetadata {
        public_account_uuid: address.to_string(),
        address,
        label: label.map(ToOwned::to_owned),
        source: PublicAccountSource::Imported,
        scope: PublicAccountScope::Global,
        derivation_index: None,
        hardware_descriptor: None,
        status,
        display_order: 0,
    }
}

#[test]
fn token_hit_miss_and_cached_usd_are_explicit() {
    let token = Address::from([0x11; 20]);
    let chain = chain(None);
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let empty_accounts = Vec::<PublicAccountMetadata>::new();
    let empty_address_book = Vec::<PublicAddressBookEntry>::new();
    let context = context(
        &chain,
        &registry,
        &rates,
        &empty_accounts,
        &empty_address_book,
    );
    let (known, _) = resolve_token_amount(context, Some(token), U256::from(1_500_000_u64), false);
    assert!(
        matches!(&known, WalletConnectAmount::KnownToken { decimals: 6, symbol, usd: None, .. } if symbol == "USDC")
    );
    assert_eq!(
        walletconnect_token_contract_recognition(&known),
        "In token list"
    );
    let (unknown, _) = resolve_token_amount(
        context,
        Some(Address::from([0x22; 20])),
        U256::from(123),
        false,
    );
    assert!(
        matches!(&unknown, WalletConnectAmount::RawToken { raw, unrecognised_contract: true, decimals_unknown: true, .. } if *raw == U256::from(123))
    );
    assert_eq!(
        walletconnect_token_contract_recognition(&unknown),
        "Unrecognised token contract; decimals unknown"
    );
}

#[test]
fn native_amount_uses_the_chain_currency_without_a_cached_price() {
    let chain = chain(None);
    let registry = EffectiveTokenRegistry {
        tokens: BTreeMap::new(),
    };
    let rates = TokenAnchorRateCache::new();
    let empty_accounts = Vec::<PublicAccountMetadata>::new();
    let empty_address_book = Vec::<PublicAddressBookEntry>::new();
    let native = native_amount(
        context(
            &chain,
            &registry,
            &rates,
            &empty_accounts,
            &empty_address_book,
        ),
        U256::from(1),
    );
    assert_eq!(native.symbol, "ETH");
    assert!(native.usd.is_none());
}

#[test]
fn allowance_warning_depends_on_the_cap_and_request_chain() {
    let token = Address::repeat_byte(0x11);
    let mut chain = chain(None);
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let approval = |chain: &EffectiveChainConfig, raw| {
        resolve_token_amount(
            context(chain, &registry, &rates, &[], &[]),
            Some(token),
            raw,
            true,
        )
        .0
    };
    let threshold = U256::ONE << 255;
    assert!(matches!(
        approval(&chain, threshold - U256::ONE),
        WalletConnectAmount::KnownToken { .. }
    ));
    for cap in [threshold, U256::MAX - U256::ONE] {
        assert!(
            approval(&chain, cap)
                .authorization_label()
                .unwrap()
                .contains("Effectively unlimited")
        );
    }
    assert!(matches!(
        approval(&chain, U256::MAX),
        WalletConnectAmount::Unlimited { .. }
    ));

    let transfer = request_with(
        WalletConnectParsedRequest::EthSendTransaction {
            transaction: transaction(token, Some(token), U256::ZERO),
        },
        Some(WalletConnectDecodedTransaction {
            target: Some(token),
            native_value: U256::ZERO,
            kind: WalletConnectDecodedCallKind::Erc20Transfer {
                recipient: Address::repeat_byte(0x33),
                amount: U256::MAX - U256::ONE,
            },
        }),
    );
    let intent =
        build_walletconnect_intent(&transfer, context(&chain, &registry, &rates, &[], &[]));
    assert_eq!(intent.risks, [] as [WalletConnectRisk; 0]);
    assert!(matches!(
        intent.amount,
        WalletConnectAmount::KnownToken { .. }
    ));

    // The same selector can approve a single NFT on another chain.
    chain.chain_id = 10;
    let id = U256::MAX - U256::ONE;
    assert!(matches!(approval(&chain, id), WalletConnectAmount::RawToken { raw, .. } if raw == id));
}

#[test]
fn party_identity_follows_ownership_then_address_book_precedence() {
    let selected = Address::from([1; 20]);
    let owned = Address::from([2; 20]);
    let contact = Address::from([3; 20]);
    let unknown = Address::from([4; 20]);
    let accounts = vec![
        account(selected, Some("Selected"), PublicAccountStatus::Active),
        account(
            owned,
            Some("Inactive global"),
            PublicAccountStatus::Inactive,
        ),
    ];
    let address_book = vec![
        PublicAddressBookEntry {
            entry_uuid: "owned-book".to_owned(),
            label: "Book owned".to_owned(),
            address: owned,
            display_order: 0,
        },
        PublicAddressBookEntry {
            entry_uuid: "contact".to_owned(),
            label: "Saved contact".to_owned(),
            address: contact,
            display_order: 1,
        },
    ];
    assert!(matches!(
        party_for(
            WalletConnectPartyRole::Recipient,
            selected,
            selected,
            &accounts,
            &address_book
        )
        .badge,
        WalletConnectPartyBadge::ThisWallet
    ));
    assert!(
        matches!(party_for(WalletConnectPartyRole::Recipient, owned, selected, &accounts, &address_book).badge, WalletConnectPartyBadge::YourAccount { label: Some(label) } if label == "Inactive global")
    );
    assert!(
        matches!(party_for(WalletConnectPartyRole::Recipient, contact, selected, &accounts, &address_book).badge, WalletConnectPartyBadge::AddressBook { label } if label == "Saved contact")
    );
    assert!(matches!(
        party_for(
            WalletConnectPartyRole::Recipient,
            unknown,
            selected,
            &accounts,
            &address_book
        )
        .badge,
        WalletConnectPartyBadge::NotInAddressBook
    ));
    assert!(
        walletconnect_party_badge_label(
            WalletConnectPartyRole::Spender,
            &party_for(
                WalletConnectPartyRole::Spender,
                unknown,
                selected,
                &accounts,
                &address_book,
            )
            .badge,
        )
        .is_none()
    );
    assert!(
        walletconnect_party_badge_label(
            WalletConnectPartyRole::Contract,
            &party_for(
                WalletConnectPartyRole::Contract,
                unknown,
                selected,
                &accounts,
                &address_book,
            )
            .badge,
        )
        .is_none()
    );
    assert!(matches!(
        party_for(
            WalletConnectPartyRole::Spender,
            selected,
            selected,
            &accounts,
            &address_book,
        )
        .badge,
        WalletConnectPartyBadge::ThisWallet
    ));
    assert!(matches!(
        party_for(
            WalletConnectPartyRole::Spender,
            contact,
            selected,
            &accounts,
            &address_book,
        )
        .badge,
        WalletConnectPartyBadge::AddressBook { label } if label == "Saved contact"
    ));
}

#[test]
fn undecoded_attached_native_value_uses_chain_hero_model() {
    let account = Address::from([0x11; 20]);
    let target = Address::from([0x22; 20]);
    let chain = chain(None);
    let registry = registry(target);
    let rates = TokenAnchorRateCache::new();
    let request = request_with(
        WalletConnectParsedRequest::EthSendTransaction {
            transaction: transaction(account, Some(target), U256::from(1)),
        },
        Some(WalletConnectDecodedTransaction {
            target: Some(target),
            native_value: U256::from(1),
            kind: WalletConnectDecodedCallKind::ContractCall {
                selector: Some([0xaa, 0xbb, 0xcc, 0xdd]),
            },
        }),
    );
    let intent = build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[]));

    assert!(matches!(
        intent.hero.summary,
        WalletConnectHeroSummary::ContractCall {
            description: None,
            ..
        }
    ));
    assert_eq!(intent.authorization, "Contract call");
    assert!(intent.attached_native.is_some());
    assert!(intent.icon.is_some());
    let summary =
        super::super::requests::walletconnect_request_authorization_summary(&request, &intent);
    let rows = summary.rows_for_test();
    assert!(rows.contains(&("Contract".to_owned(), target.to_checksum(None))));
    assert!(summary.warnings_for_test().iter().any(|warning| {
        warning.contains("Undecoded contract call") && warning.contains("0xaabbccdd")
    }));
}

#[test]
fn personal_previews_are_safe_bounded_or_byte_summaries() {
    assert_eq!(
        personal_message_summary(b"hello").preview.as_deref(),
        Some("hello")
    );
    assert_eq!(
        personal_message_summary(&walletconnect_personal_message_bytes("0x6869"))
            .preview
            .as_deref(),
        Some("hi")
    );
    assert!(personal_message_summary(&[0, 1, 2]).preview.is_none());
    assert!(
        personal_message_summary("Pay 1\u{202e}00 USDC".as_bytes())
            .preview
            .is_none()
    );
    assert!(
        personal_message_summary("Pay \u{61c}100 200".as_bytes())
            .preview
            .is_none()
    );
    assert!(
        personal_message_summary(b"a\n\n\n\n\n\n\n\n\n\n\n")
            .preview
            .is_none()
    );
    let long = "x".repeat(PERSONAL_SIGN_PREVIEW_MAX_CHARS + 10);
    let preview = personal_message_summary(long.as_bytes())
        .preview
        .expect("preview");
    assert_eq!(preview.chars().count(), PERSONAL_SIGN_PREVIEW_MAX_CHARS);
    assert!(preview.ends_with("..."));
}

#[test]
fn typed_data_domain_fallback_is_neutral() {
    let named = typed_data_summary(&json!({"domain": {"name": "Permit"}, "primaryType": "Permit"}));
    assert_eq!(named.domain_name.as_deref(), Some("Permit"));
    assert_eq!(named.primary_type, "Permit");
    let missing = typed_data_summary(&json!({"domain": {}, "primaryType": "Message"}));
    assert_eq!(missing.domain_name, None);
    assert_eq!(missing.primary_type, "Message");
    let spoofed_name = format!("\u{202e}Evil\u{0007}\nToken  {}", "x".repeat(100));
    let spoofed =
        typed_data_summary(&json!({"domain": {"name": spoofed_name}, "primaryType": "Permit"}));
    assert_eq!(
        spoofed.domain_name,
        Some(format!("Evil Token {}", "x".repeat(69)))
    );
    let invisible = typed_data_summary(
        &json!({"domain": {"name": "\u{202e} \u{2066}\t"}, "primaryType": "Permit"}),
    );
    assert_eq!(invisible.domain_name, None);
}

fn permit_typed_data(token: Address, owner: Address, spender: Address, value: &Value) -> Value {
    json!({
        "types": {
            "EIP712Domain": [
                {"name": "name", "type": "string"},
                {"name": "version", "type": "string"},
                {"name": "chainId", "type": "uint256"},
                {"name": "verifyingContract", "type": "address"}
            ],
            "Permit": [
                {"name": "owner", "type": "address"},
                {"name": "spender", "type": "address"},
                {"name": "value", "type": "uint256"},
                {"name": "nonce", "type": "uint256"},
                {"name": "deadline", "type": "uint256"}
            ]
        },
        "primaryType": "Permit",
        "domain": {
            "name": "USD Coin",
            "version": "2",
            "chainId": 1,
            "verifyingContract": token.to_string()
        },
        "message": {
            "owner": owner.to_string(),
            "spender": spender.to_string(),
            "value": value,
            "nonce": 0,
            "deadline": "0x64"
        }
    })
}

#[test]
fn canonical_eip2612_permit_projects_as_a_typed_approval() {
    let account = Address::from([0x11; 20]);
    let token = Address::from([0x22; 20]);
    let spender = Address::from([0x33; 20]);
    let chain = chain(None);
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let request = request_with(
        WalletConnectParsedRequest::EthSignTypedDataV4 {
            account,
            typed_data: permit_typed_data(token, account, spender, &json!("1000000")),
            domain_chain_id: Some(U256::from(1)),
        },
        None,
    );
    let intent = build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[]));

    assert_eq!(intent.action, WalletConnectIntentAction::Approve);
    assert!(matches!(
        &intent.amount,
        WalletConnectAmount::KnownToken {
            raw,
            decimals: 6,
            symbol,
            ..
        } if *raw == U256::from(1_000_000_u64) && symbol == "USDC"
    ));
    assert!(matches!(
        &intent.hero.summary,
        WalletConnectHeroSummary::TypedData(summary)
            if summary.domain_name.as_deref() == Some("USD Coin")
                && summary.primary_type == "Permit"
    ));
    assert!(matches!(
        intent.parties.as_slice(),
        [
            WalletConnectParty {
                role: WalletConnectPartyRole::Spender,
                address: spender_address,
                ..
            },
            WalletConnectParty {
                role: WalletConnectPartyRole::Contract,
                address: contract_address,
                ..
            },
        ] if *spender_address == spender && *contract_address == token
    ));
    assert!(intent.authorization.contains("1 USDC"));
    assert!(!intent.authorization.contains("Spender can withdraw up to"));
    let summary =
        super::super::requests::walletconnect_request_authorization_summary(&request, &intent);
    let rows = summary.rows_for_test();
    assert!(rows.contains(&("Typed data".to_owned(), "USD Coin / Permit".to_owned())));
    assert!(rows.contains(&("Contract".to_owned(), token.to_checksum(None))));
}

#[test]
fn large_permit_uses_the_verifying_contract_even_without_a_domain_chain() {
    let signer = Address::repeat_byte(0x11);
    let token = Address::repeat_byte(0x22);
    let spender = Address::repeat_byte(0x33);
    let chain = chain(None);
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let context = context(&chain, &registry, &rates, &[], &[]);
    let cap = U256::MAX - U256::ONE;
    let mut data = permit_typed_data(token, signer, spender, &json!(cap.to_string()));
    data["domain"].as_object_mut().unwrap().remove("chainId");
    data["types"]["EIP712Domain"]
        .as_array_mut()
        .unwrap()
        .retain(|field| field["name"] != "chainId");
    let registered = signing_request("eth_signTypedData_v4", &data);
    let intent = build_walletconnect_review_intent(&registered, context);
    assert_eq!(
        intent.risks,
        [WalletConnectRisk::Allowance {
            spender,
            warning: AllowanceWarning::EffectivelyUnlimited
        }]
    );
    assert!(intent.authorization.contains("Effectively unlimited"));
    assert!(intent.authorization.contains(".639934 USDC"));

    let other_chain = registry_on_chain(10, token);
    let intent = build_walletconnect_review_intent(
        &registered,
        WalletConnectIntentContext {
            token_registry: &other_chain,
            ..context
        },
    );
    assert_eq!(intent.risks, [] as [WalletConnectRisk; 0]);
    assert!(intent.authorization.contains(&cap.to_string()));
    assert!(intent.authorization.contains("unrecognised contract"));
}

#[test]
fn permit_salt_naming_another_chain_warns_and_reads_the_token_there() {
    use alloy::primitives::B256;

    let token = Address::repeat_byte(0x22);
    let mut requested = chain(None);
    let chains = wallet_ops::settings::build_effective_chain_configs(
        &wallet_ops::settings::WalletSettings::default(),
    )
    .unwrap();
    requested.name.clone_from(&chains.get(137).unwrap().name);
    let polygon_token = registry_on_chain(137, token);
    let rates = TokenAnchorRateCache::new();
    let context = WalletConnectIntentContext {
        chains: &chains,
        ..context(&requested, &polygon_token, &rates, &[], &[])
    };
    let mut data = permit_typed_data(
        token,
        Address::repeat_byte(0x11),
        Address::repeat_byte(0x33),
        &json!("1500000"),
    );
    data["domain"].as_object_mut().unwrap().remove("chainId");
    let mut review = |salt: B256| {
        data["domain"]["salt"] = json!(salt);
        let request = signing_request("eth_signTypedData_v4", &data);
        let intent = build_walletconnect_review_intent(&request, context);
        (intent.risks, intent.authorization)
    };

    let (risks, authorization) = review(U256::from(137).into());
    assert_eq!(
        risks,
        [WalletConnectRisk::SignsForOtherChain {
            signed: "Polygon (137)".to_owned(),
            requested: "Polygon (1)".to_owned(),
        }]
    );
    assert!(authorization.contains("1.5 USDC"));
    // The request's own chain, and a salt that is no chain ID.
    for salt in [U256::from(1).into(), B256::repeat_byte(0x89)] {
        let (risks, authorization) = review(salt);
        assert_eq!(risks, [] as [WalletConnectRisk; 0]);
        assert!(authorization.contains("unrecognised contract"));
    }
}

#[test]
fn keys_the_signer_ignores_do_not_hide_an_unlimited_permit() {
    let account = Address::from([0x11; 20]);
    let token = Address::from([0x22; 20]);
    let spender = Address::from([0x33; 20]);
    let chain = chain(None);
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let mut typed_data = permit_typed_data(token, account, spender, &json!(U256::MAX.to_string()));
    typed_data["message"]["memo"] = json!("x");
    typed_data["types"]["Permit"][0]["note"] = json!("x");
    let request = request_with(
        WalletConnectParsedRequest::EthSignTypedDataV4 {
            account,
            typed_data,
            domain_chain_id: Some(U256::from(1)),
        },
        None,
    );
    let intent = build_walletconnect_intent(&request, context(&chain, &registry, &rates, &[], &[]));

    assert_eq!(intent.action, WalletConnectIntentAction::Approve);
    assert_eq!(
        intent.risks,
        [WalletConnectRisk::Allowance {
            spender,
            warning: AllowanceWarning::Unlimited
        }]
    );
}

fn dai_permit_typed_data(token: Address, account: Address, spender: Address) -> Value {
    let mut typed_data = permit_typed_data(token, account, spender, &json!("0"));
    typed_data["types"]["Permit"] = json!([
        {"name": "holder", "type": "address"},
        {"name": "spender", "type": "address"},
        {"name": "nonce", "type": "uint256"},
        {"name": "expiry", "type": "uint256"},
        {"name": "allowed", "type": "bool"}
    ]);
    typed_data["message"] = json!({
        "holder": account.to_string(),
        "spender": spender.to_string(),
        "nonce": 0,
        "expiry": 0,
        "allowed": true
    });
    typed_data["domain"]["name"] = json!("Dai Stablecoin");
    typed_data["domain"]["version"] = json!("1");
    typed_data
}

fn signing_request(method: &str, data: &Value) -> WalletConnectRequestUi {
    let signer = Address::repeat_byte(0x11);
    let parsed =
        wallet_ops::parse_walletconnect_session_request(7, method, &json!([signer, data])).unwrap();
    let mut request = request_with(parsed, None);
    request.item.expiry_timestamp = None;
    request.item.raw_details = data.clone();
    request
}

#[test]
fn registered_permits_skip_descriptions_for_both_signer_and_foreign_owners() {
    use alloy::primitives::{B256, address};

    let usdc = address!("a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48");
    let dai = address!("6b175474e89094c44da98b954eedeac495271d0f");
    let signer = Address::repeat_byte(0x11);
    let spender = Address::repeat_byte(0x33);
    let chain = chain(None);
    let registry = registry(usdc);
    let rates = TokenAnchorRateCache::new();
    let context = context(&chain, &registry, &rates, &[], &[]);
    for method in ["eth_signTypedData", "eth_signTypedData_v4"] {
        for (token, owner_field, mut data) in [
            (
                usdc,
                "owner",
                permit_typed_data(usdc, signer, spender, &json!(U256::MAX.to_string())),
            ),
            (dai, "holder", dai_permit_typed_data(dai, signer, spender)),
        ] {
            let check_signer = |data: &Value| {
                let request = signing_request(method, data);
                let intent = build_walletconnect_review_intent(&request, context);
                assert!(request.description.cached_for_test().is_none());
                assert!(intent.hero.summary.description().is_none());
                assert_eq!(intent.action, WalletConnectIntentAction::Approve);
                assert_eq!(
                    intent.risks,
                    [WalletConnectRisk::Allowance {
                        spender,
                        warning: AllowanceWarning::Unlimited
                    }]
                );
            };
            check_signer(&data);
            if token == dai {
                let mut revoke = data.clone();
                revoke["message"]["allowed"] = json!(false);
                let request = signing_request(method, &revoke);
                let intent = build_walletconnect_review_intent(&request, context);
                assert_eq!(intent.risks, [] as [WalletConnectRisk; 0]);
                assert!(
                    matches!(intent.amount, WalletConnectAmount::RawToken { raw, .. } if raw.is_zero())
                );
            }
            data["message"][owner_field] = json!(Address::repeat_byte(0x44));
            let foreign = signing_request(method, &data);
            let intent = build_walletconnect_review_intent(&foreign, context);
            assert!(foreign.description.cached_for_test().is_none());
            assert!(intent.hero.summary.description().is_none());
            assert_foreign_permit(&foreign, &intent, signer, token);

            data["message"][owner_field] = json!(signer);
            data["domain"]["salt"] = json!(B256::ZERO);
            check_signer(&data);
        }
    }
}

fn assert_foreign_permit(
    request: &WalletConnectRequestUi,
    intent: &WalletConnectIntentView<'_>,
    account: Address,
    token: Address,
) {
    assert_eq!(intent.action, WalletConnectIntentAction::TypedDataSign);
    assert!(matches!(
        intent.hero.summary,
        WalletConnectHeroSummary::TypedData(_)
    ));
    assert!(matches!(
        intent.parties.as_slice(),
        [
            WalletConnectParty {
                role: WalletConnectPartyRole::Signer,
                address: signer_address,
                ..
            },
            WalletConnectParty {
                role: WalletConnectPartyRole::Contract,
                address: contract_address,
                ..
            },
        ] if *signer_address == account && *contract_address == token
    ));
    assert_eq!(intent.risks, [WalletConnectRisk::UnrecognizedTypedData]);
    let summary =
        super::super::requests::walletconnect_request_authorization_summary(request, intent);
    assert!(
        summary
            .warnings_for_test()
            .contains(&WalletConnectRisk::UnrecognizedTypedData.authorization_label())
    );
}

#[cfg(debug_assertions)]
#[test]
fn permit_batch_lookup_is_lazy_per_request_and_authorization_uses_current_metadata() {
    use super::community::FieldValue;

    let chain = chain(None);
    let rates = TokenAnchorRateCache::new();
    let empty = EffectiveTokenRegistry {
        tokens: BTreeMap::new(),
    };
    let initial = context(&chain, &empty, &rates, &[], &[]);
    let updated = registry(Address::repeat_byte(0x11));
    let current = context(&chain, &updated, &rates, &[], &[]);
    let typed_data = typed_descriptions::permit_batch().item.raw_details;
    let mut unlisted = typed_data.clone();
    unlisted["domain"]["verifyingContract"] = json!(Address::repeat_byte(0x55));

    for method in ["eth_signTypedData", "eth_signTypedData_v4"] {
        for (payload, hit) in [(&typed_data, true), (&unlisted, false)] {
            let request = signing_request(method, payload);
            let queue = build_walletconnect_intent(&request, initial);
            assert!(queue.hero.summary.description().is_none());
            assert!(request.description.cached_for_test().is_none());

            let review = build_walletconnect_review_intent(&request, initial);
            let cached = request.description.cached_for_test().unwrap();
            assert_eq!(cached.is_some(), hit);
            let clone = request.clone();
            let intent = build_walletconnect_review_intent(&clone, current);
            let summary = super::super::requests::walletconnect_request_authorization_summary(
                &clone, &intent,
            );
            assert!(std::ptr::eq(
                cached,
                clone.description.cached_for_test().unwrap()
            ));
            if hit {
                let description = summary.community_description.unwrap();
                assert!(review.hero.summary.description().unwrap().fields.iter().any(|row| matches!(&row.value,
                    FieldValue::Amount { display, .. } if display.contains("decimals unknown")
                )));
                assert!(description.fields.iter().any(|row| matches!(&row.value,
                    FieldValue::Amount { display, .. } if display.contains("USDC")
                )));
            } else {
                assert!(summary.community_description.is_none());
                assert_eq!(intent.risks, [WalletConnectRisk::UnrecognizedTypedData]);
            }
        }
    }
}

#[test]
fn token_risks_cover_maximum_foreign_and_attached_value_rules() {
    let selected = Address::from([1; 20]);
    let spender = Address::from([2; 20]);
    let foreign = Address::from([3; 20]);
    let native = WalletConnectNativeAmount {
        raw: U256::from(1),
        symbol: "ETH".to_owned(),
        display: "1 ETH".to_owned(),
        usd: None,
    };
    let chain = chain(None);
    let registry = registry(spender);
    let rates = TokenAnchorRateCache::new();
    let (amount, _) = resolve_token_amount(
        context(&chain, &registry, &rates, &[], &[]),
        Some(spender),
        U256::MAX,
        true,
    );
    let allowance = token_operation_risks(
        &WalletConnectDecodedCallKind::Erc20Approve {
            spender,
            amount: U256::MAX,
        },
        Some(&amount),
        Some(&native),
        selected,
    );
    assert!(matches!(
        allowance.as_slice(),
        [
            WalletConnectRisk::Allowance {
                warning: AllowanceWarning::Unlimited,
                ..
            },
            WalletConnectRisk::AttachedNativeValue(_)
        ]
    ));
    let equal_source = token_operation_risks(
        &WalletConnectDecodedCallKind::Erc20TransferFrom {
            from: selected,
            to: Address::ZERO,
            amount: U256::from(1),
        },
        None,
        None,
        selected,
    );
    assert_eq!(equal_source, [] as [WalletConnectRisk; 0]);
    let foreign_source = token_operation_risks(
        &WalletConnectDecodedCallKind::Erc20TransferFrom {
            from: foreign,
            to: Address::ZERO,
            amount: U256::from(1),
        },
        None,
        None,
        selected,
    );
    assert!(
        matches!(foreign_source.as_slice(), [WalletConnectRisk::ForeignTransferSource { source }] if *source == foreign)
    );
}

#[test]
fn fee_significance_omits_missing_or_zero_values() {
    for (expected, moving) in [
        (None, Some(U256::from(100))),
        (Some(U256::from(25)), None),
        (Some(U256::from(25)), Some(U256::ZERO)),
    ] {
        assert_eq!(
            classify_walletconnect_fee_significance(expected, moving),
            WalletConnectFeeSignificance::Normal
        );
    }
}

#[test]
fn moving_value_requires_finite_known_amount_and_cached_price() {
    let token = Address::from([0x55; 20]);
    let rates = TokenAnchorRateCache::new();
    rates.store_native_usd_rate(1, U256::from(1_000_000_u64), 18);
    rates.store_rate(1, token, U256::from(1_000_000_000_000_000_000_u64));
    let known_token = WalletConnectAmount::KnownToken {
        token,
        raw: U256::from(1_000_000_000_000_000_000_u128),
        decimals: 18,
        symbol: "TOK".to_owned(),
        display: "1 TOK".to_owned(),
        usd: None,
    };
    assert!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::TokenTransfer,
            &known_token,
            None,
            &rates,
        )
        .is_some()
    );
    let native = WalletConnectAmount::Native {
        raw: U256::from(1_000_000_000_000_000_000_u128),
        symbol: "ETH".to_owned(),
        display: "1 ETH".to_owned(),
        usd: None,
    };
    let attached_native = WalletConnectNativeAmount {
        raw: U256::from(1_000_000_000_000_000_000_u128),
        symbol: "ETH".to_owned(),
        display: "1 ETH".to_owned(),
        usd: None,
    };
    assert_eq!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::NativeTransfer,
            &native,
            Some(&attached_native),
            &rates,
        ),
        Some(U256::from(1_000_000_u64))
    );
    assert_eq!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::Wrap,
            &native,
            Some(&attached_native),
            &rates,
        ),
        Some(U256::from(1_000_000_u64))
    );
    assert_eq!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::TokenTransfer,
            &known_token,
            Some(&attached_native),
            &rates,
        ),
        Some(U256::from(2_000_000_u64))
    );
    let attached_without_cached_value = WalletConnectNativeAmount {
        raw: U256::MAX,
        symbol: "ETH".to_owned(),
        display: "unavailable".to_owned(),
        usd: None,
    };
    assert!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::TokenTransfer,
            &known_token,
            Some(&attached_without_cached_value),
            &rates,
        )
        .is_none()
    );
    assert!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::NativeTransfer,
            &native,
            None,
            &rates,
        )
        .is_some()
    );
    let raw = WalletConnectAmount::RawToken {
        token,
        raw: U256::from(1),
        display: "1 raw token unit".to_owned(),
        unrecognised_contract: true,
        decimals_unknown: true,
    };
    assert!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::TokenTransfer,
            &raw,
            None,
            &rates,
        )
        .is_none()
    );
    assert!(
        walletconnect_moving_usd_micro_value(
            1,
            WalletConnectIntentAction::Approve,
            &known_token,
            None,
            &rates,
        )
        .is_none()
    );
}
