//! The Pool tab's amounts chart: size range blocks behind exact amount lines, the wallet's
//! deposit marks and the ±5% shading on a log10 amount axis, painted from a [`ChartModel`]. The
//! tab owns the visible range and builds the model from it. The plot layer draws in pixels, its
//! labels at a fixed 10 px, so the chart's geometry is in pixels too. The wallet's mark labels
//! above the plot are laid out and hit-tested in `chart_labels`.

use std::cell::Cell;
use std::f64::consts::LOG10_2;
use std::rc::Rc;

use alloy::primitives::U256;
use gpui::{
    AnyElement, App, Bounds, ContentMask, Corners, ElementId, Half as _, Hsla, IntoElement as _,
    Pixels, Point, SharedString, Size, TextAlign, Window, point, px, size,
};
use gpui_component::ActiveTheme as _;
use gpui_component::plot::label::{TEXT_GAP, TEXT_SIZE};
use gpui_component::plot::scale::{Scale as _, ScaleLinear};
use gpui_component::plot::shape::Bar;
use gpui_component::plot::tooltip::{CrossLine, PlotHover, Tooltip, TooltipState};
use gpui_component::plot::{AxisText, Grid, IntoPlot, Plot, PlotAxis, axis_gutter};
use wallet_ops::PoolMode;

use crate::root::amount_privacy::level_style;

use super::chart_hover::{ChartHit, grouped, hit_test, hover_text};
use super::chart_labels::{
    label_rows, label_spans, label_top, mark_above, mark_labels, row_offset, row_pitch,
};
use super::chart_model::ChartModel;
use super::chart_scale::decades;

/// Left of the plot, for the y labels.
pub(super) const Y_LABEL_GUTTER: f32 = 44.0;
/// Right of the plot; the tab lines the position track up with both.
pub(super) const RIGHT_PADDING: f32 = 10.0;
const LINE_WIDTH: f32 = 3.0;
/// The shortest line, so a single deposit still shows: 3 px above the x axis, which is drawn over
/// the plot's floor.
const MIN_LINE_HEIGHT: f32 = 4.0;
/// Between neighbouring blocks.
const BLOCK_GAP: f32 = 2.0;
/// The primary top edge of a block that holds one of the wallet's deposits.
const MINE_EDGE: f32 = 2.0;
/// The hover band over a line.
const LINE_BAND: f32 = 14.0;
/// Lines that concern no deposit of the wallet, so the hovered one stands out in full.
const LINE_OPACITY: f32 = 0.7;
pub(super) const SHADE_OPACITY: f32 = 0.18;
/// How far apart x labels stay.
const TICK_SPACING: f32 = 56.0;
/// A label character's width as a share of the plot's text size, an upper estimate for digits.
const LABEL_CHAR_WIDTH: f32 = 0.6;
/// The least space between two x labels, or two mark labels in a row.
pub(super) const LABEL_GAP: f32 = 8.0;
const TOOLTIP_GAP: f32 = 8.0;
/// The plot layer's label gap on both sides of a label.
const LABEL_MARGIN: f32 = TEXT_GAP * 2.0;

#[derive(IntoPlot)]
pub(in crate::root) struct PoolChart {
    id: ElementId,
    model: ChartModel,
    /// Laid out in `prepaint`, which runs before `tooltip_state` and `paint`.
    frame: Frame,
    geometry: Geometry,
    /// How far above the plot each mark reaches, up to its label's row; laid out in `prepaint`.
    mark_reach: Vec<f32>,
    /// Each mark label's box from the chart's top left, `None` for a label left out; laid out in
    /// `prepaint`.
    label_boxes: Vec<Option<Bounds<Pixels>>>,
    hovered: Option<ChartHit>,
    /// Set in `hover` to the note value of the wallet's deposit amount the pointer is on, its line
    /// in Deposits mode or its mark in Exits mode, else `None`, for the tab's menu to copy its
    /// transactions.
    hovered_deposit: Rc<Cell<Option<U256>>>,
}

impl PoolChart {
    /// `id` keeps the chart's hover across frames.
    pub(in crate::root) fn new(
        id: impl Into<ElementId>,
        model: ChartModel,
        hovered_deposit: Rc<Cell<Option<U256>>>,
    ) -> Self {
        Self {
            id: id.into(),
            model,
            frame: Frame::default(),
            geometry: Geometry::default(),
            mark_reach: Vec::new(),
            label_boxes: Vec::new(),
            hovered: None,
            hovered_deposit,
        }
    }

