use gpui_component::{notification::Notification, switch::Switch};
use tokio::sync::OnceCell;
use wallet_ops::WalletSessionStore;

use super::{
    Arc, Context, Disableable, Entity, PROOF_MAINTENANCE_LABEL, Sizable, WalletRoot,
    WalletSyncLifecycleCleanupWaitGroup, Window, WindowExt,
};

struct ProofMaintenanceStop {
    wallet_id: Arc<str>,
    generation: u64,
    store: Arc<OnceCell<Arc<WalletSessionStore>>>,
    cleanup: WalletSyncLifecycleCleanupWaitGroup,
}

impl ProofMaintenanceStop {
    async fn retire(self) -> Result<(), &'static str> {
        // Even a failed observer can have taken a registration. Always drain the
        // manager as well, including a store initialized by an outgoing startup.
        let cleanup = self.cleanup.shutdown_for_wallet_replacement().await;
        if let Some(store) = self.store.get() {
            store.retire_wallet_scope(&self.wallet_id, self.generation).await
                .map_err(|_| "Could not stop all proof work. The setting is unchanged. Retry before continuing.")?;
        }
        if !matches!(cleanup, Ok(report) if report.failed_startup_tasks == 0) {
            return Err(
                "Wallet sync did not confirm shutdown. The setting is unchanged. Retry before continuing.",
            );
        }
        Ok(())
    }
}

impl WalletRoot {
    pub(super) fn render_proof_maintenance(&self, root: Entity<Self>) -> Switch {
        Switch::new("wallet-proof-maintenance")
            .small()
            .label(if self.manage_wallets.changing_proof_maintenance {
                "Waiting for sync and queued proofs to stop on all chains…"
            } else {
                PROOF_MAINTENANCE_LABEL
            })
            .checked(self.proof_maintenance_enabled())
            .disabled(!self.root_replacement_is_allowed())
            .on_click(move |enabled, window, cx| {
                root.update(cx, |root, cx| {
                    root.change_proof_maintenance(*enabled, window, cx);
                });
            })
    }

    fn proof_maintenance_available(&self, cx: &Context<'_, Self>) -> bool {
        self.root_replacement_is_allowed()
            && !self.gateway.wallet_switch_in_progress()
            && !self.wallet_sync_lifecycle_shutdown_started
            && self.maintenance_controller.read(cx).is_idle()
            && crate::root::chain_load::wallet_sync_maintenance_allows_start(
                self.public_sync_cache_resetting,
                self.merkle_forest_cache_resetting,
            )
    }

