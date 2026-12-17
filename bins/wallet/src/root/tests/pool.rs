use std::rc::Rc;

use gpui::{
    Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext,
    point, px,
};
use wallet_ops::{AmountStatisticsStatus, PoolNotice};

use super::*;
use crate::root::chain_load::{ChainSyncProgress, WalletSyncLifecycle};
use crate::root::pool::{ChartFrame, PoolSources, test_registry, test_sources, test_statistics};
use crate::root::sidebar::Activity;

pub(super) fn test_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// A wallet view on chain 1 showing Pool from `sources`, so nothing reads a session.
fn pool_root<'a>(
    path: &std::path::Path,
    runtime: &tokio::runtime::Runtime,
    sources: PoolSources,
    cx: &'a mut TestAppContext,
) -> (Entity<WalletRoot>, &'a mut VisualTestContext) {
    let (root, cx) = wallet_view_root(path, runtime, cx);
    cx.simulate_resize(gpui::size(px(1224.), px(900.)));
    root.update(cx, |root, cx| {
        root.effective_token_registry = test_registry();
        root.pool.stand_in = Some(sources);
        root.select_wallet_tab(WalletTab::Pool, cx);
    });
    draw(cx);
    (root, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    draw(cx);
}

fn frame(root: &Entity<WalletRoot>, cx: &VisualTestContext) -> ChartFrame {
    root.read_with(cx, |root, _| {
        root.pool_chart_frame().expect("WETH has marks")
    })
}

fn close(root: Entity<WalletRoot>, cx: &mut VisualTestContext, path: &std::path::Path) {
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn a_tree_tile_limits_the_deposit_figures_and_exits_hide_the_tiles(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("pool-tree-tile");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(true), true),
        cx,
    );
    let blocks = |root: &WalletRoot| -> Vec<u64> {
        let view = root
            .pool
            .view(&root.pool_sources(), &root.effective_token_registry);
        let Ok(Some(content)) = &view.content else {
            panic!("WETH has figures");
        };
        content.blocks.iter().map(|block| block.count).collect()
    };
    assert_eq!(
        root.read_with(cx, |root, _| blocks(root)),
        [2, 840, 700, 600]
    );

    click(cx, "pool-tile-2");
    root.read_with(cx, |root, _| {
        assert_eq!(root.pool.tree, Some(2));
        assert_eq!(
            blocks(root),
            [340, 300, 600],
            "the chart counts tree 2 only"
        );
    });

    // Exits have no tree, so no tile shows, and Deposits come back with tree 2 selected.
    click(cx, "pool-mode-exits");
    for tile in ["pool-tile-all", "pool-tile-2"] {
        assert!(cx.debug_bounds(tile).is_none(), "{tile}");
    }
    click(cx, "pool-mode-deposits");
    assert!(cx.debug_bounds("pool-tile-2").is_some());
    root.read_with(cx, |root, _| {
        assert_eq!(root.pool.tree, Some(2));
        assert_eq!(blocks(root), [340, 300, 600]);
    });
    close(root, cx, &path);
}

