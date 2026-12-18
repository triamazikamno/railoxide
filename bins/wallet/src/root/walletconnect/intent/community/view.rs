//! The same attributed interpretation follows the wallet's facts in both dialogs.
use alloy::primitives::{Address, Bytes};
use gpui::{
    App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, img, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    IconName, Sizable, alert::Alert, button::ButtonVariants as _, collapsible::Collapsible, h_flex,
    pagination::Pagination, v_flex,
};
use gpui_kit::TestSupportExt as _;
use ui::{
    clipboard::clipboard_with_toast,
    controls::{
        AppNoticeTone, app_button_base, app_muted_text, app_notice, app_strong_text, app_text,
    },
    theme::{self, APP_MONO_FONT_FAMILY},
};

use super::super::{WalletConnectAmount, WalletConnectIntentAction as Action};
use super::{
    CALLDATA_PAGE_BYTES, Description, FieldValue, InferredCall, Interpretation, Kind, Source,
    TokenContract,
};
use crate::assets::WalletIconSource;
use crate::root::walletconnect::{ReviewAddress, review};
use crate::root::{app_panel, decoded_tag};

// Upper bounds for text added by the view, beyond the strings and hex pages
// charged by Presentation. The section includes the tag, the disclaimer, both
// notices, transfer warning and one tooltip (raw amount or chain and contract).
pub(super) const SECTION_TEXT_BYTES: usize = 256 + 128;
// Per child: ordinal, verb, chain and raw native fallback (192), plus up to
// three labeled 42-byte addresses or the target and disclosure controls (192).
pub(super) const CHILD_TEXT_BYTES: usize = 192 + 192;

pub(super) const EFFECTIVE_ALLOWANCE_LABEL: &str = "Allowance · Effectively unlimited";

impl Description {
    pub(in crate::root) fn render_section(&self, id: impl Into<ElementId>) -> impl IntoElement {
        let disclaimer = match self.source {
            Source::WalletSignature => {
                "RailOxide description. May be incomplete or incorrect. Actual settlement can differ from these signed terms."
            }
            Source::CommunitySignature if self.children.is_empty() => {
                "Community signature description. May be incomplete or incorrect."
            }
            Source::CommunitySignature => {
                "Community signature description. May be incomplete or incorrect. Nested calls and their risks are inferred."
            }
            Source::CommunityCall if self.children.is_empty() => {
                "Community description. May be incomplete or incorrect."
            }
            Source::CommunityCall => {
                "Community description. May be incomplete or incorrect. The wallet infers nested calls and their risks from it."
            }
        };
        app_panel(theme::SURFACE_ELEVATED, theme::BORDER_SUBTLE)
            .id(id)
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(review::heading(self.intent.clone()).flex_1().min_w_0())
                            .child(decoded_tag()),
                    )
                    .child(Disclaimer(disclaimer)),
            )
            .when(self.partial, |this| {
                this.child(
                    Alert::warning(
                        "partial",
                        if self.source == Source::CommunityCall {
                            "Partially decoded transaction. Some details are unknown."
                        } else {
                            "Partially decoded signature request. Some details are unknown."
                        },
                    )
                    .small(),
                )
            })
            .child(self.render_operations())
    }

    fn render_operations(&self) -> Div {
        let mut body = v_flex().w_full().min_w_0().gap_3();
        if self.field_failure.is_some() {
            body = body.child(app_muted_text(
                "Some fields could not be displayed. Inspect the raw request.",
            ));
        }
        // A visible calldata field names its call. Hidden fields (or a failed
        // group) still leave every operation in the original sequence.
        let hidden_call = |ix: usize| self.children[ix].render_call(ix, "Call");
        let mut next_call = 0;
        let mut group = None;
        for (ix, row) in self.fields.iter().enumerate() {
            let title = row.group.as_deref().filter(|title| Some(*title) != group);
            group = row.group.as_deref();
            body = body
                .children(title.map(|title| app_strong_text(title.to_owned()).whitespace_normal()));
            match &row.value {
                FieldValue::Text(text) => {
                    body = body.child(value_row(("field", ix), &row.label, text.clone()));
                }
                FieldValue::Address(value) => {
                    body = body.child(value.render(("field", ix), &row.label));
                }
                FieldValue::Token {
                    contract,
                    symbol,
                    icon,
                } => {
                    let line = asset_line(symbol, icon.as_ref(), false)
                        .flex_wrap()
                        .child(contract_copy(("field", ix), contract));
                    body = body.child(review::field(&row.label, line));
                }
                FieldValue::Amount {
                    display,
                    raw,
                    icon,
                    contract,
                } => {
                    let line = asset_line(display, icon.as_ref(), false)
                        .child(amount_copy(("field", ix), raw))
                        .when_some(contract.as_ref(), |line, token| {
                            line.flex_wrap()
                                .child(contract_copy(("contract", ix), token))
                        });
                    body = body.child(review::field(&row.label, line));
                }
                FieldValue::Child(position) => {
                    body = body
                        .children((next_call..*position).map(hidden_call))
                        .child(self.children[*position].render_call(*position, &row.label));
                    next_call = position + 1;
                }
            }
        }
        body.children((next_call..self.children.len()).map(hidden_call))
    }
}

