use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use gpui_component::{
    Icon, IconName, Sizable,
    kbd::Kbd,
    menu::{DropdownMenu, PopupMenuItem},
    select::{SearchableVec, Select, SelectItem, SelectState},
    separator::Separator,
    tooltip::Tooltip,
};
use ui::chain_select::NetworkSelectItem;
use ui::clipboard::clipboard_with_toast;
use ui::controls::{app_button_base, app_input, app_muted_text, app_strong_text};
use ui::dialog::WalletDialogExt as _;
use ui::{icons, theme};
use wallet_ops::hardware::HardwareDeviceKind;
use wallet_ops::settings::EffectiveChainRegistry;
use wallet_ops::vault::{HardwareProfileMetadata, WalletMetadataBundle, WalletSource};

use crate::assets::RailgunActionIcon;
use crate::root::ui_helpers::dialog_footer;

use super::actions::{OpenChainSelector, OpenWalletSelector};
use super::key_export::WALLET_EXPORT_MENU_LABEL;
use super::utxo::short_hash;
use super::vault::{
    HardwareWalletDisplayInfo, hardware_device_kind_from_wallet_select_value,
    hardware_wallet_display_info,
};
use super::{
    APP_TEXT_SIZE, ChainUtxoState, WalletRoot, chain_load_overrides, dialog_max_height,
    secondary_dialog_content_width,
};

#[derive(Clone)]
pub(super) struct WalletSelectItem {
    pub(super) wallet_id: Arc<str>,
    pub(super) label: Arc<str>,
}

impl SelectItem for WalletSelectItem {
    type Value = Arc<str>;

    fn title(&self) -> SharedString {
        SharedString::from(self.label.to_string())
    }

    fn display_title(&self) -> Option<gpui::AnyElement> {
        Some(
            wallet_label_row(
                SharedString::from(self.label.to_string()),
                hardware_device_kind_from_wallet_select_value(self.wallet_id.as_ref()),
            )
            .into_any_element(),
        )
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        wallet_label_row(
            SharedString::from(self.label.to_string()),
            hardware_device_kind_from_wallet_select_value(self.wallet_id.as_ref()),
        )
    }

    fn value(&self) -> &Self::Value {
        &self.wallet_id
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.label.to_lowercase().contains(&query) || self.wallet_id.to_lowercase().contains(&query)
    }
}

pub(super) type NetworkSelectItems = ui::chain_select::ChainSelectItems<NetworkSelectItem>;

/// The configured chains among `chain_ids` with their names, in `chain_ids` order.
pub(super) fn chain_select_items(
    effective_chain_configs: &EffectiveChainRegistry,
    chain_ids: &[u64],
) -> Vec<(u64, String)> {
    chain_ids
        .iter()
        .copied()
        .filter_map(|chain_id| {
            effective_chain_configs
                .get(chain_id)
                .map(|chain| (chain_id, chain.name.clone()))
        })
        .collect()
}

/// The header's network selector over `items`, with `selected` chosen.
pub(super) fn new_chain_select(
    items: Vec<NetworkSelectItem>,
    selected: super::SelectedNetwork,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SelectState<NetworkSelectItems>> {
    cx.new(|cx| ui::chain_select::chain_select_state(items, Some(selected), window, cx))
}

/// The header's wallet selector, empty until the wallets load.
pub(super) fn new_wallet_select(
    window: &mut Window,
    cx: &mut App,
) -> Entity<SelectState<SearchableVec<WalletSelectItem>>> {
    cx.new(|cx| SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true))
}

/// The header selector's choices: the enabled EVM chains, then Tron while it is enabled.
pub(super) fn network_select_items(
    chains: impl IntoIterator<Item = (u64, String)>,
    tron_enabled: bool,
) -> Vec<NetworkSelectItem> {
    chains
        .into_iter()
        .map(|(chain_id, label)| NetworkSelectItem {
            network: super::SelectedNetwork::Evm(chain_id),
            label: label.into(),
        })
        .chain(tron_enabled.then(|| NetworkSelectItem {
            network: super::SelectedNetwork::Tron,
            label: railgun_ui::TRON_NAME.into(),
        }))
        .collect()
}

