//! The Pool tab's panel: its header with the zoom controls, then the chart over its position
//! track and legend.

use std::rc::Rc;

use alloy::primitives::{Address, B256, U256};
use gpui::{
    AnyElement, App, AppContext as _, Context, DragMoveEvent, Entity, HitboxBehavior, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, ScrollEvent,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, prelude::FluentBuilder as _,
    px, relative, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use ui::clipboard::copy_to_clipboard_with_toast;
use ui::controls::{app_button_base, app_muted_text, app_strong_text};
use ui::theme;
use wallet_ops::{
    PoolMode, PoolToken, PoolTokenView, PrivacyLevel, RAILGUN_PROTOCOL_FEE_BPS,
    pool_deposit_edge_amount, pool_deposit_transactions,
};

use crate::root::WalletRoot;
use crate::root::actions::{
    POOL_CHART_KEY_CONTEXT, PoolChartPanLeft, PoolChartPanRight, PoolChartReset, PoolChartZoomIn,
    PoolChartZoomOut,
};
use crate::root::amount_privacy::level_style;
use crate::root::utxo::short_hash;

use super::chart::{PoolChart, RIGHT_PADDING, SHADE_OPACITY, Y_LABEL_GUTTER};
use super::chart_hover::rough_amount;
use super::chart_model::ChartModel;
use super::chart_scale::amount_at;
use super::gestures::ChartStep;
use super::tab::{ChartFrame, listed_token, selected_tree};
use super::view::{PoolPage, small_text};
use super::words::{
    COPY_HASH, RESET_TOOLTIP, crowd_text, mode_title, panel_subtitle, pool_notice_text,
    zoom_tooltip,
};

pub(super) const CHART_HEIGHT: f32 = 240.0;
/// Around the chart area, whose border shows its focus.
const AREA_MARGIN: f32 = 8.0;
const AREA_PADDING: f32 = 4.0;
/// `border_1`.
const AREA_BORDER: f32 = 1.0;
/// The position track's height, which a pointer can grab.
const TRACK_HEIGHT: f32 = 14.0;
const TRACK_BAR_HEIGHT: f32 = 5.0;
/// The thumb never gets narrower than this, so it stays easy to grab.
const TRACK_THUMB_MIN_WIDTH: f32 = 10.0;
/// The opacity of lines that concern no deposit of the wallet, as the chart draws them.
const LINE_OPACITY: f32 = 0.7;

/// The drag payload, and its invisible drag view, of the position track.
struct PoolTrackDrag;

impl Render for PoolTrackDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        div().size(px(1.0))
    }
}

