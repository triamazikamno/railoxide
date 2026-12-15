use super::*;
use ui::controls::{amount_max_button, app_segment_button};
use ui::fees::estimated_fees;

pub(in crate::root) fn public_action_form(
    content_width: Pixels,
    submit_disabled: bool,
    on_submit: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    div().w(content_width).flex().flex_col().gap_3().on_action(
        move |_: &gpui_component::dialog::Confirm, window, cx| {
            // Only inputs submit; Enter on a focused control, such as the
            // Mimic Railway checkbox, belongs to that control.
            if !window.has_focused_input(cx) {
                cx.propagate();
                return;
            }
            cx.stop_propagation();
            if !submit_disabled {
                on_submit(window, cx);
            }
        },
    )
}

const MIMIC_RAILWAY_TITLE: &str = "Mimic Railway";
const MIMIC_RAILWAY_INTRO: &str = "Signs this shield with the fee, gas and approval policy Railway v5.26.1 uses for a single-asset shield. The shield transaction itself is the same one Railoxide sends.";
const MIMIC_RAILWAY_POLICY_GAS: &str = "Gas limits of 120% of the estimate";
const MIMIC_RAILWAY_POLICY_FEE: &str =
    "Railway's Standard fee, with legacy gas pricing for BNB Chain tokens";
const MIMIC_RAILWAY_POLICY_ALLOWANCE: &str =
    "Unlimited token approval for the RAILGUN contract, only when the allowance is short";
const MIMIC_RAILWAY_PUBLIC_VALUES: &str = "Public address, token, or amount";
const MIMIC_RAILWAY_TIMING: &str = "Transaction timing or later unshield behavior";

const SHIELD_APPROVAL_TITLE: &str = "Token approval";
const SHIELD_APPROVAL_EXACT: &str = "Exact amount approves only what this shield needs. Every shield then needs its own approval transaction, and no allowance is left afterwards.";
const SHIELD_APPROVAL_UNLIMITED: &str = "Unlimited when needed approves the maximum amount, only when the current allowance is too small. You sign it once per token, and the RAILGUN contract keeps a standing allowance.";
const SHIELD_APPROVAL_MIMIC: &str = "Mimic Railway requires unlimited approval.";

fn render_mimic_railway_tooltip_body() -> gpui::AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(MIMIC_RAILWAY_INTRO),
        )
        .child(render_mimic_railway_tooltip_section(
            "Policy",
            &[
                MIMIC_RAILWAY_POLICY_GAS,
                MIMIC_RAILWAY_POLICY_FEE,
                MIMIC_RAILWAY_POLICY_ALLOWANCE,
            ],
        ))
        .child(render_mimic_railway_tooltip_section(
            "Does not hide",
            &[MIMIC_RAILWAY_PUBLIC_VALUES, MIMIC_RAILWAY_TIMING],
        ))
        .into_any_element()
}

fn render_mimic_railway_tooltip_section(
    heading: &'static str,
    bullets: &[&'static str],
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(app_strong_text(heading))
        .children(
            bullets
                .iter()
                .copied()
                .map(render_mimic_railway_tooltip_bullet),
        )
}

fn render_mimic_railway_tooltip_bullet(label: &'static str) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap_1()
        .child(div().text_color(rgb(theme::TEXT_MUTED)).child("-"))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_color(rgb(theme::TEXT_MUTED))
                .child(label),
        )
}

