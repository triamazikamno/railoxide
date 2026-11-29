use alloy::primitives::{Address, U256};
use gpui::{AppContext as _, TestAppContext};
use gpui_component::select::{SearchableVec, SelectItem as _, SelectState};
use wallet_ops::{PoolMode, PoolToken, TokenAnchorRateCache};

use super::chart_scale::{LogRange, min_span};
use super::gestures::{ChartStep, Pointer, Wheel, wheel_outcome};
use super::tab::{ChartFrame, PoolTab};
use super::test_view::{
    TEST_CHAIN, TEST_USDC, TEST_WETH, test_registry, test_sources, test_statistics, test_weth,
};
use super::token_items::{PoolTokenItem, token_items};
use super::words::{compact_usd, panel_subtitle};

/// WETH from 0.004 to 9.5, as the mockup's view.
fn default_view() -> LogRange {
    LogRange {
        lo: 0.004_f64.log10(),
        hi: 9.5_f64.log10(),
    }
}

/// That with dust down to about 4 wei.
fn full() -> LogRange {
    LogRange {
        lo: -17.4,
        ..default_view()
    }
}

fn frame(range: LogRange) -> ChartFrame {
    ChartFrame {
        chain_id: TEST_CHAIN,
        token: TEST_WETH,
        full: full(),
        default_view: default_view(),
        range,
    }
}

