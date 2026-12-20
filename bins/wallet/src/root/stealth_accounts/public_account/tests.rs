use std::{collections::BTreeMap, sync::Arc, time::Duration};

use broadcaster_monitor_waku::WakuMonitorConfig;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, WeakEntity, Window, div,
};
use gpui_component::{Root, WindowExt};
use gpui_kit::test::TestWindowExt as _;
use ui::dialog::WalletDialogExt as _;
use wallet_ops::{
    BlockedShieldRefundGasReadiness, BlockedShieldRescueBlocker, BlockedShieldRescueInfo,
    BlockedShieldRescueUtxoId, BroadcasterFeePolicy, DesktopWalletSyncStartPolicy, PoiReadSource,
    PublicTransactionTracker, SelfBroadcastGasFeeQuote, TokenAnchorRateCache, UtxoOutput,
    UtxoPpoiState, ViewWalletChainSessionRequest, WalletSession, WalletSessionStore,
    settings::{
        EffectiveTokenRegistry, WalletSettings, WalletUiState, build_effective_chain_configs,
    },
    vault::{
        DesktopVaultStore, DesktopViewSession, ExecutorOperationId, ExecutorStore, KdfParams,
        PublicAccountMetadata, PublicAccountScope, PublicAccountSource, PublicAccountStatus,
        WalletSource,
    },
};
use zeroize::Zeroizing;

use crate::root::{
    ChainUtxoState, SpendAuthorizationLifetime, VaultState, WalletAppOptions,
    WalletMaintenanceController, WalletRoot, WalletRootDependencies, WalletStartupReady, WalletTab,
    public_action::PublicActionStepStatus,
    spend_authorization::SpendAuthorizationIntent,
    stealth_accounts::StealthAccountsView,
    utxo::{
        BlockedShieldRefundGasCheck, BlockedShieldRefundGasState, BlockedShieldRefundProgress,
        BlockedShieldRefundRegistration, BlockedShieldRescueRowState,
        blocked_shield_refund_action_available,
    },
};

const PASSWORD: &str = "public registration test password";
const WALLET_ID: &str = "public-registration-wallet";
const MNEMONIC: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

struct WalletTestWindow(Entity<WalletRoot>);

impl Render for WalletTestWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// What the tests here work on: a view-unlocked wallet on chain 1 with two stealth accounts,
/// in a window that draws the real overlay layers, with Stealth accounts open on its Public
/// tab.
struct StealthAccountsFixture {
    path: std::path::PathBuf,
    vault: Arc<DesktopVaultStore>,
    view_session: Arc<DesktopViewSession>,
    sessions: WalletSessionStore,
    session: Arc<WalletSession>,
    records: ExecutorStore,
    operations: [ExecutorOperationId; 2],
    recipient: alloy::primitives::Address,
    delegate: alloy::primitives::Address,
    host: Entity<Root>,
    root: Entity<WalletRoot>,
    panel: Entity<StealthAccountsView>,
}

/// Build the fixture's wallet and open its window. `runtime` is the test's Tokio runtime,
/// which the test has entered and shuts down after [`StealthAccountsFixture::close`].
fn stealth_accounts_fixture<'a>(
    runtime: &tokio::runtime::Runtime,
    cx: &'a mut TestAppContext,
) -> (StealthAccountsFixture, &'a mut VisualTestContext) {
    // Password verification wakes GPUI from Tokio's blocking pool.
    cx.executor().allow_parking();
    let path = std::env::temp_dir().join(format!(
        "railoxide-public-registration-{}",
        wallet_ops::vault::ExecutorOperationId::random()
            .unwrap()
            .opaque_id()
    ));
    let vault = Arc::new(DesktopVaultStore::open(path.clone()).unwrap());
    vault
        .create_vault_with_params(PASSWORD, KdfParams::new(1024, 1, 1))
        .unwrap();
    let metadata = vault
        .new_wallet_metadata(
            PASSWORD,
            WALLET_ID,
            0,
            WalletSource::Imported,
            "Test wallet",
        )
        .unwrap();
    vault
        .import_wallet_mnemonic_with_metadata(
            PASSWORD, WALLET_ID, 0, "english", MNEMONIC, &metadata,
        )
        .unwrap();
    let view_session = Arc::new(vault.load_view_session(PASSWORD, WALLET_ID).unwrap());
    let rpc_url = reqwest::Url::parse("http://127.0.0.1:1").unwrap();
    let poi = PoiReadSource::PoiProxy {
        rpc_url: rpc_url.clone().into(),
    };
    let http = wallet_ops::build_http_client(None).unwrap();
    let mut chain = build_effective_chain_configs(&WalletSettings::default())
        .unwrap()
        .get(1)
        .cloned()
        .unwrap();
    chain.rpc_route = wallet_ops::RpcChainRoute::new(1, vec![rpc_url]);
    chain.railgun.as_mut().unwrap().archive_rpc_url = None;
    chain.railgun.as_mut().unwrap().sync.quick_sync_endpoint = None;
    chain.railgun.as_mut().unwrap().sync.indexed_artifact_source = None;
    let sessions = WalletSessionStore::from_db(vault.db(), poi.clone()).unwrap();
    let session = Arc::new(
        runtime
            .block_on(sessions.start_view_wallet_session_immediate(
                ViewWalletChainSessionRequest {
                    view_session: view_session.clone(),
                    wallet_scope_generation: 0,
                    chain_id: 1,
                    effective_chain: chain.clone(),
                    sync_start_policy: DesktopWalletSyncStartPolicy::ImportedHistoricalBackfill,
                    init_block_number: Some(0),
                    sync_to_block: Some(0),
                    use_indexed_wallet_catch_up: false,
                    poi_read_source: poi.clone(),
                    rewind_wallet_cache: false,
                    progress_tx: None,
                },
                &http,
            ))
            .unwrap(),
    );
    let records = ExecutorStore::new(vault.db(), view_session.clone(), 1).unwrap();
    let recipient = alloy::primitives::Address::repeat_byte(0x42);
    let delegate = chain.accepted_executor_profile().unwrap().delegate();
    let operations = [0, 1].map(|index| {
        let (_, signer) = vault
            .executor_spend_signers_for_session(
                &mut vault.create_spend_grant(PASSWORD).unwrap(),
                &view_session,
                None,
                1,
                index,
            )
            .unwrap();
        if index == 0 {
            let operation = wallet_ops::vault::ExecutorOperationId::random().unwrap();
            records
                .reserve(
                    operation,
                    delegate,
                    Some(&format!("Unshield 0.001 WETH → {recipient} (unwrap)")),
                    &[],
                )
                .unwrap();
            records.bind_address(operation, signer.address()).unwrap();
            operation
        } else {
            records
                .restore_index(index, signer.address(), delegate, &[])
                .unwrap()
                .operation()
        }
    });

    cx.update(gpui_component::init);
    cx.update(ui::theme::apply_zenburn_component_theme);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let monitor_state = broadcaster_monitor::shared();
        let (events, event_rx) = broadcaster_monitor::event_channel(1);
        let cache = Arc::new(TokenAnchorRateCache::new());
        let tokens = EffectiveTokenRegistry {
            tokens: BTreeMap::new(),
        };
        // The registration flow needs no live price, relay, or RPC services.
        let refresh = wallet_ops::spawn_token_anchor_refresh_worker(
            runtime.handle(),
            cache.clone(),
            Vec::new(),
            std::iter::empty().collect(),
            tokens.clone(),
            http.clone(),
        );
        let monitor = cx.new(|cx| {
            broadcaster_monitor_gpui::BroadcasterMonitorPane::new(
                monitor_state.clone(),
                event_rx.clone(),
                &[1],
                1,
                Vec::new(),
                Arc::new(|_, _| None),
                window,
                cx,
            )
        });
        let logs = cx.new(|cx| ui::logs::LogsPane::new(ui::logs::LogStore::new(1), window, cx));
        let maintenance = cx.new(|_| WalletMaintenanceController::new(runtime.handle().clone()));
        let root = cx.new(|cx| {
            let mut root = WalletRoot::new(
                WalletStartupReady {
                    http,
                    waku_config: WakuMonitorConfig::default(),
                    monitor_event_tx: events,
                    vault_store: vault.clone(),
                    chain_ids: vec![1],
                    initial_chain_id: 1,
                    ui_state: WalletUiState::default(),
                    effective_chain_configs: std::iter::once(chain).collect(),
                    effective_token_registry: tokens,
                    public_balance_refresh_interval: Duration::from_mins(1),
                    auto_lock_timeout: None,
                    public_broadcaster_policy: BroadcasterFeePolicy::default(),
                    public_broadcaster_response_timeout: Duration::from_secs(30),
                    public_broadcaster_republish_interval: Duration::from_secs(5),
                    default_allow_suspicious_broadcasters: false,
                    mimic_railway_shields_by_default: false,
                    poi_read_source: poi,
                    site_list_source: None,
                },
                WalletRootDependencies {
                    options: WalletAppOptions {
                        db_path: path.clone(),
                    },
                    public_transaction_tracker: PublicTransactionTracker::default(),
                    runtime: runtime.handle().clone(),
                    monitor_state,
                    monitor_event_rx: event_rx,
                    monitor,
                    public_broadcaster_anchor_cache: cache,
                    public_broadcaster_anchor_refresh: refresh,
                    logs,
                    startup_root: &WeakEntity::new_invalid(),
                    maintenance_controller: &maintenance,
                },
                window,
                cx,
            );
            root.vault_state = VaultState::ViewUnlocked;
            root.view_session = Some(view_session.clone());
            root.selected_wallet_id = Some(WALLET_ID.into());
            root.wallet_metadata = vec![metadata];
            root.active_wallet_tab = WalletTab::Public;
            root.focus_vault_input_on_render = false;
            let observation = session.observation_rx.borrow().clone();
            root.chain_states.insert(
                1,
                ChainUtxoState::Ready {
                    snapshot: observation.snapshot,
                    session: session.clone(),
                    observer_token: root.wallet_sync_lifecycle.prepare_startup(1).observer_token,
                    sync_tip: *session.sync_tip_rx.borrow(),
                    poi_refreshing: false,
                    ppoi_workflow_status: observation.ppoi_workflow_status,
                },
            );
            root.ensure_stealth_accounts(window, cx);
            root.stealth_accounts.as_mut().unwrap().open = true;
            root
        });
        let shell = cx.new(|_| WalletTestWindow(root));
        Root::new(shell, window, cx)
    });
    let root = host.read_with(cx, |host, cx| {
        host.view()
            .clone()
            .downcast::<WalletTestWindow>()
            .unwrap()
            .read(cx)
            .0
            .clone()
    });
    let panel = root.read_with(cx, |root, _| {
        root.stealth_accounts.as_ref().unwrap().view.clone()
    });
    (
        StealthAccountsFixture {
            path,
            vault,
            view_session,
            sessions,
            session,
            records,
            operations,
            recipient,
            delegate,
            host,
            root,
            panel,
        },
        cx,
    )
}

