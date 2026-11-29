//! Hover over the amounts chart: which mark the pointer is on, and what its tooltip says.

use alloy::primitives::U256;
use railgun_ui::{format_scaled_amount, format_token_amount, group_thousands};
use wallet_ops::{PoolBlock, PoolLine, PoolMode, PoolOwnAmount, PoolShade, PrivacyLevel};

use crate::root::amount_privacy::level_name;

use super::chart_model::{ChartMark, ChartModel};
use super::chart_scale::decades;
use super::words::COPY_HASH_HINT;

/// How far from a line, in pixels, the pointer still picks it.
pub(super) const LINE_SLOP: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::root) enum ChartHit {
    /// An index into the model's lines.
    Line(usize),
    /// An index into the model's blocks.
    Block(usize),
    /// Exits mode: an index into the model's marks, the wallet's deposits.
    Mark(usize),
}

impl ChartHit {
    /// One index over the model's lines, then its blocks, then its marks, as a `TooltipState`
    /// carries it.
    pub(in crate::root) const fn index(self, model: &ChartModel) -> usize {
        let (lines, blocks) = (model.lines.len(), model.blocks.len());
        match self {
            Self::Line(index) => index,
            Self::Block(index) => lines + index,
            Self::Mark(index) => lines + blocks + index,
        }
    }

    pub(in crate::root) const fn from_index(index: usize, model: &ChartModel) -> Self {
        let (lines, blocks) = (model.lines.len(), model.blocks.len());
        if index < lines {
            Self::Line(index)
        } else if index < lines + blocks {
            Self::Block(index - lines)
        } else {
            Self::Mark(index - lines - blocks)
        }
    }
}

/// What lies under a pointer `x` pixels into a plot `width` pixels wide: the nearest line within
/// a few pixels; in Exits mode, else the nearest of the wallet's deposits within a few pixels or
/// whose shaded range holds the pointer; else the block under the pointer; else nothing.
pub(in crate::root) fn hit_test(model: &ChartModel, x: f32, width: f32) -> Option<ChartHit> {
    let pointer = f64::from(x);
    let pixel = |position: f64| model.range.fraction(position) * f64::from(width);
    let distance = |position: f64| (pixel(position) - pointer).abs();
    let line = nearest(model.lines.iter().map(|line| {
        let gap = distance(line.x);
        (gap <= LINE_SLOP).then_some(gap)
    }));
    // Deposits mode gives each of the wallet's amounts a line of its own.
    let mark = || {
        if model.mode != PoolMode::Exits {
            return None;
        }
        let shaded = |shade: PoolShade| {
            let edge = |value| decades(value, model.decimals).map(pixel);
            edge(shade.low)
                .zip(edge(shade.high))
                .is_some_and(|(low, high)| (low..=high).contains(&pointer))
        };
        nearest(model.marks.iter().map(|mark| {
            let gap = distance(mark.x);
            (gap <= LINE_SLOP || mark.shade.is_some_and(shaded)).then_some(gap)
        }))
    };
    let block = || {
        model
            .blocks
            .iter()
            .position(|block| (pixel(block.x0)..pixel(block.x1)).contains(&pointer))
    };
    line.map(ChartHit::Line)
        .or_else(|| mark().map(ChartHit::Mark))
        .or_else(|| block().map(ChartHit::Block))
}

