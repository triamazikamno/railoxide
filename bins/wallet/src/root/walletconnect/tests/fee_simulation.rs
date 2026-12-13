use super::fixtures::{temp_db_root, test_walletconnect_request, test_walletconnect_session};
use super::*;
use crate::root::gas_fee::Eip1559GasFeeMode;
use alloy::primitives::Address;
use std::sync::atomic::AtomicUsize;
use wallet_ops::settings::{CustomChainSettings, WalletSettings, build_effective_chain_configs};
use wallet_ops::{DappRpcReadClient, RpcBrokerError, RpcRead};

fn custom_reads(from: Address, headers: Arc<AtomicUsize>) -> DappRpcReadClient {
    let latest =
        RpcRead::from_method_params("eth_getBlockByNumber", json!(["latest", false]), 1).unwrap();
    let tx = json!({
        "chainId": "0x1", "from": from, "to": Address::repeat_byte(2),
        "value": "0x1", "input": "0xd0e30db0",
        "maxFeePerGas": "0x4a817c800", "maxPriorityFeePerGas": "0x77359400"
    });
    let estimate =
        RpcRead::from_method_params("eth_estimateGas", json!([tx, "pending"]), 1).unwrap();
    DappRpcReadClient::new(move |_, read| {
        if read == latest {
            return match headers.fetch_add(1, Ordering::SeqCst) {
                0 => Box::pin(std::future::pending()), // Initial Auto quote.
                1 => Box::pin(async { Err(RpcBrokerError::AdmissionRejected) }),
                _ => Box::pin(async {
                    let mut block: alloy::rpc::types::Block = alloy::rpc::types::Block::default();
                    block.header.inner.base_fee_per_gas = Some(5_000_000_000);
                    Ok(json!(block))
                }),
            };
        }
        assert_eq!(read, estimate);
        Box::pin(async { Ok(json!("0x186a0")) })
    })
}

const CUSTOM_CHAIN: u64 = 31337;

fn deposit_settings() -> WalletSettings {
    use wallet_ops::settings::{
        ChainContractSettings, ChainGasSettings, NativeCurrency, NativeUsdPricing,
    };
    let mut settings = WalletSettings::default();
    for (&id, chain) in &mut settings.chains.per_chain {
        chain.enabled = id == 1;
        chain.rpc_endpoints = vec!["http://127.0.0.1:1".to_owned().into()];
    }
    settings.chains.custom.insert(
        CUSTOM_CHAIN,
        CustomChainSettings {
            name: "Devnet".into(),
            native_currency: NativeCurrency {
                name: "Coin".into(),
                symbol: "COIN".into(),
                decimals: 18,
            },
            native_usd_pricing: NativeUsdPricing::default(),
            rpc_endpoints: vec!["http://127.0.0.1:1".to_owned().into()],
            explorer_urls: vec![],
            enabled: true,
            contracts: ChainContractSettings::default(),
            finality_depth: None,
            gas: ChainGasSettings::default(),
        },
    );
    settings
}

fn stage_deposit(
    root: &mut WalletRoot,
    chain_id: u64,
    reads: impl FnOnce(Address) -> DappRpcReadClient,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) {
    root.effective_chain_configs = build_effective_chain_configs(&deposit_settings()).unwrap();
    let mut request = test_walletconnect_request("approval:7", None);
    let account = request.item.account.unwrap();
    let params = json!([{
        "from": account, "to": Address::repeat_byte(2),
        "data": "0xd0e30db0", "value": "0x1"
    }]);
    request.parsed =
        parse_walletconnect_session_request(7, "eth_sendTransaction", &params).unwrap();
    let chain = format!("eip155:{chain_id}");
    request.item = request
        .parsed
        .pending_approval(7, "approval", "Example", &chain, account, None)
        .unwrap();
    request.rpc_reads = Some(reads(account));
    root.walletconnect
        .pending_requests
        .insert(request.key.clone(), request);
    root.open_walletconnect_request_dialog("approval:7".to_owned(), window, cx);
}

