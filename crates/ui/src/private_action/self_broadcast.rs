//! Self-broadcast presentation. Wallet owners supply choices, formatted costs and commands.
use super::{
    APP_MONO_FONT_FAMILY, APP_TEXT_LINE_HEIGHT, App, ButtonGroup, ButtonVariants, Disableable, Div,
    ElementId, IntoElement, ParentElement, SharedString, Sizable, Styled, Window, app_muted_text,
    app_segment_button, app_strong_text, div, relative, rems, rgb, theme,
};
use gpui::{InteractiveElement as _, StatefulInteractiveElement as _, prelude::FluentBuilder as _};
use gpui_component::{Icon, IconName, alert::Alert, collapsible::Collapsible, popover::Popover};
use serde::{Deserialize, Serialize};

pub const PUBLIC_FUNDING_DISCLOSURE: &str = "Self-broadcast links the selected gas payer, RPC metadata, and transaction timing to this action.";
pub const SPONSORSHIP_LABEL: &str = "Block builder sponsorship";
pub const SPONSORSHIP_HELP: &str = "Block builder sponsorship allows self-broadcast from an empty or underfunded Public account. A participating block builder funds the account for gas and is atomically reimbursed, with the selected incentive, by a private WETH unshield.";
pub const SPONSORSHIP_DISCLOSURE: &str = "The relay can see the submitted bundle. The builder payment is public, and the transaction links the selected Public signer to this action. Unused builder funding remains on the signer as public ETH.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeliveryChoice {
    Broadcaster,
    SelfBroadcast,
    ExternalWallet,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FundingChoice {
    PublicBalance,
    Sponsorship,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IncentiveChoice {
    Economy,
    Standard,
    Priority,
    Custom,
}

#[derive(Clone, Copy)]
pub enum SettingsEvent {
    Funding(FundingChoice),
    Incentive(IncentiveChoice),
    RandomSigner,
}

pub struct Settings {
    pub funding: FundingChoice,
    pub show_sponsorship: bool,
    pub sponsorship_unavailable: Option<String>,
    pub no_signers: bool,
    pub all_wallets: bool,
    /// A muted note under the signer picker, such as why some accounts aren't offered.
    pub signer_note: Option<String>,
    pub signer_error: Option<String>,
    /// The selected signer's balance as the picker's list shows it, on the label row while
    /// funding is Public balance.
    pub signer_balance: Option<String>,
    pub random_enabled: bool,
    pub disabled: bool,
    /// Shows the sponsorship privacy warning; set only while sponsored. The desktop lists it as
    /// privacy factors instead.
    pub sponsorship_disclosure: bool,
}

#[must_use]
pub fn delivery_selector(
    id: impl Into<ElementId>,
    selected: DeliveryChoice,
    self_broadcast_available: bool,
    show_external: bool,
    public_privacy_help: bool,
    disabled: bool,
    on_change: impl Fn(DeliveryChoice, &mut Window, &mut App) + 'static,
) -> Div {
    let choices = [
        (
            DeliveryChoice::Broadcaster,
            "broadcaster",
            "Public broadcaster",
        ),
        (DeliveryChoice::SelfBroadcast, "self", "Self-broadcast"),
        (
            DeliveryChoice::ExternalWallet,
            "external",
            "External wallet",
        ),
    ];
    div().child(
        ButtonGroup::new(id)
            .outline()
            .compact()
            .w_full()
            .children(
                choices
                    .into_iter()
                    .filter(|(choice, _, _)| {
                        show_external || *choice != DeliveryChoice::ExternalWallet
                    })
                    .map(|(choice, id, label)| {
                        app_segment_button(
                            id,
                            label,
                            choice == selected,
                            disabled
                                || (choice == DeliveryChoice::SelfBroadcast
                                    && !self_broadcast_available),
                            (choice == DeliveryChoice::SelfBroadcast && public_privacy_help).then(
                                || {
                                    help("self-privacy", PUBLIC_FUNDING_DISCLOSURE)
                                        .into_any_element()
                                },
                            ),
                        )
                        .flex_1()
                        .min_w_0()
                    }),
            )
            .on_click(move |selected, window, cx| {
                if let Some(index) = selected.first() {
                    on_change(choices[*index].0, window, cx);
                }
            }),
    )
}

fn help(id: &'static str, message: &'static str) -> impl IntoElement {
    let button = crate::controls::app_button_base("info")
        .ghost()
        .small()
        .compact()
        .icon(Icon::new(IconName::Info))
        .accessibility_label(message);
    div().id(id).child(button).tooltip(move |window, cx| {
        let width =
            (window.viewport_size().width - window.rem_size() * 3.0).min(window.rem_size() * 20.0);
        gpui_component::tooltip::Tooltip::element(move |_, _| {
            div()
                .max_w(width)
                .whitespace_normal()
                .line_height(relative(APP_TEXT_LINE_HEIGHT))
                .child(message)
        })
        .build(window, cx)
    })
}

fn settings_row(label: &'static str, control: impl IntoElement) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(app_muted_text(label))
        .child(div().min_w_0().max_w_full().child(control))
}

#[must_use]
pub fn signer_select<D>(
    state: &gpui::Entity<gpui_component::select::SelectState<D>>,
    sponsored: bool,
    missing: bool,
    error: bool,
    disabled: bool,
) -> Div
where
    D: gpui_component::select::SelectDelegate + 'static,
    <D::Item as gpui_component::select::SelectItem>::Value: PartialEq + Clone,
{
    div()
        .w_full()
        .min_w_0()
        .debug_selector(|| "self-broadcast-signer-select".into())
        .child(
            gpui_component::select::Select::new(state)
                .w_full()
                .placeholder(if missing {
                    if sponsored {
                        "Transaction signer required"
                    } else {
                        "Gas payer required"
                    }
                } else {
                    "Please select"
                })
                .menu_width(rems(27.0))
                .when(missing || error, |this| {
                    this.border_color(rgb(theme::DANGER))
                })
                .disabled(disabled),
        )
}

/// The `Gas funding` field, where the chain offers sponsorship, and the signer picker field, each
/// with its label above the control, then the messages about them. The fields share a row where
/// both fit and stack where they don't.
#[must_use]
pub fn settings(
    id: impl Into<ElementId>,
    settings: Settings,
    signer: impl IntoElement,
    on_change: impl Fn(SettingsEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let on_change = std::rc::Rc::new(on_change);
    let funding = on_change.clone();
    let sponsored = settings.funding == FundingChoice::Sponsorship;
    let random_label = if sponsored {
        "Choose random transaction signer"
    } else {
        "Choose random gas payer"
    };
    let disabled = settings.disabled;
    let signer_balance = settings.signer_balance.filter(|_| !sponsored);
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .id(id)
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap_3()
                // The bases decide when the fields stack. Alone on a line, a field still shrinks
                // to fit.
                .when(settings.show_sponsorship, |this| {
                    this.child(
                        div()
                            .flex_grow_1()
                            // Shows both segments' labels whole.
                            .flex_basis(rems(17.))
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(app_muted_text("Gas funding"))
                            .child(funding_choice(
                                sponsored,
                                disabled,
                                settings.sponsorship_unavailable.is_some(),
                                move |choice, window, cx| {
                                    funding(SettingsEvent::Funding(choice), window, cx);
                                },
                            )),
                    )
                })
                .child(
                    div()
                        .flex_grow(100.)
                        .flex_basis(rems(15.))
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    app_muted_text(match (sponsored, settings.all_wallets) {
                                        (true, true) => "Transaction signer · All wallets",
                                        (true, false) => "Transaction signer",
                                        (false, true) => "Gas payer · All wallets",
                                        (false, false) => "Gas payer",
                                    })
                                    .flex_none(),
                                )
                                .children(signer_balance.map(|balance| {
                                    app_muted_text(balance)
                                        .min_w_0()
                                        .truncate()
                                        .font_family(APP_MONO_FONT_FAMILY)
                                        .debug_selector(|| "self-broadcast-signer-balance".into())
                                })),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().min_w_0().flex_1().child(signer))
                                .child(
                                    crate::controls::app_button_base("random-signer")
                                        .outline()
                                        .compact()
                                        .icon(Icon::empty().path("railgun/icons/dices.svg"))
                                        .accessibility_label(random_label)
                                        .tooltip(random_label)
                                        .disabled(disabled || !settings.random_enabled)
                                        .on_click(move |_, window, cx| {
                                            on_change(SettingsEvent::RandomSigner, window, cx);
                                        }),
                                ),
                        ),
                ),
        )
        .when_some(settings.sponsorship_unavailable, |this, reason| {
            this.child(app_muted_text(reason).whitespace_normal())
        })
        .when_some(settings.signer_note, |this, note| {
            this.child(app_muted_text(note).whitespace_normal())
        })
        .when(settings.no_signers, |this| {
            this.child(
                app_muted_text(if sponsored {
                    "No active Public accounts are available as transaction signers."
                } else {
                    "No active Public accounts are available for self-broadcast gas payment."
                })
                .whitespace_normal(),
            )
        })
        .when_some(settings.signer_error, |this, error| {
            this.child(Alert::warning("signer-error", error).small())
        })
        .when(settings.sponsorship_disclosure, |this| {
            this.child(Alert::warning("sponsorship-privacy", SPONSORSHIP_DISCLOSURE).small())
        })
}

