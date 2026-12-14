//! Shared field layout for the wallet's transaction facts and attributed descriptions.
use alloy::primitives::Address;
use gpui::{
    Div, ElementId, FontWeight, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{h_flex, v_flex};
use ui::{
    clipboard::clipboard_with_toast,
    controls::{app_muted_text, app_strong_text},
    theme::{self, APP_MONO_FONT_FAMILY},
};

pub(super) fn heading(text: impl Into<SharedString>) -> Div {
    app_strong_text(text).text_size(px(18.)).whitespace_normal()
}

pub(super) fn field(label: &str, value: Div) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(
            app_muted_text(label.to_owned())
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_normal(),
        )
        .child(value)
}

pub(super) fn value_line() -> Div {
    h_flex().w_full().min_w_0().gap_2()
}

pub(super) fn amount(text: String, unlimited: bool) -> Div {
    app_strong_text(text)
        .min_w_0()
        .whitespace_normal()
        .when(unlimited, |this| this.text_color(rgb(theme::DANGER)))
}

#[derive(Clone)]
pub(in crate::root) enum ReviewField {
    Address(ReviewAddress),
    NativeValue(String),
}

impl ReviewField {
    pub(in crate::root) fn value(&self) -> String {
        match self {
            Self::Address(address) => address.address.to_checksum(None),
            Self::NativeValue(text) => text.clone(),
        }
    }

    pub(in crate::root) fn render(&self, id: impl Into<ElementId>, label: &str) -> Div {
        match self {
            Self::Address(address) => address.render(id, label),
            Self::NativeValue(text) => field(label, amount(text.clone(), false)),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct ReviewAddress {
    pub(super) address: Address,
    pub(super) display: String,
    pub(super) badge: Option<String>,
}

impl ReviewAddress {
    pub(super) fn full(address: Address) -> Self {
        Self {
            address,
            display: address.to_checksum(None),
            badge: None,
        }
    }

    pub(super) fn compact(address: Address, badge: Option<String>) -> Self {
        Self {
            address,
            display: super::intent::walletconnect_checksummed_address_label(&address),
            badge,
        }
    }

    pub(super) fn render(&self, id: impl Into<ElementId>, label: &str) -> Div {
        field(
            label,
            value_line()
                .when(self.badge.is_some(), Styled::flex_wrap)
                .child(
                    app_strong_text(self.display.clone())
                        .font_family(APP_MONO_FONT_FAMILY)
                        .min_w_0()
                        .whitespace_normal(),
                )
                .when_some(self.badge.as_deref(), |line, badge| {
                    line.child(badge_chip(badge))
                })
                .child(
                    clipboard_with_toast(id, self.address.to_checksum(None))
                        .accessibility_label("Copy address")
                        .tooltip("Copy address"),
                ),
        )
    }
}

fn badge_chip(label: &str) -> Div {
    div()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .bg(rgb(theme::SURFACE_HOVER_SUBTLE))
        .px(px(5.0))
        .py(px(2.0))
        .text_size(px(11.0))
        .text_color(rgb(theme::TEXT_MUTED))
        .whitespace_normal()
        .child(SharedString::from(label.to_owned()))
}