fn select_custom_fees(
    root: &mut WalletRoot,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) {
    root.set_walletconnect_gas_fee_mode(
        &Arc::from("approval:7"),
        Eip1559GasFeeMode::Custom,
        window,
        cx,
    );
    let editor = &root.walletconnect.walletconnect_gas_fee;
    editor
        .max_fee_input
        .update(cx, |input, cx| input.replace_all("20", window, cx));
    editor
        .max_priority_fee_input
        .update(cx, |input, cx| input.replace_all("2", window, cx));
}

fn with_deposit(
    cx: &mut gpui::TestAppContext,
    chain_id: u64,
    reads: impl FnOnce(Address) -> DappRpcReadClient,
    exercise: impl FnOnce(&Entity<WalletRoot>, &mut gpui::VisualTestContext, &tokio::runtime::Runtime),
) {
    let path = temp_db_root();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui::theme::apply_zenburn_component_theme(cx);
    });
    let mut root = None;
    let (host, cx) = cx.add_window_view(|window, cx| {
        let entity = crate::root::tests::public_accounts::fixture_root(&path, &runtime, window, cx);
        root = Some(entity.clone());
        gpui_component::Root::new(entity, window, cx)
    });
    let root = root.unwrap();
    root.update_in(cx, |root, window, cx| {
        stage_deposit(root, chain_id, reads, window, cx);
    });
    exercise(&root, cx, &runtime);
    cx.update(|window, _| window.remove_window());
    drop(host);
    drop(root);
    cx.run_until_parked();
    fs::remove_dir_all(path).unwrap();
}

fn drive_reads(cx: &gpui::VisualTestContext, runtime: &tokio::runtime::Runtime) {
    // An Auto quote may hand work to Tokio for candidate selection, fee sampling,
    // and finally candidate selection for a queued simulation.
    cx.run_until_parked();
    for _ in 0..3 {
        runtime.block_on(tokio::task::yield_now());
        cx.run_until_parked();
    }
}

fn drive_until(
    cx: &mut gpui::VisualTestContext,
    runtime: &tokio::runtime::Runtime,
    mut ready: impl FnMut(&mut gpui::VisualTestContext) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ready(cx) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for fee work"
        );
        drive_reads(cx, runtime);
    }
}

fn next_read<T>(
    cx: &mut gpui::VisualTestContext,
    runtime: &tokio::runtime::Runtime,
    pending: &mut mpsc::UnboundedReceiver<T>,
) -> T {
    drive_until(cx, runtime, |_| !pending.is_empty());
    pending.try_recv().unwrap()
}

fn wait_for_simulation(
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
    runtime: &tokio::runtime::Runtime,
) {
    drive_until(cx, runtime, |cx| {
        root.update_in(cx, |root, _, _| {
            !root
                .walletconnect
                .walletconnect_fee_state
                .as_ref()
                .unwrap()
                .simulation_pending()
        })
    });
}

fn current_review(
    root: &WalletRoot,
    cx: &Context<'_, WalletRoot>,
) -> WalletConnectReviewedFeeProjection {
    let request = &root.walletconnect.pending_requests["approval:7"];
    let reviewed = root
        .capture_walletconnect_reviewed_fee(request, cx)
        .unwrap();
    let state = root.walletconnect.walletconnect_fee_state.as_ref().unwrap();
    let signed_ceiling = reviewed.projection().map(|_| {
        let gas_limit = match state.gas.operation_raw_gas {
            Some(raw) => raw.saturating_add(state.gas.buffer),
            None => reviewed.reviewed_transaction().unwrap().gas_limit,
        };
        U256::from(gas_limit) * U256::from(reviewed.wallet_ops_fee().unwrap().max_fee_per_gas)
    });
    assert_eq!(
        signed_ceiling,
        state.review.projection().map(|p| p.maximum_gas_cost)
    );
    root.validate_walletconnect_reviewed_fee(request, &reviewed, cx)
        .unwrap();
    reviewed
}

