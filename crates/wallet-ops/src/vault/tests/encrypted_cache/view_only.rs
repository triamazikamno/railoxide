use super::*;
use crate::{
    DesktopWalletSyncStartPolicy, HttpContext, PoiReadSource, RpcChainRoute,
    ViewWalletChainSessionRequest, WalletSessionStore,
    rpc_broker::tests::{RpcMockGate, spawn_rpc_mock_with_gate},
    settings,
};
use futures_util::poll;
use serde_json::json;
use sync_service::WalletCacheStore;

fn save_candidate(
    store: &DesktopVaultStore,
    view: &Arc<DesktopViewSession>,
    metadata: WalletChainMetadataBundle,
) -> DesktopEncryptedWalletCacheStore {
    let chain_id = metadata.chain_id;
    let key = metadata.wallet_chain_uuid.parse().unwrap();
    let candidate =
        sample_sender_transaction_candidate(chain_id, &key, 0x21, 0x31, metadata.start_block + 10);
    let cache = DesktopEncryptedWalletCacheStore::new(store.db(), view, metadata).unwrap();
    cache
        .commit_sender_transaction_candidates_for_test(chain_id, &key, &[candidate], &[])
        .unwrap();
    cache
}

#[test]
fn view_only_copies_keep_independent_evidence_through_repair_and_deletion() {
    let (root, db, store) = desktop_store_with_vault();
    import_wallet_with_metadata(&store, TEST_WALLET_ID, "Owner");
    let first = import_observer(&store, "First", true);
    let second = import_observer(&store, "Second", false);
    let contract = "0x1111111111111111111111111111111111111111";
    let chain = |view: &DesktopViewSession| {
        store
            .wallet_chain_metadata_for_session(view, 0, 1, contract, 100)
            .unwrap()
    };
    let mut original = chain(&first);
    let copy = chain(&second);
    let first_key = original.wallet_chain_uuid.parse().unwrap();
    let second_key = copy.wallet_chain_uuid.parse().unwrap();
    let first_cache = save_candidate(&store, &first, original.clone());
    let second_cache = save_candidate(&store, &second, copy);
    store
        .rewind_wallet_chain_cache_with_session(&first, &mut original, 110)
        .unwrap();
    assert!(
        first_cache
            .list_sender_transaction_candidates(1, &first_key)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        second_cache
            .list_sender_transaction_candidates(1, &second_key)
            .unwrap()
            .len(),
        1
    );
    save_candidate(&store, &first, original);
    store
        .delete_wallet_for_session(&second, first.wallet_id())
        .unwrap();
    assert!(
        first_cache
            .list_sender_transaction_candidates(1, &first_key)
            .unwrap()
            .is_empty()
    );
    let reopened = Arc::new(
        store
            .load_view_session(TEST_PASSWORD, second.wallet_id())
            .unwrap(),
    );
    let remaining =
        DesktopEncryptedWalletCacheStore::new(db.clone(), &reopened, chain(&reopened)).unwrap();
    assert_eq!(
        remaining
            .list_sender_transaction_candidates(1, &second_key)
            .unwrap()
            .len(),
        1
    );
    drop((remaining, first_cache, second_cache, store, db));
    fs::remove_dir_all(root).unwrap();
}

async fn mock_chain(
    chain_id: u64,
    gate: Option<RpcMockGate>,
) -> (settings::EffectiveChainConfig, tokio::task::JoinHandle<()>) {
    let (url, server) = spawn_rpc_mock_with_gate(
        Arc::new(move |request| {
            let value = if request["method"] == "eth_chainId" { chain_id } else { 0 };
            json!({"jsonrpc":"2.0", "id":request["id"], "result": alloy::primitives::U64::from(value)})
        }),
        Arc::default(),
        Arc::default(),
        gate,
    ).await;
    let chains =
        settings::build_effective_chain_configs(&settings::WalletSettings::default()).unwrap();
    let mut chain = chains.get(chain_id).unwrap().clone();
    chain.rpc_route = RpcChainRoute::new(chain_id, vec![url]);
    let private = chain.railgun.as_mut().unwrap();
    private.archive_rpc_url = None;
    private.sync.quick_sync_endpoint = None;
    private.sync.indexed_artifact_source = None;
    (chain, server)
}

