//! The Pool tab's state: its controls, the wallet data switch and the visible range, with the
//! view model and chart model computed from them, which are kept until an input changes. Render
//! runs on every hover move, so it reuses them.

use std::borrow::Borrow;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::mem::Discriminant;
use std::rc::Rc;
use std::sync::Arc;

use alloy::primitives::{Address, U256};
use gpui::{Bounds, Entity, FocusHandle, Pixels, Point};
use gpui_component::select::{SearchableVec, SelectState};
use wallet_ops::settings::EffectiveTokenRegistry;
use wallet_ops::{
    AmountStatisticsStatus, POOL_DEFAULT_MIN_COUNT, POOL_MIN_COUNT_FLOOR, PoolMode, PoolToken,
    PoolView, PoolViewInput, RAILGUN_PROTOCOL_FEE_BPS, WalletUtxo, evaluate_pool_view,
};

use crate::root::ui_helpers::now_unix;

use super::chart::plot_columns;
use super::chart_model::{ChartInput, ChartModel, chart_default_view, chart_full_view};
use super::chart_scale::{LogRange, drag_track, min_span, zoom};
use super::gestures::Pointer;
use super::sources::PoolSources;
use super::token_items::PoolTokenItem;

pub(super) type TokenSelect = Entity<SelectState<SearchableVec<PoolTokenItem>>>;

/// The minimum counts the minimum control offers.
pub(super) const MIN_COUNT_PRESETS: [u64; 5] = [POOL_MIN_COUNT_FLOOR, 5, 10, 30, 100];
/// Spans or edges closer than this, in decades, are the same.
const SAME_SPAN: f64 = 1e-9;

/// What the chart shows of the selected token: its full range, its default view and the visible
/// part of the full range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::root) struct ChartFrame {
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) token: Address,
    /// The zoom-out and pan limit, down to the smallest deposit.
    pub(in crate::root) full: LogRange,
    /// Where the chart opens and Reset returns, without the dust.
    pub(in crate::root) default_view: LogRange,
    pub(in crate::root) range: LogRange,
}

impl ChartFrame {
    /// The visible range is not the default view, so Reset applies.
    pub(in crate::root) const fn zoomed(self) -> bool {
        (self.range.lo - self.default_view.lo).abs() > SAME_SPAN
            || (self.range.hi - self.default_view.hi).abs() > SAME_SPAN
    }

    /// The visible range is narrower than the full range, so it can widen and the track shows.
    pub(in crate::root) const fn narrower(self) -> bool {
        self.range.span() < self.full.span() - SAME_SPAN
    }

    pub(super) fn at_zoom_in_limit(self) -> bool {
        self.range.span() <= min_span().min(self.full.span()) + SAME_SPAN
    }
}

/// A zoomed range and the chain and token it was zoomed on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Zoom {
    chain_id: u64,
    token: Address,
    range: LogRange,
}

/// Where the position track was grabbed: the pointer's x and the visible range then.
#[derive(Debug, Clone, Copy)]
struct TrackGrab {
    x: f32,
    range: LogRange,
}

pub(in crate::root) struct PoolTab {
    /// `None`, or a token the snapshot no longer lists, shows the chain's wrapped native token
    /// while it is listed, and otherwise the first listed token.
    pub(in crate::root) token: Option<Address>,
    /// The token control: the searchable token select of the swap form's Sell token.
    pub(super) token_select: TokenSelect,
    /// The view model and rates revision the token control was last given, with the items it was
    /// given.
    pub(super) token_synced: Option<(Rc<PoolView>, u64, Vec<PoolTokenItem>)>,
    pub(in crate::root) mode: PoolMode,
    /// The selected tree tile; `None` for all trees.
    pub(in crate::root) tree: Option<u32>,
    deposits_min: u64,
    exits_min: u64,
    /// Adds the selected wallet's data once it has synced the chain. Off whenever the user enters
    /// the tab, the wallet changes or the vault locks, and never saved.
    pub(in crate::root) wallet_data: bool,
    /// `None` at the default view. A zoom on another chain or token no longer applies, and
    /// reading it then drops it.
    zoom: Cell<Option<Zoom>>,
    track_grab: Option<TrackGrab>,
    /// The chart's bounds in the last frame, which place a pointer on the amount axis.
    pub(super) chart_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The note value of the wallet's deposit amount the chart's pointer was on in the last
    /// frame, in Deposits mode, whose transactions the chart's menu copies.
    pub(super) hovered_deposit: Rc<Cell<Option<U256>>>,
    pub(super) chart_focus: FocusHandle,
    /// Sources from the debug UI fixture or a test, read in place of the session's while they are
    /// for the selected chain.
    pub(in crate::root) stand_in: Option<PoolSources>,
    cache: RefCell<PoolCache>,
}

