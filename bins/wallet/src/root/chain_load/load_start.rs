#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    pub(in crate::root) fn ensure_chain_load(&mut self, chain_id: u64, cx: &mut Context<'_, Self>) {
        let overrides = chain_load_overrides();
        self.start_chain_load(chain_id, &overrides, false, cx);
    }

    pub(in crate::root) fn ensure_chain_load_with_start_policy(
        &mut self,
        chain_id: u64,
        sync_start_policy: Option<DesktopWalletSyncStartPolicy>,
        cx: &mut Context<'_, Self>,
    ) {
        let mut overrides = chain_load_overrides();
        overrides.sync_start_policy = sync_start_policy;
        self.start_chain_load(chain_id, &overrides, false, cx);
    }

    /// Returns whether this request started a load. An existing load won't apply a new rewind.
    pub(in crate::root) fn start_chain_load(
        &mut self,
        chain_id: u64,
        overrides: &ChainLoadOverrides,
        force: bool,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Ok(resolved_chain) = self.effective_chain_configs.railgun(chain_id).cloned() else {
            self.open_session_store_for_site_lists(chain_id, cx);
            return false;
        };
        if !self.wallet_sync_start_admitted(chain_id) {
            return false;
        }
        let Some(view_session) = self.view_session.clone() else {
            return false;
        };
        let current = self.chain_states.get(&chain_id);
        if matches!(
            current,
            Some(
                ChainUtxoState::Loading { .. }
                    | ChainUtxoState::Syncing { .. }
                    | ChainUtxoState::Ready { .. }
            )
        ) && !force
        {
            return false;
        }

        let previous_start_block = current.and_then(ChainUtxoState::start_block);

        let previous_session = if force {
            match self.chain_states.remove(&chain_id) {
                Some(
                    ChainUtxoState::Syncing { session, .. } | ChainUtxoState::Ready { session, .. },
                ) => Some(session),
                Some(state) => {
                    self.chain_states.insert(chain_id, state);
                    None
                }
                None => None,
            }
        } else {
            None
        };

        self.chain_states.insert(
            chain_id,
            ChainUtxoState::Loading {
                progress: ChainSyncProgress::default(),
            },
        );
        self.handle_initial_sync_observation(
            self.active_wallet_generation,
            chain_id,
            InitialSyncObservation::Started,
        );
        self.sync_utxo_table(cx);

        let active_wallet_id: Arc<str> = Arc::from(view_session.wallet_id().to_owned());
        let active_wallet_generation = self.active_wallet_generation;
        let (progress_tx, progress_rx) = watch::channel(None);
        let registration = self.wallet_sync_lifecycle.prepare_startup(chain_id);
        let lifecycle_generation = registration.generation;
        let scope = ChainLoadScope {
            chain_id,
            wallet_id: active_wallet_id,
            wallet_generation: active_wallet_generation,
            lifecycle_generation,
            task_id: registration.task_id,
            observer_token: registration.observer_token.clone(),
        };
        let lifecycle_generation_token = Arc::clone(&registration.generation_token);
        let session_store = Arc::clone(&registration.session_store);
        let request = ViewWalletChainSessionRequest {
            view_session,
            wallet_scope_generation: lifecycle_generation,
            chain_id,
            effective_chain: resolved_chain,
            sync_start_policy: overrides
                .sync_start_policy
                .unwrap_or_else(|| self.selected_wallet_sync_start_policy()),
            init_block_number: overrides.init_block_number,
            sync_to_block: overrides.sync_to_block,
            use_indexed_wallet_catch_up: overrides.use_indexed_wallet_catch_up,
            poi_read_source: self.poi_read_source.clone(),
            rewind_wallet_cache: overrides.rewind_wallet_cache,
            progress_tx: Some(progress_tx),
        };
        let http = self.http.clone();
        let store_opener = self.wallet_session_store_opener(cx);
        let (result_tx, result_rx) = oneshot::channel();
        let join = self.runtime.spawn(async move {
            let result = Box::pin(async move {
                if wallet_sync_startup_superseded(&lifecycle_generation_token, lifecycle_generation)
                {
                    return Err(wallet_sync_startup_superseded_error());
                }
                if let Some(previous_session) = previous_session {
                    previous_session.stop().await?;
                }
                if wallet_sync_startup_superseded(&lifecycle_generation_token, lifecycle_generation)
                {
                    return Err(wallet_sync_startup_superseded_error());
                }
                let store = store_opener.get_or_open(&session_store).await?;
                if wallet_sync_startup_superseded(&lifecycle_generation_token, lifecycle_generation)
                {
                    return Err(wallet_sync_startup_superseded_error());
                }
                let session =
                    Box::pin(store.start_view_wallet_session_immediate(request, &http)).await?;
                if wallet_sync_startup_superseded(&lifecycle_generation_token, lifecycle_generation)
                {
                    if let Err(error) = session.stop().await {
                        tracing::warn!(target: LOG_TARGET,
                            chain_id,
                            %error,
                            "failed to stop superseded wallet sync session"
                        );
                    }
                    return Err(wallet_sync_startup_superseded_error());
                }
                Ok(session)
            })
            .await;
            let _ = result_tx.send(result);
        });
        self.wallet_sync_lifecycle
            .track_startup(&registration, join);

        Self::spawn_chain_progress_forwarder(scope.clone(), progress_rx, cx);

        let observer_task = self
            .wallet_sync_lifecycle
            .register_installed_observer(&registration);
        Self::spawn_chain_session_observer(
            scope,
            previous_start_block,
            result_rx,
            observer_task.cancel_rx,
            observer_task.completed_tx,
            cx,
        );
        true
    }

    /// Whether wallet sync may start: the selected wallet is not being deleted, its context is
    /// verified and no destructive cache reset is running.
    fn wallet_sync_start_admitted(&self, chain_id: u64) -> bool {
        if !chain_load_start_is_allowed(
            self.manage_wallets.deleting_wallet_id.as_deref(),
            self.selected_wallet_id.as_deref(),
        ) {
            tracing::debug!(target: LOG_TARGET, chain_id, "skipping wallet sync during wallet deletion");
            return false;
        }
        if !wallet_sync_start_is_admitted(
            matches!(
                self.vault_state,
                crate::root::VaultState::PendingSoftwareProfileOpen
            ),
            self.view_session.is_some(),
            self.selected_wallet_id.is_some(),
            !self.manage_wallets.changing_proof_maintenance
                && wallet_sync_maintenance_allows_start(
                    self.public_sync_cache_resetting,
                    self.merkle_forest_cache_resetting,
                ),
        ) {
            tracing::debug!(target: LOG_TARGET,
                chain_id,
                "skipping wallet sync without an admitted wallet context"
            );
            return false;
        }
        true
    }

    fn wallet_session_store_opener(&mut self, cx: &Context<'_, Self>) -> WalletSessionStoreOpener {
        self.prune_finished_wallet_sync_cleanups();
        let (opened, store_opened) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            if store_opened.await.is_ok() {
                let _ = this.update(cx, |root, cx| root.watch_site_lists(cx));
            }
        })
        .detach();
        WalletSessionStoreOpener {
            db_path: self.options.db_path.clone(),
            vault_db: self.vault_store.as_ref().map(|store| store.db()),
            poi_read_source: self.poi_read_source.clone(),
            site_list_source: self.site_list_source.clone(),
            http: self.http.clone(),
            pending_cleanups: self.wallet_sync_cleanup_tasks.clone(),
            opened,
        }
    }

    /// No chain load opens the session store on a network without Railgun support, so this opens
    /// it, under a chain load's admission, for its site-list refresh.
    fn open_session_store_for_site_lists(&mut self, chain_id: u64, cx: &Context<'_, Self>) {
        let session_store = self.wallet_sync_lifecycle.session_store_cell();
        if self.site_list_source.is_none() || session_store.initialized() {
            return;
        }
        if !self.wallet_sync_start_admitted(chain_id) {
            return;
        }
        let store_opener = self.wallet_session_store_opener(cx);
        let join = self.runtime.spawn(async move {
            if let Err(error) = store_opener.get_or_open(&session_store).await {
                tracing::warn!(target: LOG_TARGET,
                    %error,
                    "failed to open the wallet session store for site lists"
                );
            }
        });
        // Tracked so a lock aborts it, and the lock's cleanup awaits it before shutting down the
        // store it may have opened.
        self.wallet_sync_lifecycle.track_wallet_task(join);
    }

    /// The held site lists, empty while no session store is open. Makes no request.
    pub(in crate::root) fn held_site_lists(&self) -> Arc<wallet_ops::HeldSiteLists> {
        // Debug UI fixture: a `walletconnect-listed:` mode holds lists that name its site.
        #[cfg(debug_assertions)]
        if let Some(lists) = crate::root::walletconnect::ui_fixture_site_lists() {
            return lists;
        }
        self.site_lists_receiver()
            .map_or_else(Arc::default, |lists| Arc::clone(&lists.borrow()))
    }

    /// Changes to the held site lists of the open session store, or `None` while none is open. A
    /// store opened later has its own.
    pub(in crate::root) fn site_lists_receiver(
        &self,
    ) -> Option<watch::Receiver<Arc<wallet_ops::HeldSiteLists>>> {
        self.wallet_sync_lifecycle
            .session_store_cell()
            .get()
            .map(|store| store.site_lists())
    }
}
