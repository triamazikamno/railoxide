//! The Pool tab's page: the toolbar, the summary and, in Deposits mode, the tree tiles, above the
//! panel. While statistics are not available yet or out of date, the page is placeholders in the
//! shape of the summary, the tiles and the chart; when they are not configured or list no known
//! token, it is only a message saying why.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, Styled, Window, div, prelude::FluentBuilder as _, px, relative, rems,
    rgb,
};
use gpui_component::button::{Button, ButtonGroup};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::skeleton::Skeleton;
use gpui_component::switch::Switch;
use gpui_component::{Disableable as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex};
use railgun_ui::{format_token_amount, group_thousands};
use ui::controls::{
    app_button_base, app_muted_text, app_segment_button, app_strong_text, app_text,
};
use ui::theme::{self, APP_TEXT_LINE_HEIGHT};
use wallet_ops::{PoolMode, PoolSummary, PoolToken, PoolTreeTile, PoolView, StatisticsNotice};

use crate::assets::RailgunActionIcon;
use crate::root::amount_privacy::notice_text;
use crate::root::ui_helpers::now_unix;
use crate::root::{WalletRoot, app_status_tag};

use super::chart_hover::grouped;
use super::panel::CHART_HEIGHT;
use super::sources::PoolSources;
use super::tab::{MIN_COUNT_PRESETS, PoolTab, listed_token};
use super::words::{
    NO_LISTED_TOKEN, WALLET_DATA_UNAVAILABLE, min_count_label, mode_title, wallet_switch_label,
};

/// The wallet content's padding on both sides of the tab.
const CONTENT_PADDING: f32 = 24.0;
/// The token control's width, as the swap form's token pill.
const TOKEN_SELECT_WIDTH: f32 = 9.0;
/// The token list's width, which fits a symbol with "2,350,000 · $2.35M".
const TOKEN_MENU_WIDTH: f32 = 18.0;
/// Tiles never get narrower than this, which fits "22,086 deposits"; the ones that do not fit
/// wrap to the next row.
const TILE_MIN_WIDTH: f32 = 120.0;
const TILE_GAP: f32 = 8.0;
/// The tile placeholders shown while the trees are unknown.
const PLACEHOLDER_TILES: usize = 4;

/// One frame of the Pool tab: its state, sources and view model, and the root its controls
/// update.
pub(super) struct PoolPage<'a> {
    pub(super) root: &'a Entity<WalletRoot>,
    pub(super) tab: &'a PoolTab,
    pub(super) sources: &'a PoolSources,
    pub(super) view: &'a Rc<PoolView>,
    /// The page's width, which sets how many tiles fit in a row.
    pub(super) width: Pixels,
    pub(super) window: &'a Window,
    pub(super) cx: &'a App,
}

impl WalletRoot {
    pub(in crate::root) fn render_pool_body(
        &self,
        root: &Entity<Self>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let sources = self.pool_sources();
        let view = self.pool.view(&sources, &self.effective_token_registry);
        let page = PoolPage {
            root,
            tab: &self.pool,
            sources: &sources,
            view: &view,
            width: self.wallet_workspace_width(window) - px(CONTENT_PADDING),
            window,
            cx,
        };
        div()
            .id("wallet-pool-body")
            .debug_selector(|| "wallet-pool-body".to_owned())
            .size_full()
            .overflow_y_scrollbar()
            .child(page.render())
            .into_any_element()
    }
}

