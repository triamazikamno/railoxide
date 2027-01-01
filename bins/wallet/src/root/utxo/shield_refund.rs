use super::*;

use wallet_ops::TransactionGenerationStage;
use wallet_ops::vault::PublicAccountMetadata;
use zeroize::Zeroizing;

impl WalletRoot {
    pub(in crate::root) fn begin_blocked_shield_refund(
        &mut self,
        row: &UtxoDisplayRow,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(utxo_id) = row.utxo_id else {
            return;
        };
        if !self.has_spending_wallet() || self.blocked_shield_refunds_in_flight.contains(&utxo_id) {
            return;
        }
        if !blocked_shield_refund_action_available(row) {
            return;
        }
        self.forget_ended_blocked_shield_refund(utxo_id);
        // Each press is a user action and checks gas again, on a newly isolated route.
        if row
            .blocked_shield_rescue
            .as_ref()
            .is_some_and(|rescue| rescue.eligible)
        {
            self.start_blocked_shield_refund_gas_check(utxo_id, cx);
        } else {
            // The check starts once the lookup finds an origin that can pay gas.
            self.blocked_shield_refund_gas.remove(&utxo_id);
            self.resolve_blocked_shield_refund_authorization(utxo_id, cx);
        }
        self.store_blocked_shield_refund_funding(utxo_id);
        self.blocked_shield_refund_return = Some(utxo_id);
        // The dialog opens inside the click and shows the lookup until it answers.
        Self::open_blocked_shield_refund_dialog(utxo_id, window, cx);
    }

    /// Refund… of the refund dialog: checks again that the refund can go on, then replaces the
    /// dialog with the refund's authorization. The return record stays, so a dismissed
    /// authorization returns to the dialog.
    pub(super) fn continue_blocked_shield_refund(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .blocked_shield_refund_dialog_steps(utxo_id, cx)
            .refund
            .is_err()
        {
            return;
        }
        let Some(row) = self.active_blocked_shield_rescue_display_row(utxo_id) else {
            return;
        };
        let Some(rescue) = row.blocked_shield_rescue.clone() else {
            return;
        };
        self.forget_ended_blocked_shield_refund(utxo_id);
        // Close "Private asset status" under the dialog too, so a dismissed authorization
        // leaves the stack empty for the return. Closing it this way skips its `on_close`.
        window.close_all_dialogs(cx);
        self.private_pending_status_dialog_open = false;
        self.open_blocked_shield_refund_authorization(utxo_id, &row, &rescue, window, cx);
    }

    fn open_blocked_shield_refund_authorization(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        row: &UtxoDisplayRow,
        rescue: &BlockedShieldRescueInfo,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(origin_address) = rescue.origin_address.clone() else {
            return;
        };
        let Some(gas) = self
            .blocked_shield_refund_gas
            .get(&utxo_id)
            .and_then(BlockedShieldRefundGasState::last_check)
        else {
            return;
        };
        let hardware_origin = self
            .blocked_shield_refund_origin(utxo_id)
            .is_some_and(|origin| origin.source == PublicAccountSource::HardwareDerived);
        let summary = blocked_shield_refund_authorization_summary(
            row,
            rescue,
            &origin_address,
            hardware_origin,
            gas.readiness.quote.suggested_max_fee_per_gas,
        );
        self.request_spend_authorization(
            SpendAuthorizationIntent::BlockedShieldRefund(utxo_id),
            summary,
            window,
            cx,
        );
    }

    /// The resolved origin must still be the same active account on this chain.
    pub(in crate::root) fn blocked_shield_refund_origin(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) -> Option<&PublicAccountMetadata> {
        let rescue = self
            .blocked_shield_rescue_rows
            .get(&utxo_id)
            .map(BlockedShieldRescueRowState::info)
            .filter(|rescue| rescue.eligible)?;
        let account =
            self.selected_self_broadcast_gas_payer_account(rescue.public_account_uuid.as_deref())?;
        (account.is_scoped_to_wallet(self.view_session.as_ref()?.wallet_id())
            && account.address == parse_address(rescue.origin_address.as_deref()?)?)
        .then_some(account)
    }

