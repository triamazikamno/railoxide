#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    pub(in crate::root) fn open_private_pending_status_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.close_all_dialogs(cx);
        self.private_pending_status_dialog_open = true;
        let root = cx.entity();
        let dialog_width = (window.viewport_size().width * 0.92).min(px(520.0));
        let dialog_max_height = dialog_max_height(window);
        let content_width = secondary_dialog_content_width(dialog_width);
        window.open_wallet_dialog(cx, move |dialog, _window, cx| {
            let close_root = root.clone();
            let content_root = root.clone();
            let content = content_root
                .read(cx)
                .current_private_pending_summary()
                .map_or_else(
                    || private_pending_status_empty(content_width),
                    |summary| {
                        Self::render_private_pending_status_dialog_content(
                            &content_root,
                            &summary,
                            content_width,
                        )
                    },
                );
            dialog
                .w(dialog_width)
                .max_h(dialog_max_height)
                .title(app_strong_text("Private asset status"))
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .on_close(move |_event, _window, cx| {
                    close_root.update(cx, |root, _cx| {
                        root.private_pending_status_dialog_open = false;
                    });
                })
                .child(content)
        });
    }

    #[cfg(debug_assertions)]
    pub(super) fn fixture_ppoi_summary() -> Option<PrivatePendingSummary> {
        crate::root::private_swap::ui_fixture_ppoi().then(|| PrivatePendingSummary {
            blocked_shield_rows: Vec::new(),
            pending_poi_assets: vec![PrivatePendingAssetLine {
                label: "USDC".into(),
                amount: "42.50".into(),
                shield_wait: None,
            }],
            pending_incoming_assets: Vec::new(),
            pending_outgoing_assets: Vec::new(),
            affected_asset_count: 1,
            recoverable_poi_outputs: 1,
            recoverable_ppoi_states: vec![UtxoPpoiState::Missing],
            ppoi: PpoiActivity {
                workflow: wallet_ops::WalletPpoiWorkflowStatus::default(),
                maintenance: true,
                refreshing: true,
                in_flight: 0,
            },
            can_refund: true,
            poi_refresh_session: None,
        })
    }

    fn current_private_pending_summary(&self) -> Option<PrivatePendingSummary> {
        #[cfg(debug_assertions)]
        if let Some(summary) = Self::fixture_ppoi_summary() {
            return Some(summary);
        }
        let snapshot = self.chain_states.get(&self.last_evm_chain)?.snapshot()?;
        let presentation = self.private_asset_presentation(snapshot);
        self.private_pending_summary_from_snapshot(snapshot, &presentation.rows)
    }

    pub(super) fn private_pending_summary_from_snapshot(
        &self,
        snapshot: &ListUtxosOutput,
        assets: &[FormattedTokenTotal],
    ) -> Option<PrivatePendingSummary> {
        let chain_state = self.chain_states.get(&self.last_evm_chain);
        let blocked_shield_rows = blocked_shield_rescue_display_rows(
            snapshot,
            &self.blocked_shield_rescue_rows,
            &self.blocked_shield_refunds_in_flight,
        );
        private_pending_summary_with_workflow(
            assets,
            snapshot,
            blocked_shield_rows,
            self.ppoi_activity(chain_state),
            self.has_spending_wallet(),
            chain_state.and_then(ChainUtxoState::poi_refresh_session),
        )
    }

    pub(in crate::root) fn private_pending_status_has_shield_timer(&self) -> bool {
        let Some(snapshot) = self
            .chain_states
            .get(&self.last_evm_chain)
            .and_then(ChainUtxoState::snapshot)
        else {
            return false;
        };
        let waits = pending_shield_waits_by_token(snapshot, now_epoch_secs());
        self.private_asset_presentation(snapshot)
            .rows
            .iter()
            .filter(|asset| should_show_pending_poi_amount(asset.pending_poi_total))
            .any(|asset| {
                asset
                    .token
                    .and_then(|token| waits.get(&token).copied())
                    .is_some_and(|wait| {
                        pending_shield_wait_matches_total(wait, asset.pending_poi_total)
                    })
            })
    }

    pub(super) fn render_private_pending_status_card(
        root: &Entity<Self>,
        summary: &PrivatePendingSummary,
    ) -> gpui::Div {
        let details_root = root.clone();
        ui::private_assets::private_pending_status(
            private_pending_summary_title(summary),
            private_pending_summary_detail(summary).map(Into::into),
            app_button("wallet-private-pending-details", "Details")
                .ghost()
                .xsmall()
                .compact()
                .on_click(move |_event, window, cx| {
                    details_root.update(cx, |root, cx| {
                        root.open_private_pending_status_dialog(window, cx);
                    });
                }),
        )
    }

    fn render_private_pending_status_dialog_content(
        root: &Entity<Self>,
        summary: &PrivatePendingSummary,
        content_width: Pixels,
    ) -> gpui::Div {
        let close_root = root.clone();
        let recoverable = summary.recoverable_poi_outputs;
        div()
            .w(content_width)
            .flex()
            .flex_col()
            .gap_3()
            .when(!summary.blocked_shield_rows.is_empty(), |this| {
                this.child(private_blocked_shield_detail_section(
                    root,
                    &summary.blocked_shield_rows,
                    summary.can_refund,
                ))
            })
            .children(private_ppoi_workflow_section(summary.ppoi))
            .child(ui::private_assets::private_pending_details(
                private_pending_presentation(summary)
                    .categories
                    .into_iter()
                    .map(|category| ui::private_assets::PrivatePendingCategory {
                        title: category.title.into(),
                        count: category.count.into(),
                        detail: category.detail.into(),
                        assets: category
                            .assets
                            .into_iter()
                            .map(|asset| ui::private_assets::PrivatePendingAmount {
                                label: asset.label.into(),
                                amount: asset.amount.into(),
                                shield_wait: asset.shield_wait.map(Into::into),
                            })
                            .collect(),
                    })
                    .collect(),
            ))
            .when(recoverable > 0, |this| {
                this.child(private_pending_retry_section(
                    recoverable,
                    &summary.recoverable_ppoi_states,
                    summary.ppoi.maintenance,
                ))
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        app_button("wallet-private-pending-dialog-close", "Close")
                            .outline()
                            .small()
                            .on_click(move |_event, window, cx| {
                                close_root.update(cx, |root, _cx| {
                                    root.private_pending_status_dialog_open = false;
                                });
                                window.close_dialog(cx);
                            }),
                    )
                    .children(Self::pending_retry_button(root, summary)),
            )
    }

    fn pending_retry_button(
        root: &Entity<Self>,
        summary: &PrivatePendingSummary,
    ) -> Option<gpui_component::button::Button> {
        if !summary.ppoi.maintenance {
            return None;
        }
        let workflow = summary.ppoi.workflow;
        let outstanding = workflow
            .needs_attention
            .saturating_add(workflow.awaiting_recovery);
        let count = summary
            .recoverable_poi_outputs
            .saturating_add(usize::try_from(outstanding).unwrap_or(usize::MAX));
        if count == 0 {
            return None;
        }
        let retry_available = summary.poi_refresh_session.is_some();
        #[cfg(debug_assertions)]
        let retry_available = retry_available || crate::root::private_swap::ui_fixture_ppoi();
        let root = root.clone();
        let id = "wallet-private-pending-dialog-retry-poi";
        Some(
            app_button(id, retry_poi_label(count, summary.ppoi.refreshing))
                .primary()
                .small()
                .debug_selector(|| id.to_owned())
                .disabled(!retry_available)
                .on_click(move |_event, window, cx| {
                    root.update(cx, |root, cx| root.retry_poi_submissions(window, cx));
                }),
        )
    }
}

