mod imported;
#[cfg(test)]
mod public_tests;
#[cfg(test)]
mod viewing_key_tests;

pub(super) use imported::ImportedAccountTarget;
use imported::PublicExport;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::Arc,
};

use gpui::{
    AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement, Pixels,
    Render, SharedString, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use gpui_component::{Sizable, WindowExt, alert::Alert, button::ButtonVariants, input::InputEvent};
use gpui_kit::base::TestTextExt as _;
use ui::clipboard::secret_clipboard_with_toast;
use ui::controls::{app_button, app_muted_text, app_strong_text};
use ui::dialog::WalletDialogExt as _;
use ui::theme::{self, APP_MONO_FONT_FAMILY};
use wallet_ops::vault::{
    VaultError, WalletMetadataBundle, WalletSoftwareContextKind, WalletSource,
};
use zeroize::Zeroizing;

use super::device_auth::{
    DEVICE_AUTH_REASON_KEY_EXPORT, DeviceAuthMethod, DeviceAuthPassword, DeviceAuthPrompt,
    device_auth_buttons, masked_input_with_device_auth,
};
use super::{
    APP_TEXT_SIZE, WalletRoot, dialog_max_height, new_masked_input, secondary_dialog_content_width,
    vault_error_kind,
};

pub(in crate::root) const WALLET_EXPORT_MENU_LABEL: &str = "Export keys";
const KEY_EXPORT_DIALOG_WIDTH: Pixels = px(560.0);
const KEY_EXPORT_PASSWORD_DIALOG_WIDTH: Pixels = px(420.0);
const MASKED_VALUE: &str = "********************************";

#[derive(Default)]
pub(super) struct KeyExportState {
    wallet_id: Option<Arc<str>>,
    wallet_label: Option<Arc<str>>,
    wallet_source: Option<WalletSource>,
    wallet_context_kind: Option<WalletSoftwareContextKind>,
    base_profile_uuid: Option<Arc<str>>,
    /// Owned by the open export dialog, so closing it by any path wipes the secrets.
    secrets: Weak<RefCell<KeyExportSecrets>>,
    imported: Weak<PublicExport>,
}

#[derive(Default)]
struct KeyExportSecrets {
    mnemonic: Option<Zeroizing<String>>,
    shareable_viewing_key: Option<Zeroizing<String>>,
}

impl KeyExportState {
    fn begin(&mut self, wallet: &WalletMetadataBundle) -> Rc<RefCell<KeyExportSecrets>> {
        self.clear_values();
        self.wallet_id = Some(Arc::from(wallet.wallet_uuid.clone()));
        self.wallet_label = Some(Arc::from(wallet.label.clone()));
        self.wallet_source = Some(wallet.source);
        self.wallet_context_kind = wallet.software_context.as_ref().map(|context| context.kind);
        self.base_profile_uuid = wallet
            .software_context
            .as_ref()
            .map(|context| Arc::from(context.base_profile_uuid.clone()));
        let secrets = Rc::default();
        self.secrets = Rc::downgrade(&secrets);
        secrets
    }

    fn clear(&mut self) {
        self.clear_values();
        self.wallet_id = None;
        self.wallet_label = None;
        self.wallet_source = None;
        self.wallet_context_kind = None;
        self.base_profile_uuid = None;
    }

    fn clear_values(&mut self) {
        if let Some(secrets) = self.secrets.upgrade() {
            *secrets.borrow_mut() = KeyExportSecrets::default();
        }
        self.secrets = Weak::new();
    }

    /// Hands a revealed secret to the open export dialog; with the dialog gone it is dropped.
    fn store(&self, store: impl FnOnce(&mut KeyExportSecrets)) {
        if let Some(secrets) = self.secrets.upgrade() {
            store(&mut secrets.borrow_mut());
        }
    }

    #[cfg(test)]
    fn is_revealed(&self, kind: KeyExportSecretKind) -> bool {
        match kind {
            KeyExportSecretKind::Imported(_) => self
                .imported
                .upgrade()
                .is_some_and(|export| export.key.borrow().is_some()),
            KeyExportSecretKind::Mnemonic => self
                .secrets
                .upgrade()
                .is_some_and(|secrets| secrets.borrow().mnemonic.is_some()),
            KeyExportSecretKind::ShareableViewingKey => self
                .secrets
                .upgrade()
                .is_some_and(|secrets| secrets.borrow().shareable_viewing_key.is_some()),
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::root) enum KeyExportSecretKind {
    Mnemonic,
    ShareableViewingKey,
    Imported(ImportedKeyAction),
}

#[derive(Clone, Copy)]
pub(in crate::root) enum ImportedKeyAction {
    Reveal,
    Copy,
}

// Only the password dialog builder keeps the lease alive.
type PromptLease = Weak<Cell<Option<gpui_component::dialog::DialogId>>>;

struct KeyExportPasswordDialogContent {
    root: Entity<WalletRoot>,
    kind: KeyExportSecretKind,
    password_input: Entity<gpui_component::input::InputState>,
    error: Option<Arc<str>>,
    device_auth: Option<DeviceAuthPrompt>,
    device_auth_pending: bool,
    lease: PromptLease,
}

impl KeyExportPasswordDialogContent {
    fn new(
        root: Entity<WalletRoot>,
        kind: KeyExportSecretKind,
        device_auth: Option<DeviceAuthPrompt>,
        lease: PromptLease,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let password_input = new_masked_input(window, cx, "vault password");
        cx.subscribe_in(
            &password_input,
            window,
            |this, _input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                InputEvent::Change => {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        Self {
            root,
            kind,
            password_input,
            error: None,
            device_auth,
            device_auth_pending: false,
            lease,
        }
    }

    fn is_open(&self) -> bool {
        self.lease
            .upgrade()
            .is_some_and(|open| open.get().is_some())
    }

    fn focus_password(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.password_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.device_auth_pending || !self.is_open() {
            return;
        }
        let password = Zeroizing::new(self.password_input.read(cx).value().to_string());
        if password.trim().is_empty() {
            self.error = Some(Arc::from(key_export_password_empty_message(self.kind)));
            cx.notify();
            return;
        }
        self.submit_password(&password, window, cx);
    }

    fn submit_with_device_auth(
        &mut self,
        method: DeviceAuthMethod,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_open() {
            return;
        }
        let Some(prompt) = self
            .device_auth
            .clone()
            .filter(|_| !self.device_auth_pending)
        else {
            return;
        };
        self.device_auth_pending = true;
        self.error = None;
        cx.notify();
        prompt.run(
            method,
            match self.kind {
                KeyExportSecretKind::Imported(ImportedKeyAction::Copy) => {
                    "copy the private key to the clipboard"
                }
                _ => DEVICE_AUTH_REASON_KEY_EXPORT,
            },
            window,
            cx,
            move |dialog, outcome, window, cx| {
                dialog.finish_device_auth(method, outcome, window, cx);
            },
        );
    }

    fn finish_device_auth(
        &mut self,
        method: DeviceAuthMethod,
        outcome: DeviceAuthPassword,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.device_auth_pending = false;
        cx.notify();
        if !self.is_open() {
            return;
        }
        match outcome {
            DeviceAuthPassword::Password(password) => {
                self.submit_password(&password, window, cx);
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
    }

    fn submit_password(
        &mut self,
        password: &Zeroizing<String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_open() {
            return;
        }
        let kind = self.kind;
        let result = self.root.update(cx, |root, cx| {
            root.export_secret(kind, password, window, cx)
        });
        match result {
            Ok(()) => {
                self.password_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                if let Some(id) = self.lease.upgrade().and_then(|lease| lease.take()) {
                    window.close_dialog_by_id(id, cx);
                }
            }
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }
}

impl Render for KeyExportPasswordDialogContent {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let dialog = cx.entity();
        let device_auth_dialog = dialog.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(app_muted_text(key_export_password_prompt_copy(self.kind)).whitespace_normal())
            .child(masked_input_with_device_auth(
                &self.password_input,
                self.device_auth_pending,
                device_auth_buttons(
                    self.device_auth.as_ref(),
                    "wallet-key-export-password-touch-id",
                    self.device_auth_pending,
                    false,
                    move |method, window, cx| {
                        device_auth_dialog.update(cx, |dialog, cx| {
                            dialog.submit_with_device_auth(method, window, cx);
                        });
                    },
                ),
            ))
            .when_some(self.error.as_ref(), |this, error| {
                this.child(
                    app_muted_text(error.to_string())
                        .text_color(rgb(theme::DANGER))
                        .whitespace_normal()
                        .test_text(error.to_string()),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        app_button("wallet-key-export-password-cancel", "Cancel")
                            .debug_selector(|| "wallet-key-export-password-cancel".into())
                            .flex_none()
                            .on_click(move |_event, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        app_button(
                            key_export_password_submit_button_id(self.kind),
                            match self.kind {
                                KeyExportSecretKind::Imported(ImportedKeyAction::Copy) => "Copy",
                                _ => "Reveal",
                            },
                        )
                        .primary()
                        .flex_none()
                        .on_click(move |_event, window, cx| {
                            dialog.update(cx, |dialog, cx| dialog.submit(window, cx));
                        }),
                    ),
            )
    }
}

impl WalletRoot {
    pub(super) fn open_key_export_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(wallet) = self.selected_key_export_wallet().cloned() else {
            self.set_vault_error("Select a private wallet before exporting keys", cx);
            return;
        };
        window.close_all_dialogs(cx);
        let secrets = self.key_export.begin(&wallet);

        let root = cx.entity();
        let dialog_width = (window.viewport_size().width * 0.92).min(KEY_EXPORT_DIALOG_WIDTH);
        let dialog_max_height = dialog_max_height(window);
        let content_width = secondary_dialog_content_width(dialog_width);
        // The builder holds the only strong `secrets`, so dropping the dialog drops them.
        window.open_wallet_dialog(cx, move |dialog, _window, cx| {
            let close_root = root.clone();
            let content_root = root.clone();
            dialog
                .w(dialog_width)
                .max_h(dialog_max_height)
                .title(app_strong_text(WALLET_EXPORT_MENU_LABEL))
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .on_close(move |_event, window, cx| {
                    close_root.update(cx, |root, cx| {
                        root.clear_key_export_dialog_state(window, cx);
                    });
                })
                .child(content_root.read(cx).render_key_export_dialog_content(
                    &content_root,
                    content_width,
                    &secrets.borrow(),
                ))
        });
    }

    pub(in crate::root) fn clear_key_export_dialog_state(
        &mut self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.key_export.clear();
        if let Some(export) = self.key_export.imported.upgrade() {
            export.context_changed(window, cx);
        }
    }

    fn open_key_export_password_dialog(
        &mut self,
        kind: KeyExportSecretKind,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<KeyExportPasswordDialogContent> {
        let root = cx.entity();
        let content_root = root;
        let device_auth = self.device_auth_prompt();
        let lease = Rc::new(Cell::new(None));
        let identity = Rc::downgrade(&lease);
        let content = cx.new(|cx| {
            KeyExportPasswordDialogContent::new(
                content_root,
                kind,
                device_auth,
                identity.clone(),
                window,
                cx,
            )
        });
        let focus_content = content.clone();
        let dialog_content = content.clone();
        let dialog_width =
            (window.viewport_size().width * 0.92).min(KEY_EXPORT_PASSWORD_DIALOG_WIDTH);
        let content_width = secondary_dialog_content_width(dialog_width);
        let input = content.read(cx).password_input.clone();
        let lifetime = super::ui_helpers::dialog_lifetime(window, cx, move |window, cx| {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        });
        let id = window.open_wallet_dialog(cx, move |dialog, _window, _cx| {
            let _ = &lifetime;
            let identity = Rc::downgrade(&lease);
            dialog
                .w(dialog_width)
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .title(app_strong_text(key_export_password_dialog_title(kind)))
                .on_close(move |_, _, _| {
                    if let Some(open) = identity.upgrade() {
                        open.set(None);
                    }
                })
                .child(div().w(content_width).child(dialog_content.clone()))
        });
        if let Some(open) = identity.upgrade() {
            open.set(Some(id));
        }
        if matches!(kind, KeyExportSecretKind::Imported(_))
            && let Some(export) = self.key_export.imported.upgrade()
        {
            export.bind_prompt(identity);
        }
        cx.defer_in(window, move |_root, window, cx| {
            focus_content.update(cx, |content, cx| content.focus_password(window, cx));
        });
        content
    }

    fn selected_key_export_wallet(&self) -> Option<&WalletMetadataBundle> {
        let selected_wallet_id = self.selected_wallet_id.as_deref()?;
        self.wallet_metadata
            .iter()
            .find(|wallet| wallet.wallet_uuid == selected_wallet_id)
    }

    fn export_secret(
        &self,
        kind: KeyExportSecretKind,
        password: &Zeroizing<String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Result<(), Arc<str>> {
        match kind {
            KeyExportSecretKind::Imported(action) => {
                self.export_imported_key(action, password, window, cx)
            }
            KeyExportSecretKind::Mnemonic => self.reveal_key_export_mnemonic(password, cx),
            KeyExportSecretKind::ShareableViewingKey => {
                self.reveal_key_export_shareable_viewing_key(password, cx)
            }
        }
    }

    fn private_export_target(&self) -> Result<(&str, WalletSource), Arc<str>> {
        self.selected_view_session()
            .filter(|session| {
                self.key_export.wallet_id.as_deref() == Some(session.wallet_id())
                    && self.key_export.wallet_source == Some(session.source())
            })
            .map(|session| (session.wallet_id(), session.source()))
            .ok_or_else(|| Arc::from("Reopen Export keys for the selected wallet."))
    }

    fn reveal_key_export_mnemonic(
        &self,
        password: &Zeroizing<String>,
        cx: &mut Context<'_, Self>,
    ) -> Result<(), Arc<str>> {
        let (wallet_id, source) = self.private_export_target()?;
        if !key_export_mnemonic_available(source) {
            return Err(Arc::from("This wallet has no mnemonic to export."));
        }
        let Some(store) = self.vault_store.clone() else {
            return Err(Arc::from("Wallet vault storage is unavailable."));
        };

        match store.export_wallet_mnemonic_for_context(password, wallet_id) {
            Ok(mnemonic) => {
                self.key_export
                    .store(|secrets| secrets.mnemonic = Some(mnemonic));
                cx.notify();
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    error_kind = vault_error_kind(&error),
                    secret = "mnemonic",
                    "desktop key export failed"
                );
                Err(key_export_error_message(
                    &error,
                    KeyExportSecretKind::Mnemonic,
                ))
            }
        }
    }

    fn reveal_key_export_shareable_viewing_key(
        &self,
        password: &Zeroizing<String>,
        cx: &mut Context<'_, Self>,
    ) -> Result<(), Arc<str>> {
        let (wallet_id, source) = self.private_export_target()?;
        let Some(store) = self.vault_store.clone() else {
            return Err(Arc::from("Wallet vault storage is unavailable."));
        };

        let result = if source.is_view_only() {
            store.export_wallet_shareable_viewing_key(password, wallet_id)
        } else if source.is_hardware_derived() {
            store.export_hardware_wallet_shareable_viewing_key(
                password,
                wallet_id,
                self.view_session.as_deref(),
            )
        } else {
            store.export_wallet_shareable_viewing_key_for_context(password, wallet_id)
        };

        match result {
            Ok(shareable_viewing_key) => {
                self.key_export
                    .store(|secrets| secrets.shareable_viewing_key = Some(shareable_viewing_key));
                cx.notify();
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    error_kind = vault_error_kind(&error),
                    secret = "shareable_viewing_key",
                    "desktop key export failed"
                );
                Err(key_export_error_message(
                    &error,
                    KeyExportSecretKind::ShareableViewingKey,
                ))
            }
        }
    }

    fn render_key_export_dialog_content(
        &self,
        root: &Entity<Self>,
        content_width: Pixels,
        secrets: &KeyExportSecrets,
    ) -> gpui::Div {
        let wallet_label = self
            .key_export
            .wallet_label
            .as_ref()
            .map_or_else(|| "selected wallet".to_owned(), ToString::to_string);
        let source = self.key_export.wallet_source.unwrap_or_default();

        div()
            .w(content_width)
            .flex()
            .flex_col()
            .gap_4()
            .child(
                Alert::warning("wallet-key-export-warning", key_export_warning_copy(source))
                    .small(),
            )
            .children(
                key_export_context_warning(
                    self.key_export.wallet_context_kind,
                    self.key_export.base_profile_uuid.as_deref(),
                )
                .map(|warning| {
                    Alert::warning("wallet-key-export-context-warning", warning).small()
                }),
            )
            .child(app_muted_text(format!("Selected wallet: {wallet_label}")).whitespace_normal())
            .when(!source.is_view_only(), |body| {
                body.child(Self::render_mnemonic_export_row(
                    root,
                    source,
                    secrets.mnemonic.as_ref(),
                ))
            })
            .child(Self::render_shareable_viewing_key_export_row(
                root,
                source,
                secrets.shareable_viewing_key.as_ref(),
            ))
    }

    fn render_mnemonic_export_row(
        root: &Entity<Self>,
        source: WalletSource,
        mnemonic: Option<&Zeroizing<String>>,
    ) -> gpui::Div {
        if !key_export_mnemonic_available(source) {
            return render_key_export_unavailable_row(
                "Mnemonic seed",
                "Unavailable for hardware-derived wallets. This app does not store a Railgun mnemonic, synthetic entropy, hardware output, or hardware passphrase for this wallet.",
            );
        }
        render_key_export_reveal_row(
            root,
            KeyExportSecretKind::Mnemonic,
            "Mnemonic seed",
            "Show mnemonic seed",
            "wallet-key-export-mnemonic-copy",
            mnemonic,
        )
    }

    fn render_shareable_viewing_key_export_row(
        root: &Entity<Self>,
        source: WalletSource,
        shareable_viewing_key: Option<&Zeroizing<String>>,
    ) -> gpui::Div {
        render_key_export_reveal_row(
            root,
            KeyExportSecretKind::ShareableViewingKey,
            "Shareable view-only key",
            "Show view-only key",
            "wallet-key-export-view-only-copy",
            shareable_viewing_key,
        )
        .child(
            app_muted_text(
                "Anyone with this key can see this wallet’s past and future private transactions. You cannot revoke that access.",
            )
            .whitespace_normal(),
        )
        .when(source.is_hardware_derived(), |row| {
            row.child(
                app_muted_text("Unlock and select the matching hardware wallet before exporting this key.")
                    .whitespace_normal(),
            )
        })
    }
}

fn render_key_export_reveal_row(
    root: &Entity<WalletRoot>,
    kind: KeyExportSecretKind,
    label: &'static str,
    button_label: &'static str,
    copy_button_id: &'static str,
    value: Option<&Zeroizing<String>>,
) -> gpui::Div {
    let revealed = key_export_copy_available(value.is_some());
    let reveal_root = root.clone();
    let display_value = value.map_or_else(
        || MASKED_VALUE.to_owned(),
        |value| value.as_str().to_owned(),
    );
    let row = div()
        .flex()
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE))
        .child(app_strong_text(label))
        .child(render_key_export_value_field(
            display_value,
            revealed,
            copy_button_id,
        ));

    if revealed {
        row
    } else {
        row.child(
            div().flex().items_center().justify_end().gap_2().child(
                app_button(key_export_reveal_button_id(kind), button_label)
                    .primary()
                    .small()
                    .flex_none()
                    .on_click(move |_event, window, cx| {
                        reveal_root.update(cx, |root, cx| {
                            root.open_key_export_password_dialog(kind, window, cx);
                        });
                    }),
            ),
        )
    }
}

fn render_key_export_unavailable_row(label: &'static str, message: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE))
        .child(app_strong_text(label))
        .child(render_key_export_value_field(
            "Unavailable".to_owned(),
            false,
            "wallet-key-export-unavailable-copy",
        ))
        .child(app_muted_text(message).whitespace_normal())
}

fn render_key_export_value_field(
    value: String,
    revealed: bool,
    copy_button_id: &'static str,
) -> gpui::Div {
    key_export_field(value.clone(), revealed)
        .children(revealed.then(|| secret_clipboard_with_toast(copy_button_id, value)))
}

fn key_export_field(value: String, revealed: bool) -> gpui::Div {
    div().flex().items_start().gap_2().child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .p(px(8.0))
            .rounded_sm()
            .bg(rgb(theme::BACKGROUND))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .font_family(APP_MONO_FONT_FAMILY)
            .text_size(APP_TEXT_SIZE)
            .text_color(rgb(if revealed {
                theme::TEXT
            } else {
                theme::TEXT_MUTED
            }))
            .whitespace_normal()
            .child(SharedString::from(value)),
    )
}

pub(in crate::root) const fn key_export_mnemonic_available(source: WalletSource) -> bool {
    source.is_software()
}

pub(in crate::root) const fn key_export_context_warning(
    context_kind: Option<WalletSoftwareContextKind>,
    base_profile_uuid: Option<&str>,
) -> Option<&'static str> {
    match key_export_context_warning_predicates(context_kind, base_profile_uuid) {
        Some(_) => Some(
            "This mnemonic alone cannot restore this wallet. The exact mnemonic passphrase is also required and is not retained by the app.",
        ),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) struct KeyExportContextWarningPredicates {
    pub(in crate::root) mnemonic_alone_is_insufficient: bool,
    pub(in crate::root) passphrase_is_external: bool,
    pub(in crate::root) passphrase_is_not_retained: bool,
}

pub(in crate::root) const fn key_export_context_warning_predicates(
    context_kind: Option<WalletSoftwareContextKind>,
    base_profile_uuid: Option<&str>,
) -> Option<KeyExportContextWarningPredicates> {
    match context_kind {
        Some(WalletSoftwareContextKind::Passphrase) if base_profile_uuid.is_some() => {
            Some(KeyExportContextWarningPredicates {
                mnemonic_alone_is_insufficient: true,
                passphrase_is_external: true,
                passphrase_is_not_retained: true,
            })
        }
        _ => None,
    }
}

pub(in crate::root) const fn key_export_copy_available(revealed: bool) -> bool {
    revealed
}

pub(in crate::root) const fn key_export_reveal_button_id(
    kind: KeyExportSecretKind,
) -> &'static str {
    match kind {
        KeyExportSecretKind::Imported(ImportedKeyAction::Reveal) => "public-key-export-reveal",
        KeyExportSecretKind::Imported(ImportedKeyAction::Copy) => "public-key-export-copy",
        KeyExportSecretKind::Mnemonic => "wallet-key-export-show-mnemonic",
        KeyExportSecretKind::ShareableViewingKey => "wallet-key-export-show-view-only",
    }
}

pub(in crate::root) const fn key_export_password_submit_button_id(
    kind: KeyExportSecretKind,
) -> &'static str {
    match kind {
        KeyExportSecretKind::Imported(_) => "public-key-export-submit",
        KeyExportSecretKind::Mnemonic => "wallet-key-export-submit-mnemonic",
        KeyExportSecretKind::ShareableViewingKey => "wallet-key-export-submit-view-only",
    }
}

pub(in crate::root) const fn key_export_password_dialog_title(
    kind: KeyExportSecretKind,
) -> &'static str {
    match kind {
        KeyExportSecretKind::Imported(ImportedKeyAction::Reveal) => "Reveal private key",
        KeyExportSecretKind::Imported(ImportedKeyAction::Copy) => "Copy private key",
        KeyExportSecretKind::Mnemonic => "Reveal mnemonic seed",
        KeyExportSecretKind::ShareableViewingKey => "Reveal view-only key",
    }
}

const fn key_export_password_prompt_copy(kind: KeyExportSecretKind) -> &'static str {
    match kind {
        KeyExportSecretKind::Imported(ImportedKeyAction::Copy) => {
            "Enter the vault password to copy the private key to the clipboard without showing it on screen."
        }
        KeyExportSecretKind::Imported(ImportedKeyAction::Reveal) => {
            "Enter the vault password to reveal this account’s private key."
        }
        KeyExportSecretKind::Mnemonic => {
            "Enter the vault password to reveal only the mnemonic seed for this wallet."
        }
        KeyExportSecretKind::ShareableViewingKey => {
            "Enter the vault password to reveal only the shareable view-only key for this wallet."
        }
    }
}

const fn key_export_password_empty_message(kind: KeyExportSecretKind) -> &'static str {
    match kind {
        KeyExportSecretKind::Imported(_) => "Enter the vault password to export the private key.",
        KeyExportSecretKind::Mnemonic => "Enter the vault password to reveal the mnemonic seed.",
        KeyExportSecretKind::ShareableViewingKey => {
            "Enter the vault password to reveal the view-only key."
        }
    }
}

