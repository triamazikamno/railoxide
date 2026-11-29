//! What the amounts chart paints for one view model, mode and visible range: positions in
//! decades and the words beside them, only for what lies in the range.

use alloy::primitives::U256;
use railgun_ui::{format_scaled_amount, group_thousands};
use wallet_ops::{
    PoolBlock, PoolLine, PoolMark, PoolMode, PoolShade, PoolTokenView, PrivacyLevel,
    RAILGUN_PROTOCOL_FEE_BPS, shield_note_value,
};

use super::chart_hover::usual_amount;
use super::chart_scale::{LogRange, TickAmount, decades, full_view, ticks, y_ticks, y_top};

pub(in crate::root) struct ChartInput<'a> {
    pub(in crate::root) view: &'a PoolTokenView,
    pub(in crate::root) mode: PoolMode,
    /// The selected tree, which Deposits tooltips name; `None` for all trees.
    pub(in crate::root) tree: Option<u32>,
    pub(in crate::root) decimals: u8,
    pub(in crate::root) symbol: &'a str,
    /// The visible range: [`chart_default_view`], or zoomed and panned within [`chart_full_view`].
    pub(in crate::root) range: LogRange,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::root) struct ChartModel {
    pub(in crate::root) range: LogRange,
    pub(in crate::root) mode: PoolMode,
    pub(in crate::root) tree: Option<u32>,
    pub(in crate::root) decimals: u8,
    pub(in crate::root) symbol: String,
    /// Deposits mode: the size ranges, behind the lines.
    pub(in crate::root) blocks: Vec<ChartBlock>,
    pub(in crate::root) lines: Vec<ChartLine>,
    pub(in crate::root) marks: Vec<ChartMark>,
    /// Exits mode with wallet data: the exit values within 5% of each of the wallet's deposits.
    pub(in crate::root) shading: Vec<ChartShade>,
    /// Just above the tallest block or line in the range.
    pub(in crate::root) y_max: u64,
    pub(in crate::root) y_ticks: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::root) struct ChartBlock {
    pub(in crate::root) x0: f64,
    pub(in crate::root) x1: f64,
    pub(in crate::root) block: PoolBlock,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::root) struct ChartLine {
    pub(in crate::root) x: f64,
    /// The level of the wallet's own amount, or of the deposit an exit is close to; `None` for
    /// an amount that concerns no deposit of the wallet.
    pub(in crate::root) level: Option<PrivacyLevel>,
    pub(in crate::root) line: PoolLine,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::root) struct ChartMark {
    /// Where it sits: inside the range, except for an Exits mark kept because part of its shaded
    /// range is.
    pub(in crate::root) x: f64,
    /// The note value, which names the mark.
    pub(in crate::root) value: U256,
    /// The amount to shield, which its label names.
    pub(in crate::root) amount: U256,
    /// Such as "0.1"; the dashed line says it is the wallet's.
    pub(in crate::root) label: String,
    /// Deposits mode: the level of the other deposits of exactly this amount. Exits mode: the
    /// level of its shaded range, from the other deposits within 5% of it, as the Unshield hint
    /// gives it.
    pub(in crate::root) level: PrivacyLevel,
    /// The wallet's deposits of it.
    pub(in crate::root) deposits: u64,
    /// Exits mode: its shaded range, the exit values within 5% of it; `None` in Deposits mode.
    pub(in crate::root) shade: Option<PoolShade>,
}

/// Every shaded range is equally wide on a log axis, so its low edge places it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::root) struct ChartShade {
    pub(in crate::root) x0: f64,
    pub(in crate::root) level: PrivacyLevel,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::root) struct XTick {
    pub(in crate::root) x: f64,
    pub(in crate::root) label: String,
}

/// A size range holding less than one in this many of the deposits the chart counts is dust,
/// which the default view leaves out.
const DUST_PER: u64 = 1_000;

/// The chart's full view of `view`: every block edge, line, mark and shading edge, padded. Zero
/// has no place on a log axis, so bucket 0, whose low edge is zero, and zero values are left
/// out. `None` with nothing to draw.
pub(in crate::root) fn chart_full_view(view: &PoolTokenView, decimals: u8) -> Option<LogRange> {
    let blocks = drawn_blocks(view).flat_map(edges);
    padded_view(blocks.chain(shown_values(view)), decimals)
}