// A notice, so the caveat does not read as one more field label.
#[derive(IntoElement)]
struct Disclaimer(&'static str);

impl RenderOnce for Disclaimer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        app_notice(AppNoticeTone::Info, self.0, cx)
            .id("community-disclaimer")
            .test_support()
    }
}

impl InferredCall {
    fn render_call(&self, ix: usize, label: &str) -> impl IntoElement {
        let call = &self.call;
        let details = v_flex().min_w_0().gap_2();
        let (title, details) = match &self.interpretation {
            Interpretation::Community(nested) => (
                nested.intent.as_str(),
                details
                    .child(address_row("Target", call.to))
                    .child(nested.render_operations()),
            ),
            Interpretation::Opaque(reason) => opaque_call(details, call, *reason),
            Interpretation::BuiltIn {
                kind,
                token_amount,
                token_icon,
                token_contract,
                allowance_owner,
                warnings,
            } => {
                let (action, parties) = built_in_parties(kind, call.to, token_contract.is_some());
                let mut details = details.child(parties);
                if let Some(amount) = token_amount.as_deref() {
                    let label = match amount {
                        WalletConnectAmount::EffectivelyUnlimited { .. } => {
                            EFFECTIVE_ALLOWANCE_LABEL
                        }
                        _ if allowance_owner.is_some() => "Allowance",
                        _ => "Amount",
                    };
                    details = details.child(token_amount_row(
                        label,
                        amount,
                        token_icon.as_ref(),
                        token_contract.as_ref(),
                    ));
                }
                details = details
                    .children(allowance_owner.map(app_strong_text))
                    .children(warnings.iter().enumerate().map(|(ix, warning)| {
                        Alert::warning(("warning", ix), warning.clone()).small()
                    }));
                (action.verb(), details)
            }
        };
        let mode = if self.delegate {
            "Delegate call · "
        } else {
            ""
        };
        // The position in immutable calldata identifies even identical siblings.
        v_flex()
            .id(("inferred-call", ix))
            .min_w_0()
            .mt_2()
            .pl_3()
            .border_l_2()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .gap_1()
            .child(
                app_strong_text(format!("{label} {} · {mode}{title}", ix + 1)).whitespace_normal(),
            )
            .child(self.render_native_value())
            .child(details)
    }

    fn render_native_value(&self) -> Div {
        let call = &self.call;
        if self.delegate {
            return h_flex().min_w_0().child(
                Alert::warning("delegate-authority", format!(
                    "Inferred · Chain {} · The target’s code runs with the calling contract’s authority and can change its storage. The value field is ignored.",
                    call.chain_id
                )).small(),
            );
        }
        let value = self.native_display.clone().unwrap_or_else(|| {
            call.value
                .map_or_else(|| "Unknown".to_owned(), |v| format!("{v} raw native units"))
        });
        h_flex()
            .min_w_0()
            .gap_1()
            .child(
                app_muted_text(format!(
                    "Inferred · Chain {} · Native value {value}",
                    call.chain_id
                ))
                .min_w_0()
                .whitespace_normal(),
            )
            .when_some(call.value.filter(|raw| !raw.is_zero()), |this, raw| {
                this.child(amount_copy("native-amount", raw))
            })
    }
}

fn opaque_call(
    details: Div,
    call: &erc7730::Call,
    reason: erc7730::Failure,
) -> (&'static str, Div) {
    let (title, selector_label) = match reason {
        erc7730::Failure::ReplaceableCalldata => {
            ("Template can change at settlement", "Template selector")
        }
        _ => ("Undecoded", "Selector"),
    };
    let details = details
        .child(address_row("Target", call.to))
        .when_some(call.selector(), |this, selector| {
            this.child(value_row("selector", selector_label, selector.to_string()))
        })
        .child(CallData(call.data.clone()));
    (title, details)
}

fn built_in_parties(kind: &Kind, target: Option<Address>, token_identified: bool) -> (Action, Div) {
    let parties = v_flex().min_w_0().gap_2();
    // Known contracts are already inspectable alongside the amount.
    let target_row = |label| (!token_identified).then(|| address_row(label, target));
    match kind {
        Kind::NativeTransfer => (
            Action::NativeTransfer,
            parties.child(address_row("Recipient", target)),
        ),
        Kind::Erc20Transfer { recipient, .. } => (
            Action::TokenTransfer,
            parties
                .children(target_row("Token"))
                .child(address_row("Recipient", Some(*recipient))),
        ),
        Kind::Erc20TransferFrom { from, to, .. } => (
            Action::TransferFrom,
            parties
                .children(target_row("Token"))
                .child(address_row("Source", Some(*from)))
                .child(address_row("Recipient", Some(*to))),
        ),
        Kind::Erc20Approve { spender, .. } => (
            Action::Approve,
            parties
                .children(target_row("Token"))
                .child(address_row("Spender", Some(*spender))),
        ),
        Kind::WrappedDeposit => (Action::Wrap, parties.children(target_row("Contract"))),
        Kind::WrappedWithdraw { .. } => (Action::Unwrap, parties.children(target_row("Contract"))),
        Kind::ContractCall { .. } | Kind::ContractCreation => unreachable!("not a built-in"),
    }
}

