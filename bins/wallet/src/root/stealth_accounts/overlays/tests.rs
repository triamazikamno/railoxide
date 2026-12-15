use super::*;
use gpui::Render;
use gpui_component::Root;
use std::{cell::Cell, rc::Rc};

struct DialogHost;

impl Render for DialogHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        div().size_full()
    }
}

#[gpui::test]
fn token_picker_selects_known_tokens_and_accepts_custom_addresses(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(ui::theme::apply_zenburn_component_theme);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|_| DialogHost);
        Root::new(view, window, cx)
    });
    let registry = wallet_ops::settings::build_effective_token_registry(
        &wallet_ops::settings::WalletSettings::default(),
    )
    .unwrap();
    let known = registry
        .tokens
        .values()
        .find(|token| token.chain_id == 1 && token.symbol == "WETH")
        .unwrap()
        .token_address
        .parse::<alloy::primitives::Address>()
        .unwrap();
    let custom = alloy::primitives::Address::repeat_byte(0x42);
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    };
    for (width, height, font_size) in [(1024., 900., 14.), (640., 480., 20.)] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(height)));
        let picker = cx.update(|window, cx| {
            gpui_component::Theme::global_mut(cx).font_size = gpui::px(font_size);
            gpui_component::Theme::sync_base(cx);
            let picker = cx.new(|cx| TokenPicker::new(&registry, 1, window, cx));
            let content = picker.clone();
            window.open_wallet_dialog(cx, move |dialog, window, _| {
                dialog
                    .title("Add token to account #0")
                    .w((window.viewport_size().width * 0.92)
                        .min(rems(30.).to_pixels(window.rem_size())))
                    .max_h(window.viewport_size().height * 0.9)
                    .child(content.clone())
            });
            picker.read(cx).focus_handle(cx).focus(window, cx);
            window.draw(cx).clear(cx);
            picker
        });
        draw(cx);
        cx.update(|window, cx| picker.read(cx).focus_handle(cx).focus(window, cx));
        draw(cx);
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.simulate_input("WETH");
        draw(cx);
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.update(|_, cx| assert_eq!(picker.read(cx).token(cx), Ok(known)));

        cx.update(|window, cx| picker.read(cx).focus_handle(cx).focus(window, cx));
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        cx.simulate_input("custom");
        draw(cx);
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.update(|window, cx| {
            assert!(
                picker.read(cx).token(cx).is_err(),
                "The old known token must not remain selected"
            );
            window.draw(cx).clear(cx);
        });
        cx.simulate_input(&custom.to_checksum(None));
        cx.update(|_, cx| assert_eq!(picker.read(cx).token(cx), Ok(custom)));

        cx.update(|window, cx| picker.read(cx).focus_handle(cx).focus(window, cx));
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        cx.simulate_input(&known.to_checksum(None));
        draw(cx);
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.update(|_, cx| assert_eq!(picker.read(cx).token(cx), Ok(known)));
        cx.update(gpui_component::WindowExt::close_dialog);
    }
}

#[gpui::test]
fn restore_dialog_keeps_the_form_and_review_reachable(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(ui::theme::apply_zenburn_component_theme);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|_| DialogHost);
        Root::new(view, window, cx)
    });
    cx.simulate_resize(gpui::size(gpui::px(1024.), gpui::px(900.)));
    let reviewed = Rc::new(Cell::new(false));
    let on_review = reviewed.clone();
    let (start, count) = cx.update(|window, cx| {
        let start = cx.new(|cx| InputState::new(window, cx));
        let count = cx.new(|cx| InputState::new(window, cx).default_value("200"));
        let index = start.clone();
        let account_count = count.clone();
        window.open_wallet_dialog(cx, move |dialog, window, cx| {
            let on_review = on_review.clone();
            restore_dialog(dialog, &index, &account_count, false, window, cx).on_ok(
                move |_, _, _| {
                    on_review.set(true);
                    false
                },
            )
        });
        start.read(cx).focus_handle(cx).focus(window, cx);
        window.draw(cx).clear(cx);
        (start, count)
    });
    cx.simulate_input("12");
    cx.update(|window, cx| {
        assert_eq!(start.read(cx).value(), "12");
        window.draw(cx).clear(cx);
    });
    let review = cx
        .debug_bounds("stealth-restore-review")
        .expect("Review restore button");
    cx.simulate_click(review.center(), gpui::Modifiers::none());
    assert!(!reviewed.get(), "An invalid count must disable Review");
    cx.update(|window, cx| count.read(cx).focus_handle(cx).focus(window, cx));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    cx.simulate_input("64");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let review = cx.debug_bounds("stealth-restore-review").unwrap();
    cx.simulate_click(review.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(
        reviewed.get(),
        "Restore controls must be visible and clickable below the description"
    );

    reviewed.set(false);
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(480.)));
    cx.update(|window, cx| {
        gpui_component::Theme::global_mut(cx).font_size = gpui::px(20.);
        gpui_component::Theme::sync_base(cx);
        window.draw(cx).clear(cx);
    });
    cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(gpui::px(320.), gpui::px(300.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-2000.))),
        ..Default::default()
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let review = cx
        .debug_bounds("stealth-restore-review")
        .expect("Review after scrolling");
    cx.simulate_click(review.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(
        reviewed.get(),
        "The bounded dialog must scroll to Review at enlarged scale"
    );
}