impl PoolTab {
    pub(in crate::root) fn new(chart_focus: FocusHandle, token_select: TokenSelect) -> Self {
        Self {
            token: None,
            token_select,
            token_synced: None,
            mode: PoolMode::Deposits,
            tree: None,
            deposits_min: POOL_DEFAULT_MIN_COUNT,
            exits_min: POOL_DEFAULT_MIN_COUNT,
            wallet_data: false,
            zoom: Cell::new(None),
            track_grab: None,
            chart_bounds: Rc::default(),
            hovered_deposit: Rc::default(),
            chart_focus,
            stand_in: None,
            cache: RefCell::default(),
        }
    }

    /// The selected mode's minimum count.
    pub(in crate::root) const fn min_count(&self) -> u64 {
        match self.mode {
            PoolMode::Deposits => self.deposits_min,
            PoolMode::Exits => self.exits_min,
        }
    }

    pub(in crate::root) fn set_min_count(&mut self, count: u64) {
        let count = count.max(POOL_MIN_COUNT_FLOOR);
        match self.mode {
            PoolMode::Deposits => self.deposits_min = count,
            PoolMode::Exits => self.exits_min = count,
        }
    }

    /// Another token opens on its default view.
    pub(in crate::root) fn select_token(&mut self, token: Address) {
        self.token = Some(token);
        self.zoom.set(None);
    }

    /// Another network opens on its default view, even when Pool is not drawn before coming back.
    pub(in crate::root) fn forget_zoom(&self) {
        self.zoom.set(None);
    }

    /// Turns wallet data off and lets go of everything computed from the wallet's notes, as the
    /// vault locks or the wallet changes, before Pool draws again.
    pub(in crate::root) fn forget_wallet_data(&mut self) {
        self.wallet_data = false;
        self.token_synced = None;
        *self.cache.get_mut() = PoolCache::default();
        self.hovered_deposit.set(None);
    }

    /// Wallet data reaches the view model only while it is on and the wallet has synced.
    pub(super) const fn wallet_shown(&self, sources: &PoolSources) -> bool {
        self.wallet_data && sources.notes.is_some()
    }

    /// The view model for `sources`, computed again only when one of its inputs changed.
    pub(in crate::root) fn view(
        &self,
        sources: &PoolSources,
        registry: &EffectiveTokenRegistry,
    ) -> Rc<PoolView> {
        let mut cache = self.cache.borrow_mut();
        let leaf_counts = cache.leaf_counts(sources);
        let inputs = ViewInputs {
            chain_id: sources.chain_id,
            wrapped_native: sources.wrapped_native,
            controls: self.controls(),
            statistics: sources.statistics.clone(),
            registry,
            leaf_counts,
            notes: sources.notes.clone().filter(|_| self.wallet_shown(sources)),
        };
        if let Some((cached, view)) = &cache.view
            && cached.key() == inputs.key()
        {
            return Rc::clone(view);
        }
        let view = Rc::new(inputs.evaluate());
        cache.view = Some((inputs.into_owned(), Rc::clone(&view)));
        view
    }

    const fn controls(&self) -> Controls {
        Controls {
            token: self.token,
            mode: self.mode,
            tree: self.tree,
            min_count: self.min_count(),
        }
    }