fn address_row(label: &'static str, address: Option<Address>) -> Div {
    match address {
        Some(address) => ReviewAddress::full(address).render(label, label),
        None => review::field(label, app_muted_text("Unknown")),
    }
}

fn token_amount_row(
    label: &str,
    amount: &WalletConnectAmount,
    icon: Option<&WalletIconSource>,
    contract: Option<&TokenContract>,
) -> Div {
    match amount {
        WalletConnectAmount::EffectivelyUnlimited {
            raw, cap: display, ..
        }
        | WalletConnectAmount::KnownToken { raw, display, .. }
        | WalletConnectAmount::RawToken { raw, display, .. }
        | WalletConnectAmount::Unlimited { raw, display, .. } => {
            let unlimited = amount.allowance_warning().is_some();
            let line = asset_line(display, icon, unlimited)
                .child(amount_copy("amount", raw))
                .when_some(contract, |line, token| {
                    line.flex_wrap().child(contract_copy("contract", token))
                });
            review::field(label, line)
        }
        WalletConnectAmount::Native { .. } | WalletConnectAmount::None => {
            unreachable!("token amount")
        }
    }
}

fn asset_line(display: &str, icon: Option<&WalletIconSource>, unlimited: bool) -> Div {
    review::value_line()
        .when_some(icon, |line, path| {
            line.child(img(path.clone()).size(px(18.)).rounded_full().flex_none())
        })
        .child(review::amount(display.to_owned(), unlimited))
}

fn contract_copy(id: impl Into<ElementId>, token: &TokenContract) -> impl IntoElement {
    let address = token.address.to_checksum(None);
    let copy = clipboard_with_toast(id, address.clone())
        .label(token.label.clone())
        .accessibility_label("Copy token contract address")
        .tooltip(format!(
            "Copy token contract · Chain {}\n{address}",
            token.chain_id
        ));
    h_flex().ml_auto().flex_none().child(copy)
}

fn amount_copy(id: impl Into<ElementId>, raw: impl std::fmt::Display) -> impl IntoElement {
    let raw = raw.to_string();
    clipboard_with_toast(id, raw.clone())
        .accessibility_label("Copy raw amount")
        .tooltip(format!("Copy raw amount · {raw}"))
}

fn value_row(id: impl Into<ElementId>, label: &str, value: String) -> Div {
    let value = SharedString::from(value);
    review::field(
        label,
        review::value_line()
            .child(app_strong_text(value.clone()).min_w_0().whitespace_normal())
            .child(clipboard_with_toast(id, value).tooltip("Copy value")),
    )
}

#[derive(IntoElement)]
struct CallData(Bytes);

impl RenderOnce for CallData {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("calldata-page", cx, |_, _| None::<usize>);
        let page = *state.read(cx);
        let toggle_state = state.clone();
        let toggle = app_button_base("toggle-calldata")
            .text()
            .small()
            .compact()
            .icon(if page.is_some() {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .label(format!("Calldata ({} bytes)", self.0.len()))
            .on_click(move |_, _, cx| {
                toggle_state.update(cx, |page, cx| {
                    *page = page.is_none().then_some(1);
                    cx.notify();
                });
            });
        Collapsible::new()
            .open(page.is_some())
            .w_full()
            .child(h_flex().child(toggle))
            .when_some(page, |this, page| {
                this.content(self.render_page(page, state))
            })
    }
}

impl CallData {
    fn render_page(self, page: usize, state: gpui::Entity<Option<usize>>) -> Div {
        let pages = self.0.len().div_ceil(CALLDATA_PAGE_BYTES).max(1);
        let page = page.min(pages);
        let start = (page - 1) * CALLDATA_PAGE_BYTES;
        let end = (start + CALLDATA_PAGE_BYTES).min(self.0.len());
        let hex = alloy::hex::encode_prefixed(&self.0[start..end]);
        let copy = clipboard_with_toast("copy-calldata", "")
            .value_fn(move |_, _| alloy::hex::encode_prefixed(&self.0).into())
            .accessibility_label("Copy all calldata")
            .tooltip("Copy all calldata");
        v_flex()
            .w_full()
            .gap_1()
            .when(pages > 1, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Pagination::new("calldata-pages")
                                .compact()
                                .small()
                                .p_0()
                                .current_page(page)
                                .total_pages(pages)
                                .on_click(move |page, _, cx| {
                                    state.update(cx, |selected, cx| {
                                        *selected = Some(*page);
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(app_muted_text(format!("Bytes {}–{end}", start + 1))),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .child(
                        app_text(hex)
                            .font_family(APP_MONO_FONT_FAMILY)
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal(),
                    )
                    .child(copy),
            )
    }
}
