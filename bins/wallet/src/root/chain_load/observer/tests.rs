use super::*;
use crate::root::tests::{
    public_accounts::use_public_only_test_chains, start_ready_session, wallet_view_root,
};
use std::time::Duration;

#[gpui::test]
fn stale_proof_update_retires_the_session_before_switch_cleanup_completes(
    cx: &mut gpui::TestAppContext,
) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    let (store, session) = start_ready_session(&root, path.path(), &runtime, cx);
    let (submissions, updates) = watch::channel(0);
    let observation = session.observation_rx.clone();
    root.update(cx, |root, cx| {
        // Install the fixture's offline actor through the real observer.
        root.reset_wallet_chain_states();
        let mut session = Arc::into_inner(session).unwrap();
        session.ppoi_submissions_rx = updates;
        let registration = root.wallet_sync_lifecycle.prepare_startup(1);
        let task = root
            .wallet_sync_lifecycle
            .register_installed_observer(&registration);
        let (tx, rx) = oneshot::channel();
        assert!(tx.send(Ok(session)).is_ok());
        WalletRoot::spawn_chain_session_observer(
            ChainLoadScope {
                chain_id: 1,
                wallet_id: root.selected_wallet_id.clone().unwrap(),
                wallet_generation: root.active_wallet_generation,
                lifecycle_generation: registration.generation,
                task_id: registration.task_id,
                observer_token: registration.observer_token,
            },
            None,
            rx,
            task.cancel_rx,
            task.completed_tx,
            cx,
        );
    });
    cx.run_until_parked();

    root.update(cx, |root, _| {
        use_public_only_test_chains(root);
        root.advance_active_wallet_generation();
        root.reset_wallet_chain_states();
        submissions.send(1).unwrap();
    });
    // Drive the submission branch first, independent of Tokio select's random ordering.
    cx.run_until_parked();
    let cleanup = root.update(cx, |root, _| {
        root.supersede_wallet_sessions();
        root.wallet_sync_cleanup_wait_group()
    });
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !cleanup.is_finished() {
                cx.run_until_parked();
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let report = cleanup.shutdown_for_wallet_replacement().await.unwrap();
        assert_eq!(report.failed_startup_tasks, 0);
        assert_eq!(observation.borrow().readiness, WalletReadiness::Shutdown);
        store.shutdown().await;
    });
}