pub(in crate::root) fn render_mimic_railway_shield_control(
    root: Entity<WalletRoot>,
    checked: bool,
    disabled: bool,
    native_unavailable: Option<NativeShieldUnavailable>,
) -> gpui::Div {
    let toggle_root = root;
    // The reason is a lowercase clause for embedding; the tooltip shows it as a sentence.
    let unavailable_reason = native_unavailable.map(|reason| {
        let reason = reason.to_string();
        let mut chars = reason.chars();
        let first = chars.next().map(|first| first.to_uppercase().to_string());
        SharedString::from(format!("{}{}.", first.unwrap_or_default(), chars.as_str()))
    });
    let unavailable = unavailable_reason.is_some();
    let checkbox = Checkbox::new("wallet-public-shield-mimic-railway")
        .label(MIMIC_RAILWAY_TITLE)
        .checked(checked)
        .small()
        .disabled(disabled || unavailable)
        .on_click(move |checked, _window, cx| {
            toggle_root.update(cx, |root, cx| {
                root.public_form.mimic_railway_shield = *checked;
                root.invalidate_public_action_gas_fee_quote(PublicActionMode::Shield);
                root.refresh_public_action_gas_fee_quote(PublicActionMode::Shield, cx);
                root.public_form.native_shield_preparation.invalidate();
                root.refresh_native_shield_preparation(cx);
                root.set_public_action_error(PublicActionMode::Shield, None);
                cx.notify();
            });
        });
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .id("wallet-public-shield-mimic-railway-row")
                .child(checkbox)
                .when_some(unavailable_reason, |row, reason| {
                    row.tooltip(private_action_tooltip(
                        "Mimic Railway unavailable",
                        theme::TEXT,
                        move || {
                            div()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(reason.clone())
                                .into_any_element()
                        },
                    ))
                }),
        )
        .child(render_private_action_info_icon_with_body(
            "wallet-public-shield-mimic-railway-info".into(),
            MIMIC_RAILWAY_TITLE,
            render_mimic_railway_tooltip_body,
        ))
}

fn render_shield_approval_tooltip_body() -> gpui::AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .text_color(rgb(theme::TEXT_MUTED))
        .child(SHIELD_APPROVAL_EXACT)
        .child(SHIELD_APPROVAL_UNLIMITED)
        .into_any_element()
}

/// The approval amount of a shield that may sign an ERC-20 approval. Mimic Railway locks it to
/// its own policy.
pub(in crate::root) fn render_public_shield_approval_control(
    root: &Entity<WalletRoot>,
    chosen: PublicShieldApprovalMode,
    mimic_railway: bool,
    disabled: bool,
) -> gpui::Div {
    let selected = if mimic_railway {
        PublicShieldTransactionProfile::Railway.approval_mode(chosen)
    } else {
        chosen
    };
    // Mimic Railway disables only the other choice, so its locked one still reads as selected.
    let segment = |id: &'static str, label: &'static str, mode: PublicShieldApprovalMode| {
        let root = root.clone();
        let mimic_locked = mimic_railway && mode != selected;
        app_segment_button(id, label, selected == mode, disabled || mimic_locked, None)
            // A disabled segment in an enabled group keeps the group's bright text.
            .when(mimic_locked, |button| {
                button.text_color(rgb(theme::TEXT_SUBTLE))
            })
            .on_click(move |_event, _window, cx| {
                if mimic_railway {
                    return;
                }
                root.update(cx, |root, cx| {
                    root.public_form.shield_approval_mode = mode;
                    root.set_public_action_error(PublicActionMode::Shield, None);
                    cx.notify();
                });
            })
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .min_w(px(0.0))
                        .child(app_muted_text(SHIELD_APPROVAL_TITLE))
                        .child(render_private_action_info_icon_with_body(
                            "wallet-public-shield-approval-info".into(),
                            SHIELD_APPROVAL_TITLE,
                            render_shield_approval_tooltip_body,
                        )),
                )
                .child(
                    div().flex_none().child(
                        ButtonGroup::new("wallet-public-shield-approval")
                            .outline()
                            .compact()
                            .disabled(disabled)
                            .child(segment(
                                "wallet-public-shield-approval-exact",
                                "Exact amount",
                                PublicShieldApprovalMode::Exact,
                            ))
                            .child(segment(
                                "wallet-public-shield-approval-unlimited",
                                "Unlimited when needed",
                                PublicShieldApprovalMode::UnlimitedWhenShort,
                            )),
                    ),
                ),
        )
        .when(mimic_railway, |control| {
            control.child(app_muted_text(SHIELD_APPROVAL_MIMIC))
        })
}

pub(in crate::root) fn render_public_action_amount_input(
    root: Entity<WalletRoot>,
    mode: PublicActionMode,
    input: &Entity<InputState>,
    label: String,
    max_label: Option<String>,
    max_pending: bool,
    disabled: bool,
) -> gpui::Div {
    let max_id = match mode {
        PublicActionMode::Shield => "wallet-public-shield-max",
        PublicActionMode::Send => "wallet-public-send-max",
        PublicActionMode::Wrap => "wallet-public-wrap-max",
        PublicActionMode::Unwrap => "wallet-public-unwrap-max",
    };
    render_amount_input(
        max_id,
        input,
        label,
        max_label,
        max_pending,
        disabled,
        move |window, cx| {
            root.update(cx, |root, cx| {
                root.set_public_action_amount_to_max(mode, window, cx);
            });
        },
    )
}