#[gpui::test]
fn custom_deposit_simulation_can_retry_without_an_auto_quote(cx: &mut gpui::TestAppContext) {
    let headers = Arc::new(AtomicUsize::new(0));
    with_deposit(
        cx,
        1,
        |from| custom_reads(from, headers.clone()),
        |root, cx, runtime| {
            drive_until(cx, runtime, |_| headers.load(Ordering::SeqCst) != 0);
            root.update_in(cx, select_custom_fees);
            cx.run_until_parked();
            root.update_in(cx, |root, _, cx| {
                // A busy gateway requests another quote when approval returns to the dialog.
                root.refresh_walletconnect_gas_fee_quote(Arc::from("approval:7"), cx);
                root.simulate_current_walletconnect_transaction("approval:7", cx);
            });
            wait_for_simulation(root, cx, runtime);
            assert_eq!(headers.load(Ordering::SeqCst), 2);
            root.update_in(cx, |root, _, cx| {
                root.retry_walletconnect_fee("approval:7", cx);
            });
            wait_for_simulation(root, cx, runtime);
            let reviewed = root.update_in(cx, |root, _, cx| current_review(root, cx));
            assert_eq!(reviewed.projection().unwrap().raw_gas_limit, 100_000);
            let fee = reviewed.wallet_ops_fee().unwrap();
            assert_eq!(
                (fee.max_fee_per_gas, fee.max_priority_fee_per_gas),
                (20_000_000_000, 2_000_000_000)
            );
        },
    );
}

fn auto_reads(
    chain_id: u64,
    from: Address,
    pending: mpsc::UnboundedSender<oneshot::Sender<Value>>,
) -> DappRpcReadClient {
    let latest =
        RpcRead::from_method_params("eth_getBlockByNumber", json!(["latest", false]), chain_id)
            .unwrap();
    let price = RpcRead::from_method_params("eth_gasPrice", json!([]), chain_id).unwrap();
    let estimates = ["0x64", "0xc8"].map(|gas_price| {
        let tx = json!({
            "chainId": format!("0x{chain_id:x}"), "from": from, "to": Address::repeat_byte(2),
            "value": "0x1", "input": "0xd0e30db0", "gasPrice": gas_price
        });
        RpcRead::from_method_params("eth_estimateGas", json!([tx, "pending"]), chain_id).unwrap()
    });
    DappRpcReadClient::new(move |_, read| {
        if read == latest {
            return Box::pin(async {
                let block: alloy::rpc::types::Block = alloy::rpc::types::Block::default();
                Ok(json!(block))
            });
        }
        // A legacy provider supports gas price but neither optional fee sampler.
        if read != price && !estimates.contains(&read) {
            return Box::pin(async { Err(RpcBrokerError::InvalidResponse) });
        }
        let (send, receive) = oneshot::channel();
        pending.send(send).unwrap();
        Box::pin(async { receive.await.map_err(|_| RpcBrokerError::Shutdown) })
    })
}

fn route_deposit(
    root: &mut WalletRoot,
    _: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) -> mpsc::UnboundedReceiver<WalletConnectRelayWorkerCommand> {
    let identity = root
        .vault_store
        .as_ref()
        .unwrap()
        .load_or_create_walletconnect_relay_identity(root.view_session.as_ref().unwrap())
        .unwrap();
    let mut session = test_walletconnect_session("approval");
    session.relay_client_id.clone_from(&identity.client_id);
    root.walletconnect.request_routes.insert(
        "approval:7".to_owned(),
        WalletConnectRequestRoute::from_session(&session),
    );
    let (command_tx, command_rx) = mpsc::unbounded_channel();
    let worker = WalletConnectRelayWorkerHandle {
        worker_id: 1,
        project_id: root.walletconnect_effective_project_id(cx),
        command_tx,
    };
    root.walletconnect
        .relay_workers
        .insert(session.relay_client_id, worker);
    command_rx
}

