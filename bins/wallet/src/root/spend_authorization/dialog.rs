#[cfg(feature = "hardware")]
mod device;
mod render;

use super::super::device_auth::{
    DEVICE_AUTH_REASON_SPEND, DeviceAuthMethod, DeviceAuthPassword, DeviceAuthPrompt,
};
use super::super::{WalletRoot, new_masked_input};
use super::summary_view::new_spend_authorization_lifetime_select;
use super::{
    AuthorizedSpend, AutoLockTimestamp, ReviewStart, ReviewTerms, SpendAuthorizationCache,
    SpendAuthorizationIntent, SpendAuthorizationLifetime, SpendAuthorizationLifetimeSelect,
    SpendAuthorizationSummary, VaultRole,
};
use gpui::{Context, Entity, Focusable, Window};
use gpui_component::{
    WindowExt,
    input::{InputEvent, InputState},
    select::{SearchableVec, SelectEvent},
};
use std::cell::Cell;
use std::rc::Weak;
use std::sync::Arc;
use wallet_ops::{DesktopPrivateSpendAuthorization, vault::VaultError};
use zeroize::Zeroizing;

pub(super) struct SpendAuthorizationDialogContent {
    root: Entity<WalletRoot>,
    intent: SpendAuthorizationIntent,
    summary: SpendAuthorizationSummary,
    pub(super) password_input: Entity<InputState>,
    // gpui-component focuses a new dialog's first control unless something inside holds focus.
    unarmed_focus: gpui::FocusHandle,
    password_enter_down: bool,
    pub(super) lifetime: SpendAuthorizationLifetime,
    pub(super) lifetime_select: Entity<SpendAuthorizationLifetimeSelect>,
    payload_open: bool,
    row_group_open: bool,
    details_open: bool,
    pub(super) error: Option<Arc<str>>,
    pub(super) pending: bool,
    cancelled: bool,
    pub(super) review_authorization: Option<DesktopPrivateSpendAuthorization>,
    pub(super) device_auth: Option<DeviceAuthPrompt>,
    pub(super) device_auth_pending: bool,
    pub(super) dialog_id: Option<gpui_component::dialog::DialogId>,
    lease: Weak<Cell<bool>>,
    terms: Option<Box<ReviewTerms>>,
    pub(super) device_step: bool,
    pub(super) multiple_steps: bool,
    pub(super) vault_role: Option<&'static str>,
    pub(super) reusable: bool,
    device_label: Option<&'static str>,
    public_passphrase: bool,
    pub(super) invalid: bool,
    software: Option<DesktopPrivateSpendAuthorization>,
    pub(super) grant: Option<SpendAuthorizationCache>,
    fresh_lifetime: Option<SpendAuthorizationLifetime>,
    #[cfg(feature = "hardware")]
    swap_approval: Option<AuthorizedSpend>,
    #[cfg(feature = "hardware")]
    worker: Option<tokio::task::AbortHandle>,
    #[cfg(feature = "hardware")]
    pin_generation: Option<u64>,
}

#[cfg(debug_assertions)]
fn fixture_refusal(intent: &SpendAuthorizationIntent) -> Option<Arc<str>> {
    let SpendAuthorizationIntent::WalletConnectRequest { request_key, .. } = intent else {
        return None;
    };
    crate::root::walletconnect::is_fixture_walletconnect_key(request_key)
        .then(|| "The debug UI fixture's request can't be approved.".into())
}