pub(in crate::root) fn retry_poi_label(count: usize, retrying: bool) -> String {
    if retrying {
        "Queue PPOI retry".to_string()
    } else if count == 1 {
        "Retry".to_string()
    } else {
        format!("Retry ({count})")
    }
}

fn private_pending_status_empty(content_width: Pixels) -> gpui::Div {
    div()
        .w(content_width)
        .text_size(px(13.0))
        .line_height(px(19.0))
        .text_color(rgb(theme::TEXT_MUTED))
        .child("Nothing needs attention right now.")
}

fn private_ppoi_workflow_section(activity: PpoiActivity) -> Option<gpui::Div> {
    let status = activity.workflow;
    let title = activity.title()?;
    let detail = activity.expanded_detail()?;
    if !activity.has_outstanding() {
        return Some(private_pending_section_card(
            theme::TEXT_MUTED,
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(app_strong_text(title))
                .child(app_muted_text(detail).whitespace_normal()),
        ));
    }
    let count = usize::try_from(status.outstanding_count()).unwrap_or(usize::MAX);
    let color = if status.needs_attention > 0 || status.recovery_needs_attention > 0 {
        theme::DANGER
    } else {
        theme::WARNING
    };
    let content = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(private_pending_section_header(
            title,
            count_label(count, "PPOI output"),
            color,
            RailgunActionIcon::Clock,
        ))
        .child(
            app_muted_text(detail)
                .text_size(px(12.0))
                .line_height(px(17.0))
                .whitespace_normal(),
        )
        .child(
            app_muted_text(
                "Outgoing proof recovery runs automatically and does not affect your displayed balance.",
            )
            .text_size(px(12.0))
            .line_height(px(17.0))
            .whitespace_normal(),
        );
    Some(private_pending_section_card(color, content))
}

