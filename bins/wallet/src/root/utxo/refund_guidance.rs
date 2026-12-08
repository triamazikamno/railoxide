#[allow(clippy::wildcard_imports)]
use super::*;

/// The "Origin account" row of the refund dialog: the address beside its copy button. The
/// copy button is the Gas step's Copy address, for funding the origin from outside the wallet.
pub(super) fn blocked_shield_refund_origin_row(address: String) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(app_muted_text("Origin account"))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    app_text(address.clone())
                        .font_family(APP_MONO_FONT_FAMILY)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    clipboard_with_toast("wallet-blocked-shield-refund-origin-copy", address)
                        .tooltip("Copy origin account address"),
                ),
        )
}

/// The steps of the refund dialog of the blocked Shield `utxo_id` on the app's stepper:
/// Origin with the ways to add an origin the wallet has no account for, Gas, In Public and
/// Refund.
pub(super) fn blocked_shield_refund_stepper(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    steps: &BlockedShieldRefundSteps,
) -> gpui::Div {
    const ORIGIN: &str = "wallet-blocked-shield-refund-step-origin";
    const GAS: &str = "wallet-blocked-shield-refund-step-gas";
    const IN_PUBLIC: &str = "wallet-blocked-shield-refund-step-in-public";
    const REFUND: &str = "wallet-blocked-shield-refund-step-refund";
    let options = steps
        .origin_options
        .iter()
        .map(|option| blocked_shield_refund_origin_option(root, *option).into_any_element())
        .collect::<Vec<_>>();
    let mut rows = [
        Some((ORIGIN, "Origin", &steps.origin, options)),
        steps
            .gas
            .as_ref()
            .map(|step| (GAS, "Gas", step, Vec::new())),
        steps
            .in_public
            .as_ref()
            .map(|step| (IN_PUBLIC, "In Public", step, Vec::new())),
        Some((REFUND, "Refund", &steps.refund_step, Vec::new())),
    ]
    .into_iter()
    .flatten()
    .peekable();
    let mut stepper = app_stepper_container().w_full();
    while let Some((selector, title, step, options)) = rows.next() {
        let is_last = rows.peek().is_none();
        let color = public_action_step_color(step.mark);
        // A failed submission's message can be copied. A reverted or unobserved refund names
        // its transaction instead.
        let error_copy_id = (selector == REFUND
            && step.mark == PublicActionStepStatus::Error
            && step.action.is_none())
        .then(|| SharedString::from("wallet-blocked-shield-refund-error-copy"));
        let body = ui::private_submission::progress_step_body(
            title.to_owned(),
            step.status.clone(),
            error_copy_id,
            color,
            blocked_shield_refund_step_controls(root, utxo_id, step, options),
        );
        let body =
            with_trailing_refresh(root, utxo_id, step, body).when(!is_last, gpui::Styled::pb_3);
        stepper = stepper.child(
            app_step_row(
                render_public_action_step_marker(step.mark, color),
                body,
                is_last,
                color,
                px(32.0),
                None,
            )
            .debug_selector(move || selector.to_owned()),
        );
    }
    stepper
}

/// What sits under a step's status: its hint, then its action and the `options` it offers.
fn blocked_shield_refund_step_controls(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    step: &BlockedShieldRefundStep,
    options: Vec<gpui::AnyElement>,
) -> Option<gpui::AnyElement> {
    let hint = step
        .hint
        .clone()
        .map(|hint| app_muted_text(hint).whitespace_normal().into_any_element());
    let action = step
        .action
        .clone()
        .map(|action| blocked_shield_refund_step_action(root, utxo_id, action));
    let controls = hint
        .into_iter()
        .chain(action)
        .chain(options)
        .collect::<Vec<_>>();
    if controls.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .children(controls)
            .into_any_element(),
    )
}

/// The `body` of `step` with the step's unlabeled Refresh at its trailing edge, where a stock
/// step shows its outcome. Only a Gas step that offers funding has one, since the funding
/// button takes the labeled Refresh's place.
fn with_trailing_refresh(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    step: &BlockedShieldRefundStep,
    body: gpui::Div,
) -> gpui::Div {
    let Some(BlockedShieldRefundStepAction::Fund {
        running, checked, ..
    }) = &step.action
    else {
        return body;
    };
    let refresh = refresh_action(root, utxo_id, false, *running, Some(checked.as_str()));
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_start()
        .gap_2()
        .child(body)
        .child(div().flex_none().child(refresh))
}