/// The index of the nearest candidate, from each item's distance to the pointer, `None` for one
/// that is no candidate.
fn nearest(distances: impl Iterator<Item = Option<f64>>) -> Option<usize> {
    distances
        .enumerate()
        .filter_map(|(index, distance)| Some((index, distance?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::root) struct HoverText {
    pub(in crate::root) title: String,
    pub(in crate::root) rows: Vec<HoverRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::root) struct HoverRow {
    pub(in crate::root) label: String,
    pub(in crate::root) value: String,
    /// The row names this level, whose colour its value takes.
    pub(in crate::root) level: Option<PrivacyLevel>,
}

/// What the tooltip over `hit` says; `None` for a line, block or mark the model does not hold.
pub(in crate::root) fn hover_text(model: &ChartModel, hit: ChartHit) -> Option<HoverText> {
    Some(match hit {
        ChartHit::Line(index) => {
            let line = &model.lines.get(index)?.line;
            match model.mode {
                PoolMode::Deposits => deposit_text(model, line),
                PoolMode::Exits => exit_text(model, line),
            }
        }
        ChartHit::Block(index) => block_text(model, &model.blocks.get(index)?.block),
        ChartHit::Mark(index) => mark_text(model, model.marks.get(index)?),
    })
}

fn deposit_text(model: &ChartModel, line: &PoolLine) -> HoverText {
    let deposits = if line.at_least {
        format!("At least {}", grouped(line.count))
    } else {
        grouped(line.count)
    };
    let last_30d = line
        .count_30d
        .map_or_else(|| "Unavailable".to_owned(), grouped);
    let mut rows = vec![row("Deposits", deposits), row("Last 30 days", last_30d)];
    rows.extend(line.block.iter().flat_map(|block| {
        [
            row("Size range", range_text(model, block)),
            row(in_tree(model, "Deposits in range"), grouped(block.count)),
        ]
    }));
    if model.tree.is_none() {
        rows.extend(
            line.trees
                .iter()
                .map(|tree| row(format!("Tree #{}", tree.tree), grouped(tree.deposits))),
        );
    }
    rows.extend(line.own.iter().flat_map(own_rows));
    HoverText {
        title: amount_text(model, line.amount),
        rows,
    }
}

fn own_rows(own: &PoolOwnAmount) -> Vec<HoverRow> {
    let mut rows = vec![
        row("Yours", grouped(own.deposits)),
        row("Others", grouped(own.others)),
        level_row(own.level),
    ];
    if own.newer {
        rows.push(row("Made after these statistics", ""));
    }
    rows.push(row(COPY_HASH_HINT, ""));
    rows
}

fn exit_text(model: &ChartModel, line: &PoolLine) -> HoverText {
    let mut rows = vec![row("Exits in the last 30 days", grouped(line.count))];
    if let Some(close) = line.close_to {
        rows.push(row(
            "Close to your deposit",
            amount_text(model, close.amount),
        ));
        rows.push(level_row(close.level));
    }
    HoverText {
        title: amount_text(model, line.amount),
        rows,
    }
}

fn block_text(model: &ChartModel, block: &PoolBlock) -> HoverText {
    HoverText {
        title: range_text(model, block),
        rows: vec![row(in_tree(model, "Deposits"), grouped(block.count))],
    }
}

/// One of the wallet's deposit amounts in Exits mode, with the exit values within 5% of it.
fn mark_text(model: &ChartModel, mark: &ChartMark) -> HoverText {
    let mut rows = vec![row("Yours", grouped(mark.deposits))];
    rows.extend(mark.shade.iter().flat_map(|shade| {
        [
            row("Within 5%", span_text(model, shade.low, shade.high)),
            row("Others within 5%", grouped(shade.close.others)),
        ]
    }));
    rows.extend([level_row(mark.level), row(COPY_HASH_HINT, "")]);
    HoverText {
        title: amount_text(model, mark.amount),
        rows,
    }
}

fn row(label: impl Into<String>, value: impl Into<String>) -> HoverRow {
    HoverRow {
        label: label.into(),
        value: value.into(),
        level: None,
    }
}

fn level_row(level: PrivacyLevel) -> HoverRow {
    HoverRow {
        level: Some(level),
        ..row("Privacy", level_name(level))
    }
}

fn amount_text(model: &ChartModel, amount: U256) -> String {
    format!("{} {}", usual_amount(amount, model.decimals), model.symbol)
}

/// A size range by its edges' labels, such as "268 – 537 USDC".
fn range_text(model: &ChartModel, block: &PoolBlock) -> String {
    span_text(model, block.range.low_amount, block.range.high_amount)
}

/// The amounts from `low` to `high`, such as "1.9 – 2.1 WETH".
fn span_text(model: &ChartModel, low: U256, high: U256) -> String {
    format!(
        "{} – {} {}",
        rough_amount(low, model.decimals),
        rough_amount(high, model.decimals),
        model.symbol
    )
}

/// The significant digits of a rough amount.
const ROUGH_DIGITS: usize = 3;

/// `amount` raw units to three significant digits, such as "0.0722" or "2.31", for the edges of
/// a range; whole units stay whole, such as "268,435", and dust is written as "3e-18".
pub(super) fn rough_amount(amount: U256, decimals: u8) -> String {
    if let Some(dust) = scientific(amount, decimals, ROUGH_DIGITS) {
        return dust;
    }
    let digits = amount.to_string().len();
    let wanted = (usize::from(decimals) + ROUGH_DIGITS).saturating_sub(digits);
    let places = u8::try_from(wanted).map_or(decimals, |wanted| wanted.min(decimals));
    let unit = U256::from(10_u8).pow(U256::from(decimals - places));
    let rounded = amount.saturating_add(unit / U256::from(2_u8)) / unit;
    group_thousands(&format_scaled_amount(rounded, places))
}

/// `amount` raw units in the app's usual format, such as "500" or "1.37", for an exact amount;
/// dust, which that format rounds to "0", to three significant digits, such as "3e-18".
pub(super) fn usual_amount(amount: U256, decimals: u8) -> String {
    scientific(amount, decimals, ROUGH_DIGITS)
        .unwrap_or_else(|| format_token_amount(amount, decimals))
}

/// Below a millionth of a token, as the axis labels it, `amount` to at most `significant`
/// digits in scientific form, such as "3e-18" or "1.23e-14".
fn scientific(amount: U256, decimals: u8, significant: usize) -> Option<String> {
    let digits = amount.to_string();
    let exponent = i32::try_from(digits.len()).ok()? - 1 - i32::from(decimals);
    (!amount.is_zero() && exponent < -6).then(|| {
        let mantissa: String = digits.chars().take(significant).collect();
        let (lead, rest) = mantissa.split_at(1);
        let rest = rest.trim_end_matches('0');
        if rest.is_empty() {
            format!("{lead}e{exponent}")
        } else {
            format!("{lead}.{rest}e{exponent}")
        }
    })
}

/// `label`, naming the selected tree when there is one.
fn in_tree(model: &ChartModel, label: &str) -> String {
    model
        .tree
        .map_or_else(|| label.to_owned(), |tree| format!("{label}, tree #{tree}"))
}

/// A count grouped in thousands, such as "1,204".
pub(super) fn grouped(n: u64) -> String {
    ui::logs::format_count(usize::try_from(n).unwrap_or(usize::MAX))
}

#[cfg(test)]
mod tests {
    use wallet_ops::{PoolCloseDeposit, PoolMark, TreeDeposits};

    use super::super::chart_model::{ChartBlock, ChartInput, ChartLine};
    use super::super::chart_scale::LogRange;
    use super::super::test_view::{DECIMALS, block, line, token_view, weth};
    use super::*;

    #[test]
    fn hover_picks_the_nearest_line_then_the_block_under_the_pointer() {
        // One decade over 1,000 pixels: a block from 200 to 500 px, lines at 300 and 305 px.
        let chart_line = |x| ChartLine {
            x,
            level: None,
            line: line(weth(1), 5),
        };
        let model = ChartModel {
            range: LogRange { lo: 0.0, hi: 1.0 },
            mode: PoolMode::Deposits,
            tree: None,
            decimals: DECIMALS,
            symbol: "WETH".to_owned(),
            blocks: vec![ChartBlock {
                x0: 0.2,
                x1: 0.5,
                block: block(61, 170, false),
            }],
            lines: vec![chart_line(0.3), chart_line(0.305)],
            marks: Vec::new(),
            shading: Vec::new(),
            y_max: 180,
            y_ticks: Vec::new(),
        };
        let hit = |x| hit_test(&model, x, 1_000.0);
        assert_eq!(
            hit(297.0),
            Some(ChartHit::Line(0)),
            "a line within 4 px beats its block"
        );
        assert_eq!(
            hit(303.0),
            Some(ChartHit::Line(1)),
            "the nearer of two lines"
        );
        assert_eq!(
            hit(350.0),
            Some(ChartHit::Block(0)),
            "the block away from lines"
        );
        assert_eq!(hit(600.0), None, "nothing outside the block");
    }

    #[test]
    fn an_exits_deposit_hovers_from_its_shaded_range_unless_an_exit_line_is_near() {
        // One decade over 1,000 pixels: the wallet's 2 WETH deposit at 301 px, shaded from 1.9
        // to 2.1 WETH (279 to 322 px) with 12 other deposits within 5% of it, and an exit line
        // of 2.05 WETH at 312 px.
        let own = PoolOwnAmount {
            deposits: 1,
            others: 0,
            level: PrivacyLevel::Bad,
            newer: false,
        };
        let mut view = token_view(Vec::new(), vec![line(weth(20_500), 6)]);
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
                others: 12,
                level: PrivacyLevel::Caution,
            },
        }];
        let chart = |range| {
            ChartModel::new(&ChartInput {
                view: &view,
                mode: PoolMode::Exits,
                tree: None,
                decimals: DECIMALS,
                symbol: "WETH",
                range,
            })
        };
        let model = chart(LogRange { lo: 0.0, hi: 1.0 });
        let hit = |x| hit_test(&model, x, 1_000.0);
        assert_eq!(hit(302.0), Some(ChartHit::Mark(0)), "on the deposit");
        assert_eq!(hit(285.0), Some(ChartHit::Mark(0)), "in its shaded range");
        assert_eq!(hit(311.0), Some(ChartHit::Line(0)), "an exit line beats it");
        assert_eq!(hit(330.0), None, "nothing outside the shaded range");

        // Zoomed in from 2.04 to 2.57 WETH, the deposit is out of view but its shaded range
        // shows up to 122 px, and the exit line sits at 18 px.
        let zoomed = chart(LogRange { lo: 0.31, hi: 0.41 });
        assert_eq!(
            hit_test(&zoomed, 60.0, 1_000.0),
            Some(ChartHit::Mark(0)),
            "the part of its shaded range in view"
        );

        let text = hover_text(&model, ChartHit::Mark(0)).expect("the model holds the mark");
        assert_eq!(
            figures(&text),
            ["2 WETH", "1", "1.9 – 2.1 WETH", "12", "Caution", ""]
        );
    }

    /// The tooltip of the view's only line.
    fn line_tooltip(line: PoolLine, mode: PoolMode, decimals: u8, symbol: &str) -> HoverText {
        let model = ChartModel::new(&ChartInput {
            view: &token_view(Vec::new(), vec![line]),
            mode,
            tree: None,
            decimals,
            symbol,
            range: LogRange {
                lo: -80.0,
                hi: 80.0,
            },
        });
        hover_text(&model, ChartHit::Line(0)).expect("the model holds the line")
    }

    /// The title, then each row's value.
    fn figures(text: &HoverText) -> Vec<&str> {
        std::iter::once(text.title.as_str())
            .chain(text.rows.iter().map(|row| row.value.as_str()))
            .collect()
    }

    #[test]
    fn tooltips_carry_the_figures_of_a_line() {
        // 1,204 deposits of 500 USDC, 96 in the last 30 days, in a size range of 2,260.
        let usdc = PoolLine {
            count_30d: Some(96),
            block: Some(block(29, 2_260, false)),
            trees: vec![
                TreeDeposits {
                    tree: 0,
                    deposits: 612,
                },
                TreeDeposits {
                    tree: 1,
                    deposits: 592,
                },
            ],
            ..line(U256::from(500_000_000_u64), 1_204)
        };
        assert_eq!(
            figures(&line_tooltip(usdc, PoolMode::Deposits, 6, "USDC")),
            [
                "500 USDC",
                "1,204",
                "96",
                "268 – 537 USDC",
                "2,260",
                "612",
                "592"
            ]
        );

        // The wallet's only 1.37 WETH deposit, in tree 2, made after the statistics.
        let own = PoolLine {
            at_least: true,
            trees: vec![TreeDeposits {
                tree: 2,
                deposits: 1,
            }],
            own: Some(PoolOwnAmount {
                deposits: 1,
                others: 0,
                level: PrivacyLevel::Bad,
                newer: true,
            }),
            ..line(weth(13_700), 1)
        };
        let text = line_tooltip(own, PoolMode::Deposits, DECIMALS, "WETH");
        assert_eq!(
            figures(&text)[..3],
            ["1.37 WETH", "At least 1", "Unavailable"]
        );
        assert_eq!(text.rows[2], row("Tree #2", "1"));
        let labels: Vec<_> = text.rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels[6..], ["Made after these statistics", COPY_HASH_HINT]);

        // An exit of 1.35 WETH within 5% of the wallet's 1.37 WETH deposit.
        let exit = PoolLine {
            close_to: Some(PoolCloseDeposit {
                deposit: weth(13_700),
                amount: weth(13_700),
                others: 0,
                level: PrivacyLevel::Bad,
            }),
            ..line(weth(13_500), 6)
        };
        assert_eq!(
            figures(&line_tooltip(exit, PoolMode::Exits, DECIMALS, "WETH")),
            ["1.35 WETH", "6", "1.37 WETH", "Bad"]
        );

        // Dust keeps its scientific form, which the app's usual format would round to 0.
        let dust = line_tooltip(line(U256::ONE, 2), PoolMode::Deposits, DECIMALS, "WETH");
        assert_eq!(dust.title, "1e-18 WETH");
    }

    #[test]
    fn range_edges_keep_three_significant_digits() {
        let rough = |raw: u64, decimals| rough_amount(U256::from(raw), decimals);
        assert_eq!(rough(72_238_000_000_000_000, DECIMALS), "0.0722");
        assert_eq!(rough(9_030_900_000_000_000, DECIMALS), "0.00903");
        assert_eq!(rough(2_308_000_000_000_000_000, DECIMALS), "2.31");
        assert_eq!(
            rough(99_960_000_000_000_000, DECIMALS),
            "0.1",
            "rounds up a digit"
        );
        assert_eq!(
            rough(268_435_456_000, 6),
            "268,435",
            "whole units stay whole"
        );
        assert_eq!(rough(0, DECIMALS), "0");
        assert_eq!(rough(3, DECIMALS), "3e-18", "dust as the axis labels it");
        assert_eq!(rough(12_345, DECIMALS), "1.23e-14");
        assert_eq!(rough(1_000_000_000_000, DECIMALS), "0.000001");
    }
}