fn private_pending_section_card(accent_color: u32, content: gpui::Div) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_3()
        .p(px(10.0))
        .child(private_pending_section_accent(accent_color))
        .child(content.flex_1().min_w(px(0.0)))
}

fn private_pending_section_accent(accent_color: u32) -> gpui::Div {
    div()
        .w(px(3.0))
        .min_h(px(48.0))
        .h_full()
        .flex_none()
        .rounded_full()
        .bg(rgb_with_alpha(accent_color, 0.82))
}

fn private_pending_section_header(
    title: &'static str,
    count_label: String,
    accent_color: u32,
    icon: RailgunActionIcon,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Icon::new(icon).xsmall().text_color(rgb(accent_color)))
                .child(app_strong_text(title)),
        )
        .child(app_muted_text(count_label).text_size(px(12.0)))
}

fn private_blocked_shield_detail_section(
    root: &Entity<WalletRoot>,
    rows: &[UtxoDisplayRow],
    can_refund: bool,
) -> gpui::Div {
    let content = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(private_pending_section_header(
            "Blocked Shields",
            pending_output_count_label(rows.len()),
            theme::DANGER,
            RailgunActionIcon::Shield,
        ))
        .child(
            app_muted_text(if can_refund {
                "These can't be spent privately. When the original account is known, you can refund them to it."
            } else {
                "These can't be spent privately. Open the spending wallet to request a refund."
            })
                .text_size(px(12.0))
                .line_height(px(17.0))
                .whitespace_normal(),
        )
        .children(
            rows.iter()
                .enumerate()
                .map(|(ix, row)| private_blocked_shield_row(root, ix, row, can_refund)),
        );
    private_pending_section_card(theme::DANGER, content)
}

fn private_blocked_shield_row(
    root: &Entity<WalletRoot>,
    ix: usize,
    row: &UtxoDisplayRow,
    can_refund: bool,
) -> gpui::Div {
    let status = if can_refund {
        blocked_shield_status_label(row)
    } else {
        "Blocked Shield".to_owned()
    };
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_3()
        .text_size(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_color(rgb(theme::TEXT))
                        .child(SharedString::from(format!("{} {}", row.amount, row.token))),
                )
                .child(
                    app_muted_text(format!("{} · {}", status, short_hash(&row.source_tx_hash)))
                        .text_size(px(12.0))
                        .whitespace_normal(),
                ),
        )
        .when(can_refund, |this| {
            this.child(private_blocked_shield_action(root, ix, row))
        })
}

fn private_blocked_shield_action(
    root: &Entity<WalletRoot>,
    ix: usize,
    row: &UtxoDisplayRow,
) -> impl IntoElement {
    let action_available = blocked_shield_refund_action_available(row);
    let resolving = blocked_shield_refund_origin_resolving(row);
    let action_label = blocked_shield_action_label(row);
    let action_row = row.clone();
    let action_root = root.clone();
    let mut action = app_button(
        SharedString::from(format!("wallet-private-blocked-shield-action-{ix}")),
        action_label,
    )
    .small();
    if row
        .blocked_shield_rescue
        .as_ref()
        .is_some_and(|rescue| rescue.eligible)
    {
        action = action.danger();
    } else {
        action = action.outline();
    }
    action = action.loading(resolving).disabled(resolving);
    if action_available {
        action = action.on_click(move |_event, window, cx| {
            let row = action_row.clone();
            action_root.update(cx, |root, cx| {
                root.begin_blocked_shield_refund(&row, window, cx);
            });
        });
    } else {
        action = action.disabled(true);
    }

    action
}

fn blocked_shield_action_label(row: &UtxoDisplayRow) -> &'static str {
    if blocked_shield_refund_action_available(row) || blocked_shield_refund_origin_resolving(row) {
        "Refund"
    } else {
        "Unavailable"
    }
}