/// Where the chart opens and Reset returns: the full view without the dust below the lowest
/// size range holding at least 0.1% of the deposits the chart counts, but with every line, mark
/// and shaded range, padded and kept inside the full view. Exits have no size ranges, so there it
/// is the full view.
pub(in crate::root) fn chart_default_view(view: &PoolTokenView, decimals: u8) -> Option<LogRange> {
    let full = chart_full_view(view, decimals)?;
    let total: u64 = drawn_blocks(view).map(|block| block.count).sum();
    // Blocks ascend, so this is the lowest; without blocks there is nothing to leave out.
    let floor = drawn_blocks(view)
        .find(|block| block.count.saturating_mul(DUST_PER) >= total)
        .map_or(U256::ZERO, |block| block.range.low);
    let blocks = drawn_blocks(view)
        .filter(|block| block.range.low >= floor)
        .flat_map(edges);
    // Dust amounts repeat too (1 wei, many times), so only the wallet's own values pull the view
    // below the floor.
    let lines = line_values(view).filter(|value| *value >= floor);
    let default_view = padded_view(blocks.chain(lines).chain(wallet_values(view)), decimals)?;
    Some(default_view.inside(full))
}

/// The blocks a log axis can place: all but bucket 0, whose low edge is zero.
fn drawn_blocks(view: &PoolTokenView) -> impl Iterator<Item = &PoolBlock> {
    view.blocks
        .iter()
        .filter(|block| !block.range.low.is_zero())
}

const fn edges(block: &PoolBlock) -> [U256; 2] {
    [block.range.low, block.range.high]
}

/// The lines, marks and shading edges, which the full view includes.
fn shown_values(view: &PoolTokenView) -> impl Iterator<Item = U256> {
    line_values(view).chain(wallet_values(view))
}

fn line_values(view: &PoolTokenView) -> impl Iterator<Item = U256> {
    view.lines.iter().map(|line| line.value)
}

/// The wallet's marks and shading edges, which every view includes.
fn wallet_values(view: &PoolTokenView) -> impl Iterator<Item = U256> {
    let marks = view.marks.iter().map(|mark| mark.value);
    let shading = view
        .shading
        .iter()
        .flat_map(|shade| [shade.low, shade.high]);
    marks.chain(shading)
}

/// `values` padded as a full view; `None` without a value a log axis can place.
fn padded_view(values: impl Iterator<Item = U256>, decimals: u8) -> Option<LogRange> {
    let (lo, hi) = values.filter_map(|value| decades(value, decimals)).fold(
        None,
        |extent: Option<(f64, f64)>, x| {
            Some(extent.map_or((x, x), |(lo, hi)| (lo.min(x), hi.max(x))))
        },
    )?;
    Some(full_view(lo, hi))
}

impl ChartModel {
    pub(in crate::root) fn new(input: &ChartInput<'_>) -> Self {
        let blocks = blocks(input);
        let lines = lines(input);
        let tallest = blocks
            .iter()
            .map(|block| block.block.count)
            .chain(lines.iter().map(|line| line.line.count))
            .max()
            .unwrap_or(0);
        let y_max = y_top(tallest);
        Self {
            range: input.range,
            mode: input.mode,
            tree: input.tree,
            decimals: input.decimals,
            symbol: input.symbol.to_owned(),
            marks: marks(input),
            shading: shading(input),
            y_ticks: y_ticks(y_max),
            y_max,
            blocks,
            lines,
        }
    }

    /// At most `max` labels for the x axis: in Deposits mode each amount to shield sits at the
    /// note value it yields, in Exits mode each exit value at itself.
    pub(in crate::root) fn x_ticks(&self, max: usize) -> Vec<XTick> {
        ticks(self.range, max)
            .into_iter()
            .filter_map(|tick| {
                let amount = tick.raw(self.decimals)?;
                let x = self.visible(self.placed(amount))?;
                Some(XTick {
                    x,
                    label: tick_label(tick, amount, self.decimals),
                })
            })
            .collect()
    }

    fn placed(&self, amount: U256) -> U256 {
        match self.mode {
            PoolMode::Deposits => shield_note_value(amount, RAILGUN_PROTOCOL_FEE_BPS),
            PoolMode::Exits => amount,
        }
    }

    fn visible(&self, value: U256) -> Option<f64> {
        visible(value, self.decimals, self.range)
    }
}