    /// Fits the plot into a chart of `chart` size whose plot starts `top` pixels down.
    fn lay_out(&mut self, chart: Size<Pixels>, top: f32) {
        self.frame = Frame::new(chart, top);
        self.geometry = Geometry::new(&self.model, self.frame);
    }

    fn paint_grid(&self, plot: &Bounds<Pixels>, window: &mut Window, cx: &App) {
        let lines = self.geometry.y_ticks.iter().skip(1).map(|(y, _)| px(*y));
        Grid::new()
            .y(lines)
            .stroke(cx.theme().chart_grid)
            .paint(plot, window);
    }

    fn paint_shading(&self, plot: &Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let height = plot.size.height.as_f32();
        let shades: Vec<(f32, Hsla)> = self
            .geometry
            .shading
            .iter()
            .zip(&self.model.shading)
            .map(|(x, shade)| (*x, level_style(shade.level, cx).1.opacity(SHADE_OPACITY)))
            .collect();
        Bar::new()
            .data(shades)
            .band_width(self.geometry.shade_width)
            .cross(|(x, _)| Some(*x))
            .base(move |_| height)
            .value(|_| Some(0.0))
            .fill(|(_, color), _, _| *color)
            .paint(plot, window, cx);
    }

    fn paint_blocks(&self, plot: &Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let fill = cx.theme().muted;
        block_bars(&self.geometry, plot, self.geometry.blocks.clone())
            .value(|block| Some(block.top))
            .fill(move |_, _, _| fill)
            .corner_radii(top_corners(cx.theme().radius.half()))
            .paint(plot, window, cx);
    }

    fn paint_mine_edges(&self, plot: &Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let edge = cx.theme().primary;
        let mine = self
            .geometry
            .blocks
            .iter()
            .zip(&self.model.blocks)
            .filter(|(_, block)| block.block.mine)
            .map(|(placed, _)| *placed);
        block_bars(&self.geometry, plot, mine)
            .base(|block| block.top + MINE_EDGE)
            .value(|block| Some(block.top))
            .fill(move |_, _, _| edge)
            .paint(plot, window, cx);
    }

    fn paint_lines(&self, plot: &Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let height = plot.size.height.as_f32();
        let bright = cx.theme().foreground;
        let plain = bright.opacity(LINE_OPACITY);
        let lines: Vec<(Placed, Hsla)> = self
            .geometry
            .lines
            .iter()
            .zip(&self.model.lines)
            .enumerate()
            .map(|(index, (placed, line))| {
                let color = if self.hovered == Some(ChartHit::Line(index)) {
                    bright
                } else {
                    line.level.map_or(plain, |level| level_style(level, cx).1)
                };
                (*placed, color)
            })
            .collect();
        Bar::new()
            .data(lines)
            .band_width(LINE_WIDTH)
            .cross(|(line, _)| Some(line.x - LINE_WIDTH / 2.0))
            .base(move |_| height)
            .value(|(line, _)| Some(line.top))
            .fill(|(_, color), _, _| *color)
            .corner_radii(top_corners(px(LINE_WIDTH / 2.0)))
            .paint(plot, window, cx);
    }

    fn paint_marks(&self, plot: &Bounds<Pixels>, window: &mut Window, cx: &App) {
        for (x, reach) in self.geometry.marks.iter().zip(&self.mark_reach) {
            let top = point(plot.left(), plot.top() - px(*reach));
            Grid::new()
                .x([px(*x)])
                .stroke(cx.theme().primary)
                .dash_array(&[px(4.0), px(3.0)])
                .paint(&Bounds::from_corners(top, plot.bottom_right()), window);
        }
    }

