//! The amounts chart's scale in decades: log10 of an amount in whole token units, so 1.5 WETH
//! sits at log10 1.5. Zooming, panning, ticks and the y axis are pure, so tests cover them
//! without a window.

use std::f64::consts::LOG10_2;

use alloy::primitives::U256;

/// Views closer than this, in decades, are the same view, so rounding never reads as a change.
const SAME_VIEW: f64 = 1e-9;
/// The share of the data's span the full view adds on each side.
const FULL_VIEW_PADDING: f64 = 0.02;
/// The narrowest full view, two octaves, which gives a single amount room around it.
const MIN_FULL_SPAN: f64 = 2.0 * LOG10_2;
/// Linear steps crowd toward the top of a log axis, so a step finer than a decade labels at most
/// this many amounts.
const MAX_FINE_TICKS: usize = 10;
/// A multiple of a tick step that is this close to a range edge counts as on it.
const ON_EDGE: f64 = 1e-9;
/// The y axis keeps at most this many intervals.
const MAX_Y_INTERVALS: u64 = 5;

/// The narrowest view: about 5% of an amount.
pub(in crate::root) fn min_span() -> f64 {
    1.05_f64.log10()
}

/// Where `value` raw units of a token with `decimals` sit; `None` for zero, which a log axis
/// cannot place.
pub(in crate::root) fn decades(value: U256, decimals: u8) -> Option<f64> {
    (!value.is_zero()).then(|| value.approx_log10() - f64::from(decimals))
}

/// The raw amount at `position`, to the nearest unit, for a readout of the visible range.
pub(in crate::root) fn amount_at(position: f64, decimals: u8) -> U256 {
    let amount = 10_f64.powf(position + f64::from(decimals)).round();
    U256::try_from(amount).unwrap_or(U256::MAX)
}

/// A stretch of the amount axis in decades, `lo` below `hi`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::root) struct LogRange {
    pub(in crate::root) lo: f64,
    pub(in crate::root) hi: f64,
}

impl LogRange {
    pub(in crate::root) const fn span(self) -> f64 {
        self.hi - self.lo
    }

    /// How far across the range `position` lies: 0 at `lo`, 1 at `hi`.
    pub(in crate::root) const fn fraction(self, position: f64) -> f64 {
        (position - self.lo) / self.span()
    }

    /// The position `fraction` of the way across the range.
    pub(in crate::root) const fn at(self, fraction: f64) -> f64 {
        fraction.mul_add(self.span(), self.lo)
    }

    pub(in crate::root) fn contains(self, position: f64) -> bool {
        (self.lo..=self.hi).contains(&position)
    }

    /// Whether `lo..hi` overlaps the range.
    pub(in crate::root) const fn overlaps(self, lo: f64, hi: f64) -> bool {
        self.lo.max(lo) < self.hi.min(hi)
    }

    const fn shifted(self, by: f64) -> Self {
        Self {
            lo: self.lo + by,
            hi: self.hi + by,
        }
    }

    /// Moved the least distance that puts it inside `full`, which is at least as wide.
    pub(in crate::root) const fn inside(self, full: Self) -> Self {
        self.shifted((full.lo - self.lo).max(0.0) + (full.hi - self.hi).min(0.0))
    }
}

/// The full view of data from `lo` to `hi` decades: padded a little on each side, and widened
/// around its centre to two octaves when narrower, as for a single amount.
pub(in crate::root) const fn full_view(lo: f64, hi: f64) -> LogRange {
    let pad = (hi - lo) * FULL_VIEW_PADDING;
    let widen = ((MIN_FULL_SPAN - (hi - lo)) / 2.0 - pad).max(0.0);
    LogRange {
        lo: lo - pad - widen,
        hi: hi + pad + widen,
    }
}

/// `range` narrowed by `factor` around `anchor`, a position that keeps its place in the view; a
/// factor below 1 widens it. The span stays between [`min_span`] and `full`'s, and the result
/// inside `full`. `None` when that leaves `range` as it is, as at a zoom limit, where the caller
/// still takes the gesture but has nothing to redraw.
pub(in crate::root) fn zoom(
    range: LogRange,
    full: LogRange,
    anchor: f64,
    factor: f64,
) -> Option<LogRange> {
    let span = (range.span() / factor).clamp(min_span().min(full.span()), full.span());
    // The anchor sits as far across the new span as it did across the old one.
    let lo = range.fraction(anchor).mul_add(-span, anchor);
    changed(range, LogRange { lo, hi: lo + span }.inside(full))
}