fn reject_while_disconnected(
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
    runtime: &tokio::runtime::Runtime,
    commands: &mut mpsc::UnboundedReceiver<WalletConnectRelayWorkerCommand>,
    while_sending: impl FnOnce(),
) {
    root.update_in(cx, |root, window, cx| {
        root.reject_walletconnect_request("approval:7", window, cx);
    });
    drive_until(cx, runtime, |_| !commands.is_empty());
    while_sending();
    drive_reads(cx, runtime);
    runtime.block_on(walletconnect_relay_worker_wait_disconnected_command(
        commands,
        &mut BTreeSet::new(),
        Duration::from_secs(5),
    ));
    drive_until(cx, runtime, |cx| {
        root.update_in(cx, |root, _, _| {
            !root.walletconnect.request_actions.contains("approval:7")
        })
    });
}

fn check_auto_after_reject(
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
    runtime: &tokio::runtime::Runtime,
    pending: &mut mpsc::UnboundedReceiver<oneshot::Sender<Value>>,
    expected_price: u128,
) {
    drive_until(cx, runtime, |cx| {
        root.update_in(cx, |root, _, _| {
            !root.walletconnect.walletconnect_gas_fee.refreshing
        })
    });
    assert!(pending.is_empty(), "Reject withdrew simulation consent");
    root.update_in(cx, |root, _, cx| {
        let state = root.walletconnect.walletconnect_fee_state.as_ref().unwrap();
        assert!(!state.simulation_pending());
        assert!(root.walletconnect.walletconnect_gas_fee.quote.is_some());
        root.simulate_current_walletconnect_transaction("approval:7", cx);
    });
    next_read(cx, runtime, pending)
        .send(json!("0x186a0"))
        .unwrap();
    wait_for_simulation(root, cx, runtime);
    let reviewed = root.update_in(cx, |root, _, cx| current_review(root, cx));
    assert_eq!(
        reviewed.wallet_ops_fee().unwrap().max_fee_per_gas,
        expected_price
    );
}

#[gpui::test]
fn unsent_reject_recovers_the_auto_quote_without_resuming_simulation(
    cx: &mut gpui::TestAppContext,
) {
    let (send, mut pending) = mpsc::unbounded_channel();
    with_deposit(
        cx,
        1,
        |from| auto_reads(1, from, send),
        |root, cx, runtime| {
            let mut commands = root.update_in(cx, route_deposit);
            let initial = next_read(cx, runtime, &mut pending);
            root.update_in(cx, |root, _, cx| {
                root.simulate_current_walletconnect_transaction("approval:7", cx);
            });
            reject_while_disconnected(root, cx, runtime, &mut commands, || {
                let _ = initial.send(json!("0x64"));
            });
            next_read(cx, runtime, &mut pending)
                .send(json!("0xc8"))
                .unwrap();
            check_auto_after_reject(root, cx, runtime, &mut pending, 200);
        },
    );
}

#[gpui::test]
fn unsent_reject_preserves_simulation_retry_and_reviewed_cost(cx: &mut gpui::TestAppContext) {
    use super::super::fee::{FeeRetry, WalletConnectSimulation};

    let (send, mut pending) = mpsc::unbounded_channel();
    with_deposit(
        cx,
        1,
        |from| auto_reads(1, from, send),
        |root, cx, runtime| {
            let mut commands = root.update_in(cx, route_deposit);
            next_read(cx, runtime, &mut pending)
                .send(json!("0x64"))
                .unwrap();
            drive_reads(cx, runtime);
            root.update_in(cx, |root, _, cx| {
                root.simulate_current_walletconnect_transaction("approval:7", cx);
            });
            drop(next_read(cx, runtime, &mut pending));
            wait_for_simulation(root, cx, runtime);
            let failure = |cx: &mut gpui::VisualTestContext| {
                root.update_in(cx, |root, _, _| {
                    let state = root.walletconnect.walletconnect_fee_state.as_ref().unwrap();
                    let WalletConnectSimulation::Failed(error) = &state.simulation else {
                        panic!("expected the simulation error");
                    };
                    assert_eq!(
                        state.retry(&root.walletconnect.walletconnect_gas_fee),
                        Some(FeeRetry::Simulation)
                    );
                    error.clone()
                })
            };
            let error = failure(cx);
            reject_while_disconnected(root, cx, runtime, &mut commands, || {});
            assert_eq!(failure(cx), error);
            root.update_in(cx, |root, _, cx| {
                root.retry_walletconnect_fee("approval:7", cx);
            });
            next_read(cx, runtime, &mut pending)
                .send(json!("0x186a0"))
                .unwrap();
            wait_for_simulation(root, cx, runtime);
            let reviewed = root.update_in(cx, |root, _, cx| current_review(root, cx));
            assert_eq!(reviewed.projection().unwrap().raw_gas_limit, 100_000);
            reject_while_disconnected(root, cx, runtime, &mut commands, || {});
            drive_reads(cx, runtime);
            assert!(pending.is_empty(), "the Auto quote is still usable");
            root.update_in(cx, |root, _, cx| {
                assert_eq!(current_review(root, cx), reviewed);
            });
        },
    );
}

