use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, KeyUpEvent, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px, rgb,
};
#[cfg(feature = "hardware")]
use gpui_component::input::InputState;
use gpui_component::{
    Disableable, Sizable, alert::Alert, button::ButtonVariants, spinner::Spinner, v_flex,
};
use ui::controls::{app_button, app_muted_shimmer_text, app_muted_text, app_notice};
#[cfg(feature = "hardware")]
use ui::controls::{app_masked_input, app_strong_text};
use ui::dialog::{cancel_button, focus_on_appear};
use ui::theme;

use super::super::summary_view::{
    render_spend_authorization_details, render_spend_authorization_lifetime_row,
    render_spend_authorization_payload, render_spend_authorization_steps,
    render_spend_authorization_summary, render_step_strip,
};
use super::super::{
    SPEND_AUTHORIZATION_DETAILS_TOGGLE, SPEND_AUTHORIZATION_ROW_GROUP_TOGGLE,
    SpendAuthorizationIntent, SpendAuthorizationSummary, compact_spend_review,
    secondary_dialog_content_width, spend_authorization_dialog_body,
    spend_authorization_dialog_width, spend_review_height,
};
use super::SpendAuthorizationDialogContent;
use crate::root::device_auth::{
    DeviceAuthMethod, device_auth_buttons, masked_input_with_device_auth,
};

impl SpendAuthorizationDialogContent {
    fn toggle_payload(&mut self, cx: &mut Context<'_, Self>) {
        self.payload_open = !self.payload_open;
        cx.notify();
    }

    fn toggle_row_group(&mut self, cx: &mut Context<'_, Self>) {
        self.row_group_open = !self.row_group_open;
        cx.notify();
    }

    fn toggle_details(&mut self, cx: &mut Context<'_, Self>) {
        self.details_open = !self.details_open;
        cx.notify();
    }

    const fn controls_disabled(&self) -> bool {
        self.pending || self.cancelled || self.device_auth_pending
    }

    fn submit_label(&self) -> String {
        if self.public_passphrase {
            return "Continue".into();
        }
        if self.device_step {
            if !self.pending && self.error.is_some() {
                return "Try again".into();
            }
        } else if let Some(role) = self.vault_role {
            return format!("Unlock {role}");
        }
        self.summary.confirm_label.to_string()
    }

    // Wait for release before focusing the device action. X11 can repeat
    // Enter without marking it held, even after the password input is gone.
    fn release_password_enter(
        &mut self,
        event: &KeyUpEvent,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if event.keystroke.key == "enter" && self.password_enter_down {
            self.password_enter_down = false;
            cx.notify();
        }
    }

    fn focus_device_action(&self, cx: &App) -> bool {
        if self.password_enter_down || self.public_passphrase {
            return false;
        }
        !matches!(
            self.intent,
            SpendAuthorizationIntent::WalletConnectRequest { .. }
        ) && !self
            .root
            .read(cx)
            .current_session_needs_trezor_app_passphrase()
    }

    /// Keep the footer outside the scroll area.
    pub(in crate::root::spend_authorization) fn render_footer(
        &self,
        dialog: &Entity<Self>,
        cx: &App,
    ) -> gpui::Div {
        let footer = div().flex().flex_wrap().justify_end().gap_2();
        if self.invalid {
            return footer.child(cancel_button(app_button(
                "wallet-spend-auth-close",
                "Close",
            )));
        }
        let (submit_id, cancel_id) = if self.device_step {
            (
                "wallet-hardware-spend-auth-submit",
                "wallet-hardware-spend-auth-cancel",
            )
        } else {
            ("wallet-spend-auth-submit", "wallet-spend-auth-cancel")
        };
        let dialog = dialog.clone();
        let device_step = self.device_step;
        let public_passphrase = self.public_passphrase;
        let submit = app_button(submit_id, self.submit_label())
            .primary()
            .flex_none()
            .loading(self.pending && !self.device_step)
            .disabled(self.controls_disabled())
            .on_click(move |_event, window, cx| {
                dialog.update(cx, |dialog, cx| {
                    if dialog.device_step == device_step
                        && dialog.public_passphrase == public_passphrase
                    {
                        dialog.submit(window, cx);
                    }
                });
            });
        let cancel = cancel_button(app_button(cancel_id, "Cancel").flex_none());
        if !self.device_step {
            return footer.child(cancel).child(submit);
        }
        let submit = if self.focus_device_action(cx) {
            focus_on_appear("wallet-hardware-spend-auth-submit-focus", submit).into_any_element()
        } else {
            submit.into_any_element()
        };
        // Put the device action first in tab order and Cancel to its left.
        footer
            .flex_row_reverse()
            .justify_end()
            .child(submit)
            .child(cancel)
    }
}