impl PoolPage<'_> {
    fn render(&self) -> AnyElement {
        let page = v_flex().w_full().min_w_0().gap_3().pb_3();
        let token = listed_token(self.view);
        match (&self.view.content, token) {
            (Ok(Some(content)), Some(token)) => page
                .child(self.toolbar())
                .child(summary(&content.summary, token))
                // Exits have no tree, so they show no tiles.
                .when(self.tab.mode == PoolMode::Deposits, |page| {
                    page.child(self.tiles(token))
                })
                .child(self.panel(content, token))
                .into_any_element(),
            // Out of date is mostly the stored snapshot before the session's first fetch lands.
            (Err(StatisticsNotice::NotYetAvailable | StatisticsNotice::OutOfDate), _) => page
                .child(summary_placeholder())
                .child(self.tiles_placeholder())
                .child(chart_placeholder())
                .into_any_element(),
            (Err(reason), _) => notice(notice_text(*reason)),
            _ => notice(NO_LISTED_TOKEN),
        }
    }

    pub(super) const fn wallet_shown(&self) -> bool {
        self.tab.wallet_shown(self.sources)
    }

    fn toolbar(&self) -> impl IntoElement {
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .child(self.token_select())
            .child(self.mode_choice())
            .child(self.min_count_menu())
            .child(div().flex_1())
            .child(self.wallet_switch())
    }

    /// The searchable token select of the swap form's Sell token, which the tab keeps in step
    /// with its tokens. Its list is wider, for each token's pool balance and value.
    fn token_select(&self) -> impl IntoElement {
        div()
            .debug_selector(|| "pool-token".to_owned())
            .w(rems(TOKEN_SELECT_WIDTH))
            .flex_none()
            .child(
                ui::private_action::asset_select(&self.tab.token_select, false)
                    .small()
                    .menu_width(rems(TOKEN_MENU_WIDTH)),
            )
    }

    fn mode_choice(&self) -> ButtonGroup {
        self.choice(
            "pool-mode",
            [
                (
                    "pool-mode-deposits",
                    mode_title(PoolMode::Deposits),
                    PoolMode::Deposits,
                ),
                (
                    "pool-mode-exits",
                    mode_title(PoolMode::Exits),
                    PoolMode::Exits,
                ),
            ],
            self.tab.mode,
            |pool, mode| pool.mode = mode,
        )
        .small()
    }

    fn min_count_menu(&self) -> impl IntoElement {
        let root = self.root.clone();
        let current = self.tab.min_count();
        app_button_base("pool-min-count")
            .debug_selector(|| "pool-min-count".to_owned())
            .outline()
            .small()
            .dropdown_caret(true)
            .label(min_count_label(current))
            .dropdown_menu(move |menu, _, _| {
                MIN_COUNT_PRESETS.into_iter().fold(menu, |menu, count| {
                    let root = root.clone();
                    menu.item(
                        PopupMenuItem::new(min_count_label(count))
                            .checked(count == current)
                            .on_click(move |_, _, cx| {
                                root.update(cx, |root, cx| {
                                    root.update_pool(|pool| pool.set_min_count(count), cx);
                                });
                            }),
                    )
                })
            })
    }

    /// Available once the wallet has synced the chain; until then it shows off, and says why.
    fn wallet_switch(&self) -> impl IntoElement {
        let root = self.root.clone();
        let available = self.sources.wallet_synced;
        div()
            .debug_selector(|| "pool-wallet-data".to_owned())
            .child(
                Switch::new("pool-wallet-data")
                    .small()
                    .checked(self.wallet_shown())
                    .disabled(!available)
                    .label(SharedString::from(wallet_switch_label(
                        &self.sources.wallet_name,
                    )))
                    .when(!available, |switch| switch.tooltip(WALLET_DATA_UNAVAILABLE))
                    .on_click(move |on, _, cx| {
                        let on = *on;
                        root.update(cx, |root, cx| {
                            root.update_pool(|pool| pool.wallet_data = on, cx);
                        });
                    }),
            )
    }

    /// The tiles in equal columns, as many as fit, each of which selects its tree.
    fn tiles(&self, token: &PoolToken) -> impl IntoElement {
        div()
            .w_full()
            .grid()
            .grid_cols(tile_columns(self.width, self.view.tiles.len()))
            .gap(px(TILE_GAP))
            .children(self.view.tiles.iter().map(|tile| self.tile(tile, token)))
    }

    /// Placeholders for the tiles, each with a tile's name, fill and deposits lines.
    fn tiles_placeholder(&self) -> impl IntoElement {
        div()
            .debug_selector(|| "pool-tiles-placeholder".to_owned())
            .w_full()
            .grid()
            .grid_cols(tile_columns(self.width, PLACEHOLDER_TILES))
            .gap(px(TILE_GAP))
            .children((0..PLACEHOLDER_TILES).map(|_| {
                tile_frame(div(), false).child(
                    v_flex()
                        .gap_2()
                        .py_1()
                        .child(Skeleton::new().h(px(14.0)).w(px(64.0)).max_w_full())
                        .child(Skeleton::new().secondary().h(px(8.0)))
                        .child(
                            Skeleton::new()
                                .secondary()
                                .h(px(10.0))
                                .w(px(88.0))
                                .max_w_full(),
                        ),
                )
            }))
    }

    /// A tile: a button, so the keyboard reaches it too.
    fn tile(&self, tile: &PoolTreeTile, token: &PoolToken) -> impl IntoElement {
        let key = tile
            .tree
            .map_or_else(|| "all".to_owned(), |tree| tree.to_string());
        let id = format!("pool-tile-{key}");
        let selector = id.clone();
        let balance = self
            .wallet_shown()
            .then(|| tile_balance(tile, token.decimals));
        let lines = v_flex()
            .w_full()
            .gap_0p5()
            .child(tile_name(tile))
            .child(tile_fill(tile))
            .children(tile.deposits.map(|deposits| {
                small_text(format!("{} deposits", grouped(deposits)), theme::TEXT_MUTED)
            }))
            .children(balance);
        let root = self.root.clone();
        let tree = tile.tree;
        tile_frame(app_button_base(id), tile.selected)
            .debug_selector(move || selector)
            .h_auto()
            .selected(tile.selected)
            .accessibility_label(tile_label(tile))
            .child(lines)
            .on_click(move |_, _, cx| {
                root.update(cx, |root, cx| root.update_pool(|pool| pool.tree = tree, cx));
            })
    }

    /// Two segmented buttons, the selected one highlighted, for the caller to size.
    pub(super) fn choice<T: PartialEq + Copy + 'static>(
        &self,
        id: &'static str,
        options: [(&'static str, &'static str, T); 2],
        selected: T,
        change: fn(&mut PoolTab, T),
    ) -> ButtonGroup {
        let button = |(button_id, label, value): (&'static str, &'static str, T)| -> Button {
            let root = self.root.clone();
            app_segment_button(button_id, label, value == selected, false, None)
                .debug_selector(move || button_id.to_owned())
                .on_click(move |_, _, cx| {
                    root.update(cx, |root, cx| {
                        root.update_pool(|pool| change(pool, value), cx);
                    });
                })
        };
        let [first, second] = options;
        ButtonGroup::new(id)
            .outline()
            .compact()
            .child(button(first))
            .child(button(second))
    }
}

