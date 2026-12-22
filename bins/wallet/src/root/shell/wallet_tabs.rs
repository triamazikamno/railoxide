#[allow(clippy::wildcard_imports)]
use super::*;
use gpui_component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
};

/// The sidebar's width collapsed to its icons.
const COLLAPSED_SIDEBAR_WIDTH: gpui::Pixels = px(48.0);
/// Narrower than this beside the sidebar, the tabs need the shortcut hint's room: with it, the
/// last tab would be hidden behind it.
const WALLET_TAB_HINT_MIN_WIDTH: gpui::Rems = gpui::rems(44.0);

impl WalletRoot {
    pub(super) fn render_wallet_tabs(
        &self,
        root: &Entity<Self>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let selected_index = WalletTab::ALL
            .iter()
            .position(|tab| *tab == self.active_wallet_tab)
            .unwrap_or(0);
        let tab_root = root.clone();
        let pending_walletconnect_requests = self.walletconnect_pending_request_count();

        TabBar::new("wallet-tabs")
            .underline()
            .w_full()
            .flex_none()
            .px(px(14.0))
            .selected_index(selected_index)
            .when_some(self.render_wallet_tab_hint(window, cx), |tabs, hint| {
                tabs.suffix(hint)
            })
            .on_click(move |index, _window, cx| {
                let Some(tab) = WalletTab::ALL.get(*index).copied() else {
                    return;
                };
                tab_root.update(cx, |root, cx| {
                    root.select_wallet_tab(tab, cx);
                });
            })
            .children(WalletTab::ALL.into_iter().map(|tab| {
                let unavailable = tab.needs_railgun() && !self.selected_chain_has_railgun();
                let icon = Icon::empty()
                    .path(tab.icon_path())
                    .with_size(px(18.0))
                    .text_color(rgb(theme::TEXT))
                    // With the tab's own gap, 8px from the label, as in a Button.
                    .mr_1();
                let unread = tab == WalletTab::Activity
                    && self.active_wallet_tab != WalletTab::Activity
                    && self.wallet_activity.unread();
                Tab::new()
                    .disabled(unavailable)
                    .when(unavailable, |tab| {
                        let reason = self.railgun_unavailable_reason();
                        tab.tooltip(move |window, cx| Tooltip::new(reason).build(window, cx))
                    })
                    .when(unread, |tab| {
                        tab.tooltip(|window, cx| {
                            Tooltip::new("Funds received since you last opened Activity")
                                .build(window, cx)
                        })
                    })
                    .label(tab.label())
                    .map(|tab| {
                        if unread {
                            tab.prefix(
                                div()
                                    .debug_selector(|| "wallet-tab-activity-unread".to_owned())
                                    .child(
                                        Badge::new().dot().color(rgb(theme::PRIMARY)).child(icon),
                                    ),
                            )
                        } else {
                            tab.prefix(icon)
                        }
                    })
                    .when(
                        tab == WalletTab::Public
                            && self.active_wallet_tab != WalletTab::Public
                            && pending_walletconnect_requests > 0,
                        |tab| {
                            tab.suffix(walletconnect_tab_attention_badge(
                                pending_walletconnect_requests,
                            ))
                        },
                    )
            }))
    }

    /// The width beside the sidebar, where the wallet's tabs and content lie.
    pub(in crate::root) fn wallet_workspace_width(&self, window: &Window) -> gpui::Pixels {
        let viewport = window.viewport_size().width;
        let collapsed = if viewport < SIDEBAR_AUTO_COLLAPSE_WIDTH {
            !self.sidebar_narrow_expanded
        } else {
            self.sidebar_manually_collapsed
        };
        let sidebar = if collapsed {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            crate::root::SIDEBAR_WIDTH
        };
        (viewport - sidebar).max(px(0.0))
    }