    fn paint_axes(
        &self,
        chart: Bounds<Pixels>,
        plot: &Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let color = cx.theme().muted_foreground;
        let x_labels =
            self.geometry.x_ticks.iter().map(|(x, label)| {
                AxisText::new(label.clone(), px(*x), color).align(TextAlign::Center)
            });
        PlotAxis::new()
            .x(plot.size.height)
            .x_label(x_labels)
            .stroke(cx.theme().border)
            .paint(plot, window, cx);
        let y_labels =
            self.geometry.y_ticks.iter().map(|(y, label)| {
                AxisText::new(label.clone(), px(*y), color).align(TextAlign::Right)
            });
        PlotAxis::new()
            .y(px(self.frame.left - LABEL_MARGIN))
            .y_label(y_labels)
            .paint(&self.frame.rows(chart), window, cx);
    }
}

impl Plot for PoolChart {
    /// Lays out the mark labels in rows above the plot, which sets how far down the plot starts.
    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let labels = mark_labels(&self.model, window, cx);
        let spans = label_spans(&self.model, &labels, bounds.size.width.as_f32());
        let rows = label_rows(&spans);
        let pitch = row_pitch(&labels);
        let top = label_top(&rows, pitch);
        self.lay_out(bounds.size, top);
        self.mark_reach = rows
            .iter()
            .map(|row| row.map_or(0.0, |row| row_offset(row, pitch)))
            .collect();
        self.label_boxes = labels
            .iter()
            .zip(spans)
            .zip(rows)
            .map(|(((_, measured), span), row)| {
                let (left, _) = span?;
                let bottom = top - TEXT_GAP - row_offset(row?, pitch);
                let origin = point(px(left), px(bottom - measured.height.as_f32()));
                Some(Bounds::new(origin, *measured))
            })
            .collect();
        labels
            .into_iter()
            .zip(&self.label_boxes)
            .filter_map(|((mut label, _), placed)| {
                label.prepaint_at(bounds.origin + placed.as_ref()?.origin, window, cx);
                Some(label)
            })
            .collect()
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let plot = self.frame.bounds(bounds);
        self.paint_grid(&plot, window, cx);
        // Marks partly outside the visible range are cut at its edges.
        window.with_content_mask(Some(ContentMask { bounds: plot }), |window| {
            self.paint_shading(&plot, window, cx);
            self.paint_blocks(&plot, window, cx);
            self.paint_mine_edges(&plot, window, cx);
            self.paint_lines(&plot, window, cx);
        });
        // The marks reach up to their labels' rows, still cut at the plot's sides.
        let columns = Bounds::from_corners(point(plot.left(), bounds.top()), plot.bottom_right());
        window.with_content_mask(Some(ContentMask { bounds: columns }), |window| {
            self.paint_marks(&plot, window, cx);
        });
        self.paint_axes(bounds, &plot, window, cx);
    }

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        _bounds: Bounds<Pixels>,
        _cx: &App,
    ) -> Option<TooltipState> {
        let across = self.frame.across(position).or_else(|| {
            mark_above(
                self.frame,
                &self.geometry.marks,
                &self.label_boxes,
                position,
            )
        })?;
        let hit = hit_test(&self.model, across, self.frame.width)?;
        let (centre, _) = self.geometry.band(hit)?;
        Some(TooltipState::new(
            hit.index(&self.model),
            point(px(self.frame.left + centre), position.y),
            Vec::new(),
        ))
    }

    fn hover(&mut self, hover: Option<&PlotHover>, _window: &mut Window, _cx: &mut App) {
        self.hovered = hover
            .filter(|hover| hover.is_hovered())
            .map(|hover| ChartHit::from_index(hover.state().index, &self.model));
        let deposit = match self.hovered {
            Some(ChartHit::Line(index)) if self.model.mode == PoolMode::Deposits => self
                .model
                .lines
                .get(index)
                .filter(|line| line.line.own.is_some())
                .map(|line| line.line.value),
            Some(ChartHit::Mark(index)) => self.model.marks.get(index).map(|mark| mark.value),
            _ => None,
        };
        self.hovered_deposit.set(deposit);
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let hit = ChartHit::from_index(state.index, &self.model);
        let text = hover_text(&self.model, hit)?;
        let (_, band) = self.geometry.band(hit)?;
        let cross_line = CrossLine::new(state.cross_line)
            .span(self.frame.top, self.frame.height)
            .band(px(band));
        let tooltip = Tooltip::new(cursor, bounds.size)
            .gap(px(TOOLTIP_GAP))
            .cross_line(cross_line)
            .title(text.title);
        let tooltip = text.rows.into_iter().fold(tooltip, |tooltip, row| {
            let tooltip = tooltip.plain_row(row.label, row.value);
            if let Some(level) = row.level {
                tooltip.value_color(level_style(level, cx).1)
            } else {
                tooltip
            }
        });
        Some(tooltip.into_any_element())
    }
}

