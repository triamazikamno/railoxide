//! The wallet's mark labels above the Pool chart's plot: each one centred on its mark and kept
//! inside the chart, on the first of a few rows it fits, which sets how far down the plot starts.
//! A pointer on a label, or on its mark's line between the label and the plot, hovers that mark.

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Point, SharedString, Size, Styled as _, Window, relative,
};
use gpui_component::plot::label::TEXT_GAP;
use gpui_component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::TestSupportExt as _;
use ui::theme::APP_TEXT_LINE_HEIGHT;

use crate::root::amount_privacy::level_style;

use super::chart::{Frame, LABEL_GAP, mark_xs, plot_columns};
use super::chart_hover::LINE_SLOP;
use super::chart_model::{ChartMark, ChartModel};

/// Above the plot when no mark label needs the room.
const TOP_PADDING: f32 = 8.0;
/// The most rows of mark labels above the plot; a label that fits none is left out.
const MARK_LABEL_ROWS: usize = 3;

/// The mark labels with their measured sizes, in the model's order.
pub(super) fn mark_labels(
    model: &ChartModel,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(AnyElement, Size<Pixels>)> {
    model
        .marks
        .iter()
        .map(|mark| {
            let mut label = mark_label(mark, cx);
            let measured = label.layout_as_root(AvailableSpace::min_size(), window, cx);
            (label, measured)
        })
        .collect()
}

/// Each mark label's left and right edge in a chart `room` pixels wide: centred on its mark
/// and kept inside the chart; `None` for a mark off the plot, whose shaded range alone shows.
pub(super) fn label_spans(
    model: &ChartModel,
    labels: &[(AnyElement, Size<Pixels>)],
    room: f32,
) -> Vec<Option<(f32, f32)>> {
    let (plot_left, plot_width) = plot_columns(room);
    mark_xs(model, plot_width)
        .into_iter()
        .zip(labels)
        .map(|(x, (_, measured))| {
            (0.0..=plot_width).contains(&x).then(|| {
                let width = measured.width.as_f32();
                let left = (plot_left + x - width / 2.0).clamp(0.0, (room - width).max(0.0));
                (left, left + width)
            })
        })
        .collect()
}

/// "0.1" after its level's icon, so the level reads without its colour.
fn mark_label(mark: &ChartMark, cx: &App) -> AnyElement {
    let (icon, color) = level_style(mark.level, cx);
    h_flex()
        .id(SharedString::from(format!(
            "pool-chart-mark-{}",
            mark.value
        )))
        .gap_1()
        .text_xs()
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().primary)
        .child(icon.xsmall().text_color(color))
        .child(mark.label.clone())
        .test_support()
        .into_any_element()
}

/// Each label's row, counted up from the plot, for labels given left to right as their left and
/// right edges: the first row whose last label ends at least [`LABEL_GAP`] before it, or `None`
/// when no row has room or the label has no edges, as off the plot.
pub(super) fn label_rows(spans: &[Option<(f32, f32)>]) -> Vec<Option<usize>> {
    let mut ends = [f32::NEG_INFINITY; MARK_LABEL_ROWS];
    spans
        .iter()
        .map(|&span| {
            let (left, right) = span?;
            let row = ends.iter().position(|end| left >= end + LABEL_GAP)?;
            ends[row] = right;
            Some(row)
        })
        .collect()
}

/// How far apart the rows of mark labels sit: the tallest label and the gap below it.
pub(super) fn row_pitch(labels: &[(AnyElement, Size<Pixels>)]) -> f32 {
    let height = labels
        .iter()
        .map(|(_, measured)| measured.height.as_f32())
        .fold(0.0, f32::max);
    height + TEXT_GAP
}

/// How far down the plot starts: below the rows the labels use, or [`TOP_PADDING`] without any.
pub(super) fn label_top(rows: &[Option<usize>], pitch: f32) -> f32 {
    rows.iter()
        .flatten()
        .max()
        .map_or(TOP_PADDING, |row| row_offset(row + 1, pitch) + TEXT_GAP)
}

/// How far above the first row's bottom `row`'s bottom sits.
#[allow(clippy::cast_precision_loss)] // Below `MARK_LABEL_ROWS`.
pub(super) const fn row_offset(row: usize, pitch: f32) -> f32 {
    row as f32 * pitch
}

/// The x across the plot of the mark a pointer above the plot is on, at `position` from the
/// chart's top left: the mark whose label holds it, else one whose line, from its label down to
/// the plot, runs within [`LINE_SLOP`] of it. `marks` are the marks' x across the plot and
/// `labels` their boxes, in the model's order; a mark whose label is left out has neither.
pub(super) fn mark_above(
    frame: Frame,
    marks: &[f32],
    labels: &[Option<Bounds<Pixels>>],
    position: Point<Pixels>,
) -> Option<f32> {
    if position.y.as_f32() >= frame.top {
        return None;
    }
    let across = position.x.as_f32() - frame.left;
    let drawn = || {
        marks
            .iter()
            .zip(labels)
            .filter_map(|(x, label)| Some((*x, (*label)?)))
    };
    // A label before a line, since a higher row's line can cross a lower row's label.
    drawn()
        .find(|(_, label)| label.contains(&position))
        .or_else(|| {
            drawn().find(|(x, label)| {
                position.y >= label.bottom() && f64::from((across - x).abs()) <= LINE_SLOP
            })
        })
        .map(|(x, _)| x)
}

#[cfg(test)]
mod tests {
    use gpui::{point, px, size};

    use super::*;

    #[test]
    fn mark_labels_take_the_first_row_they_fit_or_are_left_out() {
        // 40 px labels: the second and third overlap the first and move up a row each, the
        // fourth fits none of the three rows, and the last two clear the first row's last label
        // by the gap, so they stay on it.
        let spans = [
            (0.0, 40.0),
            (20.0, 60.0),
            (30.0, 70.0),
            (40.0, 80.0),
            (50.0, 90.0),
            (100.0, 140.0),
        ];
        assert_eq!(
            label_rows(&spans.map(Some)),
            [Some(0), Some(1), Some(2), None, Some(0), Some(0)]
        );
    }

    #[test]
    fn a_mark_label_and_its_line_above_the_plot_hover_as_the_mark() {
        // A plot 40 px down with marks 300 and 600 px across it: the first one's label sits 10
        // to 24 px down over it, and the second one's label is left out.
        let frame = Frame {
            left: 44.0,
            top: 40.0,
            width: 1_000.0,
            height: 100.0,
        };
        let marks = [300.0, 600.0];
        let labels = [
            Some(Bounds::new(
                point(px(324.0), px(10.0)),
                size(px(40.0), px(14.0)),
            )),
            None,
        ];
        let above = |x: f32, y: f32| mark_above(frame, &marks, &labels, point(px(x), px(y)));
        assert_eq!(above(326.0, 12.0), Some(300.0), "on the label");
        assert_eq!(
            above(347.0, 38.0),
            Some(300.0),
            "on the line above the plot"
        );
        assert_eq!(above(500.0, 30.0), None, "away from labels and lines");
        assert_eq!(
            above(644.0, 30.0),
            None,
            "where a left out label's line would be"
        );
    }
}