    fn change_proof_maintenance(
        &mut self,
        enabled: bool,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_view_only_wallet() || self.proof_maintenance_enabled() == enabled {
            return;
        }
        if !self.proof_maintenance_available(cx) {
            self.set_wallet_management_error(
                "Wait for wallet cleanup before changing proof maintenance.",
                cx,
            );
            return;
        }
        let Some(wallet_id) = self.selected_wallet_id.clone() else {
            return;
        };
        self.manage_wallets.changing_proof_maintenance = true;
        self.manage_wallets.error = None;
        let generation = self.wallet_sync_lifecycle.current_generation();
        let store = self.wallet_sync_lifecycle.session_store_cell();
        self.supersede_wallet_sessions();
        // Keep the just-started task even if it already finished with an error.
        let cleanup =
            WalletSyncLifecycleCleanupWaitGroup::new(self.wallet_sync_cleanup_tasks.clone());
        let stop = ProofMaintenanceStop {
            wallet_id: wallet_id.clone(),
            generation,
            store,
            cleanup,
        };
        let retirement = self.runtime.spawn(stop.retire());
        self.reset_wallet_chain_states();
        // Only private sync was superseded. The Public balance scope and gateway
        // executions still belong to this unlocked wallet.
        self.publish_gateway_desktop_state();
        let wallet_generation = self.active_wallet_generation;
        self.sync_utxo_table(cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = retirement.await.unwrap_or(Err(
                "Proof shutdown was interrupted. The setting is unchanged.",
            ));
            let _ = this.update_in(cx, |root, window, cx| {
                // A lock cancels the edit. Never save under a subsequent unlock.
                if root.is_active_wallet_generation(&wallet_id, wallet_generation) {
                    root.finish_proof_maintenance_change(result, enabled, cx);
                    if let Some(message) = &root.manage_wallets.error {
                        window.push_notification(Notification::error(message.to_string()), cx);
                    }
                }
            });
        })
        .detach();
    }

    fn finish_proof_maintenance_change(
        &mut self,
        result: Result<(), &'static str>,
        enabled: bool,
        cx: &mut Context<'_, Self>,
    ) {
        self.manage_wallets.changing_proof_maintenance = false;
        // A blocked edit may have shown a retry message while we waited.
        self.manage_wallets.error = None;
        if let Err(message) = result {
            self.set_wallet_management_error(message, cx);
            return;
        }
        let (Some(store), Some(session)) =
            (&self.vault_store, self.selected_view_session().cloned())
        else {
            return;
        };
        match store.set_view_only_proof_maintenance(&session, enabled) {
            Ok(()) => {
                if let Some(wallet) = self
                    .wallet_metadata
                    .iter_mut()
                    .find(|wallet| wallet.wallet_uuid == session.wallet_id())
                {
                    wallet.proof_maintenance = enabled;
                }
            }
            Err(_) => self.set_wallet_management_error(
                "Could not save proof maintenance. Restoring the previous setting.",
                cx,
            ),
        }
        self.ensure_chain_load(self.last_evm_chain, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::super::DesktopVaultStore;
    use super::*;
    use crate::root::chain_load::ChainUtxoState;
    use crate::root::tests::{public_accounts::select_observer, wallet_view_root};

    fn refresh_public_account(
        root: &mut WalletRoot,
        index: usize,
        cx: &mut Context<'_, WalletRoot>,
    ) {
        let scope = root.current_public_balance_scope(1).unwrap();
        let cache = &root.public_balance_cache;
        let account = &root.public_accounts[index];
        let ticket = cache
            .begin_refresh(&scope, [account.public_account_uuid.clone()])
            .unwrap();
        let read = wallet_ops::PublicBalanceSnapshot {
            chain_id: 1,
            refreshed_at: std::time::SystemTime::now(),
            accounts: vec![crate::root::tests::public_accounts::observed_native_balance(account)],
        };
        root.apply_public_balance_refresh_result(ticket, Ok(Ok(read)), None, cx);
    }

    #[gpui::test]
    fn maintenance_preserves_public_balances_and_extension_send(cx: &mut gpui::TestAppContext) {
        use wallet_ops::gateway::{GatewayDraftExecution, GatewayDraftStatus};

        let path = tempfile::tempdir().unwrap();
        let missing = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
        // Keep the live gateway from pruning this synthetic, unpaired peer.
        let _gateway = root.update(cx, |root, _| root.gateway.take_shutdown_handle());
        let execution = GatewayDraftExecution::default();
        let (store, untouched, draft) = root.update_in(cx, |root, window, cx| {
            let store = root.vault_store.clone().unwrap();
            store
                .import_public_account(
                    "public list test password",
                    root.selected_view_session().unwrap(),
                    &format!("{:064x}", 2),
                    None,
                    true,
                )
                .unwrap();
            select_observer(root, window, cx);
            crate::root::tests::public_accounts::use_offline_payer_chain(root);
            let mut chain = root.effective_chain_configs.get(1).unwrap().clone();
            chain.railgun = None;
            root.effective_chain_configs = std::iter::once(chain).collect();
            root.publish_gateway_desktop_state();
            refresh_public_account(root, 1, cx);
            let untouched = root.public_balance_snapshot.as_ref().unwrap().accounts[0].clone();
            refresh_public_account(root, 0, cx);
            let draft = root.register_test_gateway_execution(&execution);
            assert!(execution.approve_review() && execution.start());
            execution.bind_generation(root.public_form.action_generation);
            (store, untouched, draft)
        });
        let empty = Arc::new(DesktopVaultStore::open(missing.path().to_owned()).unwrap());
        for (vault, saved) in [(empty, false), (store, true)] {
            root.update_in(cx, |root, window, cx| {
                root.vault_store = Some(vault);
                root.change_proof_maintenance(true, window, cx);
            });
            runtime.block_on(tokio::task::yield_now());
            cx.run_until_parked();
            root.update(cx, |root, cx| {
                assert!(!root.manage_wallets.changing_proof_maintenance);
                assert_eq!(root.manage_wallets.error.is_none(), saved);
                assert_eq!(root.proof_maintenance_enabled(), saved);
                refresh_public_account(root, 0, cx);
                let snapshot = root.public_balance_snapshot.as_ref().unwrap();
                assert!(snapshot.accounts.contains(&untouched));
                let drafts = root.gateway_public_view().drafts;
                assert!(drafts.iter().any(|entry| {
                    entry.draft_id == draft && entry.status == GatewayDraftStatus::InProgress
                }));
            });
        }
        execution.finish(true);
        root.read_with(cx, |root, _| {
            let drafts = root.gateway_public_view().drafts;
            assert_eq!(drafts[0].draft_id, draft);
            assert_eq!(drafts[0].status, GatewayDraftStatus::Done);
        });
    }

    #[gpui::test]
    fn disabling_waits_for_both_chains_and_keeps_saved_policy_on_failure(
        cx: &mut gpui::TestAppContext,
    ) {
        let path = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
        let (store, last) = root.update_in(cx, |root, window, cx| {
            select_observer(root, window, cx);
            let store = root.vault_store.clone().unwrap();
            store
                .set_view_only_proof_maintenance(root.selected_view_session().unwrap(), true)
                .unwrap();
            let lifecycle = &mut root.wallet_sync_lifecycle;
            let first = lifecycle.prepare_startup(1);
            let last = lifecycle.prepare_startup(137);
            drop(lifecycle.register_installed_observer(&first));
            let last = lifecycle.register_installed_observer(&last);
            root.open_add_wallet_dialog(window, cx);
            root.choose_import_wallet(window, cx);
            // Superseding the wallet aborts the retry task before it can release its slot.
            root.poi_artifact_cache_retry_attempts.begin(1).unwrap();
            root.change_proof_maintenance(false, window, cx);
            assert!(!root.poi_artifact_cache_retry_attempts.contains(1));
            root.repair_cache_block_input
                .update(cx, |input, cx| input.set_value("12345", window, cx));
            assert!(!root.repair_wallet_cache_from_input(cx));
            assert!(root.repair_cache_error.is_some());
            root.ensure_chain_load(1, cx);
            assert!(matches!(
                root.chain_states.get(&1),
                Some(ChainUtxoState::Idle) | None
            ));
            (store, last)
        });
        runtime.block_on(tokio::task::yield_now());
        cx.run_until_parked();
        root.update_in(cx, |root, window, cx| {
            assert!(root.manage_wallets.changing_proof_maintenance);
            assert!(root.proof_maintenance_enabled());
            assert_pending_import_refused(root, window, cx);
            assert_pending_rename_refused(root, window, cx);
        });
        last.completed_tx.send(true).unwrap();
        runtime.block_on(tokio::task::yield_now());
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            assert!(!root.manage_wallets.changing_proof_maintenance);
            assert!(root.manage_wallets.error.is_some());
            assert!(root.proof_maintenance_enabled());
            let session = root.selected_view_session().unwrap();
            assert!(
                store
                    .load_wallet_metadata_for_session(session)
                    .unwrap()
                    .proof_maintenance
            );
        });
    }

    fn assert_pending_rename_refused(
        root: &mut WalletRoot,
        window: &mut Window,
        cx: &mut Context<'_, WalletRoot>,
    ) {
        let session = root.selected_view_session().unwrap();
        root.vault_view_unlock = Some(Arc::new(session.clone_vault_view_unlock()));
        let id = root.selected_wallet_id.clone().unwrap();
        root.begin_wallet_label_edit(id.clone(), "Observer", window, cx);
        root.manage_wallet_label_input
            .update(cx, |input, cx| input.set_value("Savings", window, cx));
        root.save_wallet_label_edit(window, cx);
        assert!(root.manage_wallets.error.is_some());
        assert_eq!(root.manage_wallets.editing_wallet_id.as_ref(), Some(&id));
        assert_eq!(root.manage_wallet_label_input.read(cx).value(), "Savings");
        root.cancel_wallet_label_edit(cx);
        window.close_dialog(cx);
    }

    fn assert_pending_import_refused(
        root: &mut WalletRoot,
        window: &mut Window,
        cx: &mut Context<'_, WalletRoot>,
    ) {
        const PASSWORD: &str = "public list test password";
        let store = root.vault_store.clone().unwrap();
        let before = store.list_wallet_metadata(PASSWORD).unwrap();
        let seed = wallet_ops::vault::generate_seed_material().unwrap();
        let inputs = &root.vault_inputs;
        inputs.wallet_name_input.update(cx, |input, cx| {
            input.set_value("New wallet", window, cx);
        });
        inputs.import_mnemonic_input.update(cx, |input, cx| {
            input.set_value(seed.mnemonic.to_string(), window, cx);
        });
        inputs.add_wallet_password_input.update(cx, |input, cx| {
            input.set_value(PASSWORD, window, cx);
        });
        root.store_imported_wallet(window, cx);
        assert!(root.vault_error.is_some());
        assert!(
            store.list_wallet_metadata(PASSWORD).unwrap() == before,
            "a refused import changed the vault"
        );
        window.close_all_dialogs(cx);
    }

    #[gpui::test]
    fn proof_maintenance_restart_uses_only_the_persisted_choice(cx: &mut gpui::TestAppContext) {
        let path = tempfile::tempdir().unwrap();
        let missing = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
        root.update_in(cx, |root, window, cx| {
            select_observer(root, window, cx);
            // A missing vault rejects the write. A missing RPC route then fails
            // startup after a successful write, without sending any requests.
            let mut chain = root.effective_chain_configs.get(1).unwrap().clone();
            chain.rpc_route =
                wallet_ops::RpcChainRoute::new(1, Vec::<wallet_ops::SensitiveUrl>::new());
            root.effective_chain_configs = std::iter::empty().collect();
            let empty = DesktopVaultStore::open(missing.path().to_owned()).unwrap();
            let store = root.vault_store.replace(Arc::new(empty)).unwrap();
            root.finish_proof_maintenance_change(Ok(()), true, cx);
            assert!(root.manage_wallets.error.is_some());
            assert!(!root.proof_maintenance_enabled());
            let original = root.selected_view_session().unwrap().clone();
            assert!(
                !store
                    .load_wallet_metadata_for_session(&original)
                    .unwrap()
                    .proof_maintenance
            );
            root.vault_store = Some(store.clone());
            root.effective_chain_configs = std::iter::once(chain).collect();
            root.finish_proof_maintenance_change(Ok(()), true, cx);
            assert!(root.proof_maintenance_enabled());
            let reopened = store
                .load_view_session_with_view_session(&original, original.wallet_id())
                .unwrap();
            assert!(reopened.proof_maintenance_enabled());
            assert!(original.proof_maintenance_enabled());
        });
        runtime.block_on(tokio::task::yield_now());
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            assert!(matches!(
                root.chain_states.get(&1),
                Some(ChainUtxoState::Error { .. })
            ));
            assert!(root.proof_maintenance_enabled());
        });
    }
}