pub(in crate::root) fn key_export_error_message(
    error: &VaultError,
    kind: KeyExportSecretKind,
) -> Arc<str> {
    match error {
        VaultError::UnlockFailed => "Password did not unlock the vault. Check it and try again.".into(),
        VaultError::WalletMnemonicUnavailable => super::vault::vault_error_message(error),
        VaultError::HardwareWalletViewRequiresDevice => match kind {
            KeyExportSecretKind::Imported(_) => imported::FAILED.into(),
            KeyExportSecretKind::Mnemonic => {
                "Mnemonic seed export is unavailable for hardware-derived wallets.".into()
            }
            KeyExportSecretKind::ShareableViewingKey => {
                "Unlock the matching hardware wallet before exporting the view-only key.".into()
            }
        },
        VaultError::HardwareWalletIdentityMismatch => {
            "The active hardware wallet does not match this wallet. Unlock the matching device profile and account, then try again.".into()
        }
        VaultError::UnsupportedHardwareCustodyBackend(_) => {
            "This hardware wallet custody backend is not supported by this app version.".into()
        }
        _ => "Key export failed. See logs for non-sensitive diagnostics.".into(),
    }
}

const fn key_export_warning_copy(source: WalletSource) -> &'static str {
    if source.is_view_only() {
        return "Only reveal this key on a trusted device. Other apps may read copied keys. Close this dialog when finished.";
    }
    "Revealed keys can compromise wallet funds, balances, and transaction history. Clipboard contents may be visible outside the wallet app after copying. Only reveal keys on a trusted device and close this dialog when finished."
}