fn dialog_window(cx: &mut gpui::TestAppContext) -> &mut gpui::VisualTestContext {
    cx.update(gpui_component::init);
    cx.update(ui::theme::apply_zenburn_component_theme);
    cx.add_window_view(|window, cx| {
        let view = cx.new(|_| DialogHost);
        Root::new(view, window, cx)
    })
    .1
}

fn settle(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

fn press(cx: &mut gpui::VisualTestContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
    cx.run_until_parked();
}

#[gpui::test]
fn confirm_footer_enter_on_the_focused_cancel_does_not_confirm(cx: &mut gpui::TestAppContext) {
    let cx = dialog_window(cx);
    let (oks, cancels) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let body_clicks = Rc::new(Cell::new(0));
    let open = |cx: &mut gpui::VisualTestContext| {
        let (oks, cancels) = (oks.clone(), cancels.clone());
        let body_clicks = body_clicks.clone();
        cx.update(|window, cx| {
            window.open_wallet_alert_dialog(cx, move |dialog, _, _| {
                let (oks, cancels) = (oks.clone(), cancels.clone());
                let body_clicks = body_clicks.clone();
                dialog
                    .title("Delete?")
                    .child(
                        ui::controls::app_button("details", "Details")
                            .on_click(move |_, _, _| body_clicks.set(body_clicks.get() + 1)),
                    )
                    .footer(ui::dialog::confirm_footer(
                        gpui_component::button::Button::new("cancel").label("Cancel"),
                        gpui_component::button::Button::new("ok")
                            .label("Delete")
                            .debug_selector(|| "confirm-footer-ok".into()),
                    ))
                    .on_ok(move |_, _, _| {
                        oks.set(oks.get() + 1);
                        true
                    })
                    .on_cancel(move |_, _, _| {
                        cancels.set(cancels.get() + 1);
                        true
                    })
            });
        });
        settle(cx);
    };

    open(cx);
    press(cx, "enter");
    assert_eq!(
        (oks.get(), cancels.get()),
        (0, 1),
        "Cancel holds initial focus despite the body button, and Enter cancels"
    );

    open(cx);
    press(cx, "shift-tab");
    press(cx, "enter");
    assert_eq!(
        (body_clicks.get(), oks.get(), cancels.get()),
        (1, 0, 1),
        "Enter on a body button clicks it and does not confirm"
    );
    press(cx, "escape");
    assert_eq!(cancels.get(), 2);

    open(cx);
    press(cx, "tab");
    press(cx, "enter");
    assert_eq!(
        (oks.get(), cancels.get()),
        (1, 2),
        "Tab then Enter confirms"
    );

    open(cx);
    let ok = cx.debug_bounds("confirm-footer-ok").unwrap();
    cx.simulate_click(ok.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!((oks.get(), cancels.get()), (2, 2), "clicking OK confirms");
}

#[gpui::test]
fn dialog_footer_enter_on_the_focused_cancel_does_not_confirm(cx: &mut gpui::TestAppContext) {
    let cx = dialog_window(cx);
    let (oks, cancels) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let open = |cx: &mut gpui::VisualTestContext| {
        let (oks, cancels) = (oks.clone(), cancels.clone());
        cx.update(|window, cx| {
            window.open_wallet_dialog(cx, move |dialog, _, _| {
                let (oks, cancels) = (oks.clone(), cancels.clone());
                dialog
                    .title("Sign?")
                    .footer(crate::root::ui_helpers::dialog_footer("Sign", true))
                    .on_ok(move |_, _, _| {
                        oks.set(oks.get() + 1);
                        true
                    })
                    .on_cancel(move |_, _, _| {
                        cancels.set(cancels.get() + 1);
                        true
                    })
            });
        });
        settle(cx);
    };

    open(cx);
    press(cx, "enter");
    assert_eq!(
        (oks.get(), cancels.get()),
        (1, 0),
        "the action holds initial focus, so Enter confirms"
    );

    open(cx);
    press(cx, "tab");
    press(cx, "enter");
    assert_eq!(
        (oks.get(), cancels.get()),
        (1, 1),
        "Cancel follows the action in tab order, and Enter there cancels"
    );
}

#[test]
fn restore_range_respects_batch_and_derivation_limits() {
    assert_eq!(restore_range(" 12 ", "64"), Ok(12..76));
    assert_eq!(restore_range("2147483647", "1"), Ok(2147483647..2147483648));
    for (start, count) in [
        ("0", "0"),
        ("0", "65"),
        ("0", "200"),
        ("0", ""),
        ("0", "4294967295"),
        ("-1", "1"),
        ("", "1"),
        ("2147483648", "1"),
        ("2147483647", "2"),
    ] {
        assert!(restore_range(start, count).is_err(), "{start}, {count}");
    }
}

/// The reward claim form disables its action during every estimate.
#[gpui::test]
fn focus_on_appear_survives_disabling_without_stealing_focus(cx: &mut gpui::TestAppContext) {
    let cx = dialog_window(cx);
    let ready = Rc::new(Cell::new(false));
    let (reviews, toggles) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    cx.update(|window, cx| {
        let (ready, reviews, toggles) = (ready.clone(), reviews.clone(), toggles.clone());
        window.open_wallet_dialog(cx, move |dialog, _, _| {
            let (reviews, toggles) = (reviews.clone(), toggles.clone());
            dialog
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .child(
                    gpui_component::checkbox::Checkbox::new("reward")
                        .on_click(move |_, _, _| toggles.set(toggles.get() + 1)),
                )
                .child(ui::dialog::focus_on_appear(
                    "review-focus",
                    ui::controls::app_button("review", "Review")
                        .disabled(!ready.get())
                        .on_click(move |_, _, _| reviews.set(reviews.get() + 1)),
                ))
        });
    });
    let set_ready = |value: bool, cx: &mut gpui::VisualTestContext| {
        ready.set(value);
        cx.update(|window, _| window.refresh());
        settle(cx);
    };
    settle(cx);

    press(cx, "enter");
    assert_eq!(reviews.get(), 0);
    set_ready(true, cx);
    press(cx, "enter");
    assert_eq!((reviews.get(), toggles.get()), (1, 0));

    press(cx, "shift-tab");
    set_ready(false, cx);
    set_ready(true, cx);
    press(cx, "enter");
    assert_eq!(
        (reviews.get(), toggles.get()),
        (1, 1),
        "Enter still goes to the checkbox after a new estimate"
    );
}

#[gpui::test]
fn focused_action_takes_focus_over_or_in_place_of_another_dialog(cx: &mut gpui::TestAppContext) {
    let cx = dialog_window(cx);
    let oks = Rc::new(Cell::new(0));
    // The body's button comes first in tab order, so Enter confirms only on the focused action.
    let open = |window: &mut Window, cx: &mut gpui::App| {
        let oks = oks.clone();
        window.open_wallet_dialog(cx, move |dialog, _, _| {
            let oks = oks.clone();
            dialog
                .child(ui::controls::app_button("body", "Body"))
                .footer(ui::dialog::focused_action_footer(
                    gpui_component::button::Button::new("cancel").label("Cancel"),
                    gpui_component::button::Button::new("ok").label("OK"),
                ))
                .on_ok(move |_, _, _| {
                    oks.set(oks.get() + 1);
                    true
                })
        });
    };
    cx.update(|window, cx| open(window, cx));
    settle(cx);

    cx.update(|window, cx| open(window, cx));
    settle(cx);
    press(cx, "enter");
    assert_eq!(oks.get(), 1, "a dialog opened over another takes focus");

    cx.update(|window, cx| {
        gpui_component::WindowExt::close_dialog(window, cx);
        open(window, cx);
    });
    settle(cx);
    press(cx, "enter");
    assert_eq!(
        oks.get(),
        2,
        "a dialog opened as the previous one closes takes focus"
    );
}