fn assert_review_stale(
    root: &WalletRoot,
    reviewed: &WalletConnectReviewedFeeProjection,
    cx: &Context<'_, WalletRoot>,
) {
    let request = &root.walletconnect.pending_requests["approval:7"];
    root.validate_walletconnect_reviewed_fee(request, reviewed, cx)
        .expect_err("the previous fee review cannot authorize submission");
}

#[gpui::test]
fn request_chain_wrapper_and_buffer_changes_invalidate_the_review(cx: &mut gpui::TestAppContext) {
    let (send, mut pending) = mpsc::unbounded_channel();
    with_deposit(
        cx,
        CUSTOM_CHAIN,
        |from| auto_reads(CUSTOM_CHAIN, from, send),
        |root, cx, runtime| {
            next_read(cx, runtime, &mut pending)
                .send(json!("0x64"))
                .unwrap();
            drive_until(cx, runtime, |cx| {
                root.update_in(cx, |root, _, _| {
                    !root.walletconnect.walletconnect_gas_fee.refreshing
                })
            });
            let mut settings = deposit_settings();
            let (generic, fixed) = root.update_in(cx, |root, _, cx| {
                assert_eq!(root.selected_network, crate::root::SelectedNetwork::Evm(1));
                let generic = current_review(root, cx);
                assert!(generic.projection().is_none());
                let state = root.walletconnect.walletconnect_fee_state.as_ref().unwrap();
                assert!(state.offers_simulation());

                let chain = settings.chains.custom.get_mut(&CUSTOM_CHAIN).unwrap();
                chain.contracts.wrapped_native_token = Some(Address::repeat_byte(2).to_string());
                root.apply_saved_request_settings(&settings, cx);
                assert_review_stale(root, &generic, cx);
                let fixed = current_review(root, cx);
                assert_eq!(fixed.projection().unwrap().raw_gas_limit, 50_000);
                let state = root.walletconnect.walletconnect_fee_state.as_ref().unwrap();
                assert!(!state.offers_simulation());

                root.refresh_walletconnect_gas_fee_quote(Arc::from("approval:7"), cx);
                (generic, fixed)
            });

            let _refresh = next_read(cx, runtime, &mut pending);
            root.update_in(cx, |root, _, cx| {
                let refreshing = current_review(root, cx);
                assert_eq!(refreshing.wallet_ops_fee(), fixed.wallet_ops_fee());

                let chain = settings.chains.custom.get_mut(&CUSTOM_CHAIN).unwrap();
                chain.gas.gas_limit_buffer = Some(settings.gas.gas_limit_buffer + 1);
                root.apply_saved_request_settings(&settings, cx);
                assert_review_stale(root, &refreshing, cx);
                let buffered = current_review(root, cx);
                assert_eq!(
                    buffered.projection().unwrap().gas_limit,
                    fixed.projection().unwrap().gas_limit + 1
                );

                let chain = settings.chains.custom.get_mut(&CUSTOM_CHAIN).unwrap();
                chain.contracts.wrapped_native_token = None;
                root.apply_saved_request_settings(&settings, cx);
                assert!(current_review(root, cx).projection().is_none());
                assert_review_stale(root, &buffered, cx);
                assert_review_stale(root, &generic, cx);
            });
        },
    );
}