#[cfg(test)]
mod device_auth_tests {
    use super::KeyExportSecretKind::{Mnemonic, ShareableViewingKey};
    use super::*;

    struct DialogWindow;

    impl Render for DialogWindow {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<'_, Self>,
        ) -> impl IntoElement {
            div().size_full()
        }
    }

    #[gpui::test]
    fn key_export_device_auth_cannot_reveal_secrets_after_dismissal(cx: &mut gpui::TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        cx.update(gpui_component::init);
        let mut root = None;
        let (_host, cx) = cx.add_window_view(|window, cx| {
            root = Some(crate::root::tests::public_accounts::fixture_root(
                directory.path(),
                &runtime,
                window,
                cx,
            ));
            let view = cx.new(|_| DialogWindow);
            gpui_component::Root::new(view, window, cx)
        });
        let root = root.unwrap();
        cx.simulate_resize(gpui::size(px(1000.), px(800.)));
        let open_prompt = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                root.update(cx, |root, cx| {
                    root.open_key_export_dialog(window, cx);
                    root.open_key_export_password_dialog(KeyExportSecretKind::Mnemonic, window, cx)
                })
            })
        };
        for dismissal in ["cancel", "settings"] {
            for outcome in [
                DeviceAuthPassword::Password(Zeroizing::new("public list test password".into())),
                DeviceAuthPassword::Failed(Arc::from("old prompt failure")),
            ] {
                // Model the entity retained by the rendered password dialog.
                let dialog = open_prompt(cx);
                cx.run_until_parked();
                dialog.update(cx, |dialog, _| dialog.device_auth_pending = true);
                cx.update(|window, cx| window.draw(cx).clear(cx));
                if dismissal == "cancel" {
                    let cancel = cx
                        .debug_bounds("wallet-key-export-password-cancel")
                        .unwrap();
                    cx.simulate_click(cancel.center(), gpui::Modifiers::none());
                }
                cx.update(|window, cx| {
                    if dismissal == "settings" {
                        root.update(cx, |root, cx| root.open_settings_from_shortcut(window, cx));
                    }
                    dialog.update(cx, |dialog, cx| {
                        dialog.finish_device_auth(DeviceAuthMethod::TouchId, outcome, window, cx);
                    });
                    assert!(
                        !root.read(cx).key_export.is_revealed(Mnemonic),
                        "dismissed prompt retained a mnemonic"
                    );
                    assert!(!root.read(cx).key_export.is_revealed(ShareableViewingKey));
                    assert_eq!(
                        window.has_active_dialog(cx),
                        dismissal == "cancel",
                        "late authentication closed the surviving export dialog"
                    );
                    assert!(dialog.read(cx).error.is_none());
                    window.close_all_dialogs(cx);
                });
            }
        }
        let dialog = open_prompt(cx);
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.finish_device_auth(
                    DeviceAuthMethod::TouchId,
                    DeviceAuthPassword::Password(Zeroizing::new(
                        "public list test password".into(),
                    )),
                    window,
                    cx,
                );
            });
            assert!(root.read(cx).key_export.is_revealed(Mnemonic));
            assert!(window.has_active_dialog(cx));
            // Settings closes every dialog without its `on_close`.
            root.update(cx, |root, cx| root.open_settings_from_shortcut(window, cx));
            assert!(!root.read(cx).key_export.is_revealed(Mnemonic));
            window.remove_window();
        });
    }
}