pub(in crate::root) fn render_amount_input(
    max_id: &'static str,
    input: &Entity<InputState>,
    label: String,
    max_label: Option<String>,
    max_pending: bool,
    disabled: bool,
    on_max: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(app_muted_text(label))
                .children(max_label.map(|label| {
                    amount_max_button(max_id, Some(label))
                        .disabled(disabled)
                        // A loading button ignores clicks; it draws a spinner only in an icon slot.
                        .when(max_pending, |button| {
                            button.icon(Spinner::new()).loading(true)
                        })
                        .on_click(move |_event, window, cx| on_max(window, cx))
                })),
        )
        .child(app_input(input).disabled(disabled))
}

pub(in crate::root) fn public_send_kind_segment_button(
    id: SharedString,
    label: &'static str,
    selected: bool,
    disabled: bool,
) -> Button {
    app_segment_button(id, label, selected, disabled, None)
}

pub(in crate::root) fn public_action_title_row(
    label: String,
    icon_path: Option<WalletIconSource>,
) -> gpui::Div {
    div().flex().items_center().gap_1().child(token_label_row(
        SharedString::from(label),
        icon_path,
        px(20.0),
    ))
}

pub(in crate::root) fn public_action_context_row(label: &'static str, value: String) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(app_muted_text(label))
        .child(
            app_strong_text(value)
                .text_size(px(13.0))
                .font_family(APP_MONO_FONT_FAMILY),
        )
}

pub(in crate::root) fn render_public_action_fee_estimate(
    display: &PublicActionFeeDisplay,
    missing_cost_label: &'static str,
) -> gpui::Div {
    let expected_gas_cost = display
        .expected_gas_cost
        .clone()
        .unwrap_or_else(|| missing_cost_label.to_string());
    estimated_fees(
        display.gas_limit.map(format_gas_limit),
        expected_gas_cost,
        display.visible_maximum_gas_cost().map(str::to_owned),
        display.protocol_fee.as_ref().map(|fee| {
            (
                public_action_protocol_fee_label(RAILGUN_PROTOCOL_FEE_BPS),
                fee.clone(),
            )
        }),
        APP_MONO_FONT_FAMILY,
    )
}

pub(in crate::root) fn render_public_advanced_transaction_estimate(
    chain: Option<&wallet_ops::settings::EffectiveChainConfig>,
    estimate: &PublicAdvancedTransactionEstimate,
    expected_usd_micro_value: Option<U256>,
    maximum_usd_micro_value: Option<U256>,
) -> AnyElement {
    let Some(chain) = chain else {
        return app_muted_text("Chain is unavailable").into_any_element();
    };
    let expected_token_value = chain
        .native_currency
        .format_amount(estimate.expected_gas_cost);
    let maximum_token_value = chain.native_currency.format_amount(estimate.max_gas_cost);
    estimated_fees(
        Some(format_gas_limit(estimate.gas_limit)),
        format_value_with_usd_label(
            expected_token_value,
            estimate.expected_gas_cost,
            Some(chain.native_currency.decimals),
            expected_usd_micro_value,
            false,
        ),
        public_action_maximum_gas_cost_is_significant(
            estimate.expected_gas_cost,
            estimate.max_gas_cost,
        )
        .then(|| {
            format_value_with_usd_label(
                maximum_token_value,
                estimate.max_gas_cost,
                Some(chain.native_currency.decimals),
                maximum_usd_micro_value,
                false,
            )
        }),
        None,
        APP_MONO_FONT_FAMILY,
    )
    .into_any_element()
}