/// The control of a step `action` under the step's status, in the refund dialog of the blocked
/// Shield `utxo_id`.
fn blocked_shield_refund_step_action(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    action: BlockedShieldRefundStepAction,
) -> gpui::AnyElement {
    match action {
        BlockedShieldRefundStepAction::Refresh { running, checked } => {
            refresh_action(root, utxo_id, true, running, checked.as_deref())
        }
        BlockedShieldRefundStepAction::Fund {
            label,
            funding,
            alternative,
            ..
        } => fund_action(root, utxo_id, label, funding, alternative),
        BlockedShieldRefundStepAction::OpenPublic => open_public_action(root, utxo_id),
        BlockedShieldRefundStepAction::AddToPublic { waits, running, .. } => {
            add_to_public_action(root, utxo_id, waits, running)
        }
        BlockedShieldRefundStepAction::Transaction { hash } => transaction_action(hash),
    }
}

/// The submitted refund transaction `hash`, short, with its copy button.
fn transaction_action(hash: String) -> gpui::AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(app_muted_text("Transaction"))
        .child(app_text(short_hash(&hash)).font_family(APP_MONO_FONT_FAMILY))
        .child(
            clipboard_with_toast("wallet-blocked-shield-refund-tx-hash", hash)
                .tooltip("Copy transaction hash"),
        )
        .into_any_element()
}

/// Refresh of the Gas step, labeled while it is the step's only action. Its tooltip says when
/// the last check completed, `checked`.
fn refresh_action(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    labeled: bool,
    running: bool,
    checked: Option<&str>,
) -> gpui::AnyElement {
    const REFRESH: &str = "wallet-blocked-shield-refund-refresh";
    let root = root.clone();
    let refresh = move |_: &mut Window, cx: &mut App| {
        root.update(cx, |root, cx| {
            root.refresh_blocked_shield_refund_gas(utxo_id, cx);
        });
    };
    let last_checked = checked.map(|time| format!("Last checked {time}"));
    let button = if labeled {
        let button = app_button(REFRESH, "Refresh")
            .small()
            .outline()
            .icon(Icon::empty().path(icons::refresh_ccw_icon_path()))
            .loading(running)
            .disabled(running)
            .on_click(move |_, window, cx| refresh(window, cx));
        match last_checked {
            Some(last_checked) => button.tooltip(last_checked),
            None => button,
        }
    } else {
        let tooltip = checked.map_or_else(
            || "Check balance again".to_owned(),
            |time| format!("Check balance again · last checked {time}"),
        );
        app_refresh_button(REFRESH, tooltip, running, true, refresh)
    };
    button
        .debug_selector(|| REFRESH.to_owned())
        .into_any_element()
}

/// The button that opens the funding form `label` names, as the step drew `funding`, then the
/// `alternative` to the button.
fn fund_action(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    label: String,
    funding: BlockedShieldRefundFunding,
    alternative: String,
) -> gpui::AnyElement {
    const FUND: &str = "wallet-blocked-shield-refund-fund";
    let fund_root = root.clone();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            app_button(FUND, label)
                .small()
                .outline()
                .debug_selector(|| FUND.to_owned())
                .on_click(move |_, window, cx| {
                    fund_root.update(cx, |root, cx| {
                        root.open_blocked_shield_refund_funding(utxo_id, funding, window, cx);
                    });
                }),
        )
        .child(app_muted_text(alternative))
        .into_any_element()
}

fn open_public_action(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
) -> gpui::AnyElement {
    let root = root.clone();
    app_button("wallet-blocked-shield-refund-open-public", "Open Public")
        .small()
        .outline()
        .debug_selector(|| "wallet-blocked-shield-refund-open-public".to_owned())
        .on_click(move |_, window, cx| {
            root.update(cx, |root, cx| {
                root.open_public_for_blocked_shield_refund(utxo_id, window, cx);
            });
        })
        .into_any_element()
}

/// Add to Public…, disabled with what it `waits` for as its tooltip.
fn add_to_public_action(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    waits: Option<String>,
    running: bool,
) -> gpui::AnyElement {
    const ADD: &str = "wallet-blocked-shield-refund-add-to-public";
    let root = root.clone();
    let button = app_button(ADD, "Add to Public…")
        .small()
        .outline()
        .loading(running)
        .disabled(running || waits.is_some())
        .debug_selector(|| ADD.to_owned())
        .on_click(move |_, window, cx| {
            root.update(cx, |root, cx| {
                root.add_blocked_shield_refund_origin_to_public(utxo_id, window, cx);
            });
        });
    match waits {
        Some(reason) => button.tooltip(reason),
        None => button,
    }
    .into_any_element()
}