impl SpendAuthorizationDialogContent {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        root: Entity<WalletRoot>,
        intent: SpendAuthorizationIntent,
        summary: SpendAuthorizationSummary,
        start: ReviewStart,
        initial_lifetime: SpendAuthorizationLifetime,
        lease: Weak<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let password_input = new_masked_input(window, cx, "Vault password");
        cx.subscribe_in(
            &password_input,
            window,
            |this, _input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. }
                    if !this.device_step && this.review_authorization.is_none() =>
                {
                    this.password_enter_down = this.multiple_steps;
                    this.submit(window, cx);
                }
                InputEvent::Change
                    if !this.invalid
                        && !this.device_step
                        && !this.password_input.read(cx).value().is_empty() =>
                {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        let lifetime_select = new_spend_authorization_lifetime_select(initial_lifetime, window, cx);
        cx.subscribe(
            &lifetime_select,
            |this, _select, event: &SelectEvent<SearchableVec<SpendAuthorizationLifetime>>, cx| {
                if let SelectEvent::Confirm(Some(lifetime)) = event {
                    this.set_lifetime(*lifetime, cx);
                }
            },
        )
        .detach();
        let (terms, software, review_authorization, device_label, vault_role, reusable) =
            match start {
                ReviewStart::Review {
                    terms,
                    cached,
                    prepared,
                } => {
                    let role = terms.vault_role();
                    let label = match role {
                        Some(VaultRole::GasPayer | VaultRole::ExecutorPayer) => Some("gas payer"),
                        Some(VaultRole::SwapSource) => Some("swap source"),
                        _ => None,
                    };
                    let device = terms.device_label();
                    (
                        Some(terms),
                        cached.map(|value| *value),
                        prepared.map(|value| *value),
                        device,
                        label,
                        role != Some(VaultRole::ExecutorPayer),
                    )
                }
                #[cfg(all(debug_assertions, feature = "hardware"))]
                ReviewStart::Fixture(fixture) => (
                    None,
                    None,
                    None,
                    Some("Ledger"),
                    Some(fixture.role),
                    fixture.reusable,
                ),
            };
        let multiple_steps = device_label.is_some() && vault_role.is_some() && software.is_none();
        let device_step = device_label.is_some() && !multiple_steps;
        let summary = if let Some(label) = device_label {
            summary.with_hardware_review(
                label,
                matches!(
                    intent,
                    SpendAuthorizationIntent::WalletConnectRequest { .. }
                ),
            )
        } else {
            summary
        };
        if device_step {
            intent.device_attention();
        } else if review_authorization.is_none() {
            intent.private_attention(
                "Authorize in the desktop app",
                "Enter your vault password in the desktop app to continue.",
            );
        }
        Self {
            terms,
            software,
            device_label,
            vault_role,
            reusable,
            multiple_steps,
            device_step,
            invalid: false,
            public_passphrase: false,
            grant: None,
            fresh_lifetime: None,
            #[cfg(feature = "hardware")]
            swap_approval: None,
            #[cfg(feature = "hardware")]
            worker: None,
            #[cfg(feature = "hardware")]
            pin_generation: None,
            root,
            intent,
            summary,
            password_input,
            unarmed_focus: cx.focus_handle(),
            password_enter_down: false,
            lifetime: initial_lifetime,
            lifetime_select,
            payload_open: false,
            row_group_open: false,
            details_open: false,
            error: None,
            pending: false,
            cancelled: false,
            review_authorization,
            device_auth: None,
            device_auth_pending: false,
            lease,
            dialog_id: None,
        }
    }

    fn is_open(&self) -> bool {
        !self.cancelled && self.lease.upgrade().is_some_and(|open| open.get())
    }

    pub(super) fn focus_password(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // Leave prepared terms focused on no control. A repeat from the previous
        // password submission must never arm the new approval button.
        if !self.is_open() {
            return;
        }
        if self.device_step {
            self.unarmed_focus.focus(window, cx);
            #[cfg(feature = "hardware")]
            if !matches!(
                self.intent,
                SpendAuthorizationIntent::WalletConnectRequest { .. }
            ) {
                self.root.update(cx, |_, cx| {
                    WalletRoot::focus_trezor_app_passphrase_on_open(window, cx);
                });
            }
        } else if self.review_authorization.is_none() && !super::compact_spend_review(window) {
            self.password_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        } else {
            self.unarmed_focus.focus(window, cx);
        }
    }

