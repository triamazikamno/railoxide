use super::*;

use std::io::Read as _;
use std::sync::Mutex;

use wallet_ops::settings::{
    IndexedArtifactManifestSourceSetting, IndexedArtifactSourceModeSetting, build_site_list_source,
};

const PUBLIC_ONLY_CHAIN: u64 = 10;
const SITE_LISTS_IPNS_NAME: &str = "k51qzi5uqu5dicmabkge4lkunc4bkd198u9xicp5espmw5zdzbafkez7hyh5ft";

/// A gateway that records each request line and never answers, so a fetch stays in flight.
fn silent_gateway() -> (reqwest::Url, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let url = reqwest::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    std::thread::spawn(move || {
        let mut unanswered = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut head = [0; 1024];
            let read = stream.read(&mut head).unwrap_or(0);
            let line = String::from_utf8_lossy(&head[..read])
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned();
            recorded.lock().unwrap().push(line);
            unanswered.push(stream);
        }
    });
    (url, requests)
}

fn custom_source_settings(
    gateway: &reqwest::Url,
    site_lists_ipns_name: Option<&str>,
) -> wallet_ops::settings::WalletSettings {
    let mut settings = wallet_ops::settings::WalletSettings::default();
    settings.indexed_artifacts.source_mode = IndexedArtifactSourceModeSetting::Custom;
    settings.indexed_artifacts.publisher_pubkey = Some(format!("0x{}", "11".repeat(32)));
    settings.indexed_artifacts.manifest_source = Some(IndexedArtifactManifestSourceSetting::Url(
        "https://artifacts.example/manifest.json".to_owned(),
    ));
    settings.indexed_artifacts.site_lists_ipns_name = site_lists_ipns_name.map(str::to_owned);
    settings.poi.artifact.gateway_urls = vec![gateway.to_string()];
    settings
}

/// Drives the runtime until the gateway has seen `count` requests, then a little longer so an
/// extra one would show.
fn settled_requests(
    runtime: &tokio::runtime::Runtime,
    requests: &Mutex<Vec<String>>,
    count: usize,
) -> Vec<String> {
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while requests.lock().unwrap().len() < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("gateway requests");
        tokio::time::sleep(Duration::from_millis(200)).await;
    });
    requests.lock().unwrap().clone()
}

/// An unlocked fixture root whose remembered network has no Railgun support, so no chain load
/// opens its session store.
fn public_only_root<'a>(
    path: &std::path::Path,
    runtime: &tokio::runtime::Runtime,
    cx: &'a mut gpui::TestAppContext,
) -> (gpui::Entity<WalletRoot>, &'a mut gpui::VisualTestContext) {
    cx.update(gpui_component::init);
    let mut root = None;
    let (_host, cx) = cx.add_window_view(|window, cx| {
        let entity = crate::root::tests::public_accounts::fixture_root(path, runtime, window, cx);
        root = Some(entity.clone());
        gpui_component::Root::new(entity, window, cx)
    });
    let root = root.unwrap();
    root.update(cx, |root, _| {
        let ethereum = root.effective_chain_configs.get(1).unwrap().clone();
        let mut public_only = ethereum.clone();
        public_only.chain_id = PUBLIC_ONLY_CHAIN;
        public_only.railgun = None;
        root.effective_chain_configs = [ethereum, public_only].into_iter().collect();
        root.last_evm_chain = PUBLIC_ONLY_CHAIN;
    });
    (root, cx)
}

#[gpui::test]
fn public_only_unlock_starts_one_site_list_refresh_that_lock_stops(cx: &mut gpui::TestAppContext) {
    let path = temp_wallet_db_root("site-list-refresh");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = public_only_root(&path, &runtime, cx);
    let (gateway, requests) = silent_gateway();
    // The chain load the unlock starts for the remembered network.
    let unlock = |source: Option<wallet_ops::SiteListSource>, cx: &mut gpui::VisualTestContext| {
        root.update(cx, |root, cx| {
            root.site_list_source = source;
            root.ensure_chain_load(root.last_evm_chain, cx);
        });
    };

    // Without a site-lists name, or with indexed artifacts disabled, there is no source: unlock
    // opens no store and nothing is requested.
    let mut disabled = custom_source_settings(&gateway, Some(SITE_LISTS_IPNS_NAME));
    disabled.indexed_artifacts.source_mode = IndexedArtifactSourceModeSetting::Disabled;
    for settings in [custom_source_settings(&gateway, None), disabled] {
        unlock(build_site_list_source(&settings).unwrap(), cx);
        assert!(root.read_with(cx, |root, _| root.site_lists_receiver().is_none()));
    }
    runtime.block_on(tokio::time::sleep(Duration::from_millis(100)));
    assert!(requests.lock().unwrap().is_empty());

    // A second start before the store opens, as a chain load would make, shares the store and its
    // one refresh.
    let source = build_site_list_source(&custom_source_settings(
        &gateway,
        Some(SITE_LISTS_IPNS_NAME),
    ))
    .unwrap();
    assert!(source.is_some());
    unlock(source.clone(), cx);
    unlock(source, cx);
    let resolved = settled_requests(&runtime, &requests, 1);
    assert_eq!(resolved.len(), 1, "{resolved:?}");
    assert!(
        resolved[0].starts_with(&format!("GET /ipns/{SITE_LISTS_IPNS_NAME}")),
        "{resolved:?}"
    );
    // While the manifest fetch is in flight, the root reads the open store's held lists.
    root.read_with(cx, |root, _| {
        assert!(root.site_lists_receiver().is_some());
        assert!(root.held_site_lists().is_empty());
    });

    cx.update(|window, cx| root.update(cx, |root, cx| root.lock_vault(window, cx)));
    let (cleanups, db, poi) = root.read_with(cx, |root, _| {
        (
            root.wallet_sync_cleanup_tasks.clone(),
            root.vault_store.as_ref().unwrap().db(),
            root.poi_read_source.clone(),
        )
    });
    runtime.block_on(wait_for_wallet_sync_cleanups(cleanups));
    assert!(root.read_with(cx, |root, _| root.site_lists_receiver().is_none()));
    // The refresh ended with the store's shutdown: it holds the database no longer, and no
    // request follows.
    let reopened = WalletSessionStore::from_db(db, poi).expect("lock released the database");
    assert_eq!(settled_requests(&runtime, &requests, 1), resolved);
    runtime.block_on(reopened.shutdown());

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    let _ = fs::remove_dir_all(path);
}