impl StealthAccountsFixture {
    /// Close the window and stop the wallet session. Returns the vault directory, which the
    /// test removes once it has shut `runtime` down.
    fn close(
        self,
        runtime: &tokio::runtime::Runtime,
        cx: &mut VisualTestContext,
    ) -> std::path::PathBuf {
        cx.update(|window, cx| {
            self.root.update(cx, WalletRoot::clear_stealth_accounts);
            window.remove_window();
        });
        runtime.block_on(async {
            self.session.stop().await.unwrap();
            self.sessions.shutdown().await;
        });
        drop((
            self.host,
            self.root,
            self.panel,
            self.records,
            self.session,
            self.sessions,
            self.view_session,
            self.vault,
        ));
        cx.run_until_parked();
        self.path
    }
}

#[gpui::test]
fn account_copy_controls_and_add_to_public_authorization(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let (root, panel, records) = (&fixture.root, &fixture.panel, &fixture.records);
    let (operations, recipient, delegate) =
        (fixture.operations, fixture.recipient, fixture.delegate);
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.opened = true;
            panel.filter = super::super::view::AccountFilter::All;
            panel.refresh_visible(cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let operation = operations[0].opaque_id();
    let address = records
        .records()
        .unwrap()
        .into_iter()
        .find(|record| record.operation() == operations[0])
        .unwrap()
        .address()
        .unwrap();
    let copy = cx
        .debug_bounds(format!("stealth-row-address-{operation}").leak())
        .expect("copy control is rendered");
    cx.simulate_click(copy.center(), gpui::Modifiers::none());
    assert_eq!(
        cx.read_from_clipboard().unwrap().text(),
        Some(address.to_checksum(None))
    );
    assert!(
        panel.read_with(cx, |panel, _| panel.expanded.is_none()),
        "Copy must not expand the account"
    );
    let row = cx
        .debug_bounds(format!("stealth-row-{operation}").leak())
        .unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.expanded),
        Some(operations[0]),
        "Clicking the summary row expands its account"
    );
    assert!(cx.debug_bounds("stealth-inspector-recover").is_none());
    panel.update(cx, |panel, cx| {
        let assets = &mut panel.observations.entry(operations[0]).or_default().assets;
        assets
            .entry(wallet_ops::ExecutorAsset::Erc20(recipient))
            .or_default();
        assets
            .entry(wallet_ops::ExecutorAsset::Erc20(delegate))
            .or_default();
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let check = cx.debug_bounds("stealth-check-balances").unwrap();
    cx.simulate_click(check.center(), gpui::Modifiers::none());
    panel.read_with(cx, |panel, _| {
        assert!(panel.job.is_some());
        let assets = &panel.observations[&operations[0]].assets;
        assert_eq!(assets.len(), 3);
        assert!(
            assets.values().all(
                |balance| balance.attempt == super::super::observations::CheckAttempt::Checking
            )
        );
    });
    panel.update(cx, |panel, cx| {
        panel.stop_work(cx);
        panel.observations.clear();
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_click(copy.center(), gpui::Modifiers::none());
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.expanded),
        Some(operations[0]),
        "Copy must not collapse the account"
    );
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(panel.read_with(cx, |panel, _| panel.expanded.is_none()));
    // Status pills must fit their content.
    let status = cx
        .debug_bounds(format!("stealth-outcome-{operation}").leak())
        .unwrap();
    assert!(
        status.size.width < gpui::px(130.),
        "Status badge stretched across its column: {status:?}"
    );
    // Each action signed at a consumed nonce has a row. The submitted one is identified by
    // its transaction.
    let winner = alloy::primitives::B256::repeat_byte(32);
    let transaction = alloy::primitives::B256::repeat_byte(40);
    let superseded = alloy::primitives::B256::repeat_byte(31);
    panel.update(cx, |panel, cx| {
        use alloy::{
            eips::BlockNumHash,
            primitives::{Bytes, U256},
        };
        use wallet_ops::vault::{
            ExecutorNonceObservation, ExecutorNonceWatermark, ExecutorPayloadContext,
            ExecutorPayloadPurpose, IssuedExecutorPayload,
        };
        let block = BlockNumHash::new(25_990_899, transaction);
        let payloads = [superseded, winner].map(|hash| {
            let mut payload = serde_json::to_value(IssuedExecutorPayload::new(
                U256::ZERO,
                delegate,
                hash,
                ExecutorPayloadPurpose::Operation,
                ExecutorPayloadContext::new(
                    Bytes::new(),
                    ExecutorNonceObservation::new(block, U256::ZERO),
                    Vec::new(),
                ),
            ))
            .unwrap();
            if hash == winner {
                payload["transaction_hashes"] = serde_json::json!([transaction]);
            }
            payload
        });
        let record = panel
            .records
            .iter_mut()
            .find(|record| record.operation() == operations[0])
            .unwrap();
        let mut saved = serde_json::to_value(&*record).unwrap();
        saved["issued"] = serde_json::json!(payloads);
        saved["nonce_watermark"] =
            serde_json::json!(ExecutorNonceWatermark::new(U256::ONE, block.number));
        *record = serde_json::from_value(saved).unwrap();
        cx.notify();
    });
    let expand = cx
        .debug_bounds(format!("stealth-expand-{operation}").leak())
        .unwrap();
    cx.simulate_click(expand.center(), gpui::Modifiers::none());
    // The menu must stay reachable in narrow panels and with enlarged text.
    for (width, rem) in [(1600., 16.), (940., 16.), (1175., 20.)] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
        cx.update(|window, cx| {
            gpui_component::Theme::global_mut(cx).font_size = gpui::px(rem);
            window.set_rem_size(gpui::px(rem));
            window.draw(cx).clear(cx);
        });
        let card = cx.debug_bounds("stealth-accounts-card").unwrap();
        let balances = cx.debug_bounds("stealth-balances").unwrap();
        let payloads = cx.debug_bounds("stealth-payloads").unwrap();
        assert_eq!(
            balances.left(),
            payloads.left(),
            "Inspector tables share a leading edge"
        );
        assert_eq!(
            balances.right(),
            payloads.right(),
            "Inspector tables share a trailing edge"
        );
        if width > 1500. {
            let summary = cx.debug_bounds("stealth-outcome-summary").unwrap();
            let details = cx.debug_bounds("stealth-account-details").unwrap();
            assert!(
                balances.left() >= summary.right() && payloads.left() >= details.right(),
                "Inspector tables must stay to the right of their summaries"
            );
            assert_eq!(balances.top(), summary.top());
            assert_eq!(payloads.top(), details.top());
            assert!(
                payloads.size.width < card.size.width - gpui::px(100.),
                "Wide windows must not stretch the inspector tables"
            );
        }

        let copy = cx
            .debug_bounds(format!("stealth-transaction-{winner}-{transaction}").leak())
            .unwrap();
        assert!(
            copy.right() <= card.right(),
            "Mined transaction is clipped at {width}px with {rem}px text: {copy:?}, {card:?}"
        );
        cx.simulate_event(gpui::ScrollEvent {
            position: card.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-5000.))),
            ..Default::default()
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let copy = cx
            .debug_bounds(format!("stealth-transaction-{winner}-{transaction}").leak())
            .unwrap();
        assert!(
            copy.top() >= card.top() && copy.bottom() <= card.bottom(),
            "Transaction copy must scroll into view: {copy:?}, {card:?}"
        );
        cx.simulate_click(copy.center(), gpui::Modifiers::none());
        assert_eq!(
            cx.read_from_clipboard().unwrap().text(),
            Some(transaction.to_string())
        );
        cx.simulate_event(gpui::ScrollEvent {
            position: card.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(5000.))),
            ..Default::default()
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let check = cx.debug_bounds("stealth-check-balances").unwrap();
        assert!(
            check.right() <= card.right() && check.left() >= card.left(),
            "Account balance check is clipped at {width}px with {rem}px text: {check:?}, {card:?}"
        );
        let menu = cx
            .debug_bounds(format!("stealth-row-menu-{operation}").leak())
            .unwrap();
        assert!(
            menu.right() <= card.right(),
            "Account menu is clipped at {width}px with {rem}px text: {menu:?}, card: {card:?}"
        );
        let expand = cx
            .debug_bounds(format!("stealth-expand-{operation}").leak())
            .unwrap();
        assert!(
            expand.left() >= menu.right(),
            "The caret must follow the menu: {expand:?}, menu: {menu:?}"
        );
        assert!(
            expand.right() <= card.right(),
            "Account caret is clipped at {width}px with {rem}px text: {expand:?}, card: {card:?}"
        );
    }
    // Below the account table's minimum width, its row actions remain scrollable.
    cx.simulate_resize(gpui::size(gpui::px(800.), gpui::px(900.)));
    cx.update(|window, cx| {
        gpui_component::Theme::global_mut(cx).font_size = gpui::px(16.);
        window.set_rem_size(gpui::px(16.));
        window.draw(cx).clear(cx);
    });
    let card = cx.debug_bounds("stealth-accounts-card").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: card.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(-5000.), gpui::px(0.))),
        ..Default::default()
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let expand = cx
        .debug_bounds(format!("stealth-expand-{operation}").leak())
        .unwrap();
    assert!(expand.left() >= card.left() && expand.right() <= card.right());
    cx.simulate_click(expand.center(), gpui::Modifiers::none());
    assert!(panel.read_with(cx, |panel, _| panel.expanded.is_none()));
    cx.simulate_click(expand.center(), gpui::Modifiers::none());
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    cx.update(|window, cx| {
        gpui_component::Theme::global_mut(cx).font_size = gpui::px(16.);
        window.set_rem_size(gpui::px(16.));
        window.draw(cx).clear(cx);
    });
    panel.update(cx, |panel, cx| {
        panel.reload_records();
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let expand = cx
        .debug_bounds(format!("stealth-expand-{operation}").leak())
        .unwrap();
    cx.simulate_click(expand.center(), gpui::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    // Both menu entry points share the local Hide/Unhide command.
    let other = operations[1].opaque_id();
    let menu = cx
        .debug_bounds(format!("stealth-row-menu-{other}").leak())
        .unwrap();
    cx.simulate_click(menu.center(), gpui::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("up enter");
    assert!(
        records
            .records()
            .unwrap()
            .iter()
            .find(|record| record.operation() == operations[1])
            .unwrap()
            .is_hidden()
    );
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.show_hidden = true;
            panel.refresh_visible(cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let row = cx
        .debug_bounds(format!("stealth-row-{other}").leak())
        .unwrap();
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: row.center(),
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Right,
        position: row.center(),
        ..Default::default()
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("up enter");
    assert!(
        !records
            .records()
            .unwrap()
            .iter()
            .find(|record| record.operation() == operations[1])
            .unwrap()
            .is_hidden()
    );
    cx.update(|window, cx| window.draw(cx).clear(cx));
    // Recover is reachable from the row menu only through a completed positive balance.
    // Load one into the view fixture as a check would have left it, without starting one.
    panel.update(cx, |panel, cx| {
        use super::super::observations::{BalanceObservation, BalanceValue, CheckAttempt};
        use alloy::{
            eips::BlockNumHash,
            primitives::{B256, U256},
        };
        panel
            .observations
            .entry(operations[1])
            .or_default()
            .assets
            .insert(
                wallet_ops::ExecutorAsset::Erc20(recipient),
                BalanceObservation {
                    value: Some(BalanceValue {
                        amount: U256::ONE,
                        block: BlockNumHash::new(10, B256::repeat_byte(10)),
                        checked_at: std::time::SystemTime::now(),
                    }),
                    attempt: CheckAttempt::Available,
                    attempted_at: None,
                },
            );
        panel.refresh_visible(cx);
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    // Right-click targets the clicked account, without checking it implicitly.
    let row = cx
        .debug_bounds(format!("stealth-row-{}", operations[1].opaque_id()).leak())
        .unwrap();
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: row.center(),
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Right,
        position: row.center(),
        ..Default::default()
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(panel.read_with(cx, |panel, _| panel.job.is_none()
        && panel.observations.len() == 1
        && panel.observations[&operations[1]].assets.values().all(
            |balance| balance.attempt == super::super::observations::CheckAttempt::Available
        )));
    assert!(panel.read_with(cx, |panel, _| panel.expanded.is_none()));
    cx.simulate_keystrokes("down down enter");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.selected),
        Some(operations[1])
    );
    assert!(cx.update(WindowExt::has_active_dialog));
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(!cx.update(WindowExt::has_active_dialog));
    // Recovery returns focus to the row menu, which can reopen from the keyboard.
    cx.simulate_keystrokes("enter");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("down down enter");
    assert!(cx.update(WindowExt::has_active_dialog));
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    panel.update(cx, |panel, cx| {
        panel.observations.clear();
        panel.refresh_visible(cx);
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let expand = cx
        .debug_bounds(format!("stealth-expand-{operation}").leak())
        .unwrap();
    cx.simulate_click(expand.center(), gpui::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.expanded),
        Some(operations[0]),
        "The caret must toggle once, without also triggering the row"
    );
    cx.update(|window, cx| {
        panel.read(cx).recover_focus.clone().focus(window, cx);
        window.focus_next(cx);
        window.focus_next(cx);
        window.draw(cx).clear(cx);
    });
    for (key, expanded) in [("space", None), ("enter", Some(operations[0]))] {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(panel.read_with(cx, |panel, _| panel.expanded), expanded);
    }
    for (id, expected) in [
        (
            format!("stealth-inspector-recipient-{operation}"),
            recipient,
        ),
        (format!("stealth-delegate-{operation}"), delegate),
    ] {
        let copy = cx
            .debug_bounds(id.leak())
            .expect("copy control is rendered");
        cx.simulate_click(copy.center(), gpui::Modifiers::none());
        assert_eq!(
            cx.read_from_clipboard().unwrap().text(),
            Some(expected.to_checksum(None))
        );
    }
    // Adding an asset is account-local and never starts a balance check.
    // The dialog owns validation, keyboard submission and focus restoration.
    {
        use gpui::Focusable as _;
        use wallet_ops::ExecutorAsset;

        let choose_custom = |cx: &mut gpui::VisualTestContext| {
            cx.simulate_keystrokes("enter");
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.simulate_input("custom");
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let add = cx.debug_bounds("stealth-add-token").unwrap();
        cx.simulate_click(add.center(), gpui::Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.update(WindowExt::has_active_dialog));
        choose_custom(cx);
        cx.simulate_input(&recipient.to_checksum(None));
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(panel.read(cx).add_token_focus.contains_focused(window, cx));
            assert!(panel.read(cx).observations.is_empty());
        });

        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.update(WindowExt::has_active_dialog));
        choose_custom(cx);
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.update(WindowExt::has_active_dialog));
        assert!(panel.read_with(cx, |panel, _| panel.error.is_some()
            && panel.observations.is_empty()));
        cx.simulate_input(&recipient.to_checksum(None));
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(!cx.update(WindowExt::has_active_dialog));
        panel.read_with(cx, |panel, _| {
            let assets = &panel.observations[&operations[0]].assets;
            assert_eq!(assets.len(), 1);
            assert!(assets[&ExecutorAsset::Erc20(recipient)].value.is_none());
            assert!(!panel.observations.contains_key(&operations[1]));
            assert!(panel.job.is_none());
        });

        // Clicking Add token must submit even while the known-token selector
        // retains focus after a selection.
        let known = alloy::primitives::Address::repeat_byte(0x43);
        let known_key = (1, known.to_string());
        root.update(cx, |root, _| {
            root.effective_token_registry.tokens.insert(
                known_key.clone(),
                wallet_ops::settings::EffectiveTokenInfo {
                    chain_id: 1,
                    token_address: known.to_string(),
                    symbol: "Known token".into(),
                    decimals: 18,
                    icon_path: None,
                    price_anchor: None,
                    built_in: false,
                },
            );
        });
        let add = cx.debug_bounds("stealth-add-token").unwrap();
        cx.simulate_click(add.center(), gpui::Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_input("Known token");
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.update(WindowExt::has_active_dialog));
        let submit = cx.debug_bounds("stealth-add-token-submit").unwrap();
        cx.simulate_click(submit.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
            assert!(!window.has_active_dialog(cx));
            assert!(panel.read(cx).add_token_focus.contains_focused(window, cx));
        });
        panel.update(cx, |panel, _| {
            let assets = &mut panel.observations.get_mut(&operations[0]).unwrap().assets;
            assert!(
                assets
                    .remove(&ExecutorAsset::Erc20(known))
                    .unwrap()
                    .value
                    .is_none()
            );
            assert!(panel.job.is_none());
        });
        root.update(cx, |root, _| {
            root.effective_token_registry.tokens.remove(&known_key);
        });

        // A second account can add an NFT without changing the first account.
        panel.update(cx, |panel, cx| {
            panel.expanded = Some(operations[1]);
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let add = cx.debug_bounds("stealth-add-token").unwrap();
        cx.simulate_click(add.center(), gpui::Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let nft = cx.debug_bounds("stealth-asset-kind-erc721").unwrap();
        cx.simulate_click(nft.center(), gpui::Modifiers::none());
        cx.update(|window, cx| {
            panel
                .read(cx)
                .token_address
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_input(&recipient.to_checksum(None));
        cx.update(|window, cx| {
            panel
                .read(cx)
                .token_id
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_input("42");
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(!cx.update(WindowExt::has_active_dialog));
        panel.update(cx, |panel, cx| {
            assert!(panel.observations[&operations[1]].assets.contains_key(
                &ExecutorAsset::Erc721 {
                    collection: recipient,
                    token_id: alloy::primitives::U256::from(42)
                }
            ));
            assert_eq!(panel.observations[&operations[0]].assets.len(), 1);
            assert!(panel.job.is_none());
            panel.observations.clear();
            panel.expanded = Some(operations[0]);
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    // The summary shows only completed positive observations, independent of
    // retries. The inspector still exposes every asset and its attempt state.
    {
        use super::super::observations::{BalanceObservation, BalanceValue, CheckAttempt};
        use alloy::{eips::BlockNumHash, primitives::U256};
        use wallet_ops::ExecutorAsset;

        let token = ExecutorAsset::Erc20(recipient);
        let label = super::super::asset_label(token);
        let summary = format!("stealth-row-asset-{operation}-{label}").leak();
        let inspector = format!("stealth-asset-address-{operation}-{label}").leak();
        for (amount, attempt, visible) in [
            (Some(U256::ZERO), CheckAttempt::Available, false),
            (Some(U256::ZERO), CheckAttempt::Checking, false),
            (Some(U256::from(1)), CheckAttempt::Checking, true),
            (None, CheckAttempt::Checking, false),
            (Some(U256::ZERO), CheckAttempt::Unavailable, false),
            (Some(U256::ZERO), CheckAttempt::Stopped, false),
            (Some(U256::from(1)), CheckAttempt::Unavailable, true),
            (None, CheckAttempt::Unavailable, false),
        ] {
            cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    panel
                        .observations
                        .entry(operations[0])
                        .or_default()
                        .assets
                        .insert(
                            token,
                            BalanceObservation {
                                value: amount.map(|amount| BalanceValue {
                                    amount,
                                    block: BlockNumHash::default(),
                                    checked_at: std::time::SystemTime::now(),
                                }),
                                attempt,
                                attempted_at: Some(std::time::SystemTime::now()),
                            },
                        );
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            assert_eq!(cx.debug_bounds(summary).is_some(), visible);
            assert!(cx.debug_bounds(inspector).is_some());
            let recover = cx.debug_bounds("stealth-inspector-recover");
            assert_eq!(
                recover.is_some(),
                visible,
                "Recovery requires an observed positive balance"
            );
            if let Some(recover) = recover {
                cx.simulate_click(recover.center(), gpui::Modifiers::none());
                cx.update(|window, cx| window.draw(cx).clear(cx));
                assert!(cx.update(WindowExt::has_active_dialog));
                assert!(!cx.update(WindowExt::has_active_sheet));
                assert_eq!(
                    panel.read_with(cx, |panel, cx| panel.recovery.amount.read(cx).value()),
                    "1"
                );
                let native = cx.debug_bounds("stealth-native-funding").unwrap();
                cx.simulate_click(native.center(), gpui::Modifiers::none());
                assert!(!panel.read_with(cx, |panel, _| panel.recovery.native_funding));
                cx.simulate_keystrokes("escape");
                cx.update(|window, cx| window.draw(cx).clear(cx));
                assert!(!cx.update(WindowExt::has_active_dialog));
            }
            assert!(panel.read_with(cx, |panel, _| panel.job.is_none()));
        }
        // Each operation client the wallet opens from here on is counted.
        let opens = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&opens);
        root.update(cx, |root, _| {
            root.http = wallet_ops::HttpContext::with_rpc_client_for_tests(
                reqwest::Client::new(),
                wallet_ops::WalletNetworkMode::Direct,
            )
            .with_operation_clients_for_tests(move || {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(wallet_ops::OperationHttpClient::for_tests(
                    reqwest::Client::new(),
                    wallet_ops::OperationNetworkIsolation::Unavailable(
                        wallet_ops::WalletNetworkMode::Direct,
                    ),
                ))
            });
        });
        let opened = || opens.load(std::sync::atomic::Ordering::SeqCst);
        // Selecting another asset replaces the amount with its balance. Native
        // funding also follows balance changes while the modal remains open.
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                for (asset, amount) in [
                    (
                        ExecutorAsset::Native,
                        U256::from(2_000_000_000_000_000_000u64),
                    ),
                    (token, U256::from(3)),
                ] {
                    panel
                        .observations
                        .entry(operations[0])
                        .or_default()
                        .assets
                        .insert(
                            asset,
                            BalanceObservation {
                                value: Some(BalanceValue {
                                    amount,
                                    block: BlockNumHash::default(),
                                    checked_at: std::time::SystemTime::now(),
                                }),
                                attempt: CheckAttempt::Available,
                                attempted_at: None,
                            },
                        );
                }
                panel.open_recovery(operations[0], Some(token), None, window, cx);
            });
            window.draw(cx).clear(cx);
        });
        assert_eq!(
            panel.read_with(cx, |panel, cx| panel.recovery.amount.read(cx).value()),
            "3"
        );
        assert!(panel.read_with(cx, |panel, _| panel.recovery.native_funding));
        for (width, rem) in [(1600., 16.), (720., 20.)] {
            cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
            cx.update(|window, cx| {
                window.set_rem_size(gpui::px(rem));
                window.draw(cx).clear(cx);
            });
            let form = cx.debug_bounds("stealth-recovery-form").unwrap();
            assert!(form.left() >= gpui::px(0.) && form.right() <= gpui::px(width));
            assert!((form.center().x - gpui::px(width / 2.)).abs() < gpui::px(24.));
            let native = cx.debug_bounds("stealth-native-funding").unwrap();
            let paid = cx.debug_bounds("stealth-paid-funding").unwrap();
            assert!((native.right() - paid.left()).abs() <= gpui::px(1.));
            cx.simulate_click(paid.center(), gpui::Modifiers::none());
            assert!(!panel.read_with(cx, |panel, _| panel.recovery.native_funding));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let native = cx.debug_bounds("stealth-native-funding").unwrap();
            cx.simulate_click(native.center(), gpui::Modifiers::none());
            assert!(panel.read_with(cx, |panel, _| panel.recovery.native_funding));
        }
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        cx.update(|window, cx| {
            window.set_rem_size(gpui::px(16.));
            window.draw(cx).clear(cx);
        });
        super::super::recovery::exercise_native_gas_editor(panel, cx);
        let selector = cx.debug_bounds("stealth-recovery-select").unwrap();
        cx.simulate_click(selector.center(), gpui::Modifiers::none());
        cx.simulate_keystrokes("up enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            panel.read_with(cx, |panel, _| panel.recovery.asset),
            Some(ExecutorAsset::Native)
        );
        assert_eq!(
            panel.read_with(cx, |panel, cx| panel.recovery.amount.read(cx).value()),
            "2"
        );
        // Enter submits the ready form only from an input. A focused control takes it instead.
        let press = |cx: &mut gpui::VisualTestContext, key: &'static str| {
            let keystroke = gpui::Keystroke::parse(key).unwrap();
            cx.simulate_event(gpui::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            cx.simulate_event(gpui::KeyUpEvent { keystroke });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        // Walks back from the amount: the asset, Close, Recover, then the max tip pencil.
        let focus_before_amount = |cx: &mut gpui::VisualTestContext, stops: usize| {
            cx.update(|window, cx| {
                panel.update(cx, |panel, cx| panel.focus_recovery_amount(window, cx));
            });
            for _ in 0..stops {
                press(cx, "shift-tab");
            }
        };
        panel.update(cx, |panel, cx| {
            panel.recovery.gas_quote = Some(SelfBroadcastGasFeeQuote {
                observed_fee_model: None,
                rpc_gas_price: 1_000_000_000,
                current_base_fee_per_gas: None,
                suggested_max_fee_per_gas: 1_000_000_000,
                suggested_max_priority_fee_per_gas: 1_000_000_000,
            });
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        focus_before_amount(cx, 4);
        assert!(!cx.update(WindowExt::has_focused_input));
        press(cx, "enter");
        assert!(
            cx.update(WindowExt::has_focused_input),
            "Enter on the pencil opens its field"
        );
        assert!(panel.read_with(cx, |panel, _| panel.pending_authorization.is_none()));

        focus_before_amount(cx, 0);
        press(cx, "enter");
        assert!(
            panel.read_with(cx, |panel, _| panel.pending_authorization.is_some()),
            "Enter in the amount requests the review"
        );
        press(cx, "escape");
        assert!(panel.read_with(cx, |panel, _| panel.pending_authorization.is_none()));
        assert!(cx.update(WindowExt::has_active_dialog));

        focus_before_amount(cx, 2);
        press(cx, "enter");
        assert!(
            !cx.update(WindowExt::has_active_dialog),
            "Enter on Close closes"
        );
        assert!(panel.read_with(cx, |panel, _| panel.pending_authorization.is_none()));
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_recovery(operations[0], Some(ExecutorAsset::Native), None, window, cx);
            });
            window.draw(cx).clear(cx);
        });
        panel.update(cx, |panel, cx| {
            panel
                .observations
                .get_mut(&operations[0])
                .unwrap()
                .assets
                .get_mut(&ExecutorAsset::Native)
                .unwrap()
                .value
                .as_mut()
                .unwrap()
                .amount = U256::ZERO;
            cx.notify();
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert!(!panel.read_with(cx, |panel, _| panel.recovery.native_funding));
        // Offers arriving after the form opens appear without a load action and
        // use the same searchable picker as Private send/unshield.
        let mut offer = crate::root::tests::fee_row(1, recipient, "recovery-offer");
        offer.relay_adapt_7702 = Some(delegate);
        root.update(cx, |root, cx| {
            let ChainUtxoState::Ready { snapshot, .. } = root.chain_states.get_mut(&1).unwrap()
            else {
                panic!("ready session")
            };
            *snapshot = Arc::new(wallet_ops::ListUtxosOutput {
                chain_id: 1,
                cache_key: "recovery-test".into(),
                utxo_count: 1,
                unspent_count: 1,
                spent_count: 0,
                local_pending_spent_count: 0,
                utxos: vec![crate::root::tests::unshield_utxo_output(
                    recipient,
                    100_000_000,
                    0,
                    1,
                )],
                totals: vec![wallet_ops::TokenTotal {
                    token: recipient.to_string(),
                    total: "100000000".into(),
                    poi_verified_total: "100000000".into(),
                }],
            });
            root.monitor_state.write().upsert_fee(offer.clone());
            cx.notify();
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(
            panel.read_with(cx, |panel, _| panel
                .recovery_picker_context()
                .unwrap()
                .candidates
                .len()),
            1
        );
        cx.update(|window, cx| {
            root.update(cx, |root, cx| {
                root.open_broadcaster_picker_for_target(
                    crate::root::broadcaster_picker::BroadcasterPickerTarget::Recovery(
                        panel.downgrade(),
                    ),
                    "Recovery",
                    1,
                    recipient,
                    window,
                    cx,
                );
            });
            window.draw(cx).clear(cx);
        });
        assert_eq!(
            root.read_with(cx, |root, cx| root
                .broadcaster_picker_dialog_snapshot(cx)
                .unwrap()
                .total_count),
            1
        );
        offer.fee_expiration = std::time::UNIX_EPOCH;
        root.update(cx, |root, _| {
            root.monitor_state.write().upsert_fee(offer);
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert!(panel.read_with(cx, |panel, _| {
            panel
                .recovery_picker_context()
                .unwrap()
                .candidates
                .is_empty()
        }));
        assert_eq!(
            root.read_with(cx, |root, cx| root
                .broadcaster_picker_dialog_snapshot(cx)
                .unwrap()
                .total_count),
            0
        );
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.update(WindowExt::has_active_dialog),
            "closing the picker retains recovery"
        );
        check_recovery_broadcaster_filters(panel, cx, press);
        // Authorized preparation opens progress over the form. Dismissing it
        // must not let an asynchronous failure reopen progress or review.
        let begin_preparation =
            |cx: &mut gpui::VisualTestContext| {
                cx.update(|window, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.continue_recovery(
                        crate::root::stealth_accounts::recovery::RecoveryAuthorization::Prepare {
                            approval: Arc::new(panel.owner.recovery_approval(
                                operations[0],
                                ExecutorAsset::Native,
                                U256::ONE,
                                wallet_ops::ExecutorRecoveryFunding::ExecutorNative {
                                gas_fee: wallet_ops::PublicActionGasFeeSelection::Custom {
                                    max_fee_per_gas: 1_000_000_000,
                                    max_priority_fee_per_gas: 1_000_000_000,
                                },
                                },
                            ).unwrap()),
                        },
                        wallet_ops::DesktopPrivateSpendAuthorization::VaultPassword(
                            Zeroizing::new(PASSWORD.into()),
                        ),
                        window,
                        cx,
                    );
                    });
                    window.draw(cx).clear(cx);
                });
                assert!(cx.debug_bounds("stealth-recovery-progress").is_some());
            };
        // The open form keeps one client for all its steps, so a second preparation opens none.
        let before = opened();
        for _ in 0..2 {
            begin_preparation(cx);
            assert!(panel.read_with(cx, |panel, _| panel.job.is_some()));
            cx.simulate_keystrokes("escape");
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(cx.debug_bounds("stealth-recovery-progress").is_none());
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while panel.read_with(cx, |panel, _| panel.job.is_some()) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "preparation did not finish"
                );
                runtime.block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
                cx.run_until_parked();
            }
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(cx.debug_bounds("stealth-recovery-progress").is_none());
            assert!(panel.read_with(cx, |panel, _| panel.error.is_some()
                && panel.recovery.prepared.is_none()
                && panel.pending_authorization.is_none()));
        }
        assert_eq!(
            opened() - before,
            1,
            "both preparations read over the form's client"
        );
        // Form/quote invalidation must not discard the completed progress result.
        panel.update(cx, |panel, cx| {
            panel.invalidate_recovery();
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let reopen = cx.debug_bounds("stealth-recovery-show-progress").unwrap();
        cx.simulate_click(reopen.center(), gpui::Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("stealth-recovery-progress").is_some());
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| window.draw(cx).clear(cx));

        // Stop invalidates the pending completion, and the stopped dialog can
        // still close and reopen despite the changed job revision.
        begin_preparation(cx);
        panel.update(
            cx,
            crate::root::stealth_accounts::StealthAccountsView::stop_work,
        );
        runtime.block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
        cx.run_until_parked();
        assert!(panel.read_with(cx, |panel, _| panel.job.is_none()
            && panel.recovery.prepared.is_none()
            && panel.error.is_none()));
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let reopen = cx.debug_bounds("stealth-recovery-show-progress").unwrap();
        cx.simulate_click(reopen.center(), gpui::Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("stealth-recovery-progress").is_some());
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("stealth-recovery-progress").is_none());
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            panel.read_with(cx, |panel, _| panel.recovery.client.is_none()),
            "the closed form drops its client"
        );
        panel.update(cx, |panel, cx| {
            panel.observations.clear();
            cx.notify();
        });
    }
    cx.update(|window, cx| {
        panel.read(cx).breadcrumb_focus.clone().focus(window, cx);
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("enter");
    assert!(!root.read_with(cx, |root, _| root.stealth_accounts.as_ref().unwrap().open));
    cx.update(|window, cx| root.update(cx, |root, cx| root.open_stealth_accounts(window, cx)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.expanded),
        Some(operations[0]),
        "Breadcrumb navigation must preserve the account inspector"
    );
    let menu = cx
        .debug_bounds(format!("stealth-row-menu-{operation}").leak())
        .unwrap();
    cx.simulate_click(menu.center(), gpui::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(panel.read_with(cx, |panel, _| panel.job.is_none()
        && panel.observations.is_empty()));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.expanded),
        Some(operations[0]),
        "Opening the row menu must not collapse the account"
    );
    root.update(cx, |root, _| {
        root.spend_authorization_lifetime = SpendAuthorizationLifetime::FiveMinutes;
    });
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_input("wrong password");
    cx.simulate_keystrokes("enter");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        if cx.debug_bounds("wallet-spend-auth-error").is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "an incorrect password must leave the authorization dialog open with an inline error"
        );
        runtime.block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
    }
    assert!(panel.read_with(cx, |panel, _| panel.job.is_none()
        && panel.pending_authorization.is_some()));
    assert!(root.read_with(cx, |root, _| root.spend_authorization_cache.is_none()));
    assert!(
        records.records().unwrap()[0]
            .public_account_uuid()
            .is_none()
    );
    // Retry through the same focused password field and the shared authorization dialog.
    cx.simulate_input(PASSWORD);
    cx.simulate_keystrokes("enter");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if root.read_with(cx, |root, _| {
            root.selected_public_account().is_some_and(|account| {
                records.records().unwrap()[0].public_account_uuid()
                    == Some(account.public_account_uuid.as_str())
            })
        }) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "registration did not select its Public account"
        );
        runtime.block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
    }
    assert!(!root.read_with(cx, |root, _| root.stealth_accounts.as_ref().unwrap().open));
    assert!(panel.read_with(cx, |panel, _| panel.job.is_none() && panel.error.is_none()));
    assert!(root.read_with(cx, |root, _| root.spend_authorization_cache.is_some()));

    // A chain switch in the same update must invalidate the queued authorization.
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_public_account(operations[1], window, cx);
        });
    });
    let command = panel.read_with(cx, |panel, _| panel.pending_authorization.clone().unwrap());
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.continue_authorized_spend(
                SpendAuthorizationIntent::StealthAccounts(panel.clone(), command),
                wallet_ops::DesktopPrivateSpendAuthorization::VaultPassword(Zeroizing::new(
                    PASSWORD.into(),
                )),
                window,
                cx,
            );
            root.selected_network = crate::root::SelectedNetwork::Evm(137);
            root.last_evm_chain = 137;
        });
    });
    cx.run_until_parked();
    assert!(panel.read_with(cx, |panel, _| panel.job.is_none()));
    assert!(
        records.records().unwrap()[1]
            .public_account_uuid()
            .is_none()
    );

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// The blocked Shield whose refund dialog the tests here open. The wallet lists it only once
/// `hold_refund_utxo` adds it.
const REFUND_UTXO: BlockedShieldRescueUtxoId = BlockedShieldRescueUtxoId {
    tree: 0,
    position: 0,
    commitment: alloy::primitives::B256::ZERO,
    blinded_commitment: alloy::primitives::B256::ZERO,
};