/// `range` moved `dx` pixels of a plot `width` pixels wide, toward larger amounts for a positive
/// `dx`, and kept inside `full`. `None` when it stays put, as at either end.
pub(in crate::root) fn pan(
    range: LogRange,
    full: LogRange,
    dx: f32,
    width: f32,
) -> Option<LogRange> {
    let by = f64::from(dx) / f64::from(width) * range.span();
    changed(range, range.shifted(by).inside(full))
}

/// `start` moved `dx` pixels along a position track `width` pixels wide that spans `full`, as
/// dragging the track's thumb from where it was grabbed, and kept inside `full`.
pub(in crate::root) fn drag_track(
    start: LogRange,
    full: LogRange,
    dx: f32,
    width: f32,
) -> LogRange {
    if width <= 0.0 {
        return start;
    }
    start
        .shifted(f64::from(dx) / f64::from(width) * full.span())
        .inside(full)
}

/// `next`, unless it is `range` up to rounding.
fn changed(range: LogRange, next: LogRange) -> Option<LogRange> {
    let moved = (next.lo - range.lo).abs().max((next.hi - range.hi).abs());
    (moved > SAME_VIEW).then_some(next)
}

/// An amount to label on the x axis, `units` times ten to the `exponent` whole tokens, kept exact
/// so it converts to raw units without rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::root) struct TickAmount {
    pub(in crate::root) units: u32,
    pub(in crate::root) exponent: i32,
}

impl TickAmount {
    /// In raw units of a token with `decimals`; `None` below one raw unit or beyond `U256`.
    pub(in crate::root) fn raw(self, decimals: u8) -> Option<U256> {
        let exponent = u32::try_from(self.exponent + i32::from(decimals)).ok()?;
        U256::from(10_u8)
            .checked_pow(U256::from(exponent))?
            .checked_mul(U256::from(self.units))
    }

    fn position(self) -> f64 {
        f64::from(self.units).log10() + f64::from(self.exponent)
    }
}

/// The amounts to label across `range`, at most `max` of them: 1, 2 and 5 per decade when a
/// decade or more shows, thinned to powers of ten and then to every few decades when they do not
/// fit; otherwise the finest step of 1, 2 or 5 that fits.
pub(in crate::root) fn ticks(range: LogRange, max: usize) -> Vec<TickAmount> {
    let max = max.max(1);
    if range.span() >= 1.0 {
        decade_ticks(range, max)
    } else {
        fine_ticks(range, max.min(MAX_FINE_TICKS))
    }
}

fn decade_ticks(range: LogRange, max: usize) -> Vec<TickAmount> {
    let all: Vec<_> = (to_i32(range.lo.floor())..=to_i32(range.hi.ceil()))
        .flat_map(|exponent| [1, 2, 5].map(|units| TickAmount { units, exponent }))
        .filter(|tick| range.contains(tick.position()))
        .collect();
    if all.len() <= max {
        return all;
    }
    let powers: Vec<_> = all.into_iter().filter(|tick| tick.units == 1).collect();
    let every = powers.len().div_ceil(max).max(1);
    powers.into_iter().step_by(every).collect()
}