fn summary(summary: &PoolSummary, token: &PoolToken) -> impl IntoElement {
    let age = ui::format::format_relative_age(Duration::from_secs(
        now_unix().saturating_sub(summary.covered_timestamp),
    ));
    summary_frame()
        .child(stat(
            "Pool balance",
            format!(
                "{} {}",
                format_token_amount(summary.pool_balance, token.decimals),
                token.symbol
            ),
        ))
        .child(count_stat(
            ui::icons::shield_plus_icon_path(),
            "Deposits",
            [(summary.deposits_24h, "24h"), (summary.deposits_30d, "30d")],
        ))
        .child(count_stat(
            ui::icons::shield_minus_icon_path(),
            "Exits",
            [(summary.exits_24h, "24h"), (summary.exits_30d, "30d")],
        ))
        .child(div().flex_1())
        .child(
            v_flex()
                .child(small_text("Statistics", theme::TEXT_SUBTLE))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Icon::new(RailgunActionIcon::Clock)
                                .xsmall()
                                .text_color(rgb(theme::TEXT_MUTED)),
                        )
                        .child(app_muted_text(age).whitespace_nowrap())
                        .child(
                            app_text(format!(
                                "· block {}",
                                group_thousands(&summary.covered_block.to_string())
                            ))
                            .text_color(rgb(theme::TEXT_SUBTLE))
                            .whitespace_nowrap(),
                        ),
                ),
        )
}

/// The summary's box, which wraps its figures.
fn summary_frame() -> gpui::Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .items_end()
        .gap_x_6()
        .gap_y_2()
        .px(px(14.0))
        .py(px(10.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE))
}

/// Why the tab shows no figures, alone on the page.
fn notice(message: &'static str) -> AnyElement {
    app_muted_text(message)
        .w_full()
        .whitespace_normal()
        .debug_selector(|| "pool-statistics-notice".to_owned())
        .into_any_element()
}

/// Placeholders for the summary, each with a figure's label over its value.
fn summary_placeholder() -> impl IntoElement {
    summary_frame()
        .debug_selector(|| "pool-summary-placeholder".to_owned())
        .children((0..3).map(|_| {
            v_flex()
                .gap_2()
                .py_1()
                .child(Skeleton::new().secondary().h(px(10.0)).w(px(64.0)))
                .child(Skeleton::new().h(px(14.0)).w(px(120.0)))
        }))
}