/// The blocks' columns, rising from the plot's floor, for the caller to give a top and a fill.
fn block_bars(
    geometry: &Geometry,
    plot: &Bounds<Pixels>,
    blocks: impl IntoIterator<Item = Placed>,
) -> Bar<Placed> {
    let floor = plot.size.height.as_f32();
    Bar::new()
        .data(blocks)
        .band_width((geometry.block_width - BLOCK_GAP).max(0.0))
        .cross(|block: &Placed| Some(block.x + BLOCK_GAP / 2.0))
        .base(move |_| floor)
}

const fn top_corners(radius: Pixels) -> Corners<Pixels> {
    Corners {
        top_left: radius,
        top_right: radius,
        bottom_right: px(0.0),
        bottom_left: px(0.0),
    }
}

/// The plot area, in pixels from the chart's top left.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Frame {
    pub(super) left: f32,
    pub(super) top: f32,
    pub(super) width: f32,
    pub(super) height: f32,
}

impl Frame {
    fn new(chart: Size<Pixels>, top: f32) -> Self {
        let (left, width) = plot_columns(chart.width.as_f32());
        let height = chart.height.as_f32() - top - axis_gutter(px(TEXT_SIZE));
        Self {
            left,
            top,
            width,
            height: height.max(0.0),
        }
    }

    fn bounds(self, chart: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            chart.origin + point(px(self.left), px(self.top)),
            size(px(self.width), px(self.height)),
        )
    }

    /// The plot's rows across the whole chart, where the y labels sit.
    fn rows(self, chart: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            chart.origin + point(px(0.0), px(self.top)),
            size(chart.size.width, px(self.height)),
        )
    }

    /// How far across the plot `position`, from the chart's top left, lies; `None` outside it.
    fn across(self, position: Point<Pixels>) -> Option<f32> {
        let x = position.x.as_f32() - self.left;
        let y = position.y.as_f32() - self.top;
        ((0.0..=self.width).contains(&x) && (0.0..=self.height).contains(&y)).then_some(x)
    }
}

/// Where the plot sits across a chart `width` pixels wide, as its left edge and its width, so
/// the tab can turn a pointer into a position on the amount axis.
pub(in crate::root) const fn plot_columns(width: f32) -> (f32, f32) {
    (
        Y_LABEL_GUTTER,
        (width - Y_LABEL_GUTTER - RIGHT_PADDING).max(0.0),
    )
}

/// The model's marks in pixels from the plot's top left, in the model's order.
#[derive(Debug, Default, PartialEq)]
struct Geometry {
    /// Each block's left edge and top.
    blocks: Vec<Placed>,
    /// One octave.
    block_width: f32,
    /// Each line's centre and top.
    lines: Vec<Placed>,
    marks: Vec<f32>,
    /// Each mark's shaded range cut at the plot's sides, as its left and right edge; `None`
    /// without one.
    mark_bands: Vec<Option<(f32, f32)>>,
    /// Each shaded range's left edge.
    shading: Vec<f32>,
    shade_width: f32,
    /// Each y label's height and text.
    y_ticks: Vec<(f32, SharedString)>,
    x_ticks: Vec<(f32, SharedString)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
    x: f32,
    top: f32,
}