/// `Public balance` or `Sponsorship`, each with its info control.
fn funding_choice(
    sponsored: bool,
    disabled: bool,
    sponsorship_unavailable: bool,
    on_change: impl Fn(FundingChoice, &mut Window, &mut App) + 'static,
) -> ButtonGroup {
    ButtonGroup::new("funding")
        .outline()
        .compact()
        .w_full()
        .children(vec![
            app_segment_button(
                "public",
                "Public balance",
                !sponsored,
                disabled,
                Some(help("public-privacy", PUBLIC_FUNDING_DISCLOSURE).into_any_element()),
            )
            .flex_1()
            .min_w_0(),
            app_segment_button(
                "sponsored",
                "Sponsorship",
                sponsored,
                disabled || sponsorship_unavailable,
                Some(help("sponsorship-help", SPONSORSHIP_HELP).into_any_element()),
            )
            .flex_1()
            .min_w_0(),
        ])
        .on_click(move |selected, window, cx| {
            if let Some(index) = selected.first() {
                on_change(
                    if *index == 0 {
                        FundingChoice::PublicBalance
                    } else {
                        FundingChoice::Sponsorship
                    },
                    window,
                    cx,
                );
            }
        })
}

const INCENTIVES: [(IncentiveChoice, &str, &str); 4] = [
    (IncentiveChoice::Economy, "economy", "Economy 1%"),
    (IncentiveChoice::Standard, "standard", "Standard 5%"),
    (IncentiveChoice::Priority, "priority", "Priority 15%"),
    (IncentiveChoice::Custom, "custom", "Custom"),
];