    pub(super) fn check_current(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if !self.is_open() {
            return false;
        }
        if let Some(terms) = &self.terms
            && let Err(message) = terms.check(self.root.read(cx), &self.intent, cx)
        {
            self.invalidate(message, window, cx);
            return false;
        }
        true
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if !self.check_current(window, cx) {
            return false;
        }
        if !self.intent.approve_gateway_review(self.root.read(cx)) {
            self.invalidate(
                "The transaction is no longer awaiting approval.".into(),
                window,
                cx,
            );
            return false;
        }
        true
    }

    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.pending || self.device_auth_pending || !self.check_current(window, cx) {
            return;
        }
        if let Some(authorization) = self.review_authorization.take() {
            self.finish(AuthorizedSpend::new(authorization), window, cx);
            return;
        }
        if self.device_step {
            #[cfg(all(debug_assertions, feature = "hardware"))]
            if self.terms.is_none() {
                self.invalidate("The selected account changed. Close this dialog and review the transaction again.".into(),window,cx);
                return;
            }
            #[cfg(feature = "hardware")]
            self.start_device(window, cx);
            return;
        }
        let password = Zeroizing::new(self.password_input.read(cx).value().to_string());
        self.password_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if password.trim().is_empty() {
            self.error = Some(Arc::from(
                "Enter the vault password to authorize this spend",
            ));
            cx.notify();
            return;
        }