#[gpui::test]
fn simulation_during_auto_refresh_replaces_the_reviewed_ceiling(cx: &mut gpui::TestAppContext) {
    let (send, mut pending) = mpsc::unbounded_channel();
    with_deposit(
        cx,
        1,
        |from| auto_reads(1, from, send),
        |root, cx, runtime| {
            let review = |cx: &mut gpui::VisualTestContext| {
                root.update_in(cx, |root, _, cx| current_review(root, cx))
            };
            next_read(cx, runtime, &mut pending)
                .send(json!("0x64"))
                .unwrap();
            drive_reads(cx, runtime);
            assert!(pending.is_empty(), "estimation requires explicit consent");
            root.update_in(cx, |root, _, cx| {
                root.simulate_current_walletconnect_transaction("approval:7", cx);
            });
            next_read(cx, runtime, &mut pending)
                .send(json!("0x186a0"))
                .unwrap();
            wait_for_simulation(root, cx, runtime);
            let first = review(cx);
            assert_eq!(first.projection().unwrap().raw_gas_limit, 100_000);

            root.update_in(cx, |root, _, cx| {
                root.refresh_walletconnect_gas_fee_quote(Arc::from("approval:7"), cx);
            });
            let refresh = next_read(cx, runtime, &mut pending);
            assert!(review(cx).projection().is_none());
            root.update_in(cx, |root, _, cx| {
                root.simulate_current_walletconnect_transaction("approval:7", cx);
            });
            drive_reads(cx, runtime);
            assert!(
                pending.is_empty(),
                "simulation must wait for the fresh quote"
            );
            assert!(review(cx).projection().is_none());

            refresh.send(json!("0xc8")).unwrap();
            let estimate = next_read(cx, runtime, &mut pending);
            let estimating = review(cx);
            assert!(estimating.projection().is_none());
            estimate.send(json!("0x30d40")).unwrap();
            wait_for_simulation(root, cx, runtime);
            let updated = review(cx);
            assert_eq!(updated.projection().unwrap().raw_gas_limit, 200_000);
            assert_eq!(updated.wallet_ops_fee().unwrap().max_fee_per_gas, 200);
            root.update_in(cx, |root, _, cx| {
                assert_review_stale(root, &first, cx);
                assert_review_stale(root, &estimating, cx);
            });
        },
    );
}

