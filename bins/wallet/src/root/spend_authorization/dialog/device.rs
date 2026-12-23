use gpui::{Context, Window};
use wallet_ops::{DesktopPrivateSpendAuthorization, vault::HardwareProfileSession};

use super::super::hardware::hardware_spend_authorization_error_message;
use super::{AuthorizedSpend, SpendAuthorizationDialogContent};

impl SpendAuthorizationDialogContent {
    fn finish_swap(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let passphrase = self
            .root
            .update(cx, |root, cx| root.capture_swap_passphrase(window, cx));
        if passphrase.is_none() && self.root.read(cx).swap_source_prompt(&self.intent) {
            self.error = Some("Enter the Trezor passphrase to continue.".into());
            cx.notify();
            return;
        }
        if let Some(mut approved) = self.swap_approval.take() {
            approved.passphrase = passphrase;
            self.finish(approved, window, cx);
        }
    }

    pub(super) fn pin_prompt_current(&self, cx: &gpui::App) -> bool {
        let root = self.root.read(cx);
        self.pin_generation
            .is_some_and(|generation| root.hardware_profile_action_is_current(generation))
            && root
                .hardware_profile_unlock
                .trezor_pin_matrix_prompt
                .is_some()
    }

    pub(super) fn stop_pin_prompts(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(generation) = self.pin_generation.take() {
            self.root
                .update(cx, |root, cx| root.end_trezor_pin_prompts(generation, cx));
        }
    }

    pub(super) fn start_device(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.public_passphrase {
            self.finish_swap(window, cx);
            return;
        }
        #[cfg(debug_assertions)]
        if let Some(message) = super::fixture_refusal(&self.intent) {
            self.error = Some(message);
            cx.notify();
            return;
        }
        let Some(terms) = self.terms.as_ref() else {
            return;
        };
        let Some(device) = terms.device() else { return };
        let payer = terms.executor_payer().zip(self.software.as_ref());
        let task = self.root.update(cx, |root, cx| {
            let provider = device.uses_trezor().then(|| {
                let (generation, provider) = root.start_trezor_pin_prompts(window, cx);
                self.pin_generation = Some(generation);
                provider
            });
            root.start_hardware_spend_authorization_task(device, payer, provider, window, cx)
        });
        let join = match task {
            Ok(join) => join,
            Err(error) => {
                self.stop_pin_prompts(cx);
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.pending = true;
        self.worker = Some(join.abort_handle());
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = join.await;
            let _ = this.update_in(cx, |dialog, window, cx| match result {
                Ok(Ok((authorization, destination, session))) => {
                    dialog.accept_hardware(authorization, destination, session, window, cx);
                }
                Ok(Err(error)) => dialog.hardware_failed(
                    hardware_spend_authorization_error_message(&error),
                    window,
                    cx,
                ),
                Err(_) => dialog.hardware_failed(
                    "Hardware spend authorization failed. Try again.".into(),
                    window,
                    cx,
                ),
            });
        })
        .detach();
    }

    pub(in crate::root::spend_authorization) fn hardware_failed(
        &mut self,
        message: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !std::mem::take(&mut self.pending) || !self.check_current(window, cx) {
            return;
        }
        self.worker = None;
        self.stop_pin_prompts(cx);
        self.root.update(cx, |root, cx| {
            root.discard_review_trezor_session_if_stale(
                &message,
                self.intent.gateway_execution(),
                cx,
            );
        });
        self.error = Some(message.into());
        self.focus_password(window, cx);
        cx.notify();
    }

    pub(in crate::root::spend_authorization) fn accept_hardware(
        &mut self,
        authorization: DesktopPrivateSpendAuthorization,
        destination: Option<DesktopPrivateSpendAuthorization>,
        session: HardwareProfileSession,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !std::mem::take(&mut self.pending) || !self.approve(window, cx) {
            return;
        }
        self.worker = None;
        self.stop_pin_prompts(cx);
        self.root.update(cx, |root, cx| {
            root.refresh_active_hardware_profile_session(session, cx);
        });
        if !self.check_current(window, cx) {
            return;
        }
        let approved = AuthorizedSpend {
            authorization,
            destination,
            software: self.software.take(),
            passphrase: None,
        };
        if self.root.read(cx).swap_source_prompt(&self.intent) {
            self.swap_approval = Some(approved);
            self.public_passphrase = true;
            self.focus_password(window, cx);
            cx.notify();
        } else {
            self.finish(approved, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::root::spend_authorization::{
        SpendAuthorizationIntent,
        tests::mixed::review::{review, with_wallet},
    };
    use gpui_component::WindowExt as _;
    use wallet_ops::hardware::trezor::TrezorPinMatrixRequestKind;

    #[gpui::test]
    fn late_pin_request_after_removal_cannot_reach_the_next_review(cx: &mut gpui::TestAppContext) {
        with_wallet(cx, true, |root, cx, _| {
            let intent = root.update_in(cx, |root, window, cx| {
                let key = root.install_test_send("account-1", window, cx);
                root.send_forms.get_mut(&key).unwrap().delivery_mode =
                    crate::root::DeliveryMode::ManualCalldata;
                SpendAuthorizationIntent::PrivateSend(key, None, None, None, None, None)
            });
            let dialog = review(root, cx, intent.clone());
            let provider = dialog.update_in(cx, |dialog, window, cx| {
                let (generation, provider) =
                    root.update(cx, |root, cx| root.start_trezor_pin_prompts(window, cx));
                dialog.pin_generation = Some(generation);
                dialog.pending = true;
                window.close_all_dialogs(cx);
                provider
            });
            cx.run_until_parked();
            let _replacement = review(root, cx, intent);
            let request = std::thread::spawn(move || provider(TrezorPinMatrixRequestKind::Current));
            let deadline = Instant::now() + Duration::from_secs(5);
            while !request.is_finished() {
                cx.run_until_parked();
                assert!(root.read_with(cx, |root, _| {
                    root.hardware_profile_unlock
                        .trezor_pin_matrix_prompt
                        .is_none()
                }));
                assert!(
                    Instant::now() < deadline,
                    "dismissed review left a PIN request blocked"
                );
                std::thread::yield_now();
            }
            assert!(request.join().unwrap().is_err());
        });
    }
}