/// The builder incentive presets, then `custom_input` while Custom is selected, then `error`.
/// Choosing a preset emits [`SettingsEvent::Incentive`].
#[must_use]
pub fn incentive_controls(
    selected: IncentiveChoice,
    custom_input: impl IntoElement,
    error: Option<String>,
    disabled: bool,
    on_change: impl Fn(SettingsEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(settings_row(
            "Builder incentive",
            ButtonGroup::new("incentive")
                .outline()
                .compact()
                .children(INCENTIVES.into_iter().map(|(choice, id, label)| {
                    // The four full labels don't fit the extension's popover, so a preset's
                    // segment shows its percent alone and keeps the tier in its accessible name.
                    let percent = label.rsplit_once(' ').map_or(label, |(_, percent)| percent);
                    app_segment_button(id, percent, choice == selected, disabled, None)
                        .accessibility_label(label)
                }))
                .on_click(move |selected, window, cx| {
                    if let Some(index) = selected.first() {
                        on_change(SettingsEvent::Incentive(INCENTIVES[*index].0), window, cx);
                    }
                }),
        ))
        .when(selected == IncentiveChoice::Custom, |this| {
            this.child(settings_row("Custom incentive (1-100%)", custom_input))
        })
        .when_some(error, |this, error| {
            this.child(app_muted_text(error).whitespace_normal())
        })
}

/// What the gas price button names.
pub struct GasPrice {
    pub custom: bool,
    /// The max fee in gwei, `None` without a quote or a valid custom value.
    pub max_fee: Option<String>,
    /// While sponsored, the selected incentive and, for a valid custom one, its percent.
    pub incentive: Option<(IncentiveChoice, Option<u8>)>,
    pub disabled: bool,
}

/// A gwei amount for the button's label: two decimals from 1 gwei and three below it, without
/// trailing zeros. Text that isn't a number is returned as it is.
fn short_gwei(gwei: &str) -> String {
    let Ok(value) = gwei.parse::<f64>() else {
        return gwei.to_owned();
    };
    let text = if value >= 1.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.3}")
    };
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "0" && value > 0.0 {
        return "< 0.001".to_owned();
    }
    text.to_owned()
}