impl gpui::Render for SpendAuthorizationDialogContent {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let dialog = cx.entity();
        let payload_dialog = dialog.clone();
        let payload = self.summary.payload.as_ref().map(|payload| {
            render_spend_authorization_payload(payload, self.payload_open, move |_, _, cx| {
                payload_dialog.update(cx, Self::toggle_payload);
            })
        });
        let disclosure = |id, details, open, toggle: fn(&mut Self, &mut Context<'_, Self>)| {
            let dialog = dialog.clone();
            render_spend_authorization_details(
                id,
                details,
                open,
                move |_, _, cx| dialog.update(cx, toggle),
                cx,
            )
            .into_any_element()
        };
        let row_group = self.summary.row_group.as_ref().map(|group| {
            disclosure(
                SPEND_AUTHORIZATION_ROW_GROUP_TOGGLE,
                group,
                self.row_group_open,
                Self::toggle_row_group,
            )
        });
        let details = self.summary.details.as_ref().map(|details| {
            disclosure(
                SPEND_AUTHORIZATION_DETAILS_TOGGLE,
                details,
                self.details_open,
                Self::toggle_details,
            )
        });
        let review = render_spend_authorization_dialog_body(&self.summary, row_group, details, cx)
            .track_focus(&self.unarmed_focus)
            .children(payload);
        let width = secondary_dialog_content_width(spend_authorization_dialog_width(window));
        if self.review_authorization.is_some() && !self.invalid {
            return spend_authorization_dialog_body(review, width, window);
        }
        #[cfg(feature = "hardware")]
        let pin_visible = self.pin_prompt_current(cx);
        #[cfg(not(feature = "hardware"))]
        let pin_visible = false;
        let form = v_flex().w_full().max_w(width).flex_none().gap_2();
        let form = self.render_credentials(form, &dialog, pin_visible, cx);
        let form = form.when_some(self.error.as_ref(), |this, error| {
            this.child(
                app_muted_text(error.to_string())
                    .whitespace_normal()
                    .text_color(rgb(theme::DANGER))
                    .debug_selector(|| "wallet-spend-auth-error".into()),
            )
        });
        let short_review = self.multiple_steps && spend_review_height(window) < px(400.);
        let scroll_body = compact_spend_review(window) || short_review;
        let body = if scroll_body || pin_visible {
            // With little room or an active PIN matrix, scroll the whole body.
            review.flex_none().max_w(width).child(form)
        } else {
            spend_authorization_dialog_body(review, width, window).child(form)
        };
        body.capture_key_up(cx.listener(Self::release_password_enter))
    }
}

impl SpendAuthorizationDialogContent {
    fn render_credentials(
        &self,
        mut form: gpui::Div,
        dialog: &Entity<Self>,
        pin_visible: bool,
        cx: &App,
    ) -> gpui::Div {
        if self.invalid {
            return form;
        }
        if self.multiple_steps
            && let Some(role) = self.vault_role
        {
            let labels = [
                format!("Unlock {role}").into(),
                self.summary.confirm_label.as_ref().into(),
            ];
            let current = if self.device_step { 2 } else { 1 };
            form = form.child(
                render_step_strip(current, &labels)
                    .debug_selector(|| "wallet-spend-auth-credentials".into()),
            );
        }
        if self.device_step {
            self.render_device_entry(form, pin_visible, cx)
        } else {
            self.render_password_entry(form, dialog)
        }
    }