    /// The chart's frame for `view` on `chain_id`; `None` without token figures or anything to
    /// draw.
    pub(super) fn frame(&self, chain_id: u64, view: &PoolView) -> Option<ChartFrame> {
        let token = listed_token(view)?;
        let content = view.content.as_ref().ok()?.as_ref()?;
        let full = chart_full_view(content, token.decimals)?;
        let default_view = chart_default_view(content, token.decimals)?;
        let zoom = self.zoom.get();
        let current = zoom.filter(|zoom| zoom.chain_id == chain_id && zoom.token == token.address);
        if current.is_none() && zoom.is_some() {
            self.zoom.set(None);
        }
        Some(ChartFrame {
            chain_id,
            token: token.address,
            full,
            default_view,
            range: current.map_or(default_view, |zoom| inside(zoom.range, full)),
        })
    }

    /// Zooms `token` on `chain_id` to amounts from `lo` to `hi` whole tokens, as the debug UI
    /// fixture opens the tab. The chart fits the range into its full range.
    #[cfg(debug_assertions)]
    pub(in crate::root) fn zoom_to(&mut self, chain_id: u64, token: Address, (lo, hi): (f64, f64)) {
        *self.zoom.get_mut() = Some(Zoom {
            chain_id,
            token,
            range: LogRange {
                lo: lo.log10(),
                hi: hi.log10(),
            },
        });
    }

    /// Shows `range` of `frame`'s token; its default view shows as not zoomed.
    pub(super) fn show(&mut self, frame: ChartFrame, range: LogRange) {
        let zoomed = ChartFrame { range, ..frame }.zoomed();
        *self.zoom.get_mut() = zoomed.then_some(Zoom {
            chain_id: frame.chain_id,
            token: frame.token,
            range,
        });
    }

    /// The chart model of `frame` in `view`, built again only when either changed.
    pub(super) fn chart(&self, frame: ChartFrame, view: &Rc<PoolView>) -> Option<Rc<ChartModel>> {
        let mut cache = self.cache.borrow_mut();
        if let Some(model) = cache.chart_of(view, frame.range) {
            return Some(model);
        }
        let token = listed_token(view)?;
        let content = view.content.as_ref().ok()?.as_ref()?;
        let model = Rc::new(ChartModel::new(&ChartInput {
            view: content,
            mode: self.mode,
            tree: selected_tree(view).filter(|_| self.mode == PoolMode::Deposits),
            decimals: token.decimals,
            symbol: &token.symbol,
            range: frame.range,
        }));
        cache.chart = Some((Rc::clone(view), frame.range, Rc::clone(&model)));
        Some(model)
    }

    pub(super) const fn grab_track(&mut self, x: f32, range: LogRange) {
        self.track_grab = Some(TrackGrab { x, range });
    }

    /// The range after dragging the track grabbed at its last grab to `x` on a track `width`
    /// pixels wide.
    pub(super) fn dragged_range(&self, frame: ChartFrame, x: f32, width: f32) -> Option<LogRange> {
        let grab = self.track_grab?;
        Some(drag_track(grab.range, frame.full, x - grab.x, width))
    }

    /// Where `position`, in window pixels, lies across the chart's plot in the last frame; the
    /// plot's centre before the chart has been laid out.
    pub(super) fn pointer(&self, position: Point<Pixels>) -> Pointer {
        let Some(bounds) = self.chart_bounds.get() else {
            return Pointer { x: 0.5, width: 1.0 };
        };
        let (left, width) = plot_columns(bounds.size.width.as_f32());
        Pointer {
            x: (position.x - bounds.origin.x).as_f32() - left,
            width,
        }
    }
}

/// The token the figures are for.
pub(super) fn listed_token(view: &PoolView) -> Option<&PoolToken> {
    view.tokens
        .iter()
        .find(|token| Some(token.address) == view.token)
}

/// The selected tree tile's tree; `None` for all trees.
pub(super) fn selected_tree(view: &PoolView) -> Option<u32> {
    view.tiles
        .iter()
        .find(|tile| tile.selected)
        .and_then(|tile| tile.tree)
}

/// `range` moved into `full`, whose span may have shrunk since it was zoomed.
fn inside(range: LogRange, full: LogRange) -> LogRange {
    zoom(range, full, range.at(0.5), 1.0).unwrap_or(range)
}

/// The controls a view model depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Controls {
    token: Option<Address>,
    mode: PoolMode,
    tree: Option<u32>,
    min_count: u64,
}

