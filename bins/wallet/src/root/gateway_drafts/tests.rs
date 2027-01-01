use super::*;

fn synthetic_wallet() -> (
    std::path::PathBuf,
    DesktopVaultStore,
    Arc<DesktopViewSession>,
) {
    use wallet_ops::vault::{KdfParams, WalletSource};
    let path = std::env::temp_dir().join(format!("gateway-drafts-{:032x}", rand::random::<u128>()));
    let store = DesktopVaultStore::open(path.clone()).unwrap();
    let password = "synthetic draft test password";
    store
        .create_vault_with_params(password, KdfParams::new(1024, 1, 1))
        .unwrap();
    let metadata = store
        .new_wallet_metadata(password, "wallet", 0, WalletSource::Imported, "Wallet")
        .unwrap();
    store.import_wallet_mnemonic_with_metadata(password, "wallet", 0, "english",
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about", &metadata).unwrap();
    let wallet = Arc::new(store.load_view_session(password, "wallet").unwrap());
    (path, store, wallet)
}

impl WalletRoot {
    pub(in crate::root) fn register_test_gateway_execution(
        &self,
        execution: &GatewayDraftExecution,
    ) -> String {
        let wallet = self.view_session.as_ref().unwrap();
        let mut book = self.gateway.drafts.borrow_mut();
        let input = if execution.snapshot().private.is_some() {
            let mut input = wallet_ops::gateway::GatewayPrivateDraftInput::default();
            input.wallet = wallet.wallet_id().into();
            input.chain_id = 1;
            GatewayDraftPayload::Private(input)
        } else {
            GatewayDraftPayload::Public(GatewayDraftInput {
                account: self
                    .public_form
                    .selected_account_uuid
                    .as_deref()
                    .unwrap()
                    .into(),
                chain_id: 1,
                kind: if self.is_view_only_wallet() {
                    GatewayDraftKind::Send
                } else {
                    GatewayDraftKind::Shield
                },
                asset: "native".into(),
                amount: "1".into(),
                recipient: String::new(),
                address_book_entry: None,
                fee: GatewayDraftFee::Normal,
                mimic_railway: false,
                approval: GatewayDraftApproval::Exact,
                max: false,
            })
        };
        assert!(book.create(
            "peer",
            "review".into(),
            input,
            wallet.clone(),
            self.active_wallet_generation
        ));
        let record = book.records.get_mut("peer").unwrap();
        record.execution = Some(execution.clone());
        record.view.draft_id.clone()
    }
}

#[test]
fn selected_private_contact_is_reloaded_and_never_silently_retargeted() {
    use wallet_ops::gateway::{GatewayPrivateDraftInput, GatewayPrivateDraftKind};
    let (path, store, wallet) = synthetic_wallet();
    let entry = store
        .add_public_address_book_entry_for_session(
            &wallet,
            "Synthetic contact",
            "0x1111111111111111111111111111111111111111",
        )
        .unwrap();
    let mut input = GatewayPrivateDraftInput::default();
    input.kind = GatewayPrivateDraftKind::Unshield;
    input.address_book_entry = Some(entry.entry_uuid.clone());
    input.recipient = entry.address.to_checksum(None);
    assert_eq!(
        private::resolve_private_draft_contact(&store, &wallet, &input).unwrap(),
        input.recipient
    );
    let changed = store
        .update_public_address_book_entry_for_session(
            &wallet,
            &entry.entry_uuid,
            "Renamed contact",
            "0x2222222222222222222222222222222222222222",
        )
        .unwrap();
    assert!(private::resolve_private_draft_contact(&store, &wallet, &input).is_err());
    input.recipient = changed.address.to_checksum(None);
    assert_eq!(
        private::resolve_private_draft_contact(&store, &wallet, &input).unwrap(),
        input.recipient
    );
    input.address_book_entry = Some("removed-contact".into());
    assert!(private::resolve_private_draft_contact(&store, &wallet, &input).is_err());
    drop(wallet);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn private_drafts_share_bounded_peer_slots_and_reject_duplicate_or_stale_edits() {
    use wallet_ops::gateway::{GatewayPrivateDraftInput, GatewayPrivateDraftKind};
    let (path, store, wallet) = synthetic_wallet();
    let private_input = || {
        let mut input = GatewayPrivateDraftInput::default();
        input.wallet = "wallet".into();
        input.chain_id = 1;
        input.kind = GatewayPrivateDraftKind::PrivateSend;
        GatewayDraftPayload::Private(input)
    };
    let mut book = GatewayDraftBook::default();
    assert!(book.create("peer", "create".into(), private_input(), wallet.clone(), 1));
    let id = book.records["peer"].view.draft_id.clone();
    assert!(!book.create("peer", "create".into(), private_input(), wallet.clone(), 1));
    assert_eq!(book.records["peer"].view.draft_id, id);
    assert!(!book.update("other", &id, 1, private_input(), &wallet, 1));
    assert!(!book.update("peer", &id, 0, private_input(), &wallet, 1));
    assert!(!book.update("peer", &id, 1, private_input(), &wallet, 2));
    assert!(book.update("peer", &id, 2, private_input(), &wallet, 1));
    assert!(!book.update("peer", &id, 1, private_input(), &wallet, 1));
    let execution = GatewayDraftExecution::private("private-execution".into());
    assert!(execution.approve_review());
    assert!(execution.start());
    execution.bind_generation(1);
    book.records.get_mut("peer").unwrap().execution = Some(execution.clone());
    book.stopped(1); // The Public form may have the same generation counter.
    assert_eq!(execution.snapshot().status, GatewayDraftStatus::InProgress);
    assert!(!book.update("peer", &id, 3, private_input(), &wallet, 1));
    assert!(!book.create("peer", "another".into(), private_input(), wallet.clone(), 1));
    for ix in 1..MAX_DRAFT_PEERS {
        assert!(book.create(
            &format!("peer-{ix}"),
            "create".into(),
            private_input(),
            wallet.clone(),
            1
        ));
    }
    assert!(!book.create(
        "overflow",
        "create".into(),
        private_input(),
        wallet.clone(),
        1
    ));
    book.reconcile_wallet(Some(&wallet), 2, 1);
    assert!(book.records.is_empty());
    drop(book);
    drop(wallet);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

#[tokio::test]
async fn each_draft_opens_its_own_client_and_a_new_account_replaces_it() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (path, store, wallet) = synthetic_wallet();
    let public_input = |account: &str| -> GatewayDraftPayload {
        GatewayDraftInput {
            account: account.to_owned(),
            chain_id: 1,
            kind: GatewayDraftKind::Send,
            asset: "native".to_owned(),
            amount: "0.1".to_owned(),
            recipient: String::new(),
            address_book_entry: None,
            fee: GatewayDraftFee::Normal,
            mimic_railway: false,
            approval: GatewayDraftApproval::default(),
            max: false,
        }
        .into()
    };
    let opens = Arc::new(AtomicUsize::new(0));
    let http = {
        let opens = Arc::clone(&opens);
        HttpContext::with_rpc_client_for_tests(
            reqwest::Client::new(),
            wallet_ops::WalletNetworkMode::Direct,
        )
        .with_operation_clients_for_tests(move || {
            opens.fetch_add(1, Ordering::SeqCst);
            Ok(wallet_ops::OperationHttpClient::for_tests(
                reqwest::Client::new(),
                wallet_ops::OperationNetworkIsolation::Unavailable(
                    wallet_ops::WalletNetworkMode::Direct,
                ),
            ))
        })
    };
    let mut book = GatewayDraftBook::default();
    for peer in ["a", "b"] {
        assert!(book.create(
            peer,
            "create".into(),
            public_input("account-0"),
            wallet.clone(),
            1
        ));
    }
    // Two requests of draft a and one of draft b, all for the same account.
    for peer in ["a", "a", "b"] {
        let operation = book.records.get_mut(peer).unwrap().operation(&http);
        operation.client().await.unwrap();
    }
    assert_eq!(opens.load(Ordering::SeqCst), 2);
    let id = book.records["a"].view.draft_id.clone();
    assert!(book.update("a", &id, 1, public_input("account-1"), &wallet, 1));
    let operation = book.records.get_mut("a").unwrap().operation(&http);
    operation.client().await.unwrap();
    assert_eq!(opens.load(Ordering::SeqCst), 3);
    drop(book);
    drop(wallet);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

#[tokio::test]
async fn dismiss_retires_editable_drafts_without_removing_live_executions() {
    use wallet_ops::gateway::GatewayPrivateDraftInput;
    let (path, store, wallet) = synthetic_wallet();
    let input = GatewayDraftPayload::Private(GatewayPrivateDraftInput::default());
    let mut book = GatewayDraftBook::default();
    assert!(book.create("peer", "first".into(), input.clone(), wallet.clone(), 1));
    let id = book.records["peer"].view.draft_id.clone();
    let estimate = tokio::spawn(std::future::pending::<()>());
    book.records.get_mut("peer").unwrap().estimation = Some(estimate.abort_handle());
    assert!(!book.dismiss("other-peer", &id));
    assert!(!book.dismiss("peer", "another-draft"));
    assert!(!estimate.is_finished());
    assert!(book.dismiss("peer", &id));
    assert!(estimate.await.unwrap_err().is_cancelled());
    assert!(!book.dismiss("peer", &id));
    assert!(book.create("peer", "next".into(), input, wallet.clone(), 1));
    let next_id = book.records["peer"].view.draft_id.clone();
    assert!(!book.dismiss("peer", &id));
    let execution = GatewayDraftExecution::private("execution".into());
    book.records.get_mut("peer").unwrap().execution = Some(execution.clone());
    // The editable view can lag behind the native approval/execution owner.
    assert!(!book.dismiss("peer", &next_id));
    assert!(execution.approve_review());
    assert!(execution.start());
    assert!(!book.dismiss("peer", &next_id));
    execution.stopped();
    assert!(book.dismiss("peer", &next_id));
    drop(book);
    drop(wallet);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

#[cfg(feature = "hardware")]
#[test]
fn hardware_refresh_carries_approved_public_executions_before_generation() {
    let (path, store, wallet) = synthetic_wallet();
    let refreshed = Arc::new(
        store
            .load_view_session("synthetic draft test password", "wallet")
            .unwrap(),
    );
    let input = GatewayDraftPayload::Public(GatewayDraftInput {
        account: "public".into(),
        chain_id: 1,
        kind: GatewayDraftKind::Send,
        asset: "native".into(),
        amount: "1".into(),
        recipient: String::new(),
        address_book_entry: None,
        fee: GatewayDraftFee::Normal,
        mimic_railway: false,
        approval: GatewayDraftApproval::Exact,
        max: false,
    });
    let mut book = GatewayDraftBook::default();
    for (peer, approved) in [("approved", true), ("unapproved", false)] {
        assert!(book.create(peer, "create".into(), input.clone(), wallet.clone(), 1));
        let execution = GatewayDraftExecution::default();
        if approved {
            assert!(execution.approve_review());
        }
        book.records.get_mut(peer).unwrap().execution = Some(execution);
    }
    book.refresh_hardware_session(&wallet, &refreshed, 1);
    book.reconcile_wallet(Some(&refreshed), 1, 1);
    assert!(book.records.contains_key("approved"));
    assert!(!book.records.contains_key("unapproved"));
    drop(book);
    drop(refreshed);
    drop(wallet);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn private_gas_quotes_survive_form_edits_but_not_chain_or_delivery_changes() {
    use wallet_ops::gateway::{
        GatewayPrivateDelivery, GatewayPrivateDraftEstimate, GatewayPrivateDraftInput,
        GatewayPrivateFunding, GatewayPrivateGasFee, GatewayPrivateIncentive,
        GatewayPrivateSelfBroadcastInput,
    };
    let (path, store, wallet) = synthetic_wallet();
    let mut input = GatewayPrivateDraftInput::default();
    input.wallet = "wallet".into();
    input.chain_id = 1;
    // A sponsored draft keeps its estimate in the background, but not across an edit.
    input.delivery = GatewayPrivateDelivery::SelfBroadcast {
        delivery: GatewayPrivateSelfBroadcastInput::SelfBroadcast {
            signer: None,
            funding: GatewayPrivateFunding::Sponsorship {
                incentive: GatewayPrivateIncentive::Standard {},
            },
            fee: GatewayPrivateGasFee::Auto {},
        },
    };
    let mut book = GatewayDraftBook::default();
    assert!(book.create(
        "peer",
        "create".into(),
        GatewayDraftPayload::Private(input.clone()),
        wallet.clone(),
        1,
    ));
    let id = book.records["peer"].view.draft_id.clone();
    let record = book.records.get_mut("peer").unwrap();
    record.view.gas_quote = Some(GatewayDraftGasQuote::new("2".into(), "0.1".into()));
    record.view.estimate = Some(GatewayDraftEstimatePayload::Private(
        GatewayPrivateDraftEstimate::default(),
    ));
    record.estimated_at = Some(Instant::now());
    input.amount = "1".into();
    assert!(book.update(
        "peer",
        &id,
        1,
        GatewayDraftPayload::Private(input.clone()),
        &wallet,
        1
    ));
    let record = &book.records["peer"];
    assert!(record.view.gas_quote.is_some());
    assert!(record.prepared.is_none());
    assert!(record.view.estimate.is_none() && record.estimated_at.is_none());

    input.chain_id = 137;
    assert!(book.update(
        "peer",
        &id,
        2,
        GatewayDraftPayload::Private(input.clone()),
        &wallet,
        1
    ));
    assert!(book.records["peer"].view.gas_quote.is_none());

    book.records.get_mut("peer").unwrap().view.gas_quote =
        Some(GatewayDraftGasQuote::new("3".into(), "1".into()));
    input.delivery = GatewayPrivateDraftInput::default().delivery;
    assert!(book.update(
        "peer",
        &id,
        3,
        GatewayDraftPayload::Private(input),
        &wallet,
        1
    ));
    assert!(book.records["peer"].view.gas_quote.is_none());
    drop(book);
    drop(wallet);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn public_gas_quotes_follow_the_asset_fee_route() {
    let native = GatewayDraftInput {
        account: "account".into(),
        chain_id: 56,
        kind: GatewayDraftKind::Shield,
        asset: "native".into(),
        amount: "1".into(),
        recipient: String::new(),
        address_book_entry: None,
        fee: GatewayDraftFee::Normal,
        mimic_railway: true,
        approval: GatewayDraftApproval::Exact,
        max: false,
    };
    let token = GatewayDraftInput {
        asset: "0x55d398326f99059fF775485246999027B3197955".into(),
        ..native.clone()
    };
    let edited = GatewayDraftInput {
        amount: "2".into(),
        ..native.clone()
    };
    let [native, token, edited] = [native, token, edited].map(GatewayDraftPayload::Public);
    // On BNB the native Mimic quote is type 4 and the ERC-20 one legacy.
    assert!(quote_identity(&native) != quote_identity(&token));
    assert!(quote_identity(&native) == quote_identity(&edited));
}

#[test]
fn max_reserves_the_selected_fee_ceiling_and_token_max_still_requires_native_gas() {
    let input = GatewayDraftInput {
        account: "public".into(),
        chain_id: 1,
        kind: GatewayDraftKind::Send,
        asset: "native".into(),
        amount: String::new(),
        recipient: String::new(),
        address_book_entry: None,
        fee: GatewayDraftFee::Normal,
        mimic_railway: true,
        approval: GatewayDraftApproval::Exact,
        max: true,
    };
    let quote = PublicActionGasFeeQuote {
        observed_fee_model: None,
        rpc_gas_price: 100,
        current_base_fee_per_gas: Some(80),
        suggested_max_fee_per_gas: 100,
        suggested_max_priority_fee_per_gas: 4,
    };
    let balance = U256::from(1_000_000_000_000_u64);
    let mut previous = U256::MAX;
    for fee in [
        GatewayDraftFee::Slow,
        GatewayDraftFee::Normal,
        GatewayDraftFee::Fast,
    ] {
        let fee = draft_gas_fee(
            &fee,
            quote,
            PublicShieldTransactionProfile::Railoxide,
            PublicAssetId::Native,
            1,
        )
        .unwrap();
        let costs = estimate_public_action_gas_cost_with_profile_and_ceiling(
            1,
            &wallet_ops::settings::build_effective_chain_configs(
                &wallet_ops::settings::WalletSettings::default(),
            )
            .unwrap()
            .get(1)
            .cloned()
            .unwrap(),
            PublicActionKind::Send,
            PublicAssetId::Native,
            PublicShieldTransactionProfile::Railoxide,
            fee,
            Some(quote),
            Some(fee),
        )
        .unwrap();
        let amount = draft_amount(
            &input,
            PublicAssetId::Native,
            18,
            balance,
            balance,
            costs.maximum_cost,
        )
        .unwrap();
        assert_eq!(amount + costs.maximum_cost, balance);
        assert!(amount < previous);
        previous = amount;
    }
    let token = PublicAssetId::Erc20(Address::repeat_byte(1));
    assert_eq!(
        draft_amount(&input, token, 6, balance, U256::from(7), U256::from(7)).unwrap(),
        balance
    );
    assert!(draft_amount(&input, token, 6, balance, U256::from(6), U256::from(7)).is_err());
    assert!(draft_amount(&input, PublicAssetId::Native, 18, balance, balance, balance).is_err());
    assert!(
        draft_gas_fee(
            &GatewayDraftFee::Custom {
                max_fee_gwei: "1".into(),
                priority_fee_gwei: "2".into()
            },
            quote,
            PublicShieldTransactionProfile::Railoxide,
            PublicAssetId::Native,
            1
        )
        .is_err()
    );
}

#[tokio::test]
async fn a_custom_fee_draft_is_ready_without_a_gas_quote() {
    use wallet_ops::vault::{PublicAccountScope, PublicAccountStatus};

    let (path, store, wallet) = synthetic_wallet();
    let store = Arc::new(store);
    let settings = wallet_ops::settings::WalletSettings::default();
    let mut effective_chain = wallet_ops::settings::build_effective_chain_configs(&settings)
        .unwrap()
        .get(1)
        .cloned()
        .unwrap();
    // Every price read is refused.
    effective_chain.rpc_route =
        wallet_ops::RpcChainRoute::new(1, vec![reqwest::Url::parse("http://127.0.0.1:1").unwrap()]);
    let http = HttpContext::with_rpc_client_for_tests(
        reqwest::Client::new(),
        wallet_ops::WalletNetworkMode::Direct,
    );
    for (fee, ready) in [
        (GatewayDraftFee::Normal, false),
        (
            GatewayDraftFee::Custom {
                max_fee_gwei: "5".into(),
                priority_fee_gwei: "2".into(),
            },
            true,
        ),
    ] {
        let context = EstimationContext {
            input: GatewayDraftInput {
                account: "account".into(),
                chain_id: 1,
                kind: GatewayDraftKind::Send,
                asset: "native".into(),
                amount: "0.1".into(),
                recipient: String::new(),
                address_book_entry: None,
                fee,
                mimic_railway: false,
                approval: GatewayDraftApproval::Exact,
                max: false,
            },
            account: PublicAccountMetadata {
                public_account_uuid: "account".into(),
                address: Address::repeat_byte(1),
                label: None,
                source: PublicAccountSource::Derived,
                scope: PublicAccountScope::Global,
                derivation_index: Some(0),
                hardware_descriptor: None,
                status: PublicAccountStatus::Active,
                display_order: 0,
            },
            native_payer: NativeShieldPayer::Software,
            asset: PublicAssetId::Native,
            symbol: "ETH".into(),
            decimals: 18,
            balance: U256::from(10_u64).pow(U256::from(18)),
            native_balance: U256::from(10_u64).pow(U256::from(18)),
            recipient: Some(Address::repeat_byte(2)),
            effective_chain: effective_chain.clone(),
            ethereum: None,
            registry: wallet_ops::settings::build_effective_token_registry(&settings).unwrap(),
            anchors: Arc::new(TokenAnchorRateCache::new()),
            http: http.clone(),
            wallet: wallet.clone(),
            store: store.clone(),
            icon: None,
        };
        let estimation = estimate_draft(context, OperationHttpClientSlot::new(http.clone())).await;
        assert!(estimation.gas_quote.is_none());
        let prepared = estimation.result.ok().and_then(|(prepared, _)| prepared);
        let Some(PreparedDraft::Send(draft)) = prepared else {
            assert!(!ready, "the custom fee needs no quote");
            continue;
        };
        assert!(ready, "an automatic fee needs a quote");
        assert_eq!(
            draft.gas_fee,
            PublicActionGasFeeSelection::Custom {
                max_fee_per_gas: 5_000_000_000,
                max_priority_fee_per_gas: 2_000_000_000,
            }
        );
    }
    drop(wallet);
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn native_shield_drafts_bind_a_stealth_operation_only_when_prepared() {
    use PublicShieldTransactionProfile::{Railoxide, Railway};

    let chain = wallet_ops::settings::build_effective_chain_configs(
        &wallet_ops::settings::WalletSettings::default(),
    )
    .unwrap()
    .get(1)
    .cloned()
    .unwrap();
    let key = |profile| NativeShieldKey {
        wallet_id: Some(Arc::from("wallet")),
        chain_id: 1,
        public_account_uuid: Arc::from("account"),
        profile,
        amount: U256::from(1_u64),
    };
    // As in estimation, a draft is prepared only on the stealth route.
    let bind = |bound: &mut _, payer, profile| {
        let prepared = matches!(
            draft_native_shield_route(1, &chain, payer, profile, None),
            Ok(NativeShieldRoute::Stealth(_))
        );
        bind_draft_native_operation(bound, prepared, key(profile)).unwrap()
    };
    let mut bound = None;
    for profile in [Railoxide, Railway] {
        assert!(bind(&mut bound, NativeShieldPayer::Software, profile).is_some());
    }
    // A fallback payer's draft has no preparation and leaves the bound operation alone.
    let software = bound.clone();
    assert_eq!(
        bind(&mut bound, NativeShieldPayer::Hardware, Railoxide),
        None
    );
    assert_eq!(bound, software);
}

/// Reads `held` of the native asset and of a token for the first Public account.
fn read_public_balances(root: &mut WalletRoot, held: U256, cx: &mut Context<'_, WalletRoot>) {
    use wallet_ops::{
        PublicAccountBalance, PublicBalanceAsset, PublicBalanceEntry, PublicBalanceSnapshot,
    };

    root.publish_gateway_desktop_state();
    let scope = root.current_public_balance_scope(1).unwrap();
    let ticket = root
        .public_balance_cache
        .begin_refresh(&scope, ["account-0"])
        .unwrap();
    let row = PublicAccountBalance {
        account: root.public_accounts[0].clone(),
        balances: [
            PublicAssetId::Native,
            PublicAssetId::Erc20(Address::repeat_byte(42)),
        ]
        .map(|id| PublicBalanceEntry {
            asset: PublicBalanceAsset {
                id,
                symbol: "TEST".into(),
                decimals: 18,
            },
            amount: PublicBalanceAmount::Available(held),
        })
        .into(),
        observed_at: Some(Instant::now()),
        refreshed_at: None,
        observed_block: Some(10),
        predicted: false,
    };
    let snapshot = PublicBalanceSnapshot {
        chain_id: 1,
        refreshed_at: std::time::SystemTime::now(),
        accounts: vec![row],
    };
    root.apply_public_balance_refresh_result(ticket, Ok(Ok(snapshot)), None, cx);
}

fn native_send_input(recipient: String) -> GatewayDraftInput {
    GatewayDraftInput {
        account: "account-0".into(),
        chain_id: 1,
        kind: GatewayDraftKind::Send,
        asset: "native".into(),
        amount: "0.1".into(),
        recipient,
        address_book_entry: None,
        fee: GatewayDraftFee::Normal,
        mimic_railway: false,
        approval: GatewayDraftApproval::Exact,
        max: false,
    }
}

#[gpui::test]
fn a_public_send_draft_refuses_a_recipient_with_a_wrong_checksum(cx: &mut gpui::TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = crate::root::tests::wallet_view_root(directory.path(), &runtime, cx);
    let _gateway = root.update_in(cx, |root, _, cx| {
        crate::root::tests::public_accounts::use_offline_payer_chain(root);
        root.public_form.selected_account_uuid = Some("account-0".into());
        let ether = U256::from(1_000_000_000_000_000_000_u64);
        read_public_balances(root, ether, cx);
        // A running gateway drops the drafts of peers it hasn't paired.
        root.gateway.take_shutdown_handle()
    });
    for (recipient, status, message) in [
        (
            "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
            GatewayDraftStatus::Ready,
            "",
        ),
        // The last digit is mistyped. The message shows it wasn't looked up as a name either.
        (
            "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96046",
            GatewayDraftStatus::Editing,
            "Enter a valid EVM recipient address",
        ),
    ] {
        let estimation = root.update_in(cx, |root, window, cx| {
            let input = GatewayDraftInput {
                fee: GatewayDraftFee::Custom {
                    max_fee_gwei: "5".into(),
                    priority_fee_gwei: "2".into(),
                },
                ..native_send_input(recipient.into())
            };
            let create = GatewayDraftCommand::Create {
                request_id: recipient.into(),
                input: input.into(),
            };
            root.apply_gateway_draft_command("peer", create, window, cx);
            root.gateway.drafts.borrow().records["peer"]
                .estimation
                .clone()
                .unwrap()
        });
        runtime.block_on(async {
            while !estimation.is_finished() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            let book = root.gateway.drafts.borrow();
            let record = &book.records["peer"];
            assert_eq!(record.view.status, status, "{recipient}");
            assert_eq!(record.view.message, message, "{recipient}");
            assert_eq!(
                record.prepared.is_some(),
                status == GatewayDraftStatus::Ready
            );
        });
    }
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
}

fn check_view_only_drafts(
    root: &mut WalletRoot,
    wallet_id: String,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) {
    use wallet_ops::{gateway::GatewayPrivateDraftInput, vault::PublicAccountScope};

    // A global payer remains available across the switch.
    let account = &mut root.public_accounts[0];
    account.source = PublicAccountSource::Imported;
    account.scope = PublicAccountScope::Global;
    account.derivation_index = None;
    root.public_form.selected_account_uuid = Some("account-0".into());
    read_public_balances(root, U256::from(1_000_000_000_000_000_000_u64), cx);
    let create = |input| GatewayDraftCommand::Create {
        request_id: "stale-client".into(),
        input,
    };
    let mut private = GatewayPrivateDraftInput::default();
    private.wallet = wallet_id;
    private.chain_id = 1;
    root.apply_gateway_draft_command(
        "peer",
        create(GatewayDraftPayload::Private(private)),
        window,
        cx,
    );
    let send = native_send_input(Address::repeat_byte(9).to_string());
    for asset in ["native".to_owned(), Address::repeat_byte(42).to_string()] {
        let shield = GatewayDraftInput {
            kind: GatewayDraftKind::Shield,
            asset,
            ..send.clone()
        };
        root.apply_gateway_draft_command("peer", create(shield.into()), window, cx);
    }
    assert!(root.gateway.drafts.borrow().records.is_empty());
    assert!(!window.has_active_dialog(cx));
    assert!(root.public_form.native_shield_operation.is_none());

    root.apply_gateway_draft_command("peer", create(send.into()), window, cx);
    assert_eq!(
        root.gateway.drafts.borrow().records["peer"].view.status,
        GatewayDraftStatus::Estimating
    );
}

#[gpui::test]
fn view_only_copy_keeps_receive_and_global_send_but_retires_spending(
    cx: &mut gpui::TestAppContext,
) {
    use crate::root::spend_authorization::tests::{switch_to_view_only_copy, with_payer_session};

    const PASSWORD: &str = "public list test password";
    with_payer_session(cx, |root, window, cx| {
        let spender = root.gateway_private_view();
        assert!(spender.forms_available && spender.generation_ready);
        let execution = GatewayDraftExecution::private("pending".into());
        root.register_test_gateway_execution(&execution);
        assert!(root.gateway_review_current(&execution));

        switch_to_view_only_copy(root, PASSWORD);
        assert!(!root.gateway_review_current(&execution));
        root.publish_gateway_desktop_state();
        assert!(!execution.approve_review() && !execution.start());

        let observer = root.gateway_private_view();
        assert_ne!(observer.selected_wallet, spender.selected_wallet);
        assert!(
            observer.receive_address.is_some()
                && observer.receive_address == spender.receive_address
        );
        assert!(observer.total == spender.total && observer.assets == spender.assets);
        assert!(!observer.forms_available && !observer.generation_ready);
        let key = root
            .vault_store
            .as_ref()
            .unwrap()
            .export_wallet_shareable_viewing_key(
                PASSWORD,
                observer.selected_wallet.as_deref().unwrap(),
            )
            .unwrap();
        assert!(
            !serde_json::to_string(&observer)
                .unwrap()
                .contains(key.as_str())
        );

        check_view_only_drafts(root, observer.selected_wallet.unwrap(), window, cx);
    });
}

#[gpui::test]
fn public_drafts_need_a_balance_read_after_a_prediction(cx: &mut gpui::TestAppContext) {
    let ether = |amount: u64| U256::from(amount) * U256::from(1_000_000_000_000_000_000_u64);
    let create = |request_id: &str| GatewayDraftCommand::Create {
        request_id: request_id.into(),
        input: GatewayDraftInput {
            amount: String::new(),
            max: true,
            ..native_send_input(Address::repeat_byte(9).to_string())
        }
        .into(),
    };
    let token_max = |root: &WalletRoot| {
        let view = root.gateway_public_view();
        let mut rows = view.balances.iter();
        let row = rows.find(|row| row.account_uuid == "account-0").unwrap();
        row.assets[1].max_amount.clone()
    };
    // The balances the draft's estimate, and so its Max, starts from.
    let assert_estimating = |root: &WalletRoot, held: U256| {
        let book = root.gateway.drafts.borrow();
        let record = &book.records["peer"];
        assert_eq!(record.view.status, GatewayDraftStatus::Estimating);
        let binding = record.context_binding.as_ref().unwrap();
        assert_eq!((binding.balance, binding.native_balance), (held, held));
    };
    let assert_refused = |root: &WalletRoot| {
        let book = root.gateway.drafts.borrow();
        let record = &book.records["peer"];
        assert_eq!(record.view.status, GatewayDraftStatus::Editing);
        assert_eq!(
            record.view.message,
            "Refresh balances before preparing a transaction"
        );
        assert!(record.execution.is_none());
    };

    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = crate::root::tests::wallet_view_root(directory.path(), &runtime, cx);
    root.update_in(cx, |root, window, cx| {
        crate::root::tests::public_accounts::use_offline_payer_chain(root);
        root.public_form.selected_account_uuid = Some("account-0".into());
        read_public_balances(root, ether(1), cx);
        root.apply_gateway_draft_command("peer", create("read"), window, cx);
        assert_estimating(root, ether(1));

        // An unshield pays the account once that estimate has finished.
        let draft_id = {
            let mut book = root.gateway.drafts.borrow_mut();
            let record = book.records.get_mut("peer").unwrap();
            record.view.status = GatewayDraftStatus::Ready;
            record.estimated_at = Some(Instant::now());
            record.view.draft_id.clone()
        };
        let paid = root.public_accounts[0].clone();
        root.predict_public_payout(&[paid], &[(PublicAssetId::Native, ether(1))], None, cx);
        assert!(root.public_refreshing_accounts().is_empty());
        assert_eq!(token_max(root), None);
        let submit = GatewayDraftCommand::Submit {
            draft_id,
            revision: 0,
        };
        root.apply_gateway_draft_command("peer", submit, window, cx);
        assert_refused(root);
        root.apply_gateway_draft_command("peer", create("predicted"), window, cx);
        assert_refused(root);
        assert!(root.public_refreshing_accounts().is_empty());

        read_public_balances(root, ether(3), cx);
        assert_eq!(token_max(root).as_deref(), Some("3"));
        root.apply_gateway_draft_command("peer", create("refreshed"), window, cx);
        assert_estimating(root, ether(3));
    });
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
}

#[cfg(feature = "hardware")]
#[gpui::test]
fn discarding_a_stale_trezor_session_preserves_only_the_review_being_retried(
    cx: &mut gpui::TestAppContext,
) {
    use wallet_ops::hardware::HardwareDeviceKind;
    use wallet_ops::vault::{HardwareProfileBinding, HardwareProfileSession, TrezorPassphraseMode};

    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = crate::root::tests::wallet_view_root(directory.path(), &runtime, cx);
    for approved in [false, true] {
        root.update(cx, |root, cx| {
            let mut session = HardwareProfileSession::unmatched(
                HardwareDeviceKind::Trezor,
                HardwareProfileBinding::evm_address_fingerprint(
                    "trezor:evm:0x1111111111111111111111111111111111111111",
                ),
                Some(vec![1, 2, 3]),
            );
            session.set_trezor_passphrase_mode(TrezorPassphraseMode::EnterInApp);
            let previous = Arc::new(
                root.view_session
                    .as_ref()
                    .unwrap()
                    .clone_with_hardware_profile_session(session),
            );
            root.view_session = Some(previous.clone());
            let execution = GatewayDraftExecution::private("retry".into());
            let id = root.register_test_gateway_execution(&execution);
            if approved {
                assert!(execution.approve_review());
            }
            {
                let mut book = root.gateway.drafts.borrow_mut();
                let input = book.records["peer"].view.input.clone();
                assert!(book.create(
                    "other",
                    "other".into(),
                    input,
                    previous,
                    root.active_wallet_generation
                ));
                book.records.get_mut("other").unwrap().execution =
                    Some(GatewayDraftExecution::default());
            }

            root.discard_review_trezor_session_if_stale(
                "Trezor requested an app-entered passphrase but none was provided",
                Some(&execution),
                cx,
            );
            root.publish_gateway_desktop_state();
            assert!(root.current_session_needs_trezor_app_passphrase());
            assert!(root.gateway_review_current(&execution));
            assert_eq!(execution.has_review_approval(), approved);
            let mut book = root.gateway.drafts.borrow_mut();
            assert!(!book.records.contains_key("other"));
            assert!(execution.approve_review(), "a deliberate retry can proceed");
            execution.cancel_authorization();
            assert!(book.dismiss("peer", &id));
        });
    }
    cx.update(|window, _| window.remove_window());
}