impl WalletRoot {
    pub(super) fn repair_wallet_cache_from_input(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if self
            .chain_states
            .get(&self.last_evm_chain)
            .is_some_and(ChainUtxoState::is_syncing)
        {
            self.repair_cache_error = Some(Arc::from(
                "Wait for wallet sync to finish before repairing the cache",
            ));
            cx.notify();
            return false;
        }
        if self.view_session.is_none() {
            self.repair_cache_error = Some(Arc::from("Choose a wallet before repairing the cache"));
            cx.notify();
            return false;
        }

        let raw_block = self.repair_cache_block_input.read(cx).value();
        let rewind_from = match parse_repair_cache_block(raw_block.as_ref()) {
            Ok(rewind_from) => rewind_from,
            Err(message) => {
                self.repair_cache_error = Some(Arc::from(message));
                cx.notify();
                return false;
            }
        };

        let mut overrides = chain_load_overrides();
        overrides.init_block_number = rewind_from;
        overrides.sync_to_block = None;
        overrides.rewind_wallet_cache = true;
        let started = self.start_chain_load(self.last_evm_chain, &overrides, true, cx);
        self.repair_cache_error = (!started)
            .then(|| Arc::from("Wallet sync is unavailable. Try repairing the cache again later."));
        cx.notify();
        started
    }

    fn open_repair_cache_dialog(window: &mut Window, cx: &mut Context<'_, Self>) {
        let root = cx.entity();
        let dialog_width = (window.viewport_size().width * 0.92).min(px(420.0));
        let dialog_max_height = dialog_max_height(window);
        let content_width = secondary_dialog_content_width(dialog_width);
        window.open_wallet_dialog(cx, move |dialog, _window, cx| {
            let submit_root = root.clone();
            let content_root = root.clone();
            dialog
                .w(dialog_width)
                .max_h(dialog_max_height)
                .title(app_strong_text("Repair wallet cache"))
                .footer(dialog_footer("Repair", false))
                .on_ok(move |_event, _window, cx| {
                    submit_root.update(cx, Self::repair_wallet_cache_from_input)
                })
                .child(
                    content_root
                        .read(cx)
                        .render_repair_cache_dialog_content(content_width),
                )
        });
    }