impl PoolPage<'_> {
    pub(super) fn panel(&self, content: &PoolTokenView, token: &PoolToken) -> impl IntoElement {
        let frame = self.tab.frame(self.sources.chain_id, self.view);
        v_flex()
            .w_full()
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE))
            .child(self.panel_header(frame))
            .child(self.chart_body(content, token, frame))
    }

    fn panel_header(&self, frame: Option<ChartFrame>) -> impl IntoElement {
        let subtitle = panel_subtitle(self.tab, selected_tree(self.view), self.wallet_shown());
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .pl_3()
            .pr_2()
            .py_1p5()
            .border_b_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x_2()
                    .child(app_strong_text(mode_title(self.tab.mode)))
                    .child(
                        small_text(subtitle, theme::TEXT_SUBTLE)
                            .whitespace_normal()
                            .debug_selector(|| "pool-panel-subtitle".to_owned()),
                    ),
            )
            .child(self.panel_controls(frame))
    }

    /// The range readout and zoom controls.
    fn panel_controls(&self, frame: Option<ChartFrame>) -> impl IntoElement {
        h_flex()
            .flex_none()
            .gap_1()
            .children(
                frame
                    .filter(|frame| frame.zoomed())
                    .and_then(|frame| self.range_readout(frame)),
            )
            .children(frame.map(|frame| {
                h_flex()
                    .gap_0p5()
                    .child(self.step_button(ChartStep::ZoomOut, frame))
                    .child(self.step_button(ChartStep::ZoomIn, frame))
                    .child(self.step_button(ChartStep::Reset, frame))
            }))
    }

    /// The visible amounts, such as "1.16 – 2.25 WETH": in Deposits mode amounts to shield, as
    /// the chart labels them.
    fn range_readout(&self, frame: ChartFrame) -> Option<gpui::Div> {
        let token = listed_token(self.view)?;
        // The padding below a 1-unit deposit rounds to zero units, which reads as nothing.
        let edge = |position| {
            let value = amount_at(position, token.decimals).max(U256::ONE);
            let amount = match self.tab.mode {
                PoolMode::Deposits => pool_deposit_edge_amount(value, RAILGUN_PROTOCOL_FEE_BPS),
                PoolMode::Exits => value,
            };
            rough_amount(amount, token.decimals)
        };
        let text = format!(
            "{} – {} {}",
            edge(frame.range.lo),
            edge(frame.range.hi),
            token.symbol
        );
        Some(small_text(text, theme::TEXT).debug_selector(|| "pool-range-readout".to_owned()))
    }

    fn step_button(&self, step: ChartStep, frame: ChartFrame) -> Button {
        let root = self.root.clone();
        let mac = self.cx.platform_info().is_mac();
        let (id, disabled) = match step {
            ChartStep::ZoomIn => ("pool-zoom-in", frame.at_zoom_in_limit()),
            ChartStep::ZoomOut => ("pool-zoom-out", !frame.narrower()),
            ChartStep::PanLeft | ChartStep::PanRight | ChartStep::Reset => {
                ("pool-zoom-reset", !frame.zoomed())
            }
        };
        let button = app_button_base(id)
            .debug_selector(move || id.to_owned())
            .ghost()
            .small()
            .disabled(disabled)
            .on_click(move |_, _, cx| {
                root.update(cx, |root, cx| root.step_pool_chart(step, cx));
            });
        match step {
            ChartStep::ZoomIn => button
                .icon(IconName::Plus)
                .accessibility_label("Zoom in")
                .tooltip(zoom_tooltip(true, mac)),
            ChartStep::ZoomOut => button
                .icon(IconName::Minus)
                .accessibility_label("Zoom out")
                .tooltip(zoom_tooltip(false, mac)),
            ChartStep::PanLeft | ChartStep::PanRight | ChartStep::Reset => {
                button.label("Reset").tooltip(RESET_TOOLTIP)
            }
        }
    }

    fn chart_body(
        &self,
        content: &PoolTokenView,
        token: &PoolToken,
        frame: Option<ChartFrame>,
    ) -> AnyElement {
        let notice = self.notice_line(content, token);
        let Some(frame) = frame else {
            // Nothing to draw: the notice says why.
            return v_flex().p_3().children(notice).into_any_element();
        };
        let model = self.tab.chart(frame, self.view);
        v_flex()
            .w_full()
            .pt_1()
            .children(notice.map(|notice| div().px_3().child(notice)))
            .child(self.chart_area(model.clone(), token.address))
            .when(frame.narrower(), |body| body.child(self.track(frame)))
            .children(model.as_deref().map(|model| self.legend(model)))
            .into_any_element()
    }

    /// Why no exact amount shows, when none does.
    pub(super) fn notice_line(
        &self,
        content: &PoolTokenView,
        token: &PoolToken,
    ) -> Option<gpui::Div> {
        let notice = content.notice?;
        let text = pool_notice_text(notice, self.tab.mode, &token.symbol, self.tab.min_count());
        Some(
            app_muted_text(text)
                .whitespace_normal()
                .debug_selector(|| "pool-notice".to_owned()),
        )
    }

    /// The chart in a focusable area with its own keys and menu: with the secondary modifier the
    /// wheel zooms around the pointer, horizontal scrolling pans, and a plain wheel scrolls the
    /// tab.
    fn chart_area(&self, model: Option<Rc<ChartModel>>, token: Address) -> impl IntoElement {
        let focus = &self.tab.chart_focus;
        let focused = focus.is_focused(self.window);
        let pinch_root = self.root.clone();
        let hovered_deposit = Rc::clone(&self.tab.hovered_deposit);
        let area = div()
            .id("pool-chart-area")
            .debug_selector(|| "pool-chart-area".to_owned())
            .key_context(POOL_CHART_KEY_CONTEXT)
            .track_focus(focus)
            .on_action(step_listener::<PoolChartZoomIn>(
                self.root,
                ChartStep::ZoomIn,
            ))
            .on_action(step_listener::<PoolChartZoomOut>(
                self.root,
                ChartStep::ZoomOut,
            ))
            .on_action(step_listener::<PoolChartPanLeft>(
                self.root,
                ChartStep::PanLeft,
            ))
            .on_action(step_listener::<PoolChartPanRight>(
                self.root,
                ChartStep::PanRight,
            ))
            .on_action(step_listener::<PoolChartReset>(self.root, ChartStep::Reset))
            .on_pinch(move |event, _, cx| {
                cx.stop_propagation();
                pinch_root.update(cx, |root, cx| root.pinch_pool_chart(event, cx));
            })
            .mx(px(AREA_MARGIN))
            .px(px(AREA_PADDING))
            .rounded_md()
            .border_1()
            .border_color(if focused {
                self.cx.theme().primary
            } else {
                gpui::transparent_black()
            })
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(CHART_HEIGHT))
                    .child(self.wheel_target())
                    .children(model.map(|model| {
                        PoolChart::new("pool-chart", (*model).clone(), hovered_deposit)
                    })),
            );
        self.with_deposit_menu(area, token)
    }

    /// Right-clicking one of the wallet's deposit amounts on the chart opens a menu that copies
    /// the hashes of its deposits' transactions. Elsewhere the press only focuses the chart, as a
    /// left press does: the menu would otherwise open without items, unseen, and take the focus.
    fn with_deposit_menu(
        &self,
        area: gpui::Stateful<gpui::Div>,
        token: Address,
    ) -> impl IntoElement {
        let focus = self.tab.chart_focus.clone();
        let guard = Rc::clone(&self.tab.hovered_deposit);
        let hovered = Rc::clone(&self.tab.hovered_deposit);
        let root = self.root.downgrade();
        // Exits cover every tree, and so do the wallet's marks there.
        let tree = selected_tree(self.view).filter(|_| self.tab.mode == PoolMode::Deposits);
        area.on_mouse_down(MouseButton::Right, move |_, window, cx| {
            if guard.get().is_none() {
                window.focus(&focus, cx);
                cx.stop_propagation();
            }
        })
        // The notes are read when the menu opens, so the menu never holds them past a lock or a
        // wallet change.
        .context_menu(move |menu, _, cx| {
            let notes = root
                .upgrade()
                .and_then(|root| root.read(cx).pool_sources().notes);
            let (Some(notes), Some(value)) = (notes, hovered.get()) else {
                return menu;
            };
            copy_hash_items(menu, &pool_deposit_transactions(&notes, token, value, tree))
        })
    }

    /// The chart's place, which positions a pointer on the amount axis, and where the wheel
    /// reaches the chart. The tab's scroll area takes the wheel in the capture phase, after the
    /// areas inside it, so the chart takes it in that phase too, before the tab scrolls.
    fn wheel_target(&self) -> impl IntoElement {
        let bounds = Rc::clone(&self.tab.chart_bounds);
        let root = self.root.clone();
        canvas(
            move |chart, window, _| {
                bounds.set(Some(chart));
                window.insert_hitbox(chart, HitboxBehavior::Normal)
            },
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if !phase.capture() || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    if root.update(cx, |root, cx| root.wheel_pool_chart(event, cx)) {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    /// The window's place in the full range, under the plot, as a thumb that drags to pan.
    fn track(&self, frame: ChartFrame) -> impl IntoElement {
        #[allow(clippy::cast_possible_truncation)] // Fractions between 0 and 1.
        let (left, width) = (
            frame.full.fraction(frame.range.lo) as f32,
            (frame.range.span() / frame.full.span()) as f32,
        );
        let inset = AREA_PADDING + AREA_BORDER;
        let grab_root = self.root.clone();
        let drag_root = self.root.clone();
        div()
            .mx(px(AREA_MARGIN))
            .pl(px(inset + Y_LABEL_GUTTER))
            .pr(px(inset + RIGHT_PADDING))
            .child(
                div()
                    .id("pool-track")
                    .debug_selector(|| "pool-track".to_owned())
                    .h(px(TRACK_HEIGHT))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        grab_root.update(cx, |root, _| {
                            root.grab_pool_track(event.position.x.as_f32());
                        });
                    })
                    .on_drag(PoolTrackDrag, |_, _, _, cx| cx.new(|_| PoolTrackDrag))
                    .on_drag_move(move |event: &DragMoveEvent<PoolTrackDrag>, _, cx| {
                        cx.stop_propagation();
                        let x = event.event.position.x.as_f32();
                        let width = event.bounds.size.width.as_f32();
                        drag_root.update(cx, |root, cx| root.drag_pool_track(x, width, cx));
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(TRACK_BAR_HEIGHT))
                            .rounded_full()
                            .bg(rgb(theme::BORDER_SUBTLE))
                            // The spacer shrinks so a thumb at its minimum width stays inside.
                            .child(div().w(relative(left)))
                            .child(
                                div()
                                    .flex_none()
                                    .h_full()
                                    .w(relative(width))
                                    .min_w(px(TRACK_THUMB_MIN_WIDTH))
                                    .rounded_full()
                                    .bg(rgb(theme::TEXT_SUBTLE)),
                            ),
                    ),
            )
    }

    /// What the chart's marks and shading, and the levels of the wallet's deposits in its visible
    /// range, mean.
    fn legend(&self, model: &ChartModel) -> impl IntoElement {
        h_flex()
            .debug_selector(|| "pool-legend".to_owned())
            .w_full()
            .flex_wrap()
            .gap_x_4()
            .gap_y_1()
            .px_3()
            .pt_1()
            .pb_2p5()
            .children(self.swatch_items(model))
            .children(self.wallet_items(model))
    }

    /// What the chart's kinds of marks and its shading mean, for those it shows. Shades take
    /// their deposit's level colour, which the level keys explain, so the shading key is neutral.
    fn swatch_items(&self, model: &ChartModel) -> Vec<AnyElement> {
        let colors = self.cx.theme();
        let mut items = Vec::new();
        if !model.blocks.is_empty() {
            items.push(legend_item(
                block_swatch(colors.muted),
                "All deposits in the size range",
            ));
        }
        if !model.lines.is_empty() {
            let lines = match model.mode {
                PoolMode::Deposits => "Deposits of exactly this amount",
                PoolMode::Exits => "Exits of exactly this amount",
            };
            items.push(legend_item(
                line_swatch(colors.foreground.opacity(LINE_OPACITY)),
                lines,
            ));
        }
        if !model.marks.is_empty() {
            items.push(legend_item(mark_swatch(colors.primary), "Your deposits"));
        }
        if !model.shading.is_empty() {
            items.push(legend_item(
                block_swatch(colors.muted_foreground.opacity(SHADE_OPACITY)),
                "Shaded: exits within 5% of your deposits after the shield fee",
            ));
        }
        if model.blocks.iter().any(|block| block.block.mine) {
            let swatch = block_swatch(colors.muted)
                .border_t_2()
                .border_color(colors.primary);
            items.push(legend_item(swatch, "Size range with your deposit"));
        }
        items
    }

    /// What the levels of the wallet's marks in view mean, once per level, in the mode's terms.
    fn wallet_items(&self, model: &ChartModel) -> Vec<AnyElement> {
        [PrivacyLevel::Bad, PrivacyLevel::Caution, PrivacyLevel::Good]
            .into_iter()
            .filter(|level| model.marks.iter().any(|mark| mark.level == *level))
            .map(|level| self.level_item(level, crowd_text(model.mode, level)))
            .collect()
    }

    /// A legend entry after its level's icon, so the level reads without its colour.
    fn level_item(&self, level: PrivacyLevel, text: &'static str) -> AnyElement {
        let (icon, color) = level_style(level, self.cx);
        h_flex()
            .gap_1()
            .child(icon.xsmall().text_color(color))
            .child(small_text(text, theme::TEXT_MUTED))
            .into_any_element()
    }
}