#[gpui::test]
fn zoom_buttons_and_keys_change_the_range_and_reset_restores_it(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("pool-zoom");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(true), true),
        cx,
    );
    // The chart opens on its default view, above the dust, and the track shows its place in the
    // full range.
    let opened = frame(&root, cx);
    assert!(!opened.zoomed());
    assert_eq!(opened.range, opened.default_view);
    assert!(opened.range.lo > opened.full.lo);
    assert!(cx.debug_bounds("pool-track").is_some());
    // Reset is disabled at the default view, and nothing reads out a range.
    click(cx, "pool-zoom-reset");
    assert_eq!(frame(&root, cx).range, opened.range);
    assert!(cx.debug_bounds("pool-range-readout").is_none());

    click(cx, "pool-zoom-in");
    let zoomed = frame(&root, cx);
    assert!(zoomed.zoomed());
    assert!(cx.debug_bounds("pool-range-readout").is_some());
    assert!(cx.debug_bounds("pool-track").is_some());

    // With the chart focused, + zooms in again, the right arrow pans toward larger amounts
    // and 0 restores the default view.
    click(cx, "pool-chart-area");
    cx.simulate_keystrokes("+");
    draw(cx);
    let closer = frame(&root, cx);
    assert!(closer.range.span() < zoomed.range.span());
    cx.simulate_keystrokes("right");
    draw(cx);
    assert!(frame(&root, cx).range.lo > closer.range.lo);
    cx.simulate_keystrokes("0");
    draw(cx);
    assert_eq!(frame(&root, cx).range, opened.default_view);

    // Zooming out from the default view reaches the full range, down to the dust, where the
    // track has nothing to show and Reset still returns to the default view.
    for _ in 0..8 {
        click(cx, "pool-zoom-out");
    }
    let widest = frame(&root, cx);
    assert!(widest.zoomed() && !widest.narrower());
    assert!(cx.debug_bounds("pool-track").is_none());
    assert!(cx.debug_bounds("pool-range-readout").is_some());
    click(cx, "pool-zoom-reset");
    assert_eq!(frame(&root, cx).range, opened.default_view);
    close(root, cx, &path);
}

#[gpui::test]
fn a_zoom_does_not_survive_a_round_trip_through_another_network(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("pool-zoom-round-trip");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(true), true),
        cx,
    );
    // Pool is not drawn on the other network, so only the chain change can drop the zoom.
    click(cx, "pool-zoom-in");
    assert!(frame(&root, cx).zoomed());
    cx.update(|window, cx| {
        root.update(cx, |root, cx| {
            let mut public_only = root.effective_chain_configs.get(1).unwrap().clone();
            public_only.chain_id = 10;
            public_only.railgun = None;
            public_only.rpc_route = wallet_ops::RpcChainRoute::new(10, Vec::<reqwest::Url>::new());
            root.effective_chain_configs = root
                .effective_chain_configs
                .values()
                .cloned()
                .chain([public_only])
                .collect();
            // Chain 1 shows as loading, so coming back to it starts no sync.
            root.chain_states.insert(
                1,
                ChainUtxoState::Loading {
                    progress: ChainSyncProgress::default(),
                },
            );
            root.select_chain(10, window, cx);
            root.select_chain(1, window, cx);
            root.select_wallet_tab(WalletTab::Pool, cx);
        });
    });
    draw(cx);
    assert!(!frame(&root, cx).zoomed());
    assert!(cx.debug_bounds("pool-range-readout").is_none());
    close(root, cx, &path);
}

