use super::*;

pub(in crate::root) fn private_action_asset_title_select(
    asset_select: &Entity<SelectState<SearchableVec<PrivateActionAssetSelectItem>>>,
    disabled: bool,
) -> gpui::Div {
    div()
        .w(gpui::rems(10.625))
        .child(ui::private_action::asset_select(asset_select, disabled))
}

pub(in crate::root) fn private_action_asset_select_row(
    label: &str,
    icon_path: Option<WalletIconSource>,
) -> gpui::Div {
    ui::private_action::asset_row(label.to_owned(), icon_path.map(Into::into))
}

pub(in crate::root) fn render_fee_token_selector(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    options: &[PublicBroadcasterFeeTokenOption],
    selected_fee_token: Address,
    generating: bool,
) -> gpui::Div {
    fee_token_selector(
        delivery_element_id(key, kind, "fee-token-selector"),
        options,
        selected_fee_token,
        generating,
        move |token, _, cx| {
            root.update(cx, |root, cx| match kind {
                DeliveryFormKind::Send => root.set_send_fee_token(key, token, cx),
                DeliveryFormKind::Unshield => root.set_unshield_fee_token(key, token, cx),
            });
        },
    )
}

pub(in crate::root) fn fee_token_selector(
    id: SharedString,
    options: &[PublicBroadcasterFeeTokenOption],
    selected_fee_token: Address,
    disabled: bool,
    on_select: impl Fn(Address, &mut Window, &mut App) + Clone + 'static,
) -> gpui::Div {
    let selected_option = options
        .iter()
        .find(|option| option.token == selected_fee_token)
        .cloned();
    let options = options.to_vec();
    let trigger_id = SharedString::from(format!("{id}-trigger"));
    ui::private_action::fee_token_control(
        Popover::new(id.clone())
            .trigger_style(gpui::StyleRefinement::default().w_full())
            .trigger(
                Button::new(trigger_id.clone())
                    .debug_selector(move || trigger_id.to_string())
                    .outline()
                    .w_full()
                    .child(fee_token_selector_trigger_row(
                        selected_option.as_ref(),
                        selected_fee_token,
                    ))
                    .dropdown_caret(true)
                    .disabled(disabled || options.is_empty()),
            )
            .content(move |_state, _window, cx| {
                let popover = cx.entity();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(gpui::rems(16.25))
                    .children(options.iter().map(|option| {
                        let popover = popover.clone();
                        let on_select = on_select.clone();
                        let token = option.token;
                        app_button_base(SharedString::from(format!("{id}-{token}")))
                            .w_full()
                            .selected(token == selected_fee_token)
                            .disabled(option.eligible_broadcaster_count == 0)
                            .on_click(move |_, window, cx| {
                                popover.update(cx, |state, cx| state.dismiss(window, cx));
                                on_select(token, window, cx);
                            })
                            .child(fee_token_option_label_row(option, px(18.0)))
                    }))
            }),
    )
}

pub(in crate::root) fn fee_token_selector_trigger_row(
    option: Option<&PublicBroadcasterFeeTokenOption>,
    selected_fee_token: Address,
) -> gpui::Div {
    option.map_or_else(
        || {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(SharedString::from(short_address(&selected_fee_token)))
        },
        |option| fee_token_option_label_row(option, px(16.0)),
    )
}

pub(in crate::root) fn fee_token_option_label_row(
    option: &PublicBroadcasterFeeTokenOption,
    _icon_size: Pixels,
) -> gpui::Div {
    ui::private_action::fee_token_row(
        &option.label,
        option.icon_path.clone().map(Into::into),
        option.eligible_broadcaster_count,
    )
}

pub(in crate::root) fn render_fee_mode_toggle(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    delivery_mode: DeliveryMode,
    mode: FeeHandlingMode,
    generating: bool,
) -> gpui::Div {
    ui::private_action::fee_mode_toggle(
        delivery_element_id(key, kind, "fee-mode-toggle"),
        kind == DeliveryFormKind::Unshield,
        delivery_mode == DeliveryMode::PublicBroadcaster,
        mode == FeeHandlingMode::AddToAmount,
        generating,
        move |add, window, cx| {
            let mode = if add {
                FeeHandlingMode::AddToAmount
            } else {
                FeeHandlingMode::DeductFromAmount
            };
            root.update(cx, |root, cx| match kind {
                DeliveryFormKind::Send => root.set_send_fee_mode(key, mode, window, cx),
                DeliveryFormKind::Unshield => root.set_unshield_fee_mode(key, mode, window, cx),
            });
        },
    )
}

const PRIVATE_ACTION_INFO_TOOLTIP_MAX_WIDTH: Pixels = px(360.0);

pub(in crate::root) fn private_action_info_tooltip_width(
    viewport_width: Pixels,
    rem_size: Pixels,
) -> Option<Pixels> {
    let tooltip_chrome = rem_size * 2.5 + px(2.0);
    let available_width = viewport_width - tooltip_chrome;
    (available_width > px(0.0)).then(|| available_width.min(PRIVATE_ACTION_INFO_TOOLTIP_MAX_WIDTH))
}

pub(in crate::root) fn render_private_action_info_icon_with_body(
    id: SharedString,
    title: &'static str,
    body: impl Fn() -> gpui::AnyElement + Clone + 'static,
) -> impl IntoElement {
    render_private_action_tooltip_icon(
        id,
        IconName::Info,
        theme::TEXT_MUTED,
        theme::TEXT,
        title,
        body,
    )
}