/// The rescue info of a blocked Shield that says only whether it can be refunded.
const fn refund_info(eligible: bool) -> BlockedShieldRescueInfo {
    BlockedShieldRescueInfo {
        eligible,
        disabled_reason: None,
        origin_address: None,
        public_account_uuid: None,
        public_account_label: None,
    }
}

/// The recovery's broadcaster filter menu, driven by keyboard with `press`, reports each filter's
/// state while open, and choosing a checked filter turns it off.
fn check_recovery_broadcaster_filters(
    panel: &Entity<StealthAccountsView>,
    cx: &mut VisualTestContext,
    press: impl Fn(&mut VisualTestContext, &'static str),
) {
    let open_filters = |cx: &mut VisualTestContext| {
        let filters = cx.debug_bounds("broadcaster-filters").unwrap();
        cx.simulate_click(filters.center(), gpui::Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let filter_states = |cx: &mut VisualTestContext| {
        cx.update(|window, _| {
            let menu = window.within("popup-menu");
            (menu.find(0_usize).checked(), menu.find(1_usize).checked())
        })
    };
    let out_of_range =
        |panel: &StealthAccountsView| panel.recovery_picker_context().unwrap().allow_out_of_range;
    let favorites_only =
        |panel: &StealthAccountsView| panel.recovery_picker_context().unwrap().favorites_only;
    open_filters(cx);
    assert_eq!(filter_states(cx), (Some(false), Some(false)));
    press(cx, "down");
    press(cx, "down");
    press(cx, "enter");
    assert!(panel.read_with(cx, |panel, _| out_of_range(panel)));
    cx.update(|window, _| {
        assert_eq!(
            window.find("broadcaster-filters").label(),
            Some("Broadcaster filters: Allow out-of-range fees")
        );
    });
    open_filters(cx);
    assert_eq!(filter_states(cx), (Some(false), Some(true)));
    press(cx, "down");
    press(cx, "enter");
    assert!(panel.read_with(cx, |panel, _| favorites_only(panel)));
    open_filters(cx);
    assert_eq!(filter_states(cx), (Some(true), Some(true)));
    press(cx, "down");
    press(cx, "enter");
    open_filters(cx);
    press(cx, "down");
    press(cx, "down");
    press(cx, "enter");
    assert!(
        panel.read_with(cx, |panel, _| !out_of_range(panel)
            && !favorites_only(panel)
            && panel.pending_authorization.is_none()),
        "choosing a checked filter turns it off"
    );
}

/// The row state of a blocked Shield whose origin lookup found `blocker`.
const fn blocked_refund(blocker: BlockedShieldRescueBlocker) -> BlockedShieldRescueRowState {
    BlockedShieldRescueRowState::from_lookup(refund_info(false), Some(blocker))
}

/// Give the blocked Shield the row state `state`, as its origin lookup does, and draw.
fn set_refund_row_state(
    root: &Entity<WalletRoot>,
    state: BlockedShieldRescueRowState,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.blocked_shield_rescue_rows.insert(REFUND_UTXO, state);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
}

/// Open the refund dialog of the blocked Shield in the row state `state`, as Refund does, and
/// draw it.
fn open_refund_dialog(
    root: &Entity<WalletRoot>,
    state: BlockedShieldRescueRowState,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.blocked_shield_rescue_rows.insert(REFUND_UTXO, state);
            root.blocked_shield_refund_return = Some(REFUND_UTXO);
            WalletRoot::open_blocked_shield_refund_dialog(REFUND_UTXO, window, cx);
        });
        window.draw(cx).clear(cx);
    });
}