/// A way to add an origin the wallet has no account for, in the Origin step: the kind of
/// account it fits and the situation, over the button of the app's own command.
fn blocked_shield_refund_origin_option(
    root: &Entity<WalletRoot>,
    option: BlockedShieldRefundOriginOption,
) -> gpui::Div {
    let [title, situation, label, selector] = option.labels();
    let root = root.clone();
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap_1()
        .child(app_text(title))
        .child(app_muted_text(situation).whitespace_normal())
        .child(
            app_button(selector, label)
                .small()
                .outline()
                .debug_selector(move || selector.to_owned())
                .on_click(move |_, window, cx| {
                    root.update(cx, |root, cx| {
                        root.open_blocked_shield_refund_origin_option(option, window, cx);
                    });
                }),
        )
}

/// Enter and dismissal of the refund dialog of the blocked Shield `utxo_id`. Enter does
/// nothing, as in the spend review: the dialog's Confirm runs before a focused Close or
/// Refresh sees the key, so Enter there must not start a refund. A dismissal ends the refund
/// flow and drops a device's PIN prompt.
pub(super) fn blocked_shield_refund_dialog_keys(
    dialog: gpui_component::dialog::Dialog,
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
) -> gpui_component::dialog::Dialog {
    let close_root = root.clone();
    dialog
        .on_ok(|_, _, _| false)
        .on_close(move |_event, _window, cx| {
            close_root.update(cx, |root, cx| {
                root.forget_blocked_shield_refund_return(utxo_id);
                root.drop_blocked_shield_refund_pin_prompt(utxo_id, cx);
            });
        })
}

/// The footer of the refund dialog of the blocked Shield `utxo_id`: Close, beside Refund…
/// while `refund` is `Some`, or beside Open in Public once the Shield is `refunded`. Refund…
/// says what it still needs while that is `Err`.
pub(super) fn blocked_shield_refund_footer(
    root: &Entity<WalletRoot>,
    utxo_id: BlockedShieldRescueUtxoId,
    refund: Option<Result<(), &'static str>>,
    refunded: bool,
) -> gpui::AnyElement {
    const OPEN: &str = "wallet-blocked-shield-refund-open-account";
    let close_root = root.clone();
    let refund_root = root.clone();
    let open_root = root.clone();
    let open_button = refunded.then(|| {
        app_button(OPEN, "Open in Public")
            .primary()
            .debug_selector(|| OPEN.to_owned())
            .on_click(move |_, window, cx| {
                open_root.update(cx, |root, cx| {
                    root.open_refunded_public_account(utxo_id, window, cx);
                });
            })
    });
    let continue_button = refund.map(|refund| {
        let button = app_button("wallet-blocked-shield-refund-continue", "Refund…")
            .primary()
            .disabled(refund.is_err())
            .debug_selector(|| "wallet-blocked-shield-refund-continue".into())
            .on_click(move |_, window, cx| {
                refund_root.update(cx, |root, cx| {
                    root.continue_blocked_shield_refund(utxo_id, window, cx);
                });
            });
        match refund {
            Ok(()) => button,
            Err(reason) => button.tooltip(reason),
        }
    });
    DialogFooter::new()
        .child(
            app_button("wallet-blocked-shield-refund-close", "Close")
                .ghost()
                .debug_selector(|| "wallet-blocked-shield-refund-close".into())
                .on_click(move |_, window, cx| {
                    close_root.update(cx, |root, cx| {
                        root.forget_blocked_shield_refund_return(utxo_id);
                        root.drop_blocked_shield_refund_pin_prompt(utxo_id, cx);
                    });
                    window.close_dialog(cx);
                }),
        )
        .children(continue_button)
        .children(open_button)
        .into_any_element()
}

pub(super) const fn blocked_shield_rescue_error_info(error: String) -> BlockedShieldRescueInfo {
    BlockedShieldRescueInfo {
        eligible: false,
        disabled_reason: Some(error),
        origin_address: None,
        public_account_uuid: None,
        public_account_label: None,
    }
}

pub(super) fn blocked_shield_rescue_in_flight_info(
    base: Option<&BlockedShieldRescueInfo>,
) -> BlockedShieldRescueInfo {
    BlockedShieldRescueInfo {
        eligible: false,
        disabled_reason: Some(BLOCKED_SHIELD_REFUND_IN_FLIGHT_REASON.to_string()),
        origin_address: base.and_then(|info| info.origin_address.clone()),
        public_account_uuid: base.and_then(|info| info.public_account_uuid.clone()),
        public_account_label: base.and_then(|info| info.public_account_label.clone()),
    }
}

pub(super) fn blocked_shield_rescue_submitted_info() -> BlockedShieldRescueInfo {
    BlockedShieldRescueInfo {
        eligible: false,
        disabled_reason: Some(BLOCKED_SHIELD_REFUND_SUBMITTED_REASON.to_string()),
        origin_address: None,
        public_account_uuid: None,
        public_account_label: None,
    }
}