    pub(super) fn render_wallet_header(&self, root: &Entity<Self>) -> impl IntoElement {
        let lock_root = root.clone();
        let receive_address = self
            .view_session
            .as_ref()
            .and_then(|session| session.receive_address().ok());
        let hardware_wallet_info = self.active_hardware_wallet_display_info();

        div()
            .h(px(52.0))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px(px(14.0))
            .bg(rgb(theme::SURFACE))
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.render_wallet_selector())
                    .children(hardware_wallet_info.map(render_hardware_wallet_chip))
                    .child(self.render_wallet_actions_menu(root.clone())),
            )
            .child(self.render_chain_selector())
            .child(div().flex_1())
            .children(receive_address.clone().map(|address| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(rgb(theme::TEAL))
                    .child(SharedString::from(short_hash(&address)))
                    .child(clipboard_with_toast("wallet-receive-address-copy", address))
            }))
            .children(receive_address.map(|_| header_divider()))
            .child(
                app_button_base("wallet-lock-vault")
                    .outline()
                    .accessibility_label("Lock vault")
                    .tooltip("Lock vault")
                    .icon(Icon::default().path(icons::lock_icon_path()))
                    .on_click(move |_event, window, cx| {
                        lock_root.update(cx, |root, cx| {
                            root.request_vault_lock(window, cx);
                        });
                    }),
            )
    }

    fn render_wallet_actions_menu(&self, root: Entity<Self>) -> impl IntoElement {
        let repair_disabled = self.manage_wallets.changing_proof_maintenance
            || self.view_session.is_none()
            || self
                .chain_states
                .get(&self.last_evm_chain)
                .is_some_and(ChainUtxoState::is_syncing);
        let add_root = root.clone();
        let change_password_root = root.clone();
        let manage_root = root.clone();
        let export_root = root.clone();
        let open_passphrase_root = root.clone();
        let repair_root = root;
        let open_passphrase_wallet_id = self.selected_wallet_id.clone();
        let add_disabled = !self.root_replacement_is_allowed();
        let export_disabled = self.selected_wallet_id.is_none();
        let can_open_passphrase_wallet = open_passphrase_wallet_id
            .as_deref()
            .is_some_and(|wallet_id| self.passphrase_target(wallet_id).is_some());

        app_button_base("wallet-actions-menu-trigger")
            .outline()
            .xsmall()
            .h(px(24.0))
            .w(px(28.0))
            .accessibility_label("Wallet actions")
            .tooltip("Wallet actions")
            .icon(IconName::Ellipsis)
            .dropdown_menu(move |menu, _window, _cx| {
                let add_root = add_root.clone();
                let change_password_root = change_password_root.clone();
                let manage_root = manage_root.clone();
                let export_root = export_root.clone();
                let open_passphrase_root = open_passphrase_root.clone();
                let open_passphrase_wallet_id = open_passphrase_wallet_id.clone();
                let repair_root = repair_root.clone();
                menu.min_w(px(190.0))
                    .item(
                        PopupMenuItem::new("Add wallet")
                            .icon(IconName::Plus)
                            .disabled(add_disabled)
                            .on_click(move |_event, window, cx| {
                                add_root.update(cx, |root, cx| {
                                    root.open_add_wallet_dialog(window, cx);
                                });
                            }),
                    )
                    .when(can_open_passphrase_wallet, |menu| {
                        menu.item(
                            PopupMenuItem::new("Open passphrase wallet")
                                .icon(RailgunActionIcon::SquareAsterisk)
                                .on_click(move |_event, window, cx| {
                                    if let Some(wallet_id) = open_passphrase_wallet_id.as_ref() {
                                        open_passphrase_root.update(cx, |root, cx| {
                                            root.open_passphrase_wallet_authorization_dialog(
                                                wallet_id.clone(),
                                                window,
                                                cx,
                                            );
                                        });
                                    }
                                }),
                        )
                    })
                    .item(
                        PopupMenuItem::new(WALLET_EXPORT_MENU_LABEL)
                            .icon(RailgunActionIcon::KeyRound)
                            .disabled(export_disabled)
                            .on_click(move |_event, window, cx| {
                                export_root.update(cx, |root, cx| {
                                    root.open_key_export_dialog(window, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Manage wallets")
                            .icon(RailgunActionIcon::FolderCog)
                            .on_click(move |_event, window, cx| {
                                manage_root.update(cx, |root, cx| {
                                    root.open_manage_wallets_dialog(window, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Change vault password")
                            .icon(RailgunActionIcon::FilePenLine)
                            .on_click(move |_event, window, cx| {
                                change_password_root.update(cx, |root, cx| {
                                    root.open_change_vault_password_dialog(window, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Repair wallet cache")
                            .icon(RailgunActionIcon::Wrench)
                            .disabled(repair_disabled)
                            .on_click(move |_event, window, cx| {
                                repair_root.update(cx, |_root, cx| {
                                    Self::open_repair_cache_dialog(window, cx);
                                });
                            }),
                    )
            })
    }

    pub(super) fn render_repair_cache_dialog_content(&self, content_width: Pixels) -> gpui::Div {
        let input = self.repair_cache_block_input.clone();
        let error = self.repair_cache_error.clone();
        let start_block = self.selected_chain_wallet_start_block();
        let help_text = repair_cache_help_text(start_block.is_some());
        let start_block_hint = start_block.map(|start_block| {
            let hint_input = input.clone();
            let value = start_block.to_string();
            let label = match self.selected_wallet_source() {
                WalletSource::Generated => "generated wallet start block",
                WalletSource::Imported | WalletSource::ViewOnly => "wallet init block",
                WalletSource::LedgerDerived => "Ledger-derived wallet start block",
                WalletSource::TrezorDerived => "Trezor-derived wallet start block",
            };

            div()
                .id("wallet-repair-current-start-block")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded_sm()
                .cursor_pointer()
                .text_size(APP_TEXT_SIZE)
                .text_color(rgb(theme::PRIMARY))
                .hover(|this| this.bg(rgb(theme::SURFACE_HOVER_SUBTLE)))
                .tooltip(|window, cx| {
                    Tooltip::new("Fill repair block with this start block").build(window, cx)
                })
                .on_click(move |_event, window, cx| {
                    hint_input.update(cx, |input, cx| {
                        input.set_value(&value, window, cx);
                    });
                })
                .child(SharedString::from(format!("Use {label}: {start_block}")))
        });

        div()
            .w(content_width)
            .flex()
            .flex_col()
            .gap_3()
            .child(app_muted_text(help_text))
            .children(start_block_hint)
            .child(app_input(&input))
            .children(error.as_ref().map(|message| {
                div()
                    .text_size(APP_TEXT_SIZE)
                    .text_color(rgb(theme::DANGER))
                    .child(SharedString::from(message.to_string()))
            }))
    }

    pub(super) fn render_wallet_selector(&self) -> impl IntoElement {
        let wallet_focus = self.wallet_focus.clone();
        div()
            .id("wallet-selector")
            .h(px(24.0))
            .w(px(180.0))
            .flex()
            .items_center()
            // The key is shown only where the wallet view binding applies.
            .tooltip(move |window, cx| {
                Tooltip::new("Switch wallet")
                    .key_binding(Kbd::binding_for_action_in(
                        &OpenWalletSelector,
                        &wallet_focus,
                        window,
                    ))
                    .build(window, cx)
            })
            .child(
                Select::new(&self.wallet_select)
                    .appearance(false)
                    .small()
                    .w(px(180.0))
                    .h(px(24.0))
                    .menu_width(px(220.0))
                    .search_placeholder("Search wallets"),
            )
    }

    pub(super) fn render_chain_selector(&self) -> impl IntoElement {
        let wallet_focus = self.wallet_focus.clone();
        div()
            .id("chain-selector")
            .h(px(24.0))
            .w_48()
            .flex()
            .items_center()
            .tooltip(move |window, cx| {
                Tooltip::new("Switch network")
                    .key_binding(Kbd::binding_for_action_in(
                        &OpenChainSelector,
                        &wallet_focus,
                        window,
                    ))
                    .build(window, cx)
            })
            .child(
                ui::chain_select::chain_select(&self.chain_select)
                    .appearance(false)
                    .small()
                    .w_full()
                    .h(px(24.0))
                    .menu_width(px(240.0)),
            )
    }
}

impl WalletRoot {
    fn active_hardware_wallet_display_info(&self) -> Option<HardwareWalletDisplayInfo> {
        let selected_wallet_id = self.selected_wallet_id.as_deref()?;
        let wallet = self
            .wallet_metadata
            .iter()
            .find(|wallet| wallet.wallet_uuid == selected_wallet_id)?;
        hardware_wallet_display_info(wallet, self.active_hardware_profile_metadata(wallet))
    }

    #[cfg(feature = "hardware")]
    #[allow(clippy::unused_self)]
    pub(super) fn active_hardware_profile_metadata(
        &self,
        wallet: &WalletMetadataBundle,
    ) -> Option<&HardwareProfileMetadata> {
        let account = wallet.hardware_account.as_ref()?;
        self.hardware_profile_unlock
            .profile
            .as_ref()
            .filter(|profile| profile.profile_id == account.profile_id)
            .or_else(|| {
                self.hardware_profile
                    .active
                    .as_ref()
                    .filter(|profile| profile.profile_id == account.profile_id)
            })
    }

    #[cfg(not(feature = "hardware"))]
    #[allow(clippy::unused_self)]
    pub(super) const fn active_hardware_profile_metadata(
        &self,
        wallet: &WalletMetadataBundle,
    ) -> Option<&HardwareProfileMetadata> {
        let _ = wallet;
        None
    }
}

fn wallet_label_row(label: SharedString, device_kind: Option<HardwareDeviceKind>) -> gpui::Div {
    ui::wallet_identity::wallet_label_row(
        label,
        device_kind.map(|kind| match kind {
            HardwareDeviceKind::Ledger => "ledger",
            HardwareDeviceKind::Trezor => "trezor",
        }),
    )
}

fn render_hardware_wallet_chip(info: HardwareWalletDisplayInfo) -> impl IntoElement {
    let label = SharedString::from(info.chip_label);
    let tooltip = SharedString::from(info.detail_label);

    div()
        .id("active-hardware-wallet-detail")
        .h(px(24.0))
        .max_w(px(190.0))
        .flex()
        .items_center()
        .px(px(7.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::PRIMARY))
        .bg(rgb(theme::SURFACE))
        .text_size(px(11.0))
        .text_color(rgb(theme::PRIMARY))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(div().min_w(px(0.0)).truncate().child(label))
}

fn header_divider() -> impl IntoElement {
    Separator::vertical()
        .h(px(18.0))
        .mx(px(2.0))
        .color(rgb(theme::BORDER))
}

pub(super) fn parse_repair_cache_block(raw: &str) -> Result<Option<u64>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "0" {
        return Ok(None);
    }
    let block = trimmed
        .parse::<u64>()
        .map_err(|_| "Enter a block number, or 0 for deployment block.")?;
    Ok(Some(block))
}

pub(super) const fn repair_cache_help_text(has_start_block_hint: bool) -> &'static str {
    if has_start_block_hint {
        "Rewind and rescan this chain's wallet cache. Use 0 for deployment block, or use the wallet start block below."
    } else {
        "Rewind and rescan this chain's wallet cache. Use 0 for deployment block."
    }
}