/// Runs `step` on the chart for the key action `A`.
fn step_listener<A: 'static>(
    root: &Entity<WalletRoot>,
    step: ChartStep,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    let root = root.clone();
    move |_, _, cx| root.update(cx, |root, cx| root.step_pool_chart(step, cx))
}

/// An item per transaction in `hashes` that copies its hash, which names its short hash when
/// there are several.
fn copy_hash_items(menu: PopupMenu, hashes: &[B256]) -> PopupMenu {
    hashes.iter().fold(menu.scrollable(true), |menu, hash| {
        let hash = hash.to_string();
        let label = if hashes.len() > 1 {
            format!("{COPY_HASH} {}", short_hash(&hash))
        } else {
            COPY_HASH.to_owned()
        };
        menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
            copy_to_clipboard_with_toast(hash.clone(), window, cx);
        }))
    })
}

fn legend_item(swatch: gpui::Div, label: &'static str) -> AnyElement {
    h_flex()
        .gap_1p5()
        .child(swatch)
        .child(small_text(label, theme::TEXT_MUTED))
        .into_any_element()
}

fn block_swatch(color: Hsla) -> gpui::Div {
    div().w(px(14.0)).h(px(10.0)).rounded_t_sm().bg(color)
}

fn line_swatch(color: Hsla) -> gpui::Div {
    div().w(px(3.0)).h(px(12.0)).rounded_t_sm().bg(color)
}

fn mark_swatch(color: Hsla) -> gpui::Div {
    div()
        .w(px(14.0))
        .border_t_2()
        .border_dashed()
        .border_color(color)
}