fn session_request(
    store: &DesktopVaultStore,
    poi: &PoiReadSource,
    view: &Arc<DesktopViewSession>,
    generation: u64,
    chain: &settings::EffectiveChainConfig,
) -> ViewWalletChainSessionRequest {
    let metadata = store.load_wallet_metadata_for_session(view).unwrap();
    ViewWalletChainSessionRequest {
        view_session: view.clone(),
        wallet_scope_generation: generation,
        chain_id: chain.chain_id,
        effective_chain: chain.clone(),
        sync_start_policy: DesktopWalletSyncStartPolicy::from(&metadata),
        init_block_number: None,
        sync_to_block: Some(0),
        use_indexed_wallet_catch_up: false,
        poi_read_source: poi.clone(),
        rewind_wallet_cache: false,
        progress_tx: None,
    }
}

#[tokio::test]
async fn disable_drains_admitted_startups_and_reopens_passively() {
    let (root, db, store) = desktop_store_with_vault();
    import_wallet_with_metadata(&store, TEST_WALLET_ID, "Owner");
    let view = import_observer(&store, "Observer", true);
    let poi = PoiReadSource::PoiProxy {
        rpc_url: url::Url::parse("http://127.0.0.1:1").unwrap().into(),
    };
    let sessions = WalletSessionStore::from_db(db.clone(), poi.clone()).unwrap();
    let http = HttpContext::direct_for_tests();
    let start = |view, generation, chain| {
        let request = session_request(&store, &poi, view, generation, chain);
        Box::pin(sessions.start_view_wallet_session_immediate(request, &http))
    };
    let (first, first_server) = mock_chain(1, None).await;
    let installed = start(&view, 1, &first).await.unwrap();
    let deployment = first.require_railgun().unwrap().deployment;
    assert_eq!(installed.start_block, deployment.deployment_block);
    assert!(installed.executor_owner().is_none());

    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        drain_during_startup(&store, &poi, &view, &sessions, &http, &installed),
    )
    .await
    .expect("both wallet registrations should retire");
    assert!(start(&view, 1, &first).await.is_err());

    store.set_view_only_proof_maintenance(&view, false).unwrap();
    let metadata = store
        .find_wallet_chain_metadata_for_session(&view, 0, 1, &deployment.contract.to_checksum(None))
        .unwrap()
        .unwrap();
    let checkpoint = deployment.deployment_block + 10;
    save_candidate(&store, &view, metadata)
        .replace_wallet_cache_atomically_for_test(
            &installed.cache_key.parse().unwrap(),
            &[],
            checkpoint,
            None,
        )
        .unwrap();
    let resumed = start(&view, 2, &first).await.unwrap();
    assert_eq!(resumed.cache_key, installed.cache_key);
    assert_eq!(resumed.handle.last_scanned(), Some(checkpoint));
    assert_eq!(
        resumed
            .observation_rx
            .borrow()
            .ppoi_workflow_status
            .unchecked,
        1
    );
    sessions.shutdown().await;
    first_server.abort();
    drop((installed, resumed, sessions, store, db));
    fs::remove_dir_all(root).unwrap();
}

async fn drain_during_startup(
    store: &DesktopVaultStore,
    poi: &PoiReadSource,
    view: &Arc<DesktopViewSession>,
    sessions: &WalletSessionStore,
    http: &HttpContext,
    installed: &crate::WalletSession,
) {
    let gate = RpcMockGate::default();
    let (second, second_server) = mock_chain(137, Some(gate.clone())).await;
    let request = session_request(store, poi, view, 1, &second);
    let mut starting = Box::pin(sessions.start_view_wallet_session_immediate(request, http));
    tokio::select! {
        () = gate.request_started.notified() => {}
        _ = &mut starting => panic!("second startup should be waiting for RPC identity"),
    }
    assert!(
        sessions
            .retire_wallet_scope(TEST_WALLET_ID, 1)
            .await
            .is_err()
    );
    let mut stop = Box::pin(sessions.retire_wallet_scope(view.wallet_id(), 1));
    assert!(poll!(stop.as_mut()).is_pending());
    gate.release_response.notify_one();
    let late = starting.await.unwrap();
    stop.await.unwrap();
    for session in [installed, &late] {
        assert!(
            session
                .sync_manager
                .wallet_handle(&session.chain_key, &session.cache_key)
                .await
                .is_none()
        );
        assert!(
            session
                .sync_manager
                .chain_handle(&session.chain_key)
                .await
                .is_some()
        );
    }
    second_server.abort();
}
