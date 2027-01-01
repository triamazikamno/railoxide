use gpui::{Entity, EntityId, TestAppContext, VisualTestContext, px};
use tokio::sync::oneshot;

use super::*;
use crate::root::tests::pool::test_runtime;

fn notice(cx: &mut VisualTestContext) -> Option<EntityId> {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let notices = window.notifications(cx);
        assert!(notices.len() <= 1, "a retry replaces its predecessor");
        notices.first().map(Entity::entity_id)
    })
}

fn elapse(cx: &VisualTestContext, seconds: u64) {
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(Duration::from_secs(seconds));
    cx.run_until_parked();
}

fn start_retry(root: &Entity<WalletRoot>, cx: &mut VisualTestContext) -> oneshot::Sender<bool> {
    let (send, receive) = oneshot::channel();
    root.update_in(cx, |root, window, cx| {
        root.show_poi_retry(Some(async move { receive.await.unwrap() }), window, cx);
    });
    cx.run_until_parked();
    send
}

#[gpui::test]
fn ppoi_retry_feedback_follows_the_latest_send_and_its_context(cx: &mut TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);

    root.update_in(cx, WalletRoot::retry_poi_submissions);
    let unavailable = notice(cx).expect("a missing session reports failure");
    let (store, session) = start_ready_session(&root, path.path(), &runtime, cx);
    root.update(cx, |root, cx| {
        root.chain_states
            .get_mut(&1)
            .unwrap()
            .set_poi_refreshing(true);
        cx.notify();
    });
    elapse(cx, 1);
    assert!(
        notice(cx).is_none(),
        "installing a session clears the failure"
    );

    let first = start_retry(&root, cx);
    let pending = notice(cx).unwrap();
    assert_ne!(pending, unavailable);
    elapse(cx, 1);
    elapse(cx, 6);
    elapse(cx, 1);
    assert_eq!(notice(cx), Some(pending), "waiting has no timeout");
    let second = start_retry(&root, cx);
    let newer = notice(cx).unwrap();
    assert_ne!(newer, pending);
    second.send(true).unwrap();
    let accepted = notice(cx).unwrap();
    assert_ne!(accepted, newer);
    first.send(false).unwrap();
    assert_eq!(notice(cx), Some(accepted));
    elapse(cx, 1);
    elapse(cx, 6);
    elapse(cx, 1);
    assert!(notice(cx).is_none(), "the result dismisses automatically");

    let rejected = start_retry(&root, cx);
    let waiting = notice(cx).unwrap();
    rejected.send(false).unwrap();
    assert_ne!(notice(cx).unwrap(), waiting);
    root.update(cx, |root, cx| {
        root.advance_active_wallet_generation();
        cx.notify();
    });
    elapse(cx, 1);
    assert!(notice(cx).is_none());

    let late = start_retry(&root, cx);
    root.update(cx, |root, cx| {
        root.selected_network = SelectedNetwork::Tron;
        cx.notify();
    });
    elapse(cx, 1);
    assert!(notice(cx).is_none());
    late.send(true).unwrap();
    assert!(notice(cx).is_none());

    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        session.stop().await.unwrap();
        store.shutdown().await;
    });
}

#[gpui::test]
fn replacing_a_wallet_root_clears_its_pending_retry(cx: &mut TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (outgoing, cx) = wallet_view_root(path.path(), &runtime, cx);
    let pending = start_retry(&outgoing, cx);
    assert!(notice(cx).is_some());
    drop(outgoing.update_in(cx, WalletRoot::begin_root_replacement_shutdown));
    elapse(cx, 1);
    assert!(notice(cx).is_none());
    pending.send(true).unwrap();
    assert!(notice(cx).is_none());

    cx.update(|window, _| window.remove_window());
}

#[gpui::test]
fn ppoi_retry_controls_replace_the_window_notice_during_refresh(cx: &mut TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    cx.simulate_resize(gpui::size(px(1320.), px(900.)));
    let (store, session) = start_ready_session(&root, path.path(), &runtime, cx);
    show_unverified_output(&root, cx);
    let click_retry = |cx: &mut VisualTestContext, selector: &'static str| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let button = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        notice(cx).expect("retry acknowledges in this window")
    };
    let row = click_retry(cx, "wallet-retry-poi-0");
    let toolbar = click_retry(cx, "wallet-retry-poi-recovery");
    assert_ne!(row, toolbar);
    root.update_in(cx, |root, window, cx| {
        root.select_wallet_tab(WalletTab::Private, cx);
        root.open_private_pending_status_dialog(window, cx);
    });
    let dialog = click_retry(cx, "wallet-private-pending-dialog-retry-poi");
    assert_ne!(toolbar, dialog);
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));

    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        session.stop().await.unwrap();
        store.shutdown().await;
    });
}

fn show_unverified_output(root: &Entity<WalletRoot>, cx: &mut VisualTestContext) {
    root.update(cx, |root, cx| {
        let Some(ChainUtxoState::Ready {
            snapshot,
            poi_refreshing,
            ..
        }) = root.chain_states.get_mut(&1)
        else {
            panic!("test session ready");
        };
        *poi_refreshing = true;
        let snapshot = Arc::make_mut(snapshot);
        let mut output = utxo_output("0x1111111111111111111111111111111111111111", "42", false);
        output.ppoi_state = UtxoPpoiState::Missing;
        output.poi_spendable = false;
        snapshot.utxos.push(output);
        snapshot.utxo_count = 1;
        snapshot.unspent_count = 1;
        root.sync_utxo_table(cx);
        root.select_wallet_tab(WalletTab::UTXOs, cx);
    });
}

#[gpui::test]
fn view_only_proxy_refresh_keeps_output_details_without_retry(cx: &mut TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    cx.simulate_resize(gpui::size(px(1320.), px(900.)));
    root.update_in(cx, crate::root::tests::public_accounts::select_observer);
    let (store, session) = start_ready_session(&root, path.path(), &runtime, cx);
    show_unverified_output(&root, cx);
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    draw(cx);
    assert!(cx.debug_bounds("wallet-retry-poi-0").is_none());
    assert!(cx.debug_bounds("wallet-retry-poi-recovery").is_none());
    root.update(cx, |root, cx| {
        root.install_wallet_activity_stand_in(
            crate::root::wallet_activity::ActivityStandIn {
                chain_id: 1,
                ..Default::default()
            },
            cx,
        );
        root.select_wallet_tab(WalletTab::Activity, cx);
    });
    draw(cx);
    assert!(cx.debug_bounds("wallet-retry-poi-recovery").is_none());
    let details = cx
        .debug_bounds("wallet-activity-ppoi-details")
        .expect("owned output status");
    cx.simulate_click(details.center(), gpui::Modifiers::none());
    draw(cx);
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
    assert!(
        cx.debug_bounds("wallet-private-pending-dialog-retry-poi")
            .is_none()
    );
    cx.update(|window, _| window.remove_window());
    runtime.block_on(async {
        session.stop().await.unwrap();
        store.shutdown().await;
    });
}