/// Record the refund to the Public account `account` as in flight, as authorized submission
/// does, and draw.
fn record_refund_in_flight(root: &Entity<WalletRoot>, account: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.capture_blocked_shield_refund_closing(REFUND_UTXO, account, cx);
            root.blocked_shield_refunds_in_flight.insert(REFUND_UTXO);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
}

/// The mark and status of the refund dialog's Refund step, as it is drawn now.
fn refund_step(
    root: &Entity<WalletRoot>,
    cx: &VisualTestContext,
) -> (PublicActionStepStatus, String) {
    let step = root
        .read_with(cx, |root, cx| {
            root.blocked_shield_refund_dialog_steps(REFUND_UTXO, cx)
        })
        .refund_step;
    (step.mark, step.status)
}

/// Add `chain_id` as an enabled public-only chain, so no chain load starts, with a loaded
/// snapshot that doesn't list the refund's Shield.
fn add_ready_chain(root: &mut WalletRoot, session: &Arc<WalletSession>, chain_id: u64) {
    let mut other = root.effective_chain_configs.get(1).unwrap().clone();
    other.chain_id = chain_id;
    other.railgun = None;
    other.rpc_route = wallet_ops::RpcChainRoute::new(chain_id, Vec::<reqwest::Url>::new());
    root.effective_chain_configs = root
        .effective_chain_configs
        .values()
        .cloned()
        .chain([other])
        .collect();
    let observation = session.observation_rx.borrow().clone();
    root.chain_states.insert(
        chain_id,
        ChainUtxoState::Ready {
            snapshot: observation.snapshot,
            session: session.clone(),
            observer_token: root
                .wallet_sync_lifecycle
                .prepare_startup(chain_id)
                .observer_token,
            sync_tip: *session.sync_tip_rx.borrow(),
            poi_refreshing: false,
            ppoi_workflow_status: observation.ppoi_workflow_status,
        },
    );
}

