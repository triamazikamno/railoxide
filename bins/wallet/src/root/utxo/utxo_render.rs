use super::*;

impl WalletRoot {
    pub(in crate::root) fn focus_utxo_table_if_requested(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.focus_utxo_table_on_render
            || !should_focus_utxo_table(
                self.active_activity,
                self.active_wallet_tab,
                self.chain_states.get(&self.last_evm_chain),
            )
        {
            return;
        }
        if self
            .tx_search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            return;
        }

        self.utxo_table.read(cx).focus_handle(cx).focus(window, cx);
        self.focus_utxo_table_on_render = false;
    }

    pub(in crate::root) fn render_utxo_body(&self, root: &Entity<Self>) -> gpui::Div {
        if self.view_session.is_none() {
            return centered_message("Choose a wallet to view UTXOs");
        }
        // The debug UI fixture's rows show in the table whatever the chain's state. No release
        // build has any.
        let fixture_rows = crate::root::private_swap::ui_fixture_shows_utxos();
        match self.chain_states.get(&self.last_evm_chain) {
            Some(ChainUtxoState::Error {
                message,
                no_endpoint,
                ..
            }) if !fixture_rows => div()
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .child(self.render_chain_error_body(root, message.as_ref(), *no_endpoint)),
                ),
            Some(ChainUtxoState::Ready {
                snapshot, session, ..
            }) if snapshot.utxo_count == 0 && !fixture_rows => div()
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .gap_2()
                .child(self.render_utxo_controls(root))
                .child(centered_message(format!(
                    "No UTXOs found. Synced from block {}.",
                    session.start_block
                ))),
            state if fixture_rows || state.is_some_and(ChainUtxoState::renders_table) => div()
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .gap_2()
                .children(self.render_chain_head_notice(root))
                .child(self.render_utxo_controls(root))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .on_mouse_down(MouseButton::Left, {
                            let table = self.utxo_table.clone();
                            move |_event, window, cx| {
                                table.update(cx, |table, cx| {
                                    table.focus_handle(cx).focus(window, cx);
                                });
                            }
                        })
                        .child(DataTable::new(&self.utxo_table).large()),
                ),
            _ => centered_message("Select a chain to load UTXOs"),
        }
    }

    fn render_utxo_controls(&self, root: &Entity<Self>) -> impl IntoElement {
        let search_active = !self.tx_search_query.is_empty();
        let state = self.chain_states.get(&self.last_evm_chain);
        let snapshot = state.and_then(ChainUtxoState::snapshot);
        let local_pending_spent_count =
            snapshot.map_or(0, |snapshot| snapshot.local_pending_spent_count);
        let clear_search_input = self.tx_search_input.clone();
        let clear_search_table = self.utxo_table.clone();
        let search_input = app_input(&self.tx_search_input)
            .small()
            .when(search_active, |input| {
                input.suffix(
                    app_button_base("wallet-search-clear")
                        .ghost()
                        .xsmall()
                        .accessibility_label("Clear search")
                        .tooltip("Clear search")
                        .icon(IconName::Close)
                        .on_click(move |_event, window, cx| {
                            clear_search_input.update(cx, |input, cx| {
                                input.replace_all("", window, cx);
                            });
                            clear_search_table.update(cx, |table, cx| {
                                table.focus_handle(cx).focus(window, cx);
                            });
                        }),
                )
            });
        let spent_toggle_root = root.clone();
        let spent_toggle = Checkbox::new("wallet-toggle-spent-utxos")
            .label("Show spent")
            .checked(self.show_spent_utxos)
            .xsmall()
            .disabled(search_active)
            .opacity(if search_active { 0.45 } else { 1.0 })
            .on_click(move |checked, _window, cx| {
                let checked = *checked;
                spent_toggle_root.update(cx, |root, cx| {
                    root.set_spent_visibility(checked, cx);
                });
            });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .when(local_pending_spent_count > 0, |this| {
                this.child(
                    self.render_local_pending_spent_summary(
                        root.clone(),
                        local_pending_spent_count,
                    ),
                )
            })
            .children(self.render_executor_lock_summary(root))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_start()
                    .gap_2()
                    .child(div().w(px(280.0)).child(search_input))
                    .child(spent_toggle)
                    .child(div().flex_1())
                    .children(self.utxo_retry_button(root)),
            )
    }

    pub(in crate::root) fn render_activity_ppoi_status(
        &self,
        root: &Entity<Self>,
    ) -> Option<gpui::Div> {
        let state = self.chain_states.get(&self.selected_evm_chain()?)?;
        let snapshot = state.snapshot()?;
        let activity = self.ppoi_activity(Some(state));
        let owned = recoverable_poi_candidate_count(snapshot);
        let title = activity
            .title()
            .or_else(|| (owned > 0).then_some("PPOI status"))?;
        let detail = activity.expanded_detail().map(Into::into);
        let retry = self.utxo_retry_button_for(root, activity.workflow, owned);
        let has_actions = owned > 0 || retry.is_some();
        let card = if !has_actions && !activity.has_outstanding() {
            ui::private_assets::private_monitoring_status(title, detail)
        } else {
            let details_root = root.clone();
            let actions = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .when(owned > 0, |this| {
                    this.child(
                        app_button(
                            "wallet-activity-ppoi-details",
                            format!("Unverified outputs ({owned})"),
                        )
                        .debug_selector(|| "wallet-activity-ppoi-details".to_string())
                        .ghost()
                        .small()
                        .on_click(move |_, window, cx| {
                            details_root.update(cx, |root, cx| {
                                root.open_private_pending_status_dialog(window, cx);
                            });
                        }),
                    )
                })
                .children(retry);
            ui::private_assets::private_pending_status(title, detail, actions)
        };
        Some(div().px_3().pb_2().child(card))
    }

    fn utxo_retry_button(&self, root: &Entity<Self>) -> Option<gpui_component::button::Button> {
        let state = self.chain_states.get(&self.last_evm_chain);
        let snapshot = state.and_then(ChainUtxoState::snapshot);
        let ppoi_workflow_status = state.map_or_else(
            WalletPpoiWorkflowStatus::default,
            ChainUtxoState::ppoi_workflow_status,
        );
        let owned_ppoi_retry_candidates = snapshot.map_or(0, |snapshot| {
            recoverable_poi_candidate_count(snapshot.as_ref())
        });
        self.utxo_retry_button_for(root, ppoi_workflow_status, owned_ppoi_retry_candidates)
    }

    fn utxo_retry_button_for(
        &self,
        root: &Entity<Self>,
        ppoi_workflow_status: WalletPpoiWorkflowStatus,
        owned_ppoi_retry_candidates: usize,
    ) -> Option<gpui_component::button::Button> {
        let (poi_refreshing, session_available) = self.poi_retry_controls();
        #[cfg(debug_assertions)]
        let owned_ppoi_retry_candidates = if crate::root::private_swap::ui_fixture_ppoi() {
            1
        } else {
            owned_ppoi_retry_candidates
        };
        if !global_poi_retry_available(
            session_available,
            poi_refreshing,
            ppoi_workflow_status
                .needs_attention
                .saturating_add(ppoi_workflow_status.recovery_needs_attention),
            owned_ppoi_retry_candidates,
        ) {
            return None;
        }

        let root = root.clone();
        let id = "wallet-retry-poi-recovery";
        Some(app_button(id, poi_retry_button_label(poi_refreshing))
            .outline()
            .small()
            .debug_selector(|| id.to_owned())
            .tooltip("PPOI submission is normally automatic. Retry also processes recipient and broadcaster-fee outputs created by this wallet.")
            .on_click(move |_event, window, cx| {
                root.update(cx, |root, cx| root.retry_poi_submissions(window, cx));
            }))
    }

    fn render_local_pending_spent_summary(
        &self,
        root: Entity<Self>,
        count: usize,
    ) -> impl IntoElement {
        let begin_root = root.clone();
        let cancel_root = root.clone();
        let clear_root = root;
        local_pending_spent_card(
            "wallet",
            local_pending_spent_summary(count),
            self.local_pending_spent_clear_confirming,
            move |_window, cx| {
                begin_root.update(cx, |root, cx| {
                    root.begin_clear_local_pending_spent_confirmation(cx);
                });
            },
            move |_window, cx| {
                cancel_root.update(cx, |root, cx| {
                    root.cancel_clear_local_pending_spent_confirmation(cx);
                });
            },
            move |_window, cx| {
                clear_root.update(cx, |root, cx| {
                    root.clear_local_pending_spent_locks(cx);
                });
            },
        )
    }
}
