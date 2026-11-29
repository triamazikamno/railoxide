//! What the Pool tab's controls and chart gestures change. Each change redraws the tab, which
//! reads its figures again from memory.

use std::rc::Rc;

use alloy::primitives::Address;
use gpui::{AppContext as _, Context, PinchEvent, ScrollEvent, Window, px};
use gpui_component::select::{SearchableVec, SelectEvent, SelectState};
use wallet_ops::PoolView;

use crate::root::sidebar::Activity;
use crate::root::{WalletRoot, WalletTab};

use super::chart_scale::LogRange;
use super::gestures::{ChartStep, WHEEL_LINE, Wheel, pinch_range, wheel_outcome};
use super::tab::{ChartFrame, PoolTab, TokenSelect};
use super::token_items::{PoolTokenItem, token_items};

/// The Pool tab, with a chart the keyboard reaches.
pub(in crate::root) fn new_tab(window: &mut Window, cx: &mut Context<'_, WalletRoot>) -> PoolTab {
    PoolTab::new(
        cx.focus_handle().tab_stop(true),
        new_token_select(window, cx),
    )
}

/// The Pool tab's token control, which selects the token it confirms.
fn new_token_select(window: &mut Window, cx: &mut Context<'_, WalletRoot>) -> TokenSelect {
    let items = Vec::<PoolTokenItem>::new();
    let select =
        cx.new(|cx| SelectState::new(SearchableVec::new(items), None, window, cx).searchable(true));
    cx.subscribe(
        &select,
        |root, _, event: &SelectEvent<SearchableVec<PoolTokenItem>>, cx| {
            if let SelectEvent::Confirm(Some(token)) = event {
                root.update_pool(|pool| pool.select_token(*token), cx);
            }
        },
    )
    .detach();
    select
}

impl WalletRoot {
    /// Readies the Pool tab before a frame of the unlocked wallet view.
    pub(in crate::root) fn prepare_pool_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // Debug UI fixture: a `pool:` mode puts its sources in place of the Pool tab's.
        #[cfg(debug_assertions)]
        self.install_ui_fixture_pool();
        self.sync_pool_token_select(window, cx);
    }

    /// Before a frame of the Pool tab, gives its token control the view model's tokens and token
    /// once the view model changed, as on a pick, a chain switch or a new snapshot, or the held
    /// rates did.
    fn sync_pool_token_select(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.pool_tab_visible() {
            return;
        }
        let sources = self.pool_sources();
        let view = self.pool.view(&sources, &self.effective_token_registry);
        let rates_revision = *self
            .public_broadcaster_anchor_cache
            .subscribe_refreshes()
            .borrow();
        let pool = &mut self.pool;
        if token_select_synced(pool, &view, rates_revision) {
            return;
        }
        let held = pool.token_synced.take().map(|(_, _, items)| items);
        let items = token_items(
            &view.tokens,
            sources.chain_id,
            &self.effective_token_registry,
            &self.public_broadcaster_anchor_cache,
        );
        pool.token_select.update(cx, |select, cx| {
            let replaced = held.as_ref() != Some(&items);
            if replaced {
                select.set_items(SearchableVec::new(items.clone()), window, cx);
            }
            // New items show unfiltered under the old search text; selecting again clears it.
            if replaced || select.selected_value() != view.token.as_ref() {
                select_token(select, view.token, window, cx);
            }
        });
        pool.token_synced = Some((view, rates_revision, items));
    }

    fn pool_tab_visible(&self) -> bool {
        self.active_activity == Activity::Wallet && self.active_wallet_tab == WalletTab::Pool
    }

    /// Applies `change` to the Pool tab and redraws it.
    pub(super) fn update_pool(
        &mut self,
        change: impl FnOnce(&mut PoolTab),
        cx: &mut Context<'_, Self>,
    ) {
        change(&mut self.pool);
        cx.notify();
    }

    /// The chart's frame as the tab shows it; `None` with nothing to draw.
    pub(in crate::root) fn pool_chart_frame(&self) -> Option<ChartFrame> {
        let sources = self.pool_sources();
        let view = self.pool.view(&sources, &self.effective_token_registry);
        self.pool.frame(sources.chain_id, &view)
    }

    fn show_pool_range(
        &mut self,
        frame: ChartFrame,
        range: Option<LogRange>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(range) = range {
            self.pool.show(frame, range);
            cx.notify();
        }
    }

    pub(super) fn step_pool_chart(&mut self, step: ChartStep, cx: &mut Context<'_, Self>) {
        if let Some(frame) = self.pool_chart_frame() {
            self.show_pool_range(frame, step.apply(frame), cx);
        }
    }

    /// Zooms or pans for a wheel turn over the chart; returns whether the chart takes the event,
    /// so the tab does not scroll.
    pub(super) fn wheel_pool_chart(
        &mut self,
        event: &ScrollEvent,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(frame) = self.pool_chart_frame() else {
            return false;
        };
        let delta = event.delta.pixel_delta(px(WHEEL_LINE));
        let outcome = wheel_outcome(
            frame,
            Wheel {
                secondary: event.modifiers.secondary(cx),
                dx: delta.x.as_f32(),
                dy: delta.y.as_f32(),
                pointer: self.pool.pointer(event.position),
            },
        );
        self.show_pool_range(frame, outcome.range, cx);
        outcome.consumed
    }

    pub(super) fn pinch_pool_chart(&mut self, event: &PinchEvent, cx: &mut Context<'_, Self>) {
        if let Some(frame) = self.pool_chart_frame() {
            let pointer = self.pool.pointer(event.position);
            self.show_pool_range(frame, pinch_range(frame, event.delta, pointer), cx);
        }
    }

    /// Remembers where the position track was grabbed, `x` pixels across the window.
    pub(super) fn grab_pool_track(&mut self, x: f32) {
        if let Some(frame) = self.pool_chart_frame() {
            self.pool.grab_track(x, frame.range);
        }
    }

    /// Pans as the track's grab moves to `x` on a track `width` pixels wide.
    pub(super) fn drag_pool_track(&mut self, x: f32, width: f32, cx: &mut Context<'_, Self>) {
        let Some(frame) = self.pool_chart_frame() else {
            return;
        };
        let range = self
            .pool
            .dragged_range(frame, x, width)
            .filter(|range| *range != frame.range);
        self.show_pool_range(frame, range, cx);
    }
}

/// The token control already holds the items of `view` at `rates_revision`.
fn token_select_synced(pool: &PoolTab, view: &Rc<PoolView>, rates_revision: u64) -> bool {
    pool.token_synced
        .as_ref()
        .is_some_and(|(synced, revision, _)| {
            Rc::ptr_eq(synced, view) && *revision == rates_revision
        })
}

/// Selects `token` in the token control, or nothing without one.
fn select_token(
    select: &mut SelectState<SearchableVec<PoolTokenItem>>,
    token: Option<Address>,
    window: &mut Window,
    cx: &mut Context<'_, SelectState<SearchableVec<PoolTokenItem>>>,
) {
    match token {
        Some(token) => select.set_selected_value(&token, window, cx),
        None => select.set_selected_index(None, window, cx),
    }
}