fn check_pending_custom_simulation(
    cx: &mut gpui::TestAppContext,
    interrupt: impl FnOnce(&mut WalletRoot, &mut Window, &mut Context<'_, WalletRoot>),
) {
    let (send, mut pending) = mpsc::unbounded_channel();
    with_deposit(
        cx,
        CUSTOM_CHAIN,
        |_| {
            DappRpcReadClient::new(move |_, read| {
                let (response, receive) = oneshot::channel();
                send.send((read, response)).unwrap();
                Box::pin(async { receive.await.map_err(|_| RpcBrokerError::Shutdown) })
            })
        },
        |root, cx, runtime| {
            let _auto = next_read(cx, runtime, &mut pending);
            root.update_in(cx, select_custom_fees);
            cx.run_until_parked();
            root.update_in(cx, |root, _, cx| {
                root.simulate_current_walletconnect_transaction("approval:7", cx);
            });
            let (header, reply) = next_read(cx, runtime, &mut pending);
            assert_eq!(
                header,
                RpcRead::from_method_params(
                    "eth_getBlockByNumber",
                    json!(["latest", false]),
                    CUSTOM_CHAIN
                )
                .unwrap()
            );
            root.update_in(cx, interrupt);
            cx.run_until_parked();
            let block: alloy::rpc::types::Block = alloy::rpc::types::Block::default();
            let _ = reply.send(json!(block));
            drive_reads(cx, runtime);
            assert!(
                pending.is_empty(),
                "the superseded estimate sent the payload"
            );
            root.update_in(cx, |root, _, cx| {
                assert!(current_review(root, cx).projection().is_none());
            });
        },
    );
}

#[gpui::test]
fn reject_without_a_route_keeps_the_auto_quote_and_cancels_simulation(
    cx: &mut gpui::TestAppContext,
) {
    let (send, mut pending) = mpsc::unbounded_channel();
    with_deposit(
        cx,
        1,
        |from| auto_reads(1, from, send),
        |root, cx, runtime| {
            let initial = next_read(cx, runtime, &mut pending);
            root.update_in(cx, |root, window, cx| {
                root.simulate_current_walletconnect_transaction("approval:7", cx);
                root.reject_walletconnect_request("approval:7", window, cx);
                assert!(root.walletconnect.error.is_some());
            });
            initial.send(json!("0x64")).unwrap();
            check_auto_after_reject(root, cx, runtime, &mut pending, 100);
        },
    );
}

#[gpui::test]
fn reject_without_a_route_cancels_custom_simulation(cx: &mut gpui::TestAppContext) {
    check_pending_custom_simulation(cx, |root, window, cx| {
        root.reject_walletconnect_request("approval:7", window, cx);
        assert!(root.walletconnect.error.is_some());
    });
}

#[gpui::test]
fn editing_custom_fees_cancels_simulation_before_payload_disclosure(cx: &mut gpui::TestAppContext) {
    check_pending_custom_simulation(cx, |root, window, cx| {
        root.walletconnect
            .walletconnect_gas_fee
            .max_priority_fee_input
            .update(cx, |input, cx| input.replace_all("3", window, cx));
    });
}

#[gpui::test]
fn replacing_rpc_route_cancels_simulation_before_payload_disclosure(cx: &mut gpui::TestAppContext) {
    check_pending_custom_simulation(cx, |root, _, cx| {
        let before = current_review(root, cx);
        let mut settings = deposit_settings();
        let chain = settings.chains.custom.get_mut(&CUSTOM_CHAIN).unwrap();
        chain.rpc_endpoints = vec!["http://127.0.0.1:2".to_owned().into()];
        root.apply_saved_request_settings(&settings, cx);
        assert_review_stale(root, &before, cx);
    });
}

#[gpui::test]
fn disabling_chain_cancels_simulation_before_payload_disclosure(cx: &mut gpui::TestAppContext) {
    check_pending_custom_simulation(cx, |root, _, cx| {
        let mut settings = deposit_settings();
        let chain = settings.chains.custom.get_mut(&CUSTOM_CHAIN).unwrap();
        chain.enabled = false;
        root.apply_saved_request_settings(&settings, cx);
    });
}

#[gpui::test]
fn signing_cannot_dispatch_another_simulation(cx: &mut gpui::TestAppContext) {
    check_pending_custom_simulation(cx, |root, _, cx| {
        assert!(current_review(root, cx).projection().is_none());
        let mut request = root.walletconnect.pending_requests["approval:7"].clone();
        request.account_source = Some(PublicAccountSource::HardwareDerived);
        root.walletconnect
            .start_request_approval_progress(&request.key, &request);
        root.begin_walletconnect_submission(&request.key, request.review_token);
        root.simulate_current_walletconnect_transaction(&request.key, cx);
    });
}

#[gpui::test]
fn only_a_new_revert_warning_invalidates_approval(cx: &mut gpui::TestAppContext) {
    use super::super::fee::WalletConnectSimulationError;
    let (send, mut pending) = mpsc::unbounded_channel();
    with_deposit(
        cx,
        1,
        |from| auto_reads(1, from, send),
        |root, cx, runtime| {
            root.update_in(cx, |root, _, cx| {
                root.simulate_current_walletconnect_transaction("approval:7", cx);
            });
            next_read(cx, runtime, &mut pending)
                .send(json!("0x64"))
                .unwrap();
            let _estimate = next_read(cx, runtime, &mut pending);
            root.update_in(cx, |root, _, cx| {
                let pending_review = current_review(root, cx);
                let state = root.walletconnect.walletconnect_fee_state.as_mut().unwrap();
                state.finish_simulation(
                    Err(WalletConnectSimulationError::Reverted(Arc::from(
                        "execution reverted",
                    ))),
                    None,
                    18,
                );
                assert_review_stale(root, &pending_review, cx);
                let warned = current_review(root, cx);
                assert!(warned.reviewed_transaction().is_none());
            });
        },
    );
}