/// Below a millionth of a token, as dust deposits reach, a label in full runs to 20 characters,
/// so it is written as `1e-18`.
fn tick_label(tick: TickAmount, amount: U256, decimals: u8) -> String {
    if tick.exponent < -6 {
        format!("{}e{}", tick.units, tick.exponent)
    } else {
        group_thousands(&format_scaled_amount(amount, decimals))
    }
}

/// Where `value` sits, when that is inside `range`.
fn visible(value: U256, decimals: u8, range: LogRange) -> Option<f64> {
    decades(value, decimals).filter(|x| range.contains(*x))
}

/// Where `low..high` sits, when that overlaps `range`.
fn overlapping(low: U256, high: U256, decimals: u8, range: LogRange) -> Option<(f64, f64)> {
    let (x0, x1) = (decades(low, decimals)?, decades(high, decimals)?);
    range.overlaps(x0, x1).then_some((x0, x1))
}

fn blocks(input: &ChartInput<'_>) -> Vec<ChartBlock> {
    input
        .view
        .blocks
        .iter()
        .filter_map(|block| {
            let (x0, x1) = overlapping(
                block.range.low,
                block.range.high,
                input.decimals,
                input.range,
            )?;
            Some(ChartBlock {
                x0,
                x1,
                block: *block,
            })
        })
        .collect()
}

fn lines(input: &ChartInput<'_>) -> Vec<ChartLine> {
    input
        .view
        .lines
        .iter()
        .filter_map(|line| {
            Some(ChartLine {
                x: visible(line.value, input.decimals, input.range)?,
                level: line
                    .own
                    .map(|own| own.level)
                    .or_else(|| line.close_to.map(|close| close.level)),
                line: line.clone(),
            })
        })
        .collect()
}

fn marks(input: &ChartInput<'_>) -> Vec<ChartMark> {
    input
        .view
        .marks
        .iter()
        .filter_map(|mark| {
            let shade = mark_shade(input, mark);
            // In Exits mode the shaded range can show without its mark, and still hovers as it.
            let shaded = shade.is_some_and(|shade| {
                overlapping(shade.low, shade.high, input.decimals, input.range).is_some()
            });
            let x = decades(mark.value, input.decimals)
                .filter(|x| shaded || input.range.contains(*x))?;
            Some(ChartMark {
                x,
                value: mark.value,
                amount: mark.amount,
                label: usual_amount(mark.amount, input.decimals),
                // So the mark and its shading agree.
                level: shade.map_or(mark.own.level, |shade| shade.close.level),
                deposits: mark.own.deposits,
                shade,
            })
        })
        .collect()
}

/// In Exits mode the mark's shaded range; `None` in Deposits mode.
fn mark_shade(input: &ChartInput<'_>, mark: &PoolMark) -> Option<PoolShade> {
    match input.mode {
        PoolMode::Deposits => None,
        PoolMode::Exits => input
            .view
            .shading
            .iter()
            .find(|shade| shade.close.deposit == mark.value)
            .copied(),
    }
}