/// Click the control `selector` of the refund dialog, where it was last drawn, and draw.
fn click_refund_control(selector: &'static str, cx: &mut VisualTestContext) {
    let control = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("the dialog shows {selector}"));
    cx.simulate_click(control.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// A saved Public account with the address `Address::repeat_byte(order)`.
fn refund_public_account(
    label: &str,
    status: PublicAccountStatus,
    order: u8,
) -> PublicAccountMetadata {
    PublicAccountMetadata {
        public_account_uuid: label.into(),
        address: alloy::primitives::Address::repeat_byte(order),
        label: Some(label.into()),
        source: PublicAccountSource::Derived,
        scope: PublicAccountScope::PrivateWallet {
            wallet_uuid: WALLET_ID.into(),
        },
        derivation_index: Some(order.into()),
        hardware_descriptor: None,
        status,
        display_order: order.into(),
    }
}

/// The row state of a blocked Shield whose origin lookup found the active `account`.
fn eligible_refund(account: &PublicAccountMetadata) -> BlockedShieldRescueRowState {
    BlockedShieldRescueRowState::from_lookup(
        BlockedShieldRescueInfo {
            eligible: true,
            disabled_reason: None,
            origin_address: Some(account.address.to_string()),
            public_account_uuid: Some(account.public_account_uuid.clone()),
            public_account_label: account.label.clone(),
        },
        None,
    )
}

/// List the blocked Shield in the wallet's UTXOs, so its row offers Refund.
fn hold_refund_utxo(root: &Entity<WalletRoot>, cx: &mut VisualTestContext) {
    let zero = format!("0x{}", "0".repeat(64));
    root.update(cx, |root, _| {
        let Some(ChainUtxoState::Ready { snapshot, .. }) = root.chain_states.get_mut(&1) else {
            panic!("ready fixture");
        };
        let mut output = (**snapshot).clone();
        output.utxos.push(UtxoOutput {
            tree: REFUND_UTXO.tree,
            position: REFUND_UTXO.position,
            token: "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48".into(),
            value: "1250000000".into(),
            commitment_kind: "Shield".into(),
            activity_classification: "Blocked Shield".into(),
            blocked_shield_rescue: Some(BlockedShieldRescueInfo {
                disabled_reason: Some(
                    "Source transaction origin has not been resolved yet.".into(),
                ),
                ..refund_info(false)
            }),
            commitment: zero.clone(),
            npk: zero.clone(),
            blinded_commitment: zero,
            poi_statuses: BTreeMap::from([("d".repeat(64), "ShieldBlocked".into())]),
            ppoi_state: UtxoPpoiState::ShieldBlocked,
            ppoi_last_submission_at: None,
            poi_spendable: false,
            source_tx_hash: format!("0x{}", "1".repeat(64)),
            source_block_number: 1,
            source_block_timestamp: 1_700_000_000,
            is_spent: false,
            pending_new: false,
            pending_spent: false,
            local_pending_spent: false,
            spent_tx_hash: None,
            spent_block_number: None,
            spent_block_timestamp: None,
        });
        *snapshot = Arc::new(output);
    });
}

/// Press Refund on the blocked Shield's row, and draw.
fn press_refund(root: &Entity<WalletRoot>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            let row = root
                .active_blocked_shield_rescue_display_row(REFUND_UTXO)
                .expect("the wallet lists the Shield");
            root.begin_blocked_shield_refund(&row, window, cx);
        });
        window.draw(cx).clear(cx);
    });
}