fn render_private_action_tooltip_icon(
    id: SharedString,
    icon: IconName,
    icon_color: u32,
    title_color: u32,
    title: &'static str,
    body: impl Fn() -> gpui::AnyElement + Clone + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_color(rgb(icon_color))
        .child(Icon::new(icon).with_size(px(14.0)))
        .tooltip(private_action_tooltip(title, title_color, body))
}

/// A tooltip of `title` and `body`, wrapped to the info tooltip width of the viewport.
pub(in crate::root) fn private_action_tooltip(
    title: &'static str,
    title_color: u32,
    body: impl Fn() -> gpui::AnyElement + Clone + 'static,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |window: &mut Window, cx: &mut App| {
        let Some(width) =
            private_action_info_tooltip_width(window.viewport_size().width, window.rem_size())
        else {
            return Tooltip::element(|_window, _cx| div())
                .m(px(0.0))
                .p(px(0.0))
                .border_0()
                .build(window, cx);
        };
        let body = body.clone();
        Tooltip::element(move |_window, _cx| {
            div()
                .w(width)
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap_2()
                .whitespace_normal()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(rgb(theme::TEXT))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(title_color))
                        .child(title),
                )
                .child(body())
        })
        .build(window, cx)
    }
}

pub(in crate::root) fn render_send_result(
    key: UnshieldAssetKey,
    result: &PreparedSendCall,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .rounded_md()
        .bg(rgb(theme::SURFACE_ELEVATED))
        .border_1()
        .border_color(rgb(theme::SUCCESS))
        .child(app_strong_text("Prepared send calldata"))
        .child(app_muted_text(
            "Submit this transaction externally. The wallet has not broadcast it.",
        ))
        .child(render_unshield_copy_field(
            "To",
            result.to.to_checksum(None),
            send_element_id(key, "copy-to"),
        ))
        .child(render_unshield_copy_field(
            "Calldata",
            result.data.clone(),
            send_element_id(key, "copy-data"),
        ))
}

pub(in crate::root) fn render_unshield_result(
    key: UnshieldAssetKey,
    asset: &UnshieldAsset,
    result: &PreparedUnshieldCall,
) -> gpui::Div {
    let title = if result.native_top_up.is_some() {
        "Prepared composite unshield calldata"
    } else {
        "Prepared calldata"
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .rounded_md()
        .bg(rgb(theme::SURFACE_ELEVATED))
        .border_1()
        .border_color(rgb(theme::SUCCESS))
        .child(app_strong_text(title))
        .child(app_muted_text(
            "Submit this transaction externally. The wallet has not broadcast it.",
        ))
        .children(result.native_top_up.as_ref().map(|top_up| {
            let recipient_amount = native_top_up_primary_recipient_amount_for_fee_mode(
                result.token,
                top_up.wrapped_native_token,
                result.amount,
                result.fee_mode,
                top_up.native_amount,
            );
            render_unshield_output_row_with_optional_suffix(
                "Recipient receives",
                format_exact_asset_amount_for_display(recipient_amount, asset),
                Some(format_native_top_up_recipient_suffix(
                    result.chain_id,
                    top_up.native_amount,
                )),
            )
        }))
        .child(render_unshield_copy_field(
            "To",
            result.to.to_checksum(None),
            unshield_element_id(key, "copy-to"),
        ))
        .child(render_unshield_copy_field(
            "Calldata",
            result.data.clone(),
            unshield_element_id(key, "copy-data"),
        ))
}

pub(in crate::root) fn render_unshield_copy_field(
    label: &'static str,
    value: String,
    button_id: SharedString,
) -> gpui::Div {
    copyable_mono_field(label, value, button_id)
}

pub(in crate::root) fn render_unshield_native_top_up_control(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    plan: Option<&DesktopNativeTopUpPlan>,
    unavailable_reason: Option<String>,
    enabled: bool,
    generating: bool,
    registry: Option<&EffectiveTokenRegistry>,
) -> Option<gpui::Div> {
    let enabled = enabled && plan.is_some();
    let detail = match plan {
        Some(plan) => {
            let native_amount =
                format_native_token_amount_for_display(key.chain_id, plan.native_amount);
            let source_amount = format_token_amount_for_display(
                key.chain_id,
                plan.wrapped_native_token,
                plan.wrapped_native_amount,
                registry,
            );
            format!("Recipient receives {native_amount}; funded from private {source_amount}.")
        }
        None => unavailable_reason?,
    };
    let label = format!(
        "Also send {} for gas",
        native_token_display_label(key.chain_id)
    );
    Some(ui::private_action::native_top_up_control(
        unshield_element_id(key, "native-top-up-toggle"),
        label,
        detail,
        enabled,
        generating,
        move |checked, window, cx| {
            root.update(cx, |root, cx| {
                root.request_unshield_native_top_up_enabled(key, *checked, window, cx);
            });
        },
    ))
}

fn render_unshield_output_row_with_optional_suffix(
    label: &'static str,
    value: String,
    suffix: Option<String>,
) -> gpui::Div {
    let value_row = div()
        .min_w(px(0.0))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_1();
    let value_row = if let Some(suffix) = suffix {
        value_row
            .child(
                app_strong_text(value)
                    .text_align(gpui::TextAlign::Right)
                    .whitespace_nowrap()
                    .flex_none(),
            )
            .child(
                app_strong_text(suffix)
                    .text_align(gpui::TextAlign::Right)
                    .whitespace_nowrap()
                    .flex_none(),
            )
    } else {
        value_row.child(
            app_strong_text(value)
                .min_w(px(0.0))
                .text_align(gpui::TextAlign::Right)
                .whitespace_normal(),
        )
    };

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(app_muted_text(label).flex_none())
        .child(value_row)
}