#[gpui::test]
fn over_the_chart_the_wheel_zooms_with_the_secondary_modifier_and_otherwise_scrolls_the_tab(
    cx: &mut TestAppContext,
) {
    let path = temp_wallet_db_root("pool-wheel");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(true), true),
        cx,
    );
    // Short enough that the tab scrolls, so its scroll area competes for the wheel.
    cx.simulate_resize(gpui::size(px(1224.), px(520.)));
    draw(cx);
    let area = cx.debug_bounds("pool-chart-area").unwrap();
    // Just inside the chart's top, which stays in view and under the pointer as the tab scrolls.
    let pointer = point(area.center().x, area.top() + px(20.0));
    cx.simulate_mouse_move(pointer, None::<gpui::MouseButton>, Modifiers::none());
    // Where the chart is after a wheel turn of `dy` pixels.
    let wheel = |cx: &mut VisualTestContext, dy: f32, modifiers| {
        cx.simulate_event(ScrollEvent {
            position: pointer,
            delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
            modifiers,
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw(cx);
        cx.debug_bounds("pool-chart-area").unwrap().top()
    };
    let scrolled = wheel(cx, -40.0, Modifiers::none());
    assert!(scrolled < area.top(), "a plain wheel scrolls the tab");
    assert!(!frame(&root, cx).zoomed(), "and leaves the chart");
    let secondary = cx.update(|_, cx| Modifiers::secondary_key(cx));
    assert_eq!(
        wheel(cx, 40.0, secondary),
        scrolled,
        "the secondary modifier leaves the tab where it was"
    );
    assert!(frame(&root, cx).zoomed(), "and zooms the chart");
    close(root, cx, &path);
}

#[gpui::test]
fn a_token_without_repeated_amounts_still_shows_its_size_ranges(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("pool-no-repeat");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(false), true),
        cx,
    );
    assert!(cx.debug_bounds("pool-notice").is_some());
    assert!(cx.debug_bounds("pool-chart-area").is_some());
    root.read_with(cx, |root, _| {
        let view = root
            .pool
            .view(&root.pool_sources(), &root.effective_token_registry);
        let Ok(Some(content)) = &view.content else {
            panic!("WETH has figures");
        };
        assert_eq!(content.notice, Some(PoolNotice::NoRepeatedAmount));
        assert!(content.lines.is_empty() && !content.blocks.is_empty());
    });
    close(root, cx, &path);
}

#[gpui::test]
fn statistics_load_as_one_skeleton_and_unusable_ones_show_only_why(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("pool-no-statistics");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(true), true),
        cx,
    );
    let placeholders = [
        "pool-summary-placeholder",
        "pool-tiles-placeholder",
        "pool-chart-placeholder",
    ];
    let figures = [
        "pool-tile-all",
        "pool-tile-2",
        "pool-token",
        "pool-wallet-data",
        "pool-chart-area",
    ];
    // Loading looks the same whether or not the wallet has synced the chain and read its trees,
    // and out of date statistics load too: at chain start they are the stored snapshot.
    let loading = [
        (AmountStatisticsStatus::NotYetAvailable, true),
        (AmountStatisticsStatus::NotYetAvailable, false),
        (AmountStatisticsStatus::OutOfDate, true),
    ];
    for (statistics, synced) in loading {
        let case = format!("{statistics:?}, synced {synced}");
        root.update(cx, |root, cx| {
            root.pool.stand_in = Some(test_sources(statistics, synced));
            cx.notify();
        });
        draw(cx);
        for present in placeholders {
            assert!(cx.debug_bounds(present).is_some(), "{present}, {case}");
        }
        for absent in figures.into_iter().chain(["pool-statistics-notice"]) {
            assert!(cx.debug_bounds(absent).is_none(), "{absent}, {case}");
        }
    }

    root.update(cx, |root, cx| {
        root.pool.stand_in = Some(test_sources(AmountStatisticsStatus::NotConfigured, true));
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("pool-statistics-notice").is_some());
    for absent in placeholders.into_iter().chain(figures) {
        assert!(cx.debug_bounds(absent).is_none(), "{absent}");
    }
    close(root, cx, &path);
}