fn blocked_shield_status_label(row: &UtxoDisplayRow) -> String {
    let Some(rescue) = row.blocked_shield_rescue.as_ref() else {
        return "Refund unavailable".to_string();
    };
    if rescue.eligible {
        return "Refund available".to_string();
    }
    if let Some(reason) = &rescue.disabled_reason {
        return reason.clone();
    }
    if blocked_shield_refund_action_available(row) {
        return "Origin check needed".to_string();
    }
    "Refund unavailable".to_string()
}

fn private_pending_shield_wait_label(wait: Option<PrivatePendingShieldWait>) -> Option<String> {
    let wait = wait?;
    let display =
        shield_poi_wait_time_display(wait.latest_source_block_timestamp, now_epoch_secs())?;
    Some(if wait.has_delayed && wait.output_count == 1 {
        "Shield · taking longer than usual".to_string()
    } else if wait.has_delayed {
        format!(
            "{} Shields · some taking longer than usual",
            wait.output_count
        )
    } else if wait.output_count == 1 {
        format!("Shield · ready in {}", display.label)
    } else {
        format!(
            "{} Shields · ready in up to {}",
            wait.output_count, display.label
        )
    })
}

pub(in crate::root) fn private_pending_presentation(
    summary: &PrivatePendingSummary,
) -> wallet_ops::gateway::GatewayPrivatePending {
    use wallet_ops::gateway::{
        GatewayPrivatePending, GatewayPrivatePendingAmount, GatewayPrivatePendingCategory,
    };
    let mut pending = GatewayPrivatePending::default();
    pending.title = private_pending_summary_title(summary);
    pending.detail = private_pending_summary_detail(summary).map(str::to_owned);
    for (title, detail, assets, prefix) in [
        (
            "Pending incoming",
            "Waiting for the network to confirm.",
            &summary.pending_incoming_assets,
            "+",
        ),
        (
            "Pending outgoing",
            "Waiting for the network to confirm.",
            &summary.pending_outgoing_assets,
            "-",
        ),
        (
            "Not yet spendable",
            if summary.ppoi.maintenance {
                "These need Private Proof of Innocence (PPOI) verification before they can be spent. It usually completes on its own."
            } else {
                "These outputs are waiting for Private Proof of Innocence (PPOI) verification."
            },
            &summary.pending_poi_assets,
            "",
        ),
    ] {
        if assets.is_empty() {
            continue;
        }
        let mut category = GatewayPrivatePendingCategory::default();
        category.title = title.into();
        category.count = pending_asset_count_label(assets.len());
        category.detail = detail.into();
        category.assets = assets
            .iter()
            .map(|asset| {
                let mut row = GatewayPrivatePendingAmount::default();
                row.label.clone_from(&asset.label);
                row.amount = format!("{prefix}{}", asset.amount);
                row.shield_wait = private_pending_shield_wait_label(asset.shield_wait);
                row
            })
            .collect();
        pending.categories.push(category);
    }
    pending
}

fn private_pending_retry_section(
    recoverable: usize,
    states: &[UtxoPpoiState],
    maintenance: bool,
) -> gpui::Div {
    let content = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(private_pending_section_header(
            if maintenance { "Retry PPOI" } else { "Unverified outputs" },
            pending_output_count_label(recoverable),
            theme::DANGER,
            RailgunActionIcon::Clock,
        ))
        .child(
            app_muted_text(if maintenance {
                "Submission is normally automatic. If a sender proof is missing, open and sync the sending wallet, then retry there if maintenance is on."
            } else {
                "The sending wallet may need to supply a proof."
            })
                .text_size(px(12.0))
                .line_height(px(17.0))
                .whitespace_normal(),
        )
        .children(states.iter().map(|state| {
            app_muted_text(crate::root::utxo::ppoi_output_detail(*state, maintenance))
                .text_size(px(12.0))
                .line_height(px(17.0))
                .whitespace_normal()
        }));
    private_pending_section_card(theme::DANGER, content)
}

fn pending_output_count_label(count: usize) -> String {
    if count == 1 {
        "1 output".to_string()
    } else {
        format!("{count} outputs")
    }
}

pub(super) fn pending_asset_count_label(count: usize) -> String {
    if count == 1 {
        "1 asset".to_string()
    } else {
        format!("{count} assets")
    }
}