    fn render_wallet_tab_hint(&self, window: &Window, cx: &App) -> Option<gpui::Div> {
        let room = WALLET_TAB_HINT_MIN_WIDTH.to_pixels(window.rem_size());
        if self.wallet_workspace_width(window) < room {
            return None;
        }
        let key = Kbd::binding_for_action_in(&NextWalletTab, &self.wallet_focus, window)?;
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    key.outline()
                        .font_family(crate::assets::KEYCAP_FONT_FAMILY)
                        .font_weight(FontWeight::NORMAL)
                        .font_features(gpui::FontFeatures(Arc::new(vec![("case".into(), 1)]))),
                )
                .child(
                    div()
                        .text_size(gpui::rems(11.0 / 16.0))
                        .line_height(gpui::rems(14.0 / 16.0))
                        .text_color(cx.theme().muted_foreground)
                        .child("switch tab"),
                ),
        )
    }

    pub(super) fn render_wallet_content(
        &self,
        root: &Entity<Self>,
        window: &Window,
        cx: &gpui::App,
    ) -> gpui::AnyElement {
        match self.active_wallet_tab {
            WalletTab::Private => self.render_private_assets_body(root, cx),
            WalletTab::Public => self.render_public_wallet_body(root, window, cx),
            WalletTab::Activity => self.render_wallet_activity_body(root, cx),
            WalletTab::UTXOs => self
                .render_utxo_body(root)
                .debug_selector(|| "wallet-utxos-body".to_owned())
                .into_any_element(),
            WalletTab::Pool => self.render_pool_body(root, window, cx),
        }
    }

    /// A link that opens `chain_id`'s settings. `id` is also its debug selector.
    pub(in crate::root) fn chain_settings_link(
        root: &Entity<Self>,
        id: &'static str,
        chain_id: u64,
    ) -> Button {
        let root = root.clone();
        app_button(id, "Chain settings…")
            .debug_selector(move || id.to_owned())
            .link()
            .xsmall()
            .compact()
            .on_click(move |_event, window, cx| {
                root.update(cx, |root, cx| root.open_chain_editor(chain_id, window, cx));
            })
    }

    /// Says that the selected chain's private sync waits for a chain head, while it has none.
    pub(in crate::root) fn render_chain_head_notice(
        &self,
        root: &Entity<Self>,
    ) -> Option<gpui::Div> {
        let chain_id = self.last_evm_chain;
        let waiting = matches!(
            self.chain_states.get(&chain_id),
            Some(ChainUtxoState::Syncing { sync_tip, .. }) if sync_tip.head_block.is_none()
        );
        waiting.then(|| {
            let message = format!(
                "Waiting for {}'s latest block. The wallet will keep trying. If you use your own \
                 node, check that it's running.",
                self.evm_chain_name(chain_id)
            );
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Alert::info("wallet-chain-head-notice", message)
                        .small()
                        .flex_1()
                        .min_w_0(),
                )
                .child(Self::chain_settings_link(
                    root,
                    "wallet-chain-head-settings",
                    chain_id,
                ))
        })
    }

    pub(in crate::root) fn render_chain_error_body(
        &self,
        root: &Entity<Self>,
        message: &str,
        no_endpoint: bool,
    ) -> gpui::Div {
        let can_retry =
            matches!(self.vault_state, VaultState::ViewUnlocked) && self.view_session.is_some();
        let retry_root = root.clone();
        let chain_id = self.last_evm_chain;
        let message = if no_endpoint {
            format!(
                "Can't read {} data. Its RPC endpoints aren't responding or are for another \
                 chain.\nIf you use your own node, check that it's running.",
                self.evm_chain_name(chain_id)
            )
        } else {
            message.to_owned()
        };
        let retry = can_retry.then(|| {
            app_button("wallet-chain-retry-sync", "Retry sync")
                .outline()
                .small()
                .on_click(move |_event, _window, cx| {
                    retry_root.update(cx, |root, cx| {
                        if root.view_session.is_none() {
                            return;
                        }
                        let chain_id = root.last_evm_chain;
                        let overrides = chain_load_overrides();
                        root.start_chain_load(chain_id, &overrides, true, cx);
                    });
                })
        });
        let settings = no_endpoint
            .then(|| Self::chain_settings_link(root, "wallet-chain-error-settings", chain_id));

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .max_w(px(520.0))
                    .text_color(rgb(theme::DANGER))
                    .text_align(gpui::TextAlign::Center)
                    .child(SharedString::from(message)),
            )
            .when(can_retry || no_endpoint, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .children(retry)
                        .children(settings),
                )
            })
    }
}

fn walletconnect_tab_attention_badge(count: usize) -> impl IntoElement {
    app_status_tag(attention_count_label(count), theme::WARNING)
}

fn attention_count_label(count: usize) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}