#[derive(Default)]
struct PoolCache {
    view: Option<(ViewInputs<EffectiveTokenRegistry>, Rc<PoolView>)>,
    chart: Option<(Rc<PoolView>, LogRange, Rc<ChartModel>)>,
    /// Each chain's last leaf counts read while its forest was not being written.
    leaf_counts: BTreeMap<u64, BTreeMap<u32, u64>>,
}

impl PoolCache {
    /// The leaf counts to show: none before the wallet has synced the chain, and while the forest
    /// is being written, the last ones read, so the tiles keep their fill.
    fn leaf_counts(&mut self, sources: &PoolSources) -> Option<BTreeMap<u32, u64>> {
        let read = sources.leaf_counts.as_ref()?;
        if read.is_empty() {
            return self.leaf_counts.get(&sources.chain_id).cloned();
        }
        if self.leaf_counts.get(&sources.chain_id) != Some(read) {
            self.leaf_counts.insert(sources.chain_id, read.clone());
        }
        Some(read.clone())
    }

    /// The kept chart model, when it was built from `view` at `range`.
    fn chart_of(&self, view: &Rc<PoolView>, range: LogRange) -> Option<Rc<ChartModel>> {
        let (built_from, built_range, model) = self.chart.as_ref()?;
        let current = Rc::ptr_eq(built_from, view) && *built_range == range;
        current.then(|| Rc::clone(model))
    }
}

/// What a view model is computed from: with the registry borrowed while it is checked, and
/// owned once it is kept with the view model it gave.
struct ViewInputs<R> {
    chain_id: u64,
    wrapped_native: Option<Address>,
    controls: Controls,
    statistics: AmountStatisticsStatus,
    registry: R,
    leaf_counts: Option<BTreeMap<u32, u64>>,
    /// The wallet's notes, only while wallet data is shown.
    notes: Option<Arc<[WalletUtxo]>>,
}

/// Inputs compared by value, with the held snapshots by identity: they are replaced, never
/// changed in place.
#[derive(PartialEq, Eq)]
struct ViewKey<'a> {
    chain_id: u64,
    wrapped_native: Option<Address>,
    controls: Controls,
    statistics: (Discriminant<AmountStatisticsStatus>, *const ()),
    notes: Option<*const ()>,
    leaf_counts: Option<&'a BTreeMap<u32, u64>>,
    registry: &'a EffectiveTokenRegistry,
}

impl<R: Borrow<EffectiveTokenRegistry>> ViewInputs<R> {
    fn registry(&self) -> &EffectiveTokenRegistry {
        self.registry.borrow()
    }

    fn key(&self) -> ViewKey<'_> {
        let snapshot = match &self.statistics {
            AmountStatisticsStatus::Available(snapshot) => Arc::as_ptr(snapshot).cast::<()>(),
            _ => std::ptr::null(),
        };
        ViewKey {
            chain_id: self.chain_id,
            wrapped_native: self.wrapped_native,
            controls: self.controls,
            statistics: (std::mem::discriminant(&self.statistics), snapshot),
            notes: self
                .notes
                .as_ref()
                .map(|notes| Arc::as_ptr(notes).cast::<()>()),
            leaf_counts: self.leaf_counts.as_ref(),
            registry: self.registry(),
        }
    }

    fn evaluate(&self) -> PoolView {
        evaluate_pool_view(&PoolViewInput {
            statistics: &self.statistics,
            chain_id: self.chain_id,
            registry: self.registry(),
            token: self.controls.token,
            wrapped_native: self.wrapped_native,
            mode: self.controls.mode,
            tree: self.controls.tree,
            min_count: self.controls.min_count,
            leaf_counts: self.leaf_counts.as_ref(),
            shield_fee_bps: RAILGUN_PROTOCOL_FEE_BPS,
            wallet: self.notes.as_deref(),
            now: now_unix(),
        })
    }
}

impl ViewInputs<&EffectiveTokenRegistry> {
    fn into_owned(self) -> ViewInputs<EffectiveTokenRegistry> {
        ViewInputs {
            chain_id: self.chain_id,
            wrapped_native: self.wrapped_native,
            controls: self.controls,
            statistics: self.statistics,
            registry: self.registry.clone(),
            leaf_counts: self.leaf_counts,
            notes: self.notes,
        }
    }
}