impl Geometry {
    fn new(model: &ChartModel, frame: Frame) -> Self {
        let x = ScaleLinear::new([model.range.lo, model.range.hi], [0.0, frame.width]);
        let y = ScaleLinear::new([0.0, count_value(model.y_max)], [frame.height, 0.0]);
        let across = |position: f64| x.tick(&position).unwrap_or_default();
        let up = |count: u64| y.tick(&count_value(count)).unwrap_or_default();
        let blocks = model.blocks.iter().map(|block| Placed {
            x: across(block.x0),
            top: up(block.block.count),
        });
        let lines = model.lines.iter().map(|line| Placed {
            x: across(line.x),
            top: up(line.line.count).min(frame.height - MIN_LINE_HEIGHT),
        });
        let y_ticks = model
            .y_ticks
            .iter()
            .map(|tick| (up(*tick), grouped(*tick).into()));
        let x_ticks = without_overlap(
            model
                .x_ticks(tick_budget(frame.width))
                .into_iter()
                .map(|tick| (across(tick.x), tick.label.into())),
        );
        let edge = |value| decades(value, model.decimals).map(across);
        // A mark off the plot keeps only the part of its shaded range on it.
        let mark_bands = model.marks.iter().map(|mark| {
            let shade = mark.shade?;
            Some((
                edge(shade.low)?.max(0.0),
                edge(shade.high)?.min(frame.width),
            ))
        });
        Self {
            blocks: blocks.collect(),
            block_width: across(model.range.lo + LOG10_2),
            lines: lines.collect(),
            marks: mark_xs(model, frame.width),
            mark_bands: mark_bands.collect(),
            shading: model.shading.iter().map(|shade| across(shade.x0)).collect(),
            shade_width: across(model.range.lo + shade_span()),
            y_ticks: y_ticks.collect(),
            x_ticks,
        }
    }

    /// Where the hover band over `hit` centres, and how wide it is: over a mark, its shaded range
    /// on the plot.
    fn band(&self, hit: ChartHit) -> Option<(f32, f32)> {
        match hit {
            ChartHit::Line(index) => Some((self.lines.get(index)?.x, LINE_BAND)),
            ChartHit::Block(index) => {
                let left = self.blocks.get(index)?.x;
                Some((left + self.block_width / 2.0, self.block_width))
            }
            ChartHit::Mark(index) => {
                let (left, right) = (*self.mark_bands.get(index)?)?;
                Some((f32::midpoint(left, right), right - left))
            }
        }
    }
}

/// The marks across a plot `width` pixels wide, which its height does not move.
pub(super) fn mark_xs(model: &ChartModel, width: f32) -> Vec<f32> {
    let x = ScaleLinear::new([model.range.lo, model.range.hi], [0.0, width]);
    model
        .marks
        .iter()
        .map(|mark| x.tick(&mark.x).unwrap_or_default())
        .collect()
}

/// The ±5% shading's width in decades.
fn shade_span() -> f64 {
    (1.05_f64 / 0.95).log10()
}

/// A count as a plot value; counts stay far below 2^53.
#[allow(clippy::cast_precision_loss)]
const fn count_value(count: u64) -> f64 {
    count as f64
}

/// The x labels, left to right, without any whose estimated width would overlap the last one
/// kept: on a log axis long labels for small amounts sit closer than [`TICK_SPACING`].
fn without_overlap(ticks: impl Iterator<Item = (f32, SharedString)>) -> Vec<(f32, SharedString)> {
    let mut kept: Vec<(f32, SharedString)> = Vec::new();
    let mut right = f32::NEG_INFINITY;
    for (x, label) in ticks {
        #[allow(clippy::cast_precision_loss)] // A label is a few dozen characters.
        let half = label.len() as f32 * TEXT_SIZE * LABEL_CHAR_WIDTH / 2.0;
        if x - half >= right + LABEL_GAP {
            right = x + half;
            kept.push((x, label));
        }
    }
    kept
}