fn shading(input: &ChartInput<'_>) -> Vec<ChartShade> {
    input
        .view
        .shading
        .iter()
        .filter_map(|shade| {
            let (x0, _) = overlapping(shade.low, shade.high, input.decimals, input.range)?;
            Some(ChartShade {
                x0,
                level: shade.close.level,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use wallet_ops::{PoolCloseDeposit, PoolOwnAmount};

    use super::super::test_view::{DECIMALS, block, line, token_view, weth};
    use super::*;

    #[test]
    fn a_zoomed_view_keeps_only_the_marks_and_shading_it_shows() {
        // The wallet's deposits of 0.1 and 2 WETH, each shaded to 5% either side: no other
        // deposit is of either amount, but 30 are within 5% of each.
        let own = PoolOwnAmount {
            deposits: 1,
            others: 0,
            level: PrivacyLevel::Bad,
            newer: false,
        };
        let mut view = token_view(Vec::new(), Vec::new());
        view.marks = [1_000, 20_000]
            .map(|amount| PoolMark {
                value: weth(amount),
                amount: weth(amount),
                own,
            })
            .to_vec();
        view.shading = [1_000, 20_000]
            .map(|amount| PoolShade {
                low: weth(amount * 95 / 100),
                high: weth(amount * 105 / 100),
                close: PoolCloseDeposit {
                    deposit: weth(amount),
                    amount: weth(amount),
                    others: 30,
                    level: PrivacyLevel::Good,
                },
            })
            .to_vec();
        let zoomed = ChartModel::new(&ChartInput {
            view: &view,
            mode: PoolMode::Exits,
            tree: None,
            decimals: DECIMALS,
            symbol: "WETH",
            range: LogRange {
                lo: 1.2_f64.log10(),
                hi: 2.2_f64.log10(),
            },
        });
        // The legend lists what the model holds, so 0.1 has no entry from 1.2 to 2.2 WETH, and
        // only 2's shading, from 1.9 to 2.1, overlaps that range.
        let marks: Vec<_> = zoomed.marks.iter().map(|mark| mark.amount).collect();
        assert_eq!((marks, zoomed.shading.len()), (vec![weth(20_000)], 1));
        assert_eq!(
            zoomed.marks[0].level,
            PrivacyLevel::Good,
            "an exit mark takes its shaded range's level, not its own amount's"
        );
    }

    #[test]
    fn the_y_axis_refits_inside_one_size_range() {
        // 840 deposits from 0.072 to 0.144 WETH, 170 from 1.15 to 2.31, with lines of 412 at
        // 0.1, 24 at 1.5 and 58 at 2.
        let view = token_view(
            vec![block(57, 840, false), block(61, 170, false)],
            vec![
                line(weth(1_000), 412),
                line(weth(15_000), 24),
                line(weth(20_000), 58),
            ],
        );
        let model = |range| {
            ChartModel::new(&ChartInput {
                view: &view,
                mode: PoolMode::Deposits,
                tree: Some(2),
                decimals: DECIMALS,
                symbol: "WETH",
                range,
            })
        };
        let full = model(chart_full_view(&view, DECIMALS).expect("the view has marks"));
        assert_eq!(full.y_max, 850, "the full view fits the 840 block");
        let zoomed = model(LogRange {
            lo: 1.2_f64.log10(),
            hi: 2.2_f64.log10(),
        });
        assert_eq!(
            (zoomed.blocks.len(), zoomed.lines.len()),
            (1, 2),
            "only the 170 block and its lines are in view"
        );
        assert_eq!(
            zoomed.y_max, 180,
            "just above 170, not at the full view's maximum"
        );
    }

    #[test]
    fn the_default_view_leaves_out_dust_but_keeps_the_wallets_deposit_in_it() {
        // 2 deposits of 8 to 15 wei, under 0.1% of 2,342, below 840 from 0.072 to 0.144 WETH
        // and 1,500 from 1.15 to 2.31.
        let blocks = vec![
            block(4, 2, false),
            block(57, 840, false),
            block(61, 1_500, false),
        ];
        let lines = vec![line(weth(1_000), 412), line(weth(20_000), 58)];
        let at = |value: u64| decades(U256::from(value), DECIMALS).unwrap();
        let views = |view: &PoolTokenView| {
            let full = chart_full_view(view, DECIMALS).unwrap();
            (full, chart_default_view(view, DECIMALS).unwrap())
        };

        let (full, default) = views(&token_view(blocks.clone(), lines.clone()));
        assert!(full.contains(at(8)), "zooming out reaches the dust");
        assert!(default.lo > at(16), "the default view starts above it");
        assert!(
            default.contains(at(1 << 56)),
            "and holds the 840 from their low edge"
        );
        assert!(full.contains(default.lo) && full.contains(default.hi));

        // Dust amounts repeat too: a line of 12 wei stays out of the default view, while the
        // wallet's own deposit of 12 wei pulls it down.
        let mut with_dust_line = lines.clone();
        with_dust_line.insert(0, line(U256::from(12), 30));
        let mut view = token_view(blocks, with_dust_line);
        assert!(
            views(&view).1.lo > at(16),
            "a repeated dust amount stays out"
        );
        view.marks.push(PoolMark {
            value: U256::from(12),
            amount: U256::from(12),
            own: PoolOwnAmount {
                deposits: 1,
                others: 29,
                level: PrivacyLevel::Caution,
                newer: false,
            },
        });
        assert!(views(&view).1.contains(at(12)), "the wallet's own is in");

        // Exits have no size ranges, so the default view is the full view.
        let (full, default) = views(&token_view(Vec::new(), lines));
        assert_eq!(default, full);
    }
}