#[gpui::test]
fn the_wallet_data_switch_is_off_whenever_the_tab_is_entered_or_the_wallet_changes(
    cx: &mut TestAppContext,
) {
    let path = temp_wallet_db_root("pool-switch");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(true), true),
        cx,
    );
    let balances = |root: &WalletRoot| -> Vec<Option<U256>> {
        let view = root
            .pool
            .view(&root.pool_sources(), &root.effective_token_registry);
        view.tiles.iter().map(|tile| tile.balance).collect()
    };
    assert!(root.read_with(cx, |root, _| balances(root).iter().all(Option::is_none)));

    click(cx, "pool-wallet-data");
    assert!(root.read_with(cx, |root, _| root.pool.wallet_data));
    assert!(root.read_with(cx, |root, _| balances(root).iter().all(Option::is_some)));

    root.update(cx, |root, cx| {
        // Choosing Wallets while Pool is visible keeps it.
        root.open_wallets_activity(cx);
        assert!(root.pool.wallet_data);
        // Entering Pool from another wallet tab turns it off.
        root.select_wallet_tab(WalletTab::Public, cx);
        root.select_wallet_tab(WalletTab::Pool, cx);
        assert!(!root.pool.wallet_data);
        // So does going from Settings back to Wallets.
        root.pool.wallet_data = true;
        root.active_activity = Activity::Settings;
        root.open_wallets_activity(cx);
        assert!(!root.pool.wallet_data);
        // And a wallet change.
        root.pool.wallet_data = true;
        root.reset_wallet_scoped_state(cx);
        assert!(!root.pool.wallet_data);
    });

    // A wallet change or a lock also lets go of the wallet's notes and of every figure computed
    // from them, before Pool draws again.
    let notes = root.read_with(cx, |root, _| {
        let stand_in = root.pool.stand_in.as_ref().expect("the test sources");
        Arc::clone(stand_in.notes.as_ref().expect("a synced wallet's notes"))
    });
    let held = Arc::strong_count(&notes);
    let shown = |cx: &mut VisualTestContext| {
        root.update(cx, |root, cx| {
            root.select_wallet_tab(WalletTab::Pool, cx);
            root.pool.wallet_data = true;
            cx.notify();
        });
        draw(cx);
        assert!(Arc::strong_count(&notes) > held, "the view holds the notes");
        root.read_with(cx, |root, _| {
            let view = root
                .pool
                .view(&root.pool_sources(), &root.effective_token_registry);
            Rc::downgrade(&view)
        })
    };
    let view = shown(cx);
    root.update(cx, WalletRoot::reset_wallet_scoped_state);
    assert_eq!(Arc::strong_count(&notes), held);
    assert!(view.upgrade().is_none());
    let view = shown(cx);
    cx.update(|window, cx| root.update(cx, |root, cx| root.lock_vault(window, cx)));
    assert_eq!(Arc::strong_count(&notes), held);
    assert!(view.upgrade().is_none());
    close(root, cx, &path);
}

#[gpui::test]
fn the_wallet_data_switch_waits_for_a_synced_wallet(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("pool-switch-syncing");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = pool_root(
        &path,
        &runtime,
        test_sources(test_statistics(true), false),
        cx,
    );
    click(cx, "pool-wallet-data");
    assert!(
        !root.read_with(cx, |root, _| root.pool.wallet_data),
        "the switch is unavailable during the initial sync"
    );
    // Even a switch left on lets nothing of an unsynced wallet through.
    root.update(cx, |root, cx| {
        root.pool.wallet_data = true;
        cx.notify();
    });
    draw(cx);
    root.read_with(cx, |root, _| {
        let view = root
            .pool
            .view(&root.pool_sources(), &root.effective_token_registry);
        assert!(view.tiles.iter().all(|tile| tile.balance.is_none()));
    });
    close(root, cx, &path);
}

fn unreachable_url() -> reqwest::Url {
    "http://127.0.0.1:1".parse().unwrap()
}

/// Chain 1's configuration `chain` with an unreachable RPC and no other sync source.
fn offline(
    mut chain: wallet_ops::settings::EffectiveChainConfig,
) -> wallet_ops::settings::EffectiveChainConfig {
    chain.rpc_route = wallet_ops::RpcChainRoute::new(1, vec![unreachable_url()]);
    let private = chain.railgun.as_mut().unwrap();
    private.archive_rpc_url = None;
    private.sync.quick_sync_endpoint = None;
    private.sync.indexed_artifact_source = None;
    chain
}

