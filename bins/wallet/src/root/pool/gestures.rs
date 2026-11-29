//! What the chart's zoom buttons, keys, wheel and pinch do to the visible range. Pure, so tests
//! cover them without a window.

use super::chart_scale::{LogRange, pan, zoom};
use super::tab::ChartFrame;

/// How much a zoom button or key narrows the view.
const STEP_ZOOM: f64 = 2.0;
/// The share of the view an arrow key pans by.
const KEY_PAN: f32 = 0.1;
/// Pixels per line of a wheel that scrolls by lines.
pub(super) const WHEEL_LINE: f32 = 20.0;
/// How much one line of wheel narrows the view.
const WHEEL_ZOOM_PER_LINE: f64 = 1.25;

/// A zoom button's or key's change to the view, around its centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChartStep {
    ZoomIn,
    ZoomOut,
    PanLeft,
    PanRight,
    Reset,
}

impl ChartStep {
    /// The range after the step; `None` when it leaves the view as it is.
    pub(super) fn apply(self, frame: ChartFrame) -> Option<LogRange> {
        let centre = frame.range.at(0.5);
        match self {
            Self::ZoomIn => zoom(frame.range, frame.full, centre, STEP_ZOOM),
            Self::ZoomOut => zoom(frame.range, frame.full, centre, STEP_ZOOM.recip()),
            Self::PanLeft => pan(frame.range, frame.full, -KEY_PAN, 1.0),
            Self::PanRight => pan(frame.range, frame.full, KEY_PAN, 1.0),
            Self::Reset => frame.zoomed().then_some(frame.default_view),
        }
    }
}

/// A pointer `x` pixels into a plot `width` pixels wide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Pointer {
    pub(super) x: f32,
    pub(super) width: f32,
}

impl Pointer {
    /// The position under the pointer, kept inside the view.
    fn anchor(self, range: LogRange) -> f64 {
        range.at(f64::from(self.x / self.width.max(1.0)).clamp(0.0, 1.0))
    }
}

/// A wheel turn over the chart, in pixels: positive `dy` turns away from the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Wheel {
    /// The platform's secondary modifier: Cmd on macOS, Ctrl elsewhere.
    pub(super) secondary: bool,
    pub(super) dx: f32,
    pub(super) dy: f32,
    pub(super) pointer: Pointer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct WheelOutcome {
    /// The chart takes the event, so the tab does not scroll.
    pub(super) consumed: bool,
    /// The new visible range; `None` when it stays.
    pub(super) range: Option<LogRange>,
}

/// With the secondary modifier the wheel zooms around the pointer and the chart takes the event,
/// also at a zoom limit where nothing changes. A mostly horizontal turn pans and is taken too.
/// Any other turn is left to the tab, which scrolls.
pub(super) fn wheel_outcome(frame: ChartFrame, wheel: Wheel) -> WheelOutcome {
    if wheel.secondary {
        let factor = WHEEL_ZOOM_PER_LINE.powf(f64::from(wheel.dy / WHEEL_LINE));
        let anchor = wheel.pointer.anchor(frame.range);
        return WheelOutcome {
            consumed: true,
            range: zoom(frame.range, frame.full, anchor, factor),
        };
    }
    if wheel.dx.abs() > wheel.dy.abs() {
        // Content follows the fingers, so moving them left shows larger amounts.
        let width = wheel.pointer.width.max(1.0);
        return WheelOutcome {
            consumed: true,
            range: pan(frame.range, frame.full, -wheel.dx, width),
        };
    }
    WheelOutcome {
        consumed: false,
        range: None,
    }
}

/// A pinch's zoom around the pointer: a `delta` of 0.1 shows 10% less.
pub(super) fn pinch_range(frame: ChartFrame, delta: f32, pointer: Pointer) -> Option<LogRange> {
    let factor = (1.0 + f64::from(delta)).max(0.1);
    zoom(frame.range, frame.full, pointer.anchor(frame.range), factor)
}