/// How many x labels fit across a plot `width` pixels wide.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to zero first.
const fn tick_budget(width: f32) -> usize {
    (width / TICK_SPACING).max(0.0) as usize
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
        Styled as _, TestAppContext, div,
    };
    use gpui_kit::TestSupportExt as _;
    use gpui_kit::test::TestWindowExt as _;
    use wallet_ops::{
        PoolCloseDeposit, PoolLine, PoolMark, PoolOwnAmount, PoolShade, PrivacyLevel,
    };

    use super::super::chart_model::ChartInput;
    use super::super::chart_scale::LogRange;
    use super::super::test_view::{DECIMALS, block, line, token_view, weth};
    use super::*;

    /// WETH from 1 to 10 in Deposits mode: a block of 170 from 1.15 to 2.31 that holds the
    /// wallet's 2 WETH deposit, lines of 85 at 1.5 and 170 at 2, the deposit's mark, and the
    /// shading of 1.9 to 2.1.
    fn model() -> ChartModel {
        let own = PoolOwnAmount {
            deposits: 1,
            others: 169,
            level: PrivacyLevel::Good,
            newer: false,
        };
        let mut view = token_view(
            vec![block(61, 170, true)],
            vec![
                line(weth(15_000), 85),
                PoolLine {
                    own: Some(own),
                    ..line(weth(20_000), 170)
                },
            ],
        );
        view.marks = vec![PoolMark {
            value: weth(20_000),
            amount: weth(20_000),
            own,
        }];
        view.shading = vec![PoolShade {
            low: weth(19_000),
            high: weth(21_000),
            close: PoolCloseDeposit {
                deposit: weth(20_000),
                amount: weth(20_000),
                others: 0,
                level: PrivacyLevel::Bad,
            },
        }];
        ChartModel::new(&ChartInput {
            view: &view,
            mode: PoolMode::Deposits,
            tree: None,
            decimals: DECIMALS,
            symbol: "WETH",
            range: LogRange { lo: 0.0, hi: 1.0 },
        })
    }

    /// Pixels across a plot of 1,000 per decade from 1 WETH.
    fn at(amount: f32) -> f32 {
        amount.log10() * 1_000.0
    }

    fn assert_near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.05,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn the_chart_places_blocks_lines_marks_and_shading() {
        let mut chart = PoolChart::new("pool-chart", model(), Rc::default());
        // A 1,000 by 100 pixel plot inside its gutters.
        chart.lay_out(size(px(1_054.0), px(126.0)), 8.0);
        assert_eq!(
            chart.frame,
            Frame {
                left: 44.0,
                top: 8.0,
                width: 1_000.0,
                height: 100.0,
            }
        );
        let geometry = &chart.geometry;
        // 170 deposits on an axis that ends at 180.
        let full = 100.0 * (1.0 - 170.0 / 180.0);
        assert_near(geometry.blocks[0].x, at(2_f32.powi(60) / 1e18));
        assert_near(geometry.blocks[0].top, full);
        assert_near(geometry.block_width, at(2.0));
        assert_near(geometry.lines[0].x, at(1.5));
        assert_near(geometry.lines[0].top, 100.0 * (1.0 - 85.0 / 180.0));
        assert_near(geometry.lines[1].x, at(2.0));
        assert_near(geometry.lines[1].top, full);
        assert_near(geometry.marks[0], at(2.0));
        assert_near(geometry.shading[0], at(1.9));
        assert_near(geometry.shade_width, at(1.05 / 0.95));
        // Deposits ticks sit at the note value their amount yields; 1 WETH falls just below.
        let labels: Vec<_> = geometry
            .x_ticks
            .iter()
            .map(|(_, label)| label.as_str())
            .collect();
        assert_eq!(labels, ["2", "5", "10"]);
        assert_near(geometry.x_ticks[0].0, at(2.0 * 0.9975));
        let y_labels: Vec<_> = geometry
            .y_ticks
            .iter()
            .map(|(_, label)| label.as_str())
            .collect();
        assert_eq!(y_labels, ["0", "50", "100", "150"]);
    }

    struct ChartProbe;

    impl Render for ChartProbe {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<'_, Self>,
        ) -> impl IntoElement {
            div()
                .id("chart-probe")
                .w(px(640.0))
                .h(px(200.0))
                .child(PoolChart::new("pool-chart", model(), Rc::default()))
                .test_support()
        }
    }

    #[gpui_kit::test]
    fn a_mark_label_sits_over_its_mark(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let probe = cx.new(|_| ChartProbe);
            gpui_component::Root::new(probe, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            let chart = window.find("chart-probe").bounds();
            let label = window
                .find(format!("pool-chart-mark-{}", weth(20_000)))
                .bounds();
            // The 2 WETH mark, log10 2 of the way across the plot.
            let (left, width) = plot_columns(chart.size.width.as_f32());
            let mark = 2_f32.log10().mul_add(width, chart.origin.x.as_f32() + left);
            assert!(
                (label.center().x.as_f32() - mark).abs() < 1.0,
                "the label centres on its mark: {label:?} in {chart:?}"
            );
            assert!(
                label.origin.y >= chart.origin.y && label.bottom() < chart.center().y,
                "the label sits at the top of the chart: {label:?} in {chart:?}"
            );
        });
    }
}