    /// The gas approval for a refund whose matched origin is a stealth account in Public.
    pub(in crate::root) fn blocked_shield_refund_executor_gas_payment(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) -> Option<wallet_ops::HardwareExecutorAction> {
        let account = self.blocked_shield_refund_origin(utxo_id)?;
        let PublicAccountSource::ExecutorDerived(source) = account.source else {
            return None;
        };
        Some(wallet_ops::HardwareExecutorAction::GasPayment {
            account: account.public_account_uuid.clone(),
            operation: source.operation(),
        })
    }

    /// Look up the origin of a blocked Shield. The result is stored as the row's state, which
    /// the table and the open refund dialog draw. It opens nothing.
    pub(super) fn resolve_blocked_shield_refund_authorization(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .blocked_shield_rescue_rows
            .get(&utxo_id)
            .is_some_and(BlockedShieldRescueRowState::is_resolving)
        {
            return;
        }
        let Some(session) = self.selected_chain_session() else {
            tracing::warn!(
                target: LOG_TARGET,
                "blocked Shield refund origin resolution requested without selected chain session"
            );
            return;
        };
        let Some(view_session) = self.view_session.clone() else {
            tracing::warn!(
                target: LOG_TARGET,
                "blocked Shield refund origin resolution requested without unlocked wallet"
            );
            return;
        };
        let Some(vault_store) = self.vault_store.clone() else {
            tracing::warn!(
                target: LOG_TARGET,
                "blocked Shield refund origin resolution requested without vault store"
            );
            return;
        };
        let Ok(effective_chain) = self
            .effective_chain_configs
            .enabled(self.last_evm_chain)
            .cloned()
        else {
            return;
        };
        let lookup_generation = self.next_blocked_shield_rescue_lookup_generation();
        self.blocked_shield_rescue_rows.insert(
            utxo_id,
            BlockedShieldRescueRowState::resolving(lookup_generation),
        );
        self.sync_utxo_table(cx);

        let http = self.http.clone();
        let request = BlockedShieldRescueEligibilityRequest {
            chain_id: self.last_evm_chain,
            effective_chain,
            view_session,
            session,
            vault_store,
            utxo_id,
        };
        let resolve = self.runtime.spawn(async move {
            let client = http.operation_http_client().await?;
            wallet_ops::resolve_blocked_shield_rescue_eligibility(request, &http, &client).await
        });
        cx.spawn(async move |this, cx| {
            let (info, blocker) = match resolve.await {
                Ok(Ok(mut eligibility)) => {
                    let blocker = eligibility.blocker.take();
                    (
                        blocked_shield_rescue_info_from_eligibility(eligibility),
                        blocker,
                    )
                }
                Ok(Err(error)) => (blocked_shield_rescue_error_info(error.to_string()), None),
                Err(error) => (blocked_shield_rescue_error_info(error.to_string()), None),
            };
            let _ = this.update(cx, |root, cx| {
                root.apply_blocked_shield_rescue_lookup(
                    utxo_id,
                    lookup_generation,
                    info,
                    blocker,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    /// Store the answer of the origin lookup `lookup_generation` of `utxo_id`, unless a newer
    /// lookup or an invalidation replaced it.
    pub(in crate::root) fn apply_blocked_shield_rescue_lookup(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        lookup_generation: u64,
        info: BlockedShieldRescueInfo,
        blocker: Option<BlockedShieldRescueBlocker>,
        cx: &mut Context<'_, Self>,
    ) {
        let accepts_result = self
            .blocked_shield_rescue_rows
            .get(&utxo_id)
            .is_some_and(|state| state.accepts_lookup_result(lookup_generation));
        if !accepts_result {
            return;
        }
        let checks_gas =
            self.lookup_checks_blocked_shield_refund_gas(utxo_id, &info, blocker.as_ref());
        self.blocked_shield_rescue_rows.insert(
            utxo_id,
            BlockedShieldRescueRowState::from_lookup(info, blocker),
        );
        if checks_gas {
            self.start_blocked_shield_refund_gas_check(utxo_id, cx);
        }
        self.retry_blocked_shield_refund_origin_lookup(utxo_id, cx);
        self.sync_utxo_table(cx);
        cx.notify();
    }

    /// Whether the origin lookup's answer starts the gas check of the open refund dialog of
    /// `utxo_id`. An origin the wallet has an account for can pay gas, so the dialog checks it.
    fn lookup_checks_blocked_shield_refund_gas(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
        info: &BlockedShieldRescueInfo,
        blocker: Option<&BlockedShieldRescueBlocker>,
    ) -> bool {
        self.blocked_shield_refund_return == Some(utxo_id)
            && !self.blocked_shield_refund_gas.contains_key(&utxo_id)
            && (info.eligible
                || matches!(
                    blocker,
                    Some(
                        BlockedShieldRescueBlocker::OriginStealth { .. }
                            | BlockedShieldRescueBlocker::OriginInactive { .. }
                    )
                ))
    }

    /// What the refund dialog of the blocked Shield `utxo_id` shows now. A Shield whose row
    /// state was invalidated or pruned shows its row's own rescue info.
    fn blocked_shield_refund_dialog_state(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) -> BlockedShieldRefundDialogState {
        // The debug UI fixture answers for its synthesized Shield. No release build has one.
        if let Some(state) = crate::root::private_swap::ui_fixture_refund_dialog_state(utxo_id) {
            return state;
        }
        let Some(state) = self.blocked_shield_rescue_rows.get(&utxo_id) else {
            let info = self
                .active_blocked_shield_rescue_display_row(utxo_id)
                .and_then(|row| row.blocked_shield_rescue)
                .unwrap_or(BlockedShieldRescueInfo {
                    eligible: false,
                    disabled_reason: None,
                    origin_address: None,
                    public_account_uuid: None,
                    public_account_label: None,
                });
            return BlockedShieldRefundDialogState::Unavailable {
                info,
                blocker: None,
            };
        };
        if state.is_resolving() {
            BlockedShieldRefundDialogState::Checking
        } else if state.info.eligible {
            BlockedShieldRefundDialogState::Available(state.info.clone())
        } else {
            BlockedShieldRefundDialogState::Unavailable {
                info: state.info.clone(),
                blocker: state.blocker.clone(),
            }
        }
    }

    /// The refund dialog of the blocked Shield `utxo_id` as it is drawn now, from its dialog
    /// state, its gas state, its refund's progress and local data. A submitted or ended
    /// refund keeps the steps drawn when it went in flight.
    pub(in crate::root) fn blocked_shield_refund_dialog_steps(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
        cx: &App,
    ) -> BlockedShieldRefundSteps {
        let record = self.blocked_shield_refund_closings.get(&utxo_id);
        if let Some(record) = record.filter(|record| record.progress.is_submitted()) {
            return record.steps.clone().with_progress(&record.progress);
        }
        let dialog = self.blocked_shield_refund_dialog_state(utxo_id);
        let registration_wait = match &dialog {
            BlockedShieldRefundDialogState::Unavailable {
                blocker: Some(BlockedShieldRescueBlocker::OriginStealth { operation, .. }),
                ..
            } => self.stealth_public_registration_wait(*operation, cx),
            _ => None,
        };
        let row = self.active_blocked_shield_rescue_display_row(utxo_id);
        let eligible_uuid = if let BlockedShieldRefundDialogState::Available(info) = &dialog {
            info.public_account_uuid.as_deref()
        } else {
            None
        };
        let public_stealth_index = eligible_uuid
            .and_then(|uuid| {
                self.public_accounts
                    .iter()
                    .find(|account| account.public_account_uuid == uuid)
            })
            .and_then(|account| {
                if let PublicAccountSource::ExecutorDerived(source) = account.source {
                    Some(source.index())
                } else {
                    None
                }
            });
        let inputs = BlockedShieldRefundStepInputs {
            dialog: &dialog,
            gas: self.blocked_shield_refund_gas.get(&utxo_id),
            funding: self.blocked_shield_refund_funding_options.get(&utxo_id),
            amount: row
                .as_ref()
                .map(|row| format!("{} {}", row.amount, row.token)),
            native: native_wrapped_output_labels(self.last_evm_chain)
                .map_or("native currency", |(native, _)| native),
            public_stealth_index,
            row_qualifies: row
                .as_ref()
                .is_some_and(blocked_shield_refund_action_available),
            refund_in_flight: self.blocked_shield_refunds_in_flight.contains(&utxo_id),
            progress: record.map_or(BlockedShieldRefundProgress::Idle, |record| {
                record.progress.clone()
            }),
            registration_wait,
            stealth_accounts_busy: self.stealth_accounts_job_running(cx),
            registration: self
                .blocked_shield_refund_registration
                .as_ref()
                .filter(|(registering, _)| *registering == utxo_id)
                .map(|(_, registration)| registration),
            has_stealth_accounts: self.stealth_session().is_some(),
        };
        // The debug UI fixture's synthesized Shield has no row; the fixture stands in for it.
        #[cfg(debug_assertions)]
        let inputs = crate::root::private_swap::ui_fixture_refund_step_inputs(utxo_id, inputs);
        blocked_shield_refund_steps(&inputs)
    }

    /// Drop a device's PIN prompt when the dialog of `utxo_id` is left. Only the Shield whose
    /// refund is in flight owns the prompt, so another Shield's dialog leaves it alone.
    pub(super) fn drop_blocked_shield_refund_pin_prompt(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        cx: &mut Context<'_, Self>,
    ) {
        if self.blocked_shield_refunds_in_flight.contains(&utxo_id) {
            self.clear_trezor_pin_matrix_prompt(cx);
        }
    }

    /// Open the refund dialog of the blocked Shield `utxo_id`. Its builder derives the steps
    /// on every frame, so the dialog follows the origin lookup, the gas check and the refund's
    /// submission.
    pub(in crate::root) fn open_blocked_shield_refund_dialog(
        utxo_id: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        Self::show_blocked_shield_refund_dialog(utxo_id, None, window, cx);
    }

    /// Authorization replaced the refund dialog before any submission started. Keep the
    /// refusal local to the reopened dialog so a retry or dismissal clears it.
    pub(in crate::root) fn reject_blocked_shield_refund(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
        reason: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.blocked_shield_refund_return == Some(utxo_id) {
            Self::show_blocked_shield_refund_dialog(utxo_id, Some(reason), window, cx);
        }
    }

    fn show_blocked_shield_refund_dialog(
        utxo_id: BlockedShieldRescueUtxoId,
        refusal: Option<String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let refusal = refusal.map(BlockedShieldRefundProgress::Failed);
        let root = cx.entity();
        window.open_wallet_dialog(cx, move |dialog, window, cx| {
            // The dialog layer is drawn outside the root's lease, so the root can be read.
            let mut steps = root
                .read(cx)
                .blocked_shield_refund_dialog_steps(utxo_id, cx);
            if let Some(refusal) = &refusal {
                steps = steps.with_progress(refusal);
            }
            let content = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(app_text(steps.summary.clone()).whitespace_normal())
                .when_some(steps.origin_address.clone(), |this, address| {
                    this.child(blocked_shield_refund_origin_row(address))
                })
                .child(blocked_shield_refund_stepper(&root, utxo_id, &steps));
            // The device prompt belongs to the refund in flight, not to another Shield's dialog.
            #[cfg(feature = "hardware")]
            let content = content.when_some(
                root.read(cx)
                    .hardware_profile_unlock
                    .trezor_pin_matrix_prompt
                    .as_ref()
                    .filter(|_| {
                        root.read(cx)
                            .blocked_shield_refunds_in_flight
                            .contains(&utxo_id)
                    }),
                |this, prompt| {
                    this.child(crate::root::vault_ui::render_trezor_pin_matrix_prompt(
                        &root, prompt,
                    ))
                },
            );
            blocked_shield_refund_dialog_keys(dialog, &root, utxo_id)
                .w((window.viewport_size().width * 0.92).min(window.rem_size() * 34.0))
                .max_h(dialog_max_height(window))
                .title(app_strong_text("Refund blocked Shield"))
                .child(content)
                .footer(blocked_shield_refund_footer(
                    &root,
                    utxo_id,
                    steps.commit.then_some(steps.refund),
                    steps.refunded(),
                ))
        });
    }

    /// Open Public of the refund dialog: leaves the refund flow for Public's inactive
    /// accounts.
    pub(super) fn open_public_for_blocked_shield_refund(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.leave_blocked_shield_refund_for_public(utxo_id, window, cx);
        self.set_public_account_section_open(PublicAccountStatus::Inactive, window, cx);
    }

    /// Open in Public of a confirmed refund: leaves the dialog for the origin's account in
    /// Public, selected, where the refunded tokens are.
    pub(super) fn open_refunded_public_account(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let account = self
            .blocked_shield_refund_closings
            .get(&utxo_id)
            .and_then(|closing| closing.public_account_uuid.clone());
        self.leave_blocked_shield_refund_for_public(utxo_id, window, cx);
        if let Some(account) = account {
            self.set_public_selected_balance(
                account.into(),
                wallet_ops::PublicAssetId::Native,
                window,
                cx,
            );
        }
        self.set_public_account_section_open(PublicAccountStatus::Active, window, cx);
    }

    /// Leave the refund dialog of `utxo_id` for Public's account list. The return record goes
    /// first, so the dialog doesn't reopen over the list.
    fn leave_blocked_shield_refund_for_public(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget_blocked_shield_refund_return(utxo_id);
        // Close every dialog, so nothing stays over the account list. This dialog opened
        // inside a Refund click, over nothing or over "Private asset status", and a dialog
        // opened since covers this button until it is dismissed.
        window.close_all_dialogs(cx);
        self.select_wallet_tab(WalletTab::Public, cx);
        // Put the origin in sight. Stealth accounts may be open in place of the account list,
        // and a kept search may filter the origin out. The caller opens the origin's section.
        self.close_stealth_accounts(cx);
        self.public_form
            .search_input
            .update(cx, |input, cx| input.replace_all("", window, cx));
        // The input's Change event lands after the caller reconciles the selection.
        self.public_form.search_query = Arc::from("");
    }

    pub(in crate::root) fn blocked_shield_refund_request(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
        spend_authorization: DesktopPrivateSpendAuthorization,
        vault_password: Option<Zeroizing<String>>,
    ) -> Result<BlockedShieldRescueSelfBroadcastRequest, String> {
        let view_session = self
            .selected_view_session()
            .ok_or("Unlock the wallet again.")?;
        view_session
            .require_spending_wallet()
            .map_err(|error| error.to_string())?;
        let origin = self
            .blocked_shield_refund_origin(utxo_id)
            .ok_or("The blocked Shield refund origin is no longer available.")?;
        let password = refund_gas_password(
            origin,
            view_session.source().is_hardware_derived(),
            &spend_authorization,
            vault_password,
        )?;
        let chain_id = self.last_evm_chain;
        let effective_chain = self
            .effective_chain_configs
            .railgun(chain_id)
            .map_err(|error| error.to_string())?
            .clone();
        let session = self
            .selected_chain_session()
            .ok_or("Open the refund network again.")?;
        let vault_store = self.vault_store.clone().ok_or("Open the vault again.")?;
        let transaction_tracking =
            self.public_transaction_tracking_context(chain_id, &origin.public_account_uuid)?;
        let gas = self
            .blocked_shield_refund_gas
            .get(&utxo_id)
            .and_then(BlockedShieldRefundGasState::last_check)
            .ok_or("Refresh the refund's gas and try again.")?;
        Ok(BlockedShieldRescueSelfBroadcastRequest {
            transaction_tracking: Some(transaction_tracking),
            chain_id,
            effective_chain,
            view_session: Arc::clone(view_session),
            session,
            vault_store,
            protected_software_seed_session: spend_authorization.protected_seed_session(),
            spend_authorization,
            vault_password: password,
            trezor_pin_matrix_provider: None,
            utxo_id,
            requested_public_account_uuid: Some(origin.public_account_uuid.clone()),
            verify_proof: true,
            gas_fee: SelfBroadcastGasFeeSelection::Auto,
            shown_max_fee_per_gas: gas.readiness.quote.suggested_max_fee_per_gas,
            progress_tx: None,
            command_rx: None,
            event_tx: None,
        })
    }

    pub(in crate::root) fn submit_blocked_shield_refund_authorized(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        spend_authorization: DesktopPrivateSpendAuthorization,
        vault_password: Option<Zeroizing<String>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.blocked_shield_refunds_in_flight.contains(&utxo_id) {
            tracing::warn!(target: LOG_TARGET, "duplicate blocked Shield refund request ignored");
            return;
        }
        let mut request = match self.blocked_shield_refund_request(
            utxo_id,
            spend_authorization,
            vault_password,
        ) {
            Ok(request) => request,
            Err(error) => {
                self.reject_blocked_shield_refund(utxo_id, error, window, cx);
                return;
            }
        };
        let public_account_uuid = request
            .requested_public_account_uuid
            .as_deref()
            .expect("refund requests always specify the origin");
        self.capture_blocked_shield_refund_closing(utxo_id, public_account_uuid, cx);
        self.blocked_shield_refunds_in_flight.insert(utxo_id);
        self.sync_utxo_table(cx);
        let http = self.http.clone();
        #[cfg(feature = "hardware")]
        if request
            .view_session
            .hardware_profile_session()
            .is_some_and(|session| session.device_kind == HardwareDeviceKind::Trezor)
        {
            request.trezor_pin_matrix_provider =
                Some(self.trezor_pin_matrix_provider_for_operation(window, cx));
        }
        let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
        request.event_tx = Some(event_tx);
        Self::watch_blocked_shield_refund_events(utxo_id, event_rx, window, cx);
        // The refund dialog shows the submission. Its return record keeps it over the
        // closed authorization until the user closes it.
        self.blocked_shield_refund_return = Some(utxo_id);
        Self::open_blocked_shield_refund_dialog(utxo_id, window, cx);
        let submit = self.spawn_public_transaction_submission(request.chain_id, async move {
            let client = http.operation_http_client().await?;
            wallet_ops::submit_blocked_shield_rescue_self_broadcast(request, &http, &client).await
        });
        cx.spawn(async move |this, cx| {
            let result = submit.await;
            let _ = this.update(cx, |root, cx| {
                root.blocked_shield_refunds_in_flight.remove(&utxo_id);
                match result {
                    Ok(Ok(result)) => {
                        root.close_blocked_shield_refund(utxo_id, &result.tx);
                    }
                    Ok(Err(error)) => {
                        let message = error.to_string();
                        if crate::root::spend_authorization::is_spend_authorization_failure_error(
                            &message,
                        ) {
                            root.clear_spend_authorization(cx);
                        }
                        root.discard_active_trezor_session_if_stale(&message, cx);
                        root.blocked_shield_rescue_rows.insert(
                            utxo_id,
                            BlockedShieldRescueRowState::from_info(
                                blocked_shield_rescue_error_info(message.clone()),
                            ),
                        );
                        tracing::warn!(
                            target: LOG_TARGET,
                            %message,
                            "blocked Shield refund submission failed"
                        );
                        root.fail_blocked_shield_refund(utxo_id, message, cx);
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: LOG_TARGET,
                            %error,
                            "blocked Shield refund task failed"
                        );
                        root.fail_blocked_shield_refund(
                            utxo_id,
                            "The refund task stopped before it finished.".to_owned(),
                            cx,
                        );
                    }
                }
                root.sync_utxo_table(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn watch_blocked_shield_refund_events(
        utxo_id: BlockedShieldRescueUtxoId,
        mut event_rx: tokio::sync::mpsc::UnboundedReceiver<SelfBroadcastSessionEvent>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = event_rx.recv().await {
                let _ = this.update_in(cx, |root, _window, cx| {
                    root.apply_blocked_shield_refund_event(utxo_id, event, cx);
                });
            }
        })
        .detach();
    }

    /// Show `event` of the in-flight refund of `utxo_id` in its dialog and row.
    pub(in crate::root) fn apply_blocked_shield_refund_event(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        event: SelfBroadcastSessionEvent,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.blocked_shield_refunds_in_flight.contains(&utxo_id) {
            return;
        }
        match event {
            SelfBroadcastSessionEvent::HardwareProfileSessionRefreshed { session } => {
                #[cfg(feature = "hardware")]
                self.refresh_active_hardware_profile_session(session, cx);
                #[cfg(not(feature = "hardware"))]
                let _ = session;
            }
            // The transaction may still be mined, so the steps stay frozen and the row
            // keeps its in-flight state while the submission watches for the receipt.
            SelfBroadcastSessionEvent::StepFailed {
                stage: TransactionGenerationStage::WaitingForSelfBroadcastReceipt,
                message,
            } => {
                self.discard_active_trezor_session_if_stale(&message, cx);
                self.set_blocked_shield_refund_progress(
                    utxo_id,
                    BlockedShieldRefundProgress::Uncertain(message),
                );
            }
            SelfBroadcastSessionEvent::StepFailed { message, .. }
            | SelfBroadcastSessionEvent::AttemptRejected { message, .. } => {
                self.discard_active_trezor_session_if_stale(&message, cx);
                self.blocked_shield_rescue_rows.insert(
                    utxo_id,
                    BlockedShieldRescueRowState::from_info(blocked_shield_rescue_error_info(
                        message.clone(),
                    )),
                );
                self.set_blocked_shield_refund_progress(
                    utxo_id,
                    BlockedShieldRefundProgress::Failed(message),
                );
            }
            SelfBroadcastSessionEvent::AttemptSubmitted(info) => {
                self.set_blocked_shield_refund_progress(
                    utxo_id,
                    BlockedShieldRefundProgress::Submitted {
                        tx_hash: info.tx_hash,
                    },
                );
            }
            SelfBroadcastSessionEvent::PendingOutputPoiProofsRequired { .. } => {}
        }
        cx.notify();
    }

    /// End the refund of `utxo_id` on the failure `message`, which the Refund step shows. An
    /// open refund flow looks the origin up again, so the other steps leave the error the row
    /// shows. Gas is read again only on Refresh.
    fn fail_blocked_shield_refund(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        message: String,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_blocked_shield_refund_progress(
            utxo_id,
            BlockedShieldRefundProgress::Failed(message),
        );
        if self.blocked_shield_refund_return == Some(utxo_id) {
            self.resolve_blocked_shield_refund_authorization(utxo_id, cx);
        }
    }
}

/// Private derivation authorizes the proof. A native hardware origin signs the outer
/// transaction separately, while a stealth origin needs its own scoped device approval.
fn refund_gas_password(
    origin: &PublicAccountMetadata,
    hardware_wallet: bool,
    authorization: &DesktopPrivateSpendAuthorization,
    payer_password: Option<Zeroizing<String>>,
) -> Result<Option<Zeroizing<String>>, &'static str> {
    use DesktopPrivateSpendAuthorization as Authorization;
    match (hardware_wallet, origin.source, authorization) {
        (
            false,
            PublicAccountSource::Derived
            | PublicAccountSource::Imported
            | PublicAccountSource::ExecutorDerived(_),
            Authorization::VaultPassword(password)
            | Authorization::ProtectedSoftwareSeed { password, .. },
        ) => Ok(Some(password.clone())),
        (true, PublicAccountSource::HardwareDerived, Authorization::PreauthorizedSigner(_)) => {
            Ok(None)
        }
        (
            true,
            PublicAccountSource::ExecutorDerived(_),
            Authorization::HardwareExecutor(hardware),
        ) if hardware.is_gas_payment_for(&origin.public_account_uuid) => Ok(None),
        (
            true,
            PublicAccountSource::Derived | PublicAccountSource::Imported,
            Authorization::PreauthorizedSigner(_),
        ) => payer_password
            .map(Some)
            .ok_or("Unlock the origin account to pay for refund gas."),
        _ => Err(
            "This approval does not authorize the blocked Shield refund and its origin account.",
        ),
    }
}