pub(in crate::root) fn render_public_action_active_status_notice(
    root: Entity<WalletRoot>,
    mode: PublicActionMode,
    title_override: Option<&str>,
    step: &PublicActionStepState,
    requires_device_approval: bool,
    command_available: bool,
    submitted_detail: Option<&str>,
) -> gpui::Div {
    let step_kind = step.step;
    let discard_available = public_action_discard_attempt_available(command_available, step);
    let view_root = root.clone();
    let discard_root = root;
    let title = title_override.map_or_else(
        || match mode {
            PublicActionMode::Shield => "Public shield".to_owned(),
            PublicActionMode::Send => "Public send".to_owned(),
            PublicActionMode::Wrap => "Public wrap".to_owned(),
            PublicActionMode::Unwrap => "Public unwrap".to_owned(),
        },
        str::to_owned,
    );
    let title = format!(
        "{title} {}",
        if step.status == PublicActionStepStatus::Error {
            "needs attention"
        } else {
            "in progress"
        }
    );
    let detail = format!(
        "{}: {}",
        public_action_step_label(step.step),
        public_action_step_state_detail(step, requires_device_approval, submitted_detail)
    );
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::SURFACE_ELEVATED))
        .border_1()
        .border_color(rgb(theme::INFO))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap_1()
                .child(app_strong_text(title))
                .child(app_muted_text(detail).whitespace_normal()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(
                    app_button(
                        SharedString::from(format!(
                            "wallet-public-action-{}-view-progress",
                            public_action_step_id(step_kind)
                        )),
                        "View status",
                    )
                    .outline()
                    .small()
                    .on_click(move |_event, window, cx| {
                        view_root.update(cx, |root, cx| {
                            root.show_public_action_progress_dialog(window, cx);
                        });
                    }),
                )
                .when(discard_available, |this| {
                    this.child(
                        app_button(
                            SharedString::from(format!(
                                "wallet-public-action-{}-discard-attempt",
                                public_action_step_id(step_kind)
                            )),
                            "Discard attempt",
                        )
                        .danger()
                        .small()
                        .on_click(move |_event, _window, cx| {
                            discard_root.update(cx, |root, cx| {
                                root.discard_public_action_attempt(cx);
                            });
                        }),
                    )
                }),
        )
}

pub(in crate::root) fn render_public_action_progress_footer(
    root: Entity<WalletRoot>,
    action: ProgressFooterAction,
) -> gpui::Div {
    let button_root = root;
    let (id, label) = match action {
        ProgressFooterAction::Stop => ("wallet-public-action-stop", "Stop"),
        ProgressFooterAction::Close => ("wallet-public-action-close", "Close"),
    };
    let button = app_button(id, label).small().flex_none();
    let button = match action {
        ProgressFooterAction::Stop => button.danger().icon(Icon::new(RailgunActionIcon::Square)),
        ProgressFooterAction::Close => button.outline(),
    };
    div()
        .w_full()
        .flex()
        .justify_end()
        .pt(px(2.0))
        .child(button.on_click(move |_event, window, cx| {
            button_root.update(cx, |root, cx| match action {
                ProgressFooterAction::Stop => root.stop_public_action_progress(cx),
                ProgressFooterAction::Close => root.close_public_action_progress_dialog(window, cx),
            });
        }))
}

pub(in crate::root) fn public_action_closed_active_step(
    steps: &[PublicActionStepState],
) -> Option<&PublicActionStepState> {
    steps
        .iter()
        .find(|step| step.status == PublicActionStepStatus::Pending)
        .or_else(|| {
            steps
                .iter()
                .find(|step| step.status == PublicActionStepStatus::Error)
        })
}

pub(in crate::root) fn public_action_closed_status_step(
    steps: &[PublicActionStepState],
    lifecycle: PublicActionProgressLifecycle,
) -> Option<&PublicActionStepState> {
    public_action_closed_active_step(steps).or_else(|| {
        (lifecycle == PublicActionProgressLifecycle::DialogReplacedWhileConfirmedHistoryRemains)
            .then(|| steps.last())
            .flatten()
    })
}

pub(in crate::root) const fn public_action_mode_verb(mode: PublicActionMode) -> &'static str {
    match mode {
        PublicActionMode::Shield => "Shield",
        PublicActionMode::Send => "Send",
        PublicActionMode::Wrap => "Wrap",
        PublicActionMode::Unwrap => "Unwrap",
    }
}

pub(in crate::root) fn public_action_max_label(
    entry: &PublicBalanceEntry,
    native_gas_reserve: Option<U256>,
) -> Option<String> {
    if entry.asset.id == PublicAssetId::Native {
        let max_amount =
            public_action_max_amount_after_reserve(entry.amount.amount()?, native_gas_reserve?)?;
        let max_amount = PublicBalanceAmount::Available(max_amount);
        return Some(format!(
            "{} {} after est. gas",
            public_balance_amount_label(&max_amount, entry.asset.decimals),
            entry.asset.symbol,
        ));
    }
    entry.amount.amount().map(|_| {
        format!(
            "{} {}",
            public_balance_amount_label(&entry.amount, entry.asset.decimals),
            entry.asset.symbol,
        )
    })
}