/// Starts chain 1's session for the fixture wallet without reaching a network, and shows the
/// chain as ready.
pub(in crate::root) fn start_ready_session(
    root: &Entity<WalletRoot>,
    path: &std::path::Path,
    runtime: &tokio::runtime::Runtime,
    cx: &mut VisualTestContext,
) -> (
    wallet_ops::WalletSessionStore,
    Arc<wallet_ops::WalletSession>,
) {
    let (view, vault, chain) = root.read_with(cx, |root, _| {
        (
            root.view_session.clone().unwrap(),
            root.vault_store.clone().unwrap(),
            offline(root.effective_chain_configs.get(1).unwrap().clone()),
        )
    });
    let poi = wallet_ops::PoiReadSource::PoiProxy {
        rpc_url: unreachable_url().into(),
    };
    let store = wallet_ops::WalletSessionStore::from_db(vault.db(), poi.clone()).unwrap();
    let mut lifecycle = WalletSyncLifecycle::new();
    let registration = lifecycle.prepare_startup(1);
    let session = runtime.block_on(async {
        let http = wallet_ops::build_wallet_network_context(wallet_ops::WalletNetworkConfig {
            network_mode: Some(wallet_ops::WalletNetworkMode::Direct),
            proxy: None,
            data_dir: path,
        })
        .await
        .unwrap();
        Box::pin(store.start_view_wallet_session_immediate(
            wallet_ops::ViewWalletChainSessionRequest {
                view_session: view,
                wallet_scope_generation: registration.generation,
                chain_id: 1,
                effective_chain: chain,
                sync_start_policy:
                    wallet_ops::DesktopWalletSyncStartPolicy::ImportedHistoricalBackfill,
                init_block_number: Some(0),
                sync_to_block: Some(0),
                use_indexed_wallet_catch_up: false,
                poi_read_source: poi,
                rewind_wallet_cache: false,
                progress_tx: None,
            },
            &http,
        ))
        .await
        .unwrap()
    });
    let session = Arc::new(session);
    let observation = session.observation_rx.borrow().clone();
    root.update(cx, |root, _| {
        root.chain_states.insert(
            1,
            ChainUtxoState::Ready {
                snapshot: observation.snapshot,
                session: Arc::clone(&session),
                observer_token: registration.observer_token,
                sync_tip: wallet_ops::WalletSyncTip::default(),
                poi_refreshing: false,
                ppoi_workflow_status: observation.ppoi_workflow_status,
            },
        );
    });
    (store, session)
}

#[gpui::test]
fn the_wallet_data_switch_stays_on_while_a_synced_chain_catches_up(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("pool-catch-up");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let (store, session) = start_ready_session(&root, &path, &runtime, cx);
    root.update(cx, |root, cx| {
        root.select_wallet_tab(WalletTab::Pool, cx);
        // With the switch off, it is available and the notes are not read.
        let off = root.pool_sources();
        assert!(off.wallet_synced && off.notes.is_none());
        root.pool.wallet_data = true;
        assert!(
            root.pool_sources().notes.is_some(),
            "a synced wallet's notes count"
        );

        let Some(ChainUtxoState::Ready {
            snapshot,
            session,
            observer_token,
            sync_tip,
            poi_refreshing,
            ppoi_workflow_status,
        }) = root.chain_states.remove(&1)
        else {
            panic!("chain 1 is ready");
        };
        let syncing = |catching_up| ChainUtxoState::Syncing {
            snapshot: Arc::clone(&snapshot),
            progress: ChainSyncProgress::default(),
            catching_up,
            session: Arc::clone(&session),
            observer_token: observer_token.clone(),
            sync_tip,
            poi_refreshing,
            ppoi_workflow_status,
        };
        // Taking in newer blocks keeps the switch on and the wallet's data in the view.
        root.chain_states.insert(1, syncing(true));
        assert!(root.pool.wallet_data);
        assert!(root.pool_sources().notes.is_some());
        // An initial sync has none to show, and leaves the switch unavailable.
        root.chain_states.insert(1, syncing(false));
        let initial = root.pool_sources();
        assert!(!initial.wallet_synced && initial.notes.is_none());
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