/// Store `state` as the result of the blocked Shield's gas check, and draw.
fn set_refund_gas(
    root: &Entity<WalletRoot>,
    state: BlockedShieldRefundGasState,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.blocked_shield_refund_gas.insert(REFUND_UTXO, state);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
}

/// A completed gas check that read `balance` against `estimate`, in wei.
fn checked_gas(balance: u64, estimate: u64) -> BlockedShieldRefundGasState {
    BlockedShieldRefundGasState::Checked(BlockedShieldRefundGasCheck {
        readiness: BlockedShieldRefundGasReadiness {
            balance: alloy::primitives::U256::from(balance),
            estimate: alloy::primitives::U256::from(estimate),
            quote: SelfBroadcastGasFeeQuote {
                observed_fee_model: None,
                rpc_gas_price: 1,
                current_base_fee_per_gas: None,
                suggested_max_fee_per_gas: 1,
                suggested_max_priority_fee_per_gas: 1,
            },
        },
        checked_at: std::time::SystemTime::UNIX_EPOCH,
    })
}

/// How many refund gas checks have started.
fn gas_checks_started(root: &Entity<WalletRoot>, cx: &VisualTestContext) -> u64 {
    root.read_with(cx, |root, _| root.blocked_shield_refund_gas_generation)
}

/// Whether a spend authorization dialog is open.
fn authorization_requested(root: &Entity<WalletRoot>, cx: &VisualTestContext) -> bool {
    root.read_with(cx, |root, _| {
        root.spend_authorization_attention
            .iter()
            .any(|lease| lease.strong_count() > 0)
    })
}

/// Refund on an eligible row opens the guided dialog and checks gas. Spend authorization
/// waits for Refund…, which a short balance keeps disabled. Enter is Refund…. Refund… closes
/// "Private asset status" under the dialog too, so a cancelled authorization returns to the
/// dialog at once.
#[gpui::test]
fn refund_opens_the_guided_dialog_before_authorization(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    let origin = refund_public_account("spending", PublicAccountStatus::Active, 1);
    root.update(cx, |root, _| root.public_accounts = vec![origin.clone()]);
    hold_refund_utxo(root, cx);
    set_refund_row_state(root, eligible_refund(&origin), cx);
    let started = gas_checks_started(root, cx);
    let refund_shown = |cx: &mut VisualTestContext| {
        cx.debug_bounds("wallet-blocked-shield-refund-continue")
            .is_some()
    };
    // Refund is also offered inside "Private asset status", so the dialog stacks on it.
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.open_private_pending_status_dialog(window, cx);
        });
    });

    press_refund(root, cx);
    cx.run_until_parked();
    assert!(refund_shown(cx), "Refund must open the refund dialog");
    assert!(!authorization_requested(root, cx));
    assert_eq!(gas_checks_started(root, cx), started + 1);

    // The check finds the origin short of gas.
    set_refund_gas(root, checked_gas(0, 10), cx);
    assert!(
        root.read_with(cx, |root, cx| root
            .blocked_shield_refund_dialog_steps(REFUND_UTXO, cx))
            .refund
            .is_err()
    );
    click_refund_control("wallet-blocked-shield-refund-continue", cx);
    assert!(refund_shown(cx), "the refund dialog must stay");
    assert!(!authorization_requested(root, cx));
    let press_enter = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    press_enter(cx);
    assert!(
        refund_shown(cx),
        "Enter must keep the dialog while gas is short"
    );
    assert!(!authorization_requested(root, cx));

    // With gas, Enter still starts nothing: only Refund… requests authorization, in place of
    // both dialogs.
    set_refund_gas(root, checked_gas(20, 10), cx);
    press_enter(cx);
    assert!(refund_shown(cx), "Enter must keep the ready dialog");
    assert!(!authorization_requested(root, cx));

    // The origin can disappear after lookup. Refusal must show a reason on the refund
    // step and leave Refund… available for another attempt once the origin returns.
    root.update(cx, |root, _| root.public_accounts.clear());
    click_refund_control("wallet-blocked-shield-refund-continue", cx);
    assert!(!authorization_requested(root, cx));
    cx.update(|window, _| {
        window.find("wallet-blocked-shield-refund-error-copy");
    });
    root.update(cx, |root, _| root.public_accounts.push(origin));
    click_refund_control("wallet-blocked-shield-refund-continue", cx);
    assert!(authorization_requested(root, cx));
    assert!(!refund_shown(cx));
    assert!(!root.read_with(cx, |root, _| root.private_pending_status_dialog_open));

    // Cancel closes the authorization, as its Cancel button does.
    cx.update(|window, cx| {
        window.close_dialog(cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        refund_shown(cx),
        "a cancelled authorization must return to the dialog"
    );

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// A funding dialog replaces the refund dialog and hands back to it on close. The returning
/// dialog keeps the last gas check and reads nothing until Refresh.
#[gpui::test]
fn refund_dialog_returns_from_funding_with_its_last_gas_check(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    let origin = refund_public_account("spending", PublicAccountStatus::Active, 1);
    root.update(cx, |root, _| root.public_accounts = vec![origin.clone()]);
    hold_refund_utxo(root, cx);
    set_refund_row_state(root, eligible_refund(&origin), cx);
    press_refund(root, cx);
    set_refund_gas(root, checked_gas(20, 10), cx);
    let started = gas_checks_started(root, cx);
    let refund_shown = |cx: &mut VisualTestContext| {
        cx.debug_bounds("wallet-blocked-shield-refund-continue")
            .is_some()
    };

    // A funding form closes every dialog as it opens. The swap dialog does the same on each
    // view change, within one update.
    for view in ["funding form", "funding form, next view"] {
        cx.update(|window, cx| {
            window.close_all_dialogs(cx);
            window.open_wallet_dialog(cx, move |dialog, _, _| dialog.child(view));
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            !refund_shown(cx),
            "the refund dialog must not open over {view}"
        );
    }
    assert_eq!(
        root.read_with(cx, |root, _| root.blocked_shield_refund_return),
        Some(REFUND_UTXO)
    );

    // The funding form closes.
    cx.update(|window, cx| {
        window.close_dialog(cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(refund_shown(cx), "the refund dialog must return");
    assert_eq!(
        gas_checks_started(root, cx),
        started,
        "returning reads no gas"
    );
    assert!(
        root.read_with(cx, |root, cx| root
            .blocked_shield_refund_dialog_steps(REFUND_UTXO, cx))
            .refund
            .is_ok(),
        "Refund… stays as the last check left it"
    );

    // Refresh starts one check, and pressing it again while that runs starts none.
    click_refund_control("wallet-blocked-shield-refund-refresh", cx);
    click_refund_control("wallet-blocked-shield-refund-refresh", cx);
    assert_eq!(gas_checks_started(root, cx), started + 1);

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// Open Public must end on the account list with the inactive origin in sight, whatever the
/// Public tab and the dialog stack held when it was clicked, and the refund dialog must not
/// return over it. Refund after activation shows the origin in Public.
#[gpui::test]
fn refund_open_public_shows_the_inactive_origin(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let (root, panel) = (&fixture.root, &fixture.panel);
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    // Stealth accounts covers a Public list whose search keeps only the active account.
    let account = refund_public_account;
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.public_accounts = vec![
                account("spending", PublicAccountStatus::Active, 1),
                account("savings", PublicAccountStatus::Inactive, 2),
            ];
            root.public_form
                .search_input
                .update(cx, |input, cx| input.replace_all("spending", window, cx));
        });
    });
    assert!(
        root.read_with(cx, |root, _| root.public_list_accounts().1.is_empty()),
        "the search must hide the inactive account"
    );
    // Refund is also offered inside this dialog, so the refund dialog stacks on it.
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.open_private_pending_status_dialog(window, cx);
        });
    });
    open_refund_dialog(
        root,
        blocked_refund(BlockedShieldRescueBlocker::OriginInactive {
            public_account_uuid: "savings".into(),
            label: Some("savings".into()),
        }),
        cx,
    );

    click_refund_control("wallet-blocked-shield-refund-open-public", cx);
    // The deferred return check has run by now.
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        !cx.update(WindowExt::has_active_dialog),
        "the action must not leave a dialog over the account list"
    );
    root.read_with(cx, |root, _| {
        assert_eq!(root.blocked_shield_refund_return, None);
        assert!(root.stealth_accounts_body().is_none());
        assert!(
            root.stealth_accounts
                .as_ref()
                .is_some_and(|kept| kept.view == *panel),
            "leaving Stealth accounts must keep its view"
        );
    });
    assert!(
        cx.debug_bounds("public-row-savings").is_some(),
        "the Inactive section must be open and list the origin"
    );

    // The user activates the account and presses Refund again, whose lookup finds it active.
    let savings = account("savings", PublicAccountStatus::Active, 2);
    root.update(cx, |root, _| root.public_accounts[1] = savings.clone());
    hold_refund_utxo(root, cx);
    set_refund_row_state(root, eligible_refund(&savings), cx);
    press_refund(root, cx);
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-step-in-public")
            .is_some()
    );
    let in_public = root
        .read_with(cx, |root, cx| {
            root.blocked_shield_refund_dialog_steps(REFUND_UTXO, cx)
        })
        .in_public
        .expect("an active origin has an In Public step");
    assert_eq!(in_public.mark, PublicActionStepStatus::Done);

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// The refund dialog must follow the origin lookup of its Shield: it opens on the check, and
/// shows each result the lookup stores without another dialog opening.
#[gpui::test]
fn refund_dialog_follows_the_origin_lookup(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));

    open_refund_dialog(root, BlockedShieldRescueRowState::resolving(1), cx);
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-step-origin")
            .is_some()
    );
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-open-public")
            .is_none(),
        "the origin check must not offer the action of an unavailable refund"
    );

    // The lookup finds an origin that can't refund yet.
    set_refund_row_state(
        root,
        blocked_refund(BlockedShieldRescueBlocker::OriginInactive {
            public_account_uuid: "savings".into(),
            label: Some("savings".into()),
        }),
        cx,
    );
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-open-public")
            .is_some(),
        "the open dialog must offer the action that leads to the fix"
    );

    // Another lookup finds the origin able to refund.
    set_refund_row_state(
        root,
        BlockedShieldRescueRowState::from_info(refund_info(true)),
        cx,
    );
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-open-public")
            .is_none(),
        "an available refund has no fix to lead to"
    );
    let in_public = root
        .read_with(cx, |root, cx| {
            root.blocked_shield_refund_dialog_steps(REFUND_UTXO, cx)
        })
        .in_public
        .expect("an active origin has an In Public step");
    assert_eq!(in_public.mark, PublicActionStepStatus::Done);

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// A private Bridge destination without a delivery outcome or a session on the source chain.
fn refund_destination(fixture: &StealthAccountsFixture) -> (ExecutorOperationId, u32) {
    let operation = ExecutorOperationId::random().unwrap();
    let record = fixture
        .records
        .reserve_swap_destination(
            operation,
            fixture.delegate,
            wallet_ops::vault::SwapDestinationRecord {
                origin_chain: 137,
                origin_operation: ExecutorOperationId::random().unwrap(),
                destination_token: alloy::primitives::Address::repeat_byte(0x55),
                outcome: None,
            },
        )
        .unwrap();
    let (_, signer) = fixture
        .vault
        .executor_spend_signers_for_session(
            &mut fixture.vault.create_spend_grant(PASSWORD).unwrap(),
            &fixture.view_session,
            None,
            1,
            record.index(),
        )
        .unwrap();
    fixture
        .records
        .bind_address(operation, signer.address())
        .unwrap();
    (operation, record.index())
}