/// The fee card's button, which names the gas price setting, or the builder incentive and the gas
/// price mode under sponsorship, and opens `content` in a popover toward the card. The popover
/// still opens while the button is disabled, so hosts build `content` disabled then.
#[must_use]
pub fn gas_price_button(
    id: impl Into<ElementId>,
    gas_price: GasPrice,
    content: impl Fn(&mut Window, &mut App) -> gpui::AnyElement + 'static,
) -> Popover {
    use gpui_component::Selectable as _;
    let mode = if gas_price.custom { "Custom" } else { "Auto" };
    let (name, label) = if let Some((choice, percent)) = gas_price.incentive {
        let incentive = match (choice, percent) {
            (IncentiveChoice::Custom, Some(percent)) => format!("Custom {percent}%"),
            _ => INCENTIVES
                .iter()
                .find(|(preset, _, _)| *preset == choice)
                .map_or("", |(_, _, label)| *label)
                .to_owned(),
        };
        (
            "Gas price and builder incentive",
            format!("{incentive} · {mode}"),
        )
    } else {
        (
            "Gas price",
            gas_price.max_fee.map_or_else(
                || mode.to_owned(),
                |fee| format!("{mode} · {} gwei", short_gwei(&fee)),
            ),
        )
    };
    Popover::new(id)
        // The button sits at the card's trailing edge, so the popover opens toward the card.
        .anchor(gpui::Anchor::TopRight)
        .trigger(
            crate::controls::app_button("gas-price", label.clone())
                .outline()
                .small()
                .icon(Icon::empty().path("ui/icons/pencil.svg"))
                .selected(gas_price.custom)
                .disabled(gas_price.disabled)
                .accessibility_label(format!("{name}: {label}")),
        )
        .content(move |_, window, cx| {
            use gpui_component::scroll::ScrollableElement as _;
            let viewport = window.viewport_size();
            let insets = gpui_component::window_paddings(window);
            let margin = window.rem_size() * 3.0;
            div()
                .w(rems(24.))
                .max_w(viewport.width - margin)
                // The popover is moved, not shrunk, to fit the window, so a short window scrolls
                // the controls. The scrollbar variant also brings a focused field into view.
                .max_h((viewport.height - insets.top - insets.bottom - margin).max(gpui::px(1.)))
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
                .overflow_y_scrollbar()
                .child(content(window, cx))
        })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum FeeDisplay {
    PublicBalance {
        expected_gas_cost: String,
        maximum_gas_cost: Option<String>,
        protocol_fee: Option<String>,
    },
    PublicBalanceError,
    Ready {
        expected_sponsorship_cost: String,
        gas_cost: String,
        builder_premium: String,
        primary_unshield_protocol_fee: Option<String>,
        expected_excess_deposit: String,
        maximum_spend: String,
        show_excess_deposit_breakdown: bool,
    },
    Error(String),
}

/// The colour of the fee card's message.
#[derive(Clone, Copy)]
pub enum MessageTone {
    Danger,
    Warning,
}

/// The fee card: its title with `header` on the title's line, then `message`, then `display`'s
/// rows. Without `display` and `message` it is the title line alone.
#[must_use]
pub fn estimated_fees(
    id: impl Into<ElementId>,
    display: Option<&FeeDisplay>,
    header: impl IntoElement,
    message: Option<(String, MessageTone)>,
    protocol_fee_label: String,
    open: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Div {
    let header = header.into_any_element();
    let message = message.map(|(message, tone)| {
        app_muted_text(message)
            .whitespace_normal()
            .text_color(rgb(match tone {
                MessageTone::Danger => theme::DANGER,
                MessageTone::Warning => theme::WARNING,
            }))
    });
    if let Some(FeeDisplay::PublicBalance {
        expected_gas_cost,
        maximum_gas_cost,
        protocol_fee,
    }) = display
    {
        return crate::fees::gas_fee_rows(
            crate::fees::fees_card(Some(header)).children(message),
            None,
            expected_gas_cost.clone(),
            maximum_gas_cost.clone(),
            protocol_fee.clone().map(|fee| (protocol_fee_label, fee)),
            APP_MONO_FONT_FAMILY,
        );
    }
    let card = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .p_2p5()
        .rounded_md()
        .bg(rgb(theme::SURFACE_ELEVATED))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(crate::fees::fees_header(Some(header)))
        .children(message);
    let Some(display) = display else {
        return card;
    };
    match display {
        FeeDisplay::Ready { expected_sponsorship_cost, gas_cost, builder_premium,
            primary_unshield_protocol_fee, expected_excess_deposit, maximum_spend,
            show_excess_deposit_breakdown,
        } => card.child(
            Collapsible::new().open(open).w_full().min_w_0()
                .child(crate::controls::app_button_base(id)
                    .ghost().w_full().min_w_0().h_auto().min_h_8().px_0().py_1()
                    .accessibility_label("Expected transaction cost")
                    .child(div().w_full().min_w_0().flex().items_center().gap_3()
                        .child(div().min_w_0().whitespace_normal().child("Expected transaction cost"))
                        .child(app_strong_text(expected_sponsorship_cost.clone())
                            .flex_1().min_w_0().whitespace_normal().text_right()
                            .font_family(APP_MONO_FONT_FAMILY))
                        .child(Icon::new(if open { IconName::ChevronUp } else { IconName::ChevronDown })
                            .xsmall().flex_none().text_color(rgb(theme::TEXT_MUTED))))
                    .on_click(move |_, window, cx| on_toggle(!open, window, cx)))
                .content(div().min_w_0().flex().flex_col().gap_1().px_2().py_2()
                    .border_t_1().border_color(rgb(theme::BORDER))
                    .child(cost_row("Expected network gas", gas_cost.clone()))
                    .child(cost_row("Builder premium", builder_premium.clone()))
                    .when(*show_excess_deposit_breakdown, |this| this
                        .child(div().my_1().border_t_1().border_color(rgb(theme::BORDER)))
                        .child(cost_row("Unshielded up front", maximum_spend.clone()))
                        .child(cost_row("Excess deposited to signer", expected_excess_deposit.clone()))
                        .child(app_muted_text("Unused builder funding remains on the signer as public ETH.")
                            .min_w_0().whitespace_normal()))))
            .when_some(primary_unshield_protocol_fee.clone(), |this, fee| this
                .child(cost_row(protocol_fee_label, fee))),
        FeeDisplay::PublicBalanceError => card.child(Alert::error(id,
            "Fee estimate is unavailable for the current inputs.").small()),
        FeeDisplay::Error(message) => card.child(Alert::error(id, message.clone()).small()),
        FeeDisplay::PublicBalance { .. } => card,
    }
}

fn cost_row(label: impl Into<SharedString>, value: String) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap_2()
        .text_size(rems(0.875))
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .child(app_muted_text(label).min_w_0().whitespace_normal())
        .child(
            app_strong_text(value)
                .min_w_0()
                .whitespace_normal()
                .text_right()
                .font_family(APP_MONO_FONT_FAMILY),
        )
}

#[must_use]
pub fn signer_trigger_row(label: String, address_label: String) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1()
        .child(div().min_w_0().truncate().child(label))
        .child(app_muted_text(address_label).text_size(rems(0.875)))
}

#[must_use]
pub fn signer_menu_row(label: String, address_label: String, balance_label: String) -> Div {
    signer_menu_row_with_action(label, address_label, balance_label, None)
}

/// A signer row whose `action` follows its balance at the trailing edge.
#[must_use]
pub fn signer_menu_row_with_action(
    label: String,
    address_label: String,
    balance_label: String,
    action: Option<gpui::AnyElement>,
) -> Div {
    div()
        .w_full()
        .py_1()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap_1()
                .child(app_strong_text(label.clone()).min_w_0().truncate())
                .child(app_muted_text(address_label)),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    app_muted_text(balance_label)
                        .debug_selector(move || format!("gas-payer-balance-{label}"))
                        .flex_none()
                        .text_right(),
                )
                .children(action),
        )
}

#[cfg(test)]
mod tests {
    use super::short_gwei;

    #[test]
    fn short_gwei_rounds_for_the_button_label() {
        assert_eq!(short_gwei("0.103451791"), "0.103");
        assert_eq!(short_gwei("12.3456"), "12.35");
        assert_eq!(short_gwei("2"), "2");
        assert_eq!(short_gwei("0.0000001"), "< 0.001");
        assert_eq!(short_gwei("abc"), "abc");
    }
}