/// A placeholder for the chart, in the panel's box.
fn chart_placeholder() -> impl IntoElement {
    div()
        .debug_selector(|| "pool-chart-placeholder".to_owned())
        .w_full()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE))
        .child(Skeleton::new().secondary().h(px(CHART_HEIGHT)))
}

fn stat(label: &'static str, value: String) -> impl IntoElement {
    v_flex()
        .child(small_text(label, theme::TEXT_SUBTLE))
        .child(app_strong_text(value).whitespace_nowrap())
}

/// An icon and label over counts, each followed by its period: "67 24h   2,048 30d".
fn count_stat(
    icon: &'static str,
    label: &'static str,
    counts: [(u64, &'static str); 2],
) -> impl IntoElement {
    v_flex()
        .child(
            h_flex()
                .gap_1()
                .child(
                    Icon::empty()
                        .path(icon)
                        .xsmall()
                        .text_color(rgb(theme::TEXT_SUBTLE)),
                )
                .child(small_text(label, theme::TEXT_SUBTLE)),
        )
        .child(
            h_flex()
                .items_baseline()
                .gap_3()
                .children(counts.map(|(count, period)| {
                    h_flex()
                        .items_baseline()
                        .gap_1()
                        .child(app_strong_text(grouped(count)).whitespace_nowrap())
                        .child(small_text(period, theme::TEXT_MUTED))
                })),
        )
}

/// Text a step smaller than body text, on the shared line height.
pub(super) fn small_text(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .text_xs()
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .text_color(rgb(color))
        .whitespace_nowrap()
        .child(text.into())
}

/// As many equal columns as tiles of [`TILE_MIN_WIDTH`] fit across `width`, at most one per
/// tile, so a tile that wraps stays as wide as the others.
fn tile_columns(width: Pixels, tiles: usize) -> u16 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // At least 1, and small.
    let fit = ((width.as_f32() + TILE_GAP) / (TILE_MIN_WIDTH + TILE_GAP))
        .floor()
        .max(1.0) as u16;
    fit.min(u16::try_from(tiles).unwrap_or(u16::MAX)).max(1)
}

/// A tile's box: highlighted while `selected`.
fn tile_frame<E: Styled>(element: E, selected: bool) -> E {
    element
        .px_2()
        .py(px(6.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(if selected {
            theme::PRIMARY
        } else {
            theme::BORDER
        }))
        .bg(rgb(if selected {
            theme::SURFACE_HOVER_SUBTLE
        } else {
            theme::SURFACE
        }))
}

fn tile_label(tile: &PoolTreeTile) -> String {
    tile.tree
        .map_or_else(|| "All trees".to_owned(), |tree| format!("Tree #{tree}"))
}

fn tile_name(tile: &PoolTreeTile) -> impl IntoElement {
    let name = tile
        .tree
        .map_or_else(|| "All trees".to_owned(), |tree| format!("#{tree}"));
    h_flex()
        .gap_1()
        .child(app_strong_text(name).font_weight(FontWeight::SEMIBOLD))
        .when(tile.current, |row| {
            row.child(app_status_tag("current", theme::TEXT_MUTED))
        })
}

/// The fill bar and its percent, or "Full"; an empty line without a fill, so tiles line up.
fn tile_fill(tile: &PoolTreeTile) -> AnyElement {
    let Some(percent) = tile.fill_percent() else {
        return small_text("\u{a0}", theme::TEXT_MUTED).into_any_element();
    };
    let label = if percent >= 100 {
        "Full".to_owned()
    } else {
        format!("{percent}%")
    };
    #[allow(clippy::cast_precision_loss)] // At most 100.
    let fraction = percent.min(100) as f32 / 100.0;
    h_flex()
        .gap_1p5()
        .child(
            div()
                .flex_1()
                .h(px(5.0))
                .rounded_full()
                .bg(rgb(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(rgb(theme::TEXT_MUTED)),
                ),
        )
        .child(small_text(label, theme::TEXT_MUTED))
        .into_any_element()
}

/// The wallet's balance in the tree, or an empty line where it holds none.
fn tile_balance(tile: &PoolTreeTile, decimals: u8) -> AnyElement {
    let text = tile
        .balance
        .filter(|balance| !balance.is_zero())
        .map_or_else(
            || "\u{a0}".to_owned(),
            |balance| format!("{} yours", format_token_amount(balance, decimals)),
        );
    small_text(text, theme::PRIMARY).into_any_element()
}