/// Add to Public… of a stealth origin registers it from the refund dialog. Stealth accounts
/// stays closed, the dialog stays, and the origin is looked up again in the reloaded Public
/// accounts. Stop of a running registration leaves Add to Public available.
#[gpui::test]
fn refund_adds_a_stealth_origin_to_public_from_the_dialog(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let (root, panel, records) = (&fixture.root, &fixture.panel, &fixture.records);
    let (operation, index) = refund_destination(&fixture);
    panel.update(cx, |panel, _| panel.reload_records());
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.stealth_accounts.as_mut().unwrap().open = false;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    hold_refund_utxo(root, cx);
    open_refund_dialog(
        root,
        blocked_refund(BlockedShieldRescueBlocker::OriginStealth { operation, index }),
        cx,
    );

    // Stop ends a running registration, which leaves Add to Public available.
    root.update(cx, |root, cx| {
        root.blocked_shield_refund_registration =
            Some((REFUND_UTXO, BlockedShieldRefundRegistration::Running));
        cx.notify();
    });
    panel.update(cx, StealthAccountsView::stop_work);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        root.read_with(cx, |root, _| root
            .blocked_shield_refund_registration
            .clone()),
        None
    );

    // A Stealth accounts job, such as Restore, turns Add to Public away, so the step waits.
    let in_public_step = |cx: &VisualTestContext| {
        root.read_with(cx, |root, cx| {
            root.blocked_shield_refund_dialog_steps(REFUND_UTXO, cx)
        })
        .in_public
        .expect("a stealth origin has an In Public step")
    };
    let busy = runtime.spawn(std::future::pending::<()>());
    panel.update(cx, |panel, cx| {
        panel.job = Some(busy.abort_handle());
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        in_public_step(cx).status,
        "Waits for Stealth accounts to finish"
    );
    click_refund_control("wallet-blocked-shield-refund-add-to-public", cx);
    assert!(
        panel.read_with(cx, |panel, _| panel.pending_authorization.is_none()),
        "a waiting Add to Public must start no registration"
    );
    busy.abort();
    panel.update(cx, |panel, cx| {
        panel.job = None;
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(in_public_step(cx).status, "Not in Public yet");

    // Admission errors belong to the refund dialog while Stealth accounts is closed.
    let metadata = root.update(cx, |root, _| std::mem::take(&mut root.wallet_metadata));
    click_refund_control("wallet-blocked-shield-refund-add-to-public", cx);
    let refused = in_public_step(cx);
    assert_eq!(refused.mark, PublicActionStepStatus::Error);
    assert!(refused.hint.is_some());
    assert!(panel.read_with(cx, |panel, _| panel.pending_authorization.is_none()));
    root.update(cx, |root, _| root.wallet_metadata = metadata);

    click_refund_control("wallet-blocked-shield-refund-add-to-public", cx);
    let generation = root.read_with(cx, |root, _| root.blocked_shield_rescue_lookup_generation);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_input(PASSWORD);
    cx.simulate_keystrokes("enter");
    let registered = || {
        records
            .records()
            .unwrap()
            .into_iter()
            .find(|record| record.operation() == operation)
            .and_then(|record| record.public_account_uuid().map(str::to_owned))
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let uuid = loop {
        cx.run_until_parked();
        let finished = root.read_with(cx, |root, _| {
            root.blocked_shield_refund_registration.is_none()
                && root.blocked_shield_rescue_lookup_generation != generation
        });
        if let Some(uuid) = registered().filter(|_| finished) {
            break uuid;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "registration from the refund dialog did not finish"
        );
        runtime.block_on(async { tokio::time::sleep(Duration::from_millis(10)).await });
    };
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(!root.read_with(cx, |root, _| root.stealth_accounts.as_ref().unwrap().open));
    assert!(!cx.update(WindowExt::has_active_sheet));
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-continue")
            .is_some(),
        "the refund dialog must stay"
    );
    let account = root
        .read_with(cx, |root, _| {
            root.public_accounts
                .iter()
                .find(|account| account.public_account_uuid == uuid)
                .cloned()
        })
        .expect("Public accounts must be reloaded with the registered origin");

    // The lookup finds the origin in Public.
    set_refund_row_state(root, eligible_refund(&account), cx);
    assert!(root.read_with(cx, |root, _| {
        root.active_blocked_shield_rescue_display_row(REFUND_UTXO)
            .and_then(|row| row.blocked_shield_rescue)
            .is_some_and(|rescue| rescue.eligible)
    }));
    let in_public = root
        .read_with(cx, |root, cx| {
            root.blocked_shield_refund_dialog_steps(REFUND_UTXO, cx)
        })
        .in_public
        .expect("an active origin has an In Public step");
    assert_eq!(in_public.mark, PublicActionStepStatus::Done);

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// Import private key… of an unknown origin leaves the refund dialog for the import, and the
/// dialog returns when the import closes, looking the origin up again.
#[gpui::test]
fn refund_dialog_returns_from_import_and_looks_the_origin_up(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    let imported = refund_public_account("imported", PublicAccountStatus::Active, 3);
    hold_refund_utxo(root, cx);
    open_refund_dialog(
        root,
        BlockedShieldRescueRowState::from_lookup(
            BlockedShieldRescueInfo {
                origin_address: Some(imported.address.to_string()),
                ..refund_info(false)
            },
            Some(BlockedShieldRescueBlocker::OriginUnknown),
        ),
        cx,
    );
    let refund_shown = |cx: &mut VisualTestContext| {
        cx.debug_bounds("wallet-blocked-shield-refund-continue")
            .is_some()
    };

    click_refund_control("wallet-blocked-shield-refund-import", cx);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        !refund_shown(cx),
        "the import must replace the refund dialog"
    );
    assert_eq!(
        root.read_with(cx, |root, _| root.blocked_shield_refund_return),
        Some(REFUND_UTXO)
    );

    // The import adds the origin, which reloads Public accounts.
    root.update(cx, |root, cx| {
        root.public_accounts.push(imported.clone());
        root.invalidate_blocked_shield_rescue_rows(cx);
    });
    let generation = root.read_with(cx, |root, _| root.blocked_shield_rescue_lookup_generation);
    cx.update(|window, cx| {
        window.close_dialog(cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(refund_shown(cx), "the refund dialog must return");
    assert_ne!(
        root.read_with(cx, |root, _| root.blocked_shield_rescue_lookup_generation),
        generation,
        "the returning dialog must look the origin up again"
    );

    // The lookup finds the imported origin.
    set_refund_row_state(root, eligible_refund(&imported), cx);
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-step-gas")
            .is_some()
    );
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-step-in-public")
            .is_some()
    );

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// Restore from the refund dialog can save the origin's stealth account after the origin
/// lookup read the records. When Stealth accounts shows the record before the lookup answers
/// that the wallet has no account, the origin is looked up once more, and only once.
#[gpui::test]
fn refund_looks_a_restored_stealth_origin_up_again(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let (root, panel) = (&fixture.root, &fixture.panel);
    let operation = fixture.operations[1];
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    let origin = fixture
        .records
        .records()
        .unwrap()
        .into_iter()
        .find(|record| record.operation() == operation)
        .and_then(|record| record.address())
        .unwrap();
    let unknown = || {
        (
            BlockedShieldRescueInfo {
                origin_address: Some(origin.to_checksum(None)),
                ..refund_info(false)
            },
            Some(BlockedShieldRescueBlocker::OriginUnknown),
        )
    };
    let lookups = |cx: &VisualTestContext| {
        root.read_with(cx, |root, _| root.blocked_shield_rescue_lookup_generation)
    };
    hold_refund_utxo(root, cx);
    open_refund_dialog(root, BlockedShieldRescueRowState::resolving(u64::MAX), cx);

    // Stealth accounts shows the restored record while the lookup runs.
    panel.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let started = lookups(cx);
    // The lookup read the records before the restore.
    root.update(cx, |root, cx| {
        let (info, blocker) = unknown();
        root.apply_blocked_shield_rescue_lookup(REFUND_UTXO, u64::MAX, info, blocker, cx);
    });
    let retry = lookups(cx);
    assert_ne!(retry, started, "the origin must be looked up again");

    // Another answer of no account, and later changes, look nothing up.
    root.update(cx, |root, cx| {
        let (info, blocker) = unknown();
        root.apply_blocked_shield_rescue_lookup(REFUND_UTXO, retry, info, blocker, cx);
    });
    panel.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(lookups(cx), retry, "the origin must be looked up only once");

    // The lookup finds the restored stealth account.
    set_refund_row_state(
        root,
        blocked_refund(BlockedShieldRescueBlocker::OriginStealth {
            operation,
            index: 1,
        }),
        cx,
    );
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-step-gas")
            .is_some()
    );
    assert!(
        cx.debug_bounds("wallet-blocked-shield-refund-step-in-public")
            .is_some()
    );

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// The refund dialog shows its submission: while the refund is in flight it offers only
/// Close, and a refused submission shows its message in the Refund step, with Refresh and
/// Refund… offered again.
#[gpui::test]
fn refund_dialog_returns_after_a_refused_submission(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    let origin = refund_public_account("spending", PublicAccountStatus::Active, 1);
    root.update(cx, |root, _| root.public_accounts = vec![origin.clone()]);
    hold_refund_utxo(root, cx);
    open_refund_dialog(root, eligible_refund(&origin), cx);
    set_refund_gas(root, checked_gas(20, 10), cx);
    let shown =
        |selector: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(selector).is_some();
    assert!(shown("wallet-blocked-shield-refund-continue", cx));

    record_refund_in_flight(root, "spending", cx);
    assert!(shown("wallet-blocked-shield-refund-step-refund", cx));
    assert!(
        !shown("wallet-blocked-shield-refund-continue", cx),
        "a submitted refund offers only Close"
    );
    assert!(!shown("wallet-blocked-shield-refund-refresh", cx));

    // The receipt wait fails while the submission still watches for it, so the dialog stays
    // frozen.
    root.update(cx, |root, cx| {
        root.apply_blocked_shield_refund_event(
            REFUND_UTXO,
            wallet_ops::SelfBroadcastSessionEvent::StepFailed {
                stage: wallet_ops::TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
                message: "The receipt didn't arrive yet".into(),
            },
            cx,
        );
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(refund_step(root, cx).0, PublicActionStepStatus::Pending);
    assert!(
        !shown("wallet-blocked-shield-refund-continue", cx),
        "an uncertain broadcast offers only Close"
    );

    // Preflight refuses the refund. The origin lookup the failure starts finds the origin
    // as before, which the row state already holds.
    root.update(cx, |root, cx| {
        root.blocked_shield_refunds_in_flight.remove(&REFUND_UTXO);
        root.set_blocked_shield_refund_progress(
            REFUND_UTXO,
            BlockedShieldRefundProgress::Failed("Preflight refused the refund".into()),
        );
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        refund_step(root, cx),
        (
            PublicActionStepStatus::Error,
            "Preflight refused the refund".to_owned()
        )
    );
    assert!(shown("wallet-blocked-shield-refund-refresh", cx));
    assert!(
        shown("wallet-blocked-shield-refund-continue", cx),
        "a refusal must offer Refund… again"
    );

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// A confirmed refund offers Open in Public, which leaves the dialog for the origin's account
/// in Public, selected. A submitted refund doesn't offer it yet.
#[gpui::test]
fn confirmed_refund_opens_the_origin_in_public(cx: &mut TestAppContext) {
    const OPEN: &str = "wallet-blocked-shield-refund-open-account";
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    let origin = refund_public_account("savings", PublicAccountStatus::Active, 2);
    root.update(cx, |root, _| {
        root.public_accounts = vec![
            refund_public_account("spending", PublicAccountStatus::Active, 1),
            origin.clone(),
        ];
    });
    hold_refund_utxo(root, cx);
    open_refund_dialog(root, eligible_refund(&origin), cx);
    set_refund_gas(root, checked_gas(20, 10), cx);
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.capture_blocked_shield_refund_closing(REFUND_UTXO, "savings", cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert!(cx.debug_bounds(OPEN).is_none());

    let confirmed = wallet_ops::SelfBroadcastTxOutcome::Receipt(wallet_ops::SelfBroadcastReceipt {
        receipt: wallet_ops::TxReceiptOutput {
            tx_hash: "0xabc".into(),
            status: true,
            block_number: 10,
            gas_used: 21_000,
            contract_address: None,
        },
        executor: None,
    });
    root.update(cx, |root, cx| {
        root.close_blocked_shield_refund(REFUND_UTXO, &confirmed);
        cx.notify();
    });
    // A kept search that matches only the other account must not move the selection there.
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            root.public_form
                .search_input
                .update(cx, |input, cx| input.replace_all("spending", window, cx));
        });
    });
    cx.run_until_parked();
    assert_eq!(
        root.read_with(cx, |root, _| root.public_form.search_query.clone())
            .as_ref(),
        "spending"
    );
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click_refund_control(OPEN, cx);
    assert!(!cx.update(WindowExt::has_active_dialog));
    root.read_with(cx, |root, _| {
        assert_eq!(root.active_wallet_tab, WalletTab::Public);
        assert_eq!(
            root.public_form.selected_account_uuid.as_deref(),
            Some("savings")
        );
    });

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// A network switch drops the refund dialog's return, so the dialog of a refund in flight
/// doesn't reopen on the new network, and the refund keeps its in-flight guard there.
#[gpui::test]
fn a_network_switch_leaves_the_refund_dialog_closed(cx: &mut TestAppContext) {
    const OTHER_CHAIN: u64 = 10;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    let origin = refund_public_account("spending", PublicAccountStatus::Active, 1);
    root.update(cx, |root, _| root.public_accounts = vec![origin.clone()]);
    hold_refund_utxo(root, cx);
    open_refund_dialog(root, eligible_refund(&origin), cx);
    set_refund_gas(root, checked_gas(20, 10), cx);
    record_refund_in_flight(root, "spending", cx);
    assert!(cx.update(WindowExt::has_active_dialog));

    // The paired extension selects another enabled chain.
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            add_ready_chain(root, &fixture.session, OTHER_CHAIN);
            root.apply_gateway_public_command(
                "peer",
                wallet_ops::gateway::GatewayPublicCommand::SelectChain {
                    chain_id: OTHER_CHAIN,
                },
                window,
                cx,
            );
            root.sync_utxo_table(cx);
        });
    });
    // The second frame runs after any deferred reopen the first scheduled.
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    assert!(!cx.update(WindowExt::has_active_dialog));
    root.read_with(cx, |root, _| {
        assert_eq!(root.last_evm_chain, OTHER_CHAIN);
        assert_eq!(root.blocked_shield_refund_return, None);
        assert!(root.blocked_shield_refunds_in_flight.contains(&REFUND_UTXO));
    });

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}

/// Only a confirmed refund retires the row's Refund. A reverted refund, or one whose
/// inclusion wasn't observed, offers it again.
#[gpui::test]
fn only_a_confirmed_refund_retires_the_rows_refund(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let entered = runtime.enter();
    let (fixture, cx) = stealth_accounts_fixture(&runtime, cx);
    let root = &fixture.root;
    let origin = refund_public_account("spending", PublicAccountStatus::Active, 1);
    root.update(cx, |root, _| {
        root.public_accounts = vec![origin.clone()];
        root.blocked_shield_rescue_rows
            .insert(REFUND_UTXO, eligible_refund(&origin));
    });
    hold_refund_utxo(root, cx);
    let receipt = |status| {
        wallet_ops::SelfBroadcastTxOutcome::Receipt(wallet_ops::SelfBroadcastReceipt {
            receipt: wallet_ops::TxReceiptOutput {
                tx_hash: "0xabc".into(),
                status,
                block_number: 10,
                gas_used: 21_000,
                contract_address: None,
            },
            executor: None,
        })
    };
    let unobserved = wallet_ops::SelfBroadcastTxOutcome::InclusionUnobserved {
        tx_hash: "0xabc".into(),
    };
    let refund_after = |outcome: &wallet_ops::SelfBroadcastTxOutcome,
                        cx: &mut VisualTestContext| {
        root.update(cx, |root, _| {
            root.close_blocked_shield_refund(REFUND_UTXO, outcome);
            root.active_blocked_shield_rescue_display_row(REFUND_UTXO)
                .is_some_and(|row| blocked_shield_refund_action_available(&row))
        })
    };

    // Each failure follows a confirmation, so it must undo the submitted mark.
    assert!(!refund_after(&receipt(true), cx));
    assert!(refund_after(&receipt(false), cx));
    assert!(!refund_after(&receipt(true), cx));
    assert!(refund_after(&unobserved, cx));

    let path = fixture.close(&runtime, cx);
    drop(entered);
    runtime.shutdown_timeout(Duration::from_secs(1));
    std::fs::remove_dir_all(path).unwrap();
}