pub(in crate::root) fn public_action_max_amount_after_reserve(
    amount: U256,
    reserve: U256,
) -> Option<U256> {
    (amount > reserve).then_some(amount - reserve)
}

/// Blocks an Unwrap the account's native balance can't pay gas for. An unknown balance doesn't
/// block; the submission preflight still rejects an under-funded account.
pub(in crate::root) fn public_unwrap_gas_error(
    native_balance: Option<U256>,
    maximum_gas_cost: U256,
    native_amount_label: impl FnOnce(U256) -> String,
) -> Option<String> {
    (native_balance? < maximum_gas_cost).then(|| {
        format!(
            "Unwrap needs up to {} for gas",
            native_amount_label(maximum_gas_cost)
        )
    })
}

pub(in crate::root) fn public_action_asset_label(
    chain: Option<&wallet_ops::settings::EffectiveChainConfig>,
    asset: PublicAssetId,
    registry: Option<&wallet_ops::settings::EffectiveTokenRegistry>,
) -> String {
    public_asset_label(chain, asset, registry)
}

#[cfg(test)]
mod form_enter_tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;

    struct PublicFormEnterProbe {
        input: Entity<InputState>,
        focus: gpui::FocusHandle,
        submit_disabled: bool,
        submissions: usize,
        dialog_confirmations: usize,
        dialog_closes: usize,
        toggles: usize,
    }

    impl gpui::Render for PublicFormEnterProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
            let submit_probe = cx.entity();
            let confirm_probe = cx.entity();
            let close_probe = cx.entity();
            let toggle_probe = cx.entity();
            gpui_kit::base::Dialog::new(cx)
                .focus_handle(self.focus.clone())
                .on_ok(move |event, window, cx| {
                    confirm_probe.update(cx, |probe, _| probe.dialog_confirmations += 1);
                    crate::root::ui_helpers::confirm_focused_control(event, window, cx)
                })
                .on_close(move |_, _, cx| {
                    close_probe.update(cx, |probe, _| probe.dialog_closes += 1);
                })
                .popup(
                    public_action_form(px(400.0), self.submit_disabled, move |_, cx| {
                        submit_probe.update(cx, |probe, _| probe.submissions += 1);
                    })
                    .child(app_input(&self.input))
                    .child(Checkbox::new("probe-checkbox").on_click(move |_, _, cx| {
                        toggle_probe.update(cx, |probe, _| probe.toggles += 1);
                    })),
                )
        }
    }

    #[gpui::test]
    fn public_form_enter_submits_once_when_enabled_without_confirming_dialog(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        cx.update(ui::theme::apply_zenburn_component_theme);
        let mut probe = None;
        // `has_focused_input` reads the focused input from the kit Root.
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PublicFormEnterProbe {
                input: cx.new(|cx| InputState::new(window, cx)),
                focus: cx.focus_handle(),
                submit_disabled: false,
                submissions: 0,
                dialog_confirmations: 0,
                dialog_closes: 0,
                toggles: 0,
            });
            probe = Some(view.clone());
            gpui_component::Root::new(view, window, cx)
        });
        let probe = probe.unwrap();
        for disabled in [false, true] {
            probe.update(cx, |probe, cx| {
                probe.submit_disabled = disabled;
                cx.notify();
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let focus = probe.read(cx).input.read(cx).focus_handle(cx);
                focus.focus(window, cx);
                // Renders a frame first, so the kit registers the focused input.
                window.press("enter", cx);
            });
            cx.run_until_parked();
            cx.update(|_, cx| {
                let probe = probe.read(cx);
                assert_eq!(probe.submissions, 1);
                assert_eq!(probe.dialog_confirmations, 0);
                assert_eq!(probe.dialog_closes, 0);
            });
        }
        probe.update(cx, |probe, cx| {
            probe.submit_disabled = false;
            cx.notify();
        });
        cx.update(|window, cx| {
            window.press("tab", cx);
            assert_eq!(window.find("probe-checkbox").focused(), Some(true));
            window.press("enter", cx);
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let probe = probe.read(cx);
            assert_eq!(probe.toggles, 1);
            assert_eq!(probe.submissions, 1);
            assert_eq!(probe.dialog_closes, 0);
        });
    }
}