fn tab(cx: &mut TestAppContext) -> PoolTab {
    cx.add_empty_window().update(|window, cx| {
        let items = Vec::<PoolTokenItem>::new();
        let token_select =
            cx.new(|cx| SelectState::new(SearchableVec::new(items), None, window, cx));
        PoolTab::new(cx.focus_handle(), token_select)
    })
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

#[test]
fn the_wheel_zooms_with_the_secondary_modifier_and_leaves_a_plain_turn_to_the_tab() {
    // Three quarters of the way across a 400 pixel plot.
    let pointer = Pointer {
        x: 300.0,
        width: 400.0,
    };
    let wheel = |secondary, dx, dy| Wheel {
        secondary,
        dx,
        dy,
        pointer,
    };
    let at_full = frame(full());

    let plain = wheel_outcome(at_full, wheel(false, 0.0, -40.0));
    assert!(!plain.consumed, "a plain wheel scrolls the tab");
    assert_eq!(plain.range, None);

    let zoomed = wheel_outcome(at_full, wheel(true, 0.0, 40.0));
    assert!(zoomed.consumed);
    let range = zoomed.range.expect("turning away zooms in");
    assert!(range.span() < full().span());
    assert_close(range.fraction(full().at(0.75)), 0.75);

    // At the narrowest view a modified turn changes nothing, and the tab still does not scroll.
    let narrowest = LogRange {
        lo: 0.0,
        hi: min_span(),
    };
    let at_limit = wheel_outcome(frame(narrowest), wheel(true, 0.0, 40.0));
    assert!(at_limit.consumed);
    assert_eq!(at_limit.range, None);

    // Moving the fingers left shows larger amounts.
    let panned = wheel_outcome(frame(range), wheel(false, -40.0, 5.0));
    assert!(panned.consumed);
    assert!(panned.range.expect("there is room to pan").lo > range.lo);
}

#[test]
fn zoom_steps_keep_the_centre_and_zoom_back_out_to_the_default_view() {
    let at_default = frame(default_view());
    assert!(!at_default.zoomed() && at_default.narrower());
    assert_eq!(ChartStep::Reset.apply(at_default), None);
    let zoomed = ChartStep::ZoomIn
        .apply(at_default)
        .expect("the default view narrows");
    assert_close(zoomed.span(), default_view().span() / 2.0);
    assert_close(zoomed.at(0.5), default_view().at(0.5));
    let out = ChartStep::ZoomOut
        .apply(frame(zoomed))
        .expect("the zoomed view widens");
    assert_close(out.lo, default_view().lo);
    assert_close(out.hi, default_view().hi);
}

#[gpui::test]
fn the_visible_range_follows_the_token_and_survives_tree_mode_and_minimum_changes(
    cx: &mut TestAppContext,
) {
    let mut pool = tab(cx);
    let registry = test_registry();
    let sources = test_sources(test_statistics(true), true);
    let shown = |pool: &PoolTab| {
        let view = pool.view(&sources, &registry);
        pool.frame(TEST_CHAIN, &view).expect("the token has marks")
    };
    let opened = shown(&pool);
    assert!(!opened.zoomed(), "the chart opens on the default view");
    // Around 0.2 WETH, inside both the Deposits and the Exits ranges.
    let around = LogRange { lo: -0.8, hi: -0.6 };
    pool.show(opened, around);

    pool.tree = Some(2);
    pool.set_min_count(30);
    assert_eq!(shown(&pool).range, around);
    pool.mode = PoolMode::Exits;
    assert_eq!(shown(&pool).range, around);

    // The stand-in USDC has deposits in tree 0 only.
    (pool.mode, pool.tree) = (PoolMode::Deposits, None);
    pool.select_token(TEST_USDC);
    assert!(
        !shown(&pool).zoomed(),
        "another token opens on its default view"
    );
    pool.select_token(TEST_WETH);
    assert!(!shown(&pool).zoomed(), "and so does going back");
}

#[gpui::test]
fn the_exits_subtitle_states_the_30_day_window_and_every_tree(cx: &mut TestAppContext) {
    let mut pool = tab(cx);
    // Exits have no tree, so a selected tree does not narrow them.
    pool.mode = PoolMode::Exits;
    assert_eq!(
        panel_subtitle(&pool, Some(2), true),
        "last 30 days · every tree · at least 5 exits"
    );
}

#[test]
fn tokens_with_a_usd_value_lead_largest_first_then_the_others_by_symbol() {
    // WETH at $3,000 and USDC at $1, from rates the wallet already holds; RAIL and abc have none.
    let rates = TokenAnchorRateCache::new();
    rates.store_native_usd_rate(TEST_CHAIN, U256::from(3_000_000_000_u64), 18);
    rates.store_rate(TEST_CHAIN, TEST_WETH, U256::from(10).pow(U256::from(18)));
    rates.store_rate(TEST_CHAIN, TEST_USDC, U256::from(3_000_000_000_u64));
    let token = |address, symbol: &str, decimals, pool_balance| PoolToken {
        address,
        symbol: symbol.into(),
        decimals,
        pool_balance,
    };
    let tokens = [
        token(Address::repeat_byte(0x44), "RAIL", 18, test_weth(50_000)),
        token(TEST_USDC, "USDC", 6, U256::from(2_350_000_000_000_u64)),
        token(Address::repeat_byte(0x45), "abc", 18, test_weth(100)),
        token(TEST_WETH, "WETH", 18, test_weth(2_255_300)),
    ];
    let listed: Vec<String> = token_items(&tokens, TEST_CHAIN, &test_registry(), &rates)
        .iter()
        .map(|item| format!("{} {}", item.title(), item.detail))
        .collect();
    // Ignoring case puts abc before RAIL.
    assert_eq!(
        listed,
        [
            "WETH 22,553 · $67.7M",
            "USDC 2,350,000 · $2.35M",
            "abc 1",
            "RAIL 500"
        ]
    );
}

#[test]
fn usd_values_shorten_to_three_significant_digits() {
    let dollars = |whole: u64| U256::from(whole) * U256::from(1_000_000_u64);
    for (usd_micro, text) in [
        (U256::from(950_400_000_u64), "$950"),
        (U256::from(999_600_000_u64), "$1K"),
        (dollars(12_345), "$12.3K"),
        (dollars(2_350_000), "$2.35M"),
        (dollars(100_000_000), "$100M"),
        (dollars(1_200_000_000), "$1.2B"),
        // Rounding carries into the next suffix.
        (dollars(999_950), "$1M"),
    ] {
        assert_eq!(compact_usd(usd_micro), text, "{usd_micro}");
    }
}