    /// The password input with its device-auth buttons, the lifetime row, and the Apple Watch
    /// note when Apple Watch is offered, added to `container`.
    fn render_password_entry(
        &self,
        container: gpui::Div,
        device_auth_dialog: &Entity<Self>,
    ) -> gpui::Div {
        let device_auth_dialog = device_auth_dialog.clone();
        container
            .child(masked_input_with_device_auth(
                &self.password_input,
                self.controls_disabled(),
                device_auth_buttons(
                    self.device_auth.as_ref(),
                    "wallet-spend-auth-touch-id",
                    self.device_auth_pending,
                    self.pending || self.cancelled,
                    move |method, window, cx| {
                        device_auth_dialog.update(cx, |dialog, cx| {
                            dialog.submit_with_device_auth(method, window, cx);
                        });
                    },
                ),
            ))
            .when(self.reusable, |this| {
                let label = self.vault_role.map_or_else(
                    || "Remember authorization".to_owned(),
                    |role| format!("Remember {role} unlock"),
                );
                this.child(render_spend_authorization_lifetime_row(
                    &self.lifetime_select,
                    self.controls_disabled(),
                    label,
                ))
                .when(self.lifetime.requires_reusable_authorization_warning(), |this| {
                    let warning = self.vault_role.map_or_else(
                        || "Spending remains authorized for the selected lifetime without re-entering the password. Only use this on a trusted device.".to_owned(),
                        |role| format!("The password used for the {role} can authorize other eligible spends in this wallet for the selected lifetime. Device approval is still required for private spends."),
                    );
                    this.child(Alert::warning("wallet-spend-auth-session-warning", warning).small())
                })
            })
            .when(
                self.device_auth
                    .as_ref()
                    .is_some_and(|prompt| prompt.includes(DeviceAuthMethod::AppleWatch)),
                |this| {
                    this.child(
                        app_muted_text("Apple Watch always authorizes only this spend.")
                            .text_xs()
                            .whitespace_normal(),
                    )
                },
            )
    }

    fn render_device_entry(&self, form: gpui::Div, pin_visible: bool, cx: &App) -> gpui::Div {
        let device = self.device_label.unwrap_or("hardware wallet");
        #[cfg(feature = "hardware")]
        let form = {
            let root = self.root.read(cx);
            form.when(
                self.public_passphrase || root.current_session_needs_trezor_app_passphrase(),
                |this| {
                    this.child(render_trezor_app_passphrase(
                        &root.hardware_profile.trezor_app_passphrase_input,
                        self.pending,
                    ))
                },
            )
            .when_some(
                root.hardware_profile_unlock
                    .trezor_pin_matrix_prompt
                    .as_ref()
                    .filter(|_| pin_visible),
                |this, prompt| {
                    this.child(crate::root::vault_ui::render_trezor_pin_matrix_prompt(
                        &self.root, prompt,
                    ))
                },
            )
        };
        #[cfg(not(feature = "hardware"))]
        let _ = (pin_visible, cx);
        if self.pending {
            form.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Spinner::new().small())
                    .child(app_muted_shimmer_text(format!("Waiting for {device}…"))),
            )
        } else if self.public_passphrase {
            form
        } else {
            form.child(
                app_muted_text(format!(
                    "Connect and unlock your {device} to approve key derivation."
                ))
                .whitespace_normal(),
            )
        }
    }
}

/// Both authorization routes show the wallet's warnings before any community interpretation.
fn render_spend_authorization_dialog_body(
    summary: &SpendAuthorizationSummary,
    row_group: Option<AnyElement>,
    details: Option<AnyElement>,
    cx: &App,
) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_3()
        .children(summary.steps.as_ref().map(render_spend_authorization_steps))
        .when(!summary.detail.is_empty(), |this| {
            this.child(app_muted_text(summary.detail.to_string()).whitespace_normal())
        })
        .child(render_spend_authorization_summary(
            summary, row_group, details, cx,
        ))
        .when_some(summary.context.as_ref(), |this, context| {
            this.child(app_muted_text(context.to_string()).whitespace_normal())
        })
        .when_some(summary.notice.as_ref(), |this, (tone, text)| {
            this.child(app_notice(*tone, text.to_string(), cx))
        })
        .children(summary.warnings.iter().enumerate().map(|(index, warning)| {
            Alert::warning(
                SharedString::from(format!("wallet-spend-auth-warning-{index}")),
                warning.to_string(),
            )
            .small()
        }))
        .when_some(
            summary.community_description.as_deref(),
            |this, description| this.child(description.render_section("authorization-community")),
        )
}

/// The Trezor app passphrase prompt, shown when the Trezor session expired.
#[cfg(feature = "hardware")]
fn render_trezor_app_passphrase(input: &Entity<InputState>, pending: bool) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(app_strong_text("Trezor app passphrase"))
        .child(
            app_muted_text(
                "The Trezor session expired. Enter the passphrase for the wallet you intend to spend from.",
            )
            .whitespace_normal(),
        )
        .child(app_masked_input(input, pending))
}
