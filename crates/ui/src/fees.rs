use gpui::{
    AnyElement, Div, ParentElement, SharedString, Styled, div, prelude::FluentBuilder as _, px, rgb,
};

use crate::{
    controls::{app_muted_text, app_strong_text},
    theme,
};

/// Shared fee presentation; callers own estimation, currency formatting, and row visibility.
#[must_use]
pub fn estimated_fees(
    gas_limit: Option<String>,
    expected_gas_cost: String,
    maximum_gas_cost: Option<String>,
    protocol_fee: Option<(String, String)>,
    mono_font: impl Into<SharedString>,
) -> Div {
    gas_fee_rows(
        fees_card(None),
        gas_limit,
        expected_gas_cost,
        maximum_gas_cost,
        protocol_fee,
        mono_font,
    )
}

/// The rows of [`estimated_fees`] under `card`.
pub(crate) fn gas_fee_rows(
    card: Div,
    gas_limit: Option<String>,
    expected_gas_cost: String,
    maximum_gas_cost: Option<String>,
    protocol_fee: Option<(String, String)>,
    mono_font: impl Into<SharedString>,
) -> Div {
    let mono_font = mono_font.into();
    card.when_some(gas_limit, |this, limit| {
        this.child(fee_row("Gas limit", limit, false, &mono_font))
    })
    .child(fee_row(
        "Expected gas cost",
        expected_gas_cost,
        false,
        &mono_font,
    ))
    .when_some(maximum_gas_cost, |this, maximum| {
        this.child(fee_row("Maximum gas cost", maximum, true, &mono_font))
    })
    .when_some(protocol_fee, |this, (label, value)| {
        this.child(fee_row(label, value, false, &mono_font))
    })
}

/// [`estimated_fees`] for a network that charges fees rather than gas, such as Tron.
#[must_use]
pub fn estimated_network_fees(
    expected_fee: String,
    maximum_fee: Option<String>,
    mono_font: impl Into<SharedString>,
) -> Div {
    let mono_font = mono_font.into();
    fees_card(None)
        .child(fee_row("Expected fee", expected_fee, false, &mono_font))
        .when_some(maximum_fee, |this, maximum| {
            this.child(fee_row("Maximum fee", maximum, true, &mono_font))
        })
}

/// The card and its `Estimated fees` title, with `trailing` on the title's line. It wraps under
/// the title when narrow.
pub(crate) fn fees_card(trailing: Option<AnyElement>) -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap_2()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::SURFACE_ELEVATED))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(fees_header(trailing))
}

/// The `Estimated fees` title, with `trailing` at the end of its line or under it when narrow.
pub(crate) fn fees_header(trailing: Option<AnyElement>) -> Div {
    div()
        .min_w(px(0.0))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(app_strong_text("Estimated fees"))
        .children(trailing)
}

fn fee_row(
    label: impl Into<SharedString>,
    value: String,
    muted: bool,
    mono_font: &SharedString,
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(app_muted_text(label).flex_none())
        .child(
            (if muted {
                app_muted_text(value)
            } else {
                app_strong_text(value)
            })
            .min_w(px(0.0))
            .text_size(px(13.0))
            .font_family(mono_font.clone())
            .whitespace_normal(),
        )
}