fn fine_ticks(range: LogRange, max: usize) -> Vec<TickAmount> {
    let (lo, hi) = (10_f64.powf(range.lo), 10_f64.powf(range.hi));
    let finest = to_i32((hi - lo).log10().floor()) - 2;
    (finest..finest + 4)
        .flat_map(|exponent| [1, 2, 5].map(|step| (step, exponent)))
        .find_map(|(step, exponent)| {
            let size = f64::from(step) * 10_f64.powi(exponent);
            let first = to_i64((lo / size - ON_EDGE).ceil());
            let last = to_i64((hi / size + ON_EDGE).floor());
            (usize::try_from(last - first + 1).ok()? <= max).then(|| {
                (first..=last)
                    .filter_map(|multiple| {
                        let units = u32::try_from(multiple * i64::from(step)).ok()?;
                        Some(TickAmount { units, exponent })
                    })
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// `x`, a whole number well within range, as an integer.
#[allow(clippy::cast_possible_truncation)]
const fn to_i32(x: f64) -> i32 {
    x as i32
}

/// `x`, a whole number well within range, as an integer.
#[allow(clippy::cast_possible_truncation)]
const fn to_i64(x: f64) -> i64 {
    x as i64
}

/// The top of the y axis for marks up to `tallest`: the next value above it at two significant
/// digits, so the tallest mark nearly fills the plot.
pub(in crate::root) const fn y_top(tallest: u64) -> u64 {
    let unit = if tallest < 10 {
        1
    } else {
        10_u64.pow(tallest.ilog10() - 1)
    };
    (tallest / unit).saturating_add(1).saturating_mul(unit)
}

/// The y axis labels from 0 to `top`, in the finest step of 1, 2 or 5 that keeps at most five
/// intervals.
pub(in crate::root) fn y_ticks(top: u64) -> Vec<u64> {
    let step = (0..19)
        .flat_map(|power| [1, 2, 5].map(|units| units * 10_u64.pow(power)))
        .find(|step| top / step <= MAX_Y_INTERVALS)
        .unwrap_or(1);
    (0..=top / step).map(|index| index * step).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The full view of WETH in the mockup: 0.004 to 9.5 WETH.
    fn weth_full() -> LogRange {
        LogRange {
            lo: 0.004_f64.log10(),
            hi: 9.5_f64.log10(),
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn positions_convert_back_to_raw_amounts() {
        let usdc = U256::from(500_000_000_u64);
        let position = decades(usdc, 6).expect("a nonzero amount has a place");
        assert_close(position, 500_f64.log10());
        assert_eq!(amount_at(position, 6), usdc);
        assert_eq!(decades(U256::ZERO, 6), None);
    }

    #[test]
    fn zoom_keeps_the_anchor_in_place() {
        let full = weth_full();
        // A pointer three quarters of the way across.
        let anchor = full.at(0.75);
        let zoomed = zoom(full, full, anchor, 2.0).expect("the full view can narrow");
        assert_close(zoomed.span(), full.span() / 2.0);
        assert_close(zoomed.fraction(anchor), 0.75);
        let again = zoom(zoomed, full, anchor, 3.0).expect("and narrow again");
        assert_close(again.fraction(anchor), 0.75);
    }

    #[test]
    fn pan_moves_toward_larger_amounts_and_stops_at_the_ends() {
        let full = weth_full();
        let zoomed = zoom(full, full, full.at(0.5), 4.0).expect("the full view can narrow");
        let panned = pan(zoomed, full, 100.0, 400.0).expect("there is room to the right");
        assert_close(panned.lo - zoomed.lo, zoomed.span() / 4.0);
        let end = pan(zoomed, full, 1e6, 400.0).expect("pans to the top end");
        assert_close(end.hi, full.hi);
        assert_eq!(pan(end, full, 10.0, 400.0), None, "nothing past the end");

        // The track spans the full range, so a quarter of its width is a quarter of the full span.
        let dragged = drag_track(zoomed, full, 100.0, 400.0);
        assert_close(dragged.lo - zoomed.lo, full.span() / 4.0);
        assert_close(dragged.span(), zoomed.span());
        assert_close(drag_track(zoomed, full, -1e6, 400.0).lo, full.lo);
    }

    #[test]
    fn zoom_stops_at_the_narrowest_span_and_the_full_range() {
        let full = weth_full();
        let anchor = 1.37_f64.log10();
        let narrowest = zoom(full, full, anchor, 1e6).expect("the full view can narrow");
        assert_close(narrowest.span(), min_span());
        assert_eq!(
            zoom(narrowest, full, anchor, 2.0),
            None,
            "zooming in at the limit changes nothing"
        );

        // Zooming out around a point near the top end moves the view back inside the data.
        let near_top = zoom(full, full, 9.0_f64.log10(), 50.0).expect("narrows near the top");
        let widest = zoom(near_top, full, 9.0_f64.log10(), 1e-6).expect("widens");
        assert_close(widest.lo, full.lo);
        assert_close(widest.hi, full.hi);
        assert_eq!(
            zoom(widest, full, anchor, 0.5),
            None,
            "zooming out at the full view changes nothing"
        );
    }

    #[test]
    fn ticks_step_by_decades_or_finer_below_one() {
        let amounts = |range: LogRange| -> Vec<(u32, i32)> {
            ticks(range, 16)
                .into_iter()
                .map(|tick| (tick.units, tick.exponent))
                .collect()
        };
        let range = |lo: f64, hi: f64| LogRange {
            lo: lo.log10(),
            hi: hi.log10(),
        };
        // A decade or more: 1, 2 and 5 per decade, 0.005 to 5.
        let mut decades: Vec<(u32, i32)> = vec![(5, -3)];
        decades.extend((-2..=0).flat_map(|exponent| [1, 2, 5].map(|units| (units, exponent))));
        assert_eq!(amounts(weth_full()), decades);
        // Less than a decade: 0.2 steps over 1.16 to 2.25 and 0.05 steps over 1.2 to 1.6.
        assert_eq!(
            amounts(range(1.16, 2.25)),
            [12_u32, 14, 16, 18, 20, 22].map(|units| (units, -1))
        );
        assert_eq!(
            amounts(range(1.2, 1.6)),
            [120_u32, 125, 130, 135, 140, 145, 150, 155, 160].map(|units| (units, -2))
        );
    }
}