        #[cfg(all(debug_assertions, feature = "hardware"))]
        if self.terms.is_none() {
            if password.as_str() == "fixture" {
                self.advance_to_device(window, cx);
            } else {
                self.error = Some("Incorrect vault password. Try again.".into());
                self.focus_password(window, cx);
                cx.notify();
            }
            return;
        }
        self.submit_password(password, self.lifetime, window, cx);
    }

    fn submit_with_device_auth(
        &mut self,
        method: DeviceAuthMethod,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.pending
            || self.device_step
            || !self.check_current(window, cx)
            || self.device_auth_pending
            || self.review_authorization.is_some()
        {
            return;
        }
        let Some(prompt) = self.device_auth.clone() else {
            return;
        };
        self.device_auth_pending = true;
        self.error = None;
        cx.notify();
        prompt.run(
            method,
            DEVICE_AUTH_REASON_SPEND,
            window,
            cx,
            move |dialog, outcome, window, cx| {
                dialog.finish_device_auth(method, outcome, window, cx);
            },
        );
    }

    pub(super) fn finish_device_auth(
        &mut self,
        method: DeviceAuthMethod,
        outcome: DeviceAuthPassword,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !std::mem::take(&mut self.device_auth_pending) || !self.check_current(window, cx) {
            return;
        }
        match outcome {
            DeviceAuthPassword::Password(password) => {
                // Watch approval is for this action only. It must never seed
                // the reusable password authorization cache.
                let lifetime = match method {
                    DeviceAuthMethod::AppleWatch => SpendAuthorizationLifetime::Once,
                    DeviceAuthMethod::TouchId => self.lifetime,
                };
                self.submit_password(password, lifetime, window, cx);
            }
            DeviceAuthPassword::Cancelled => self.focus_password(window, cx),
            DeviceAuthPassword::Failed(message) => {
                self.device_auth = self
                    .device_auth
                    .take()
                    .and_then(|prompt| prompt.without(method));
                self.error = Some(message);
                self.focus_password(window, cx);
            }
        }
        cx.notify();
    }

    fn password_store(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) -> Option<Arc<wallet_ops::vault::DesktopVaultStore>> {
        if !self.is_open() {
            return None;
        }
        #[cfg(debug_assertions)]
        if let Some(message) = fixture_refusal(&self.intent) {
            self.error = Some(message);
            cx.notify();
            return None;
        }
        let store = self.root.read(cx).vault_store.clone();
        if store.is_none() {
            self.error = Some("Wallet vault storage is unavailable".into());
            cx.notify();
        }
        store
    }

    fn submit_password(
        &mut self,
        password: Zeroizing<String>,
        lifetime: SpendAuthorizationLifetime,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.check_current(window, cx) {
            return;
        }
        let Some(store) = self.password_store(cx) else {
            return;
        };
        let root = self.root.read(cx);
        // Check the password before dismissing the review or starting an operation.
        // The operation still obtains its own scoped spend grant when it runs.
        let join = root.runtime.spawn_blocking(move || {
            store.create_spend_grant(&password).map(drop)?;
            let validated_at = AutoLockTimestamp::now();
            WalletRoot::renew_device_auth(&store, &password);
            Ok::<_, VaultError>((password, validated_at))
        });
        self.pending = true;
        self.error = None;
        let root = self.root.downgrade();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = match join.await {
                Ok(result) => result.map_err(|error| match error {
                    VaultError::UnlockFailed => Arc::from("Incorrect vault password. Try again."),
                    error => error.to_string().into(),
                }),
                Err(_) => Err("Password check failed. Try again.".into()),
            };
            // Password verification can reseal device enrollments even after the review closes.
            let _ = root.update(cx, |root, cx| {
                root.refresh_device_auth_status();
                cx.notify();
            });
            let _ = this.update_in(cx, |dialog, window, cx| {
                if !std::mem::take(&mut dialog.pending) || !dialog.check_current(window, cx) {
                    return;
                }
                match result {
                    Ok((password, validated_at)) => {
                        dialog.accept_password(password, lifetime, validated_at, window, cx);
                    }
                    Err(error) => {
                        dialog
                            .root
                            .update(cx, WalletRoot::clear_spend_authorization);
                        dialog.error = Some(error);
                        dialog.focus_password(window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn accept_password(
        &mut self,
        password: Zeroizing<String>,
        lifetime: SpendAuthorizationLifetime,
        validated_at: AutoLockTimestamp,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.device_step || !self.approve(window, cx) {
            return;
        }
        let root = self.root.read(cx);
        let authorization = match root.desktop_spend_authorization(password.clone()) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.invalidate(error.to_string(), window, cx);
                return;
            }
        };
        if self.reusable {
            self.fresh_lifetime = Some(lifetime);
            self.grant = SpendAuthorizationCache::new(
                password,
                lifetime,
                root.current_spend_authorization_scope(),
                validated_at,
            );
        }
        self.password_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if self.device_label.is_some() {
            self.software = Some(authorization);
            self.advance_to_device(window, cx);
        } else {
            self.finish(AuthorizedSpend::new(authorization), window, cx);
        }
    }

    fn advance_to_device(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.device_step = true;
        self.error = None;
        self.intent.device_attention();
        self.focus_password(window, cx);
        cx.notify();
    }

    fn finish(
        &mut self,
        approved: AuthorizedSpend,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.approve(window, cx) {
            return;
        }
        self.cancelled = true;
        let intent = self.intent.clone();
        if let Some(id) = self.dialog_id.take() {
            window.close_dialog_by_id(id, cx);
        }
        self.root.update(cx, |root, cx| {
            if let Some(lifetime) = self.fresh_lifetime.take() {
                root.publish_spend_grant(lifetime, self.grant.take(), cx);
            }
            root.dispatch_spend(intent, approved, window, cx);
        });
    }

    fn discard(&mut self, cx: &mut Context<'_, Self>) {
        self.cancelled = true;
        self.pending = false;
        self.device_auth_pending = false;
        self.review_authorization = None;
        self.software = None;
        self.grant = None;
        self.fresh_lifetime = None;
        #[cfg(feature = "hardware")]
        {
            self.stop_pin_prompts(cx);
            self.swap_approval = None;
            if let Some(worker) = self.worker.take() {
                worker.abort();
            }
        }
        cx.notify();
    }

    fn invalidate(&mut self, message: String, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.discard(cx);
        self.clear_inputs(window, cx);
        self.invalid = true;
        self.error = Some(message.into());
        self.root.update(cx, |root, cx| {
            root.invalidate_spend_authorization(&self.intent, cx);
        });
    }

    fn clear_inputs(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.password_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if self.device_step {
            self.root.update(cx, |root, cx| {
                root.clear_trezor_app_passphrase_input(window, cx);
            });
        }
    }

    pub(super) fn removed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.cancelled {
            self.clear_inputs(window, cx);
            self.cancel(cx);
        }
    }

    pub(super) fn cancel(&mut self, cx: &mut Context<'_, Self>) {
        if self.cancelled {
            return;
        }
        self.discard(cx);
        self.root.update(cx, |root, cx| {
            root.cancel_spend_authorization(&self.intent, cx);
        });
    }
    fn set_lifetime(&mut self, lifetime: SpendAuthorizationLifetime, cx: &mut Context<'_, Self>) {
        if !self.pending && !self.device_auth_pending && self.lifetime != lifetime {
            self.lifetime = lifetime;
            cx.notify();
        }
    }
}
