use super::{
    ImportedKeyAction, KEY_EXPORT_DIALOG_WIDTH, KeyExportSecretKind, MASKED_VALUE, PromptLease,
    WalletRoot, dialog_max_height, key_export_field, key_export_reveal_button_id,
    secondary_dialog_content_width,
};
use crate::root::stealth_accounts::StealthAccountTarget;
use alloy::primitives::Address;
use gpui::{
    App, Context, Entity, InteractiveElement as _, ParentElement as _, Styled as _, Window, div,
};
use gpui_component::{
    IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::base::TestTextExt as _;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use ui::{
    clipboard::copy_secret_with_toast,
    controls::{app_button_base, app_muted_text, app_strong_text, app_text},
    dialog::WalletDialogExt as _,
};
use wallet_ops::vault::{
    DesktopViewSession, PublicAccountFamily, PublicAccountMetadata, PublicAccountSource,
    PublicKeyExportError,
};
use zeroize::Zeroizing;

const CONTEXT_CHANGED: &str =
    "The wallet or network family changed. Close this dialog and export again.";
const UNAVAILABLE: &str = "This account is no longer available.";
pub(super) const FAILED: &str = "Couldn’t export the private key. Close this dialog and try again.";
const WARNING: &str = "Anyone with this key can spend from this account wherever the key is accepted. Other apps, clipboard history and sync services may keep a copy.";

const fn export_error(error: PublicKeyExportError) -> &'static str {
    match error {
        PublicKeyExportError::WrongPassword => {
            "Password did not unlock the vault. Check it and try again."
        }
        PublicKeyExportError::Unavailable => UNAVAILABLE,
        PublicKeyExportError::Unreadable => "The stored key could not be read.",
        PublicKeyExportError::AddressMismatch => {
            "The stored key does not match this account’s address."
        }
        PublicKeyExportError::Vault => FAILED,
    }
}

#[derive(Clone)]
pub(in crate::root) struct ImportedAccountTarget {
    session: Arc<DesktopViewSession>,
    family: PublicAccountFamily,
    pub(in crate::root) account: PublicAccountMetadata,
}

impl ImportedAccountTarget {
    fn same_context(&self, root: &WalletRoot) -> bool {
        matches!(root.vault_state, crate::root::VaultState::ViewUnlocked)
            && root.selected_wallet_id.as_deref() == Some(self.session.wallet_id())
            && root
                .view_session
                .as_ref()
                .is_some_and(|view| view.is_same_wallet_session(&self.session))
            && root.public_account_family() == self.family
    }

    fn matches_row(&self, current: &PublicAccountMetadata) -> bool {
        current.source == PublicAccountSource::Imported
            && current.address == self.account.address
            && current.scope == self.account.scope
            && current.status == self.account.status
    }
}

enum ExportTarget {
    Imported(ImportedAccountTarget),
    Stealth(StealthAccountTarget),
}

impl WalletRoot {
    fn validate_export(&self, target: &ExportTarget) -> Result<(), &'static str> {
        match target {
            ExportTarget::Imported(target) => self.validate_imported_account(target),
            ExportTarget::Stealth(target) => target
                .session()
                .is_some_and(|session| self.stealth_session_is_current(&session))
                .then_some(())
                .ok_or(CONTEXT_CHANGED),
        }
    }

    fn public_account_family(&self) -> PublicAccountFamily {
        if self.tron_selected() {
            PublicAccountFamily::Tron
        } else {
            PublicAccountFamily::Evm
        }
    }

    pub(in crate::root) fn imported_account_target(
        &self,
        uuid: &str,
    ) -> Option<ImportedAccountTarget> {
        let session = self.view_session.as_ref()?;
        let account = self.listed_account_for_uuid(Some(uuid))?;
        (account.source == PublicAccountSource::Imported
            && account.is_active_for_wallet(session.wallet_id()))
        .then(|| ImportedAccountTarget {
            session: session.clone(),
            family: self.public_account_family(),
            account: account.clone(),
        })
    }

    pub(in crate::root) fn validate_imported_account(
        &self,
        target: &ImportedAccountTarget,
    ) -> Result<(), &'static str> {
        if !target.same_context(self) {
            return Err(CONTEXT_CHANGED);
        }
        let account = &target.account;
        if !self
            .listed_account_for_uuid(Some(&account.public_account_uuid))
            .is_some_and(|current| target.matches_row(current))
        {
            return Err(UNAVAILABLE);
        }
        self.vault_store
            .as_ref()
            .ok_or(FAILED)?
            .validate_imported_account(&target.session, target.family, account)
            .map_err(export_error)
    }

    pub(in crate::root) fn open_public_key_export_dialog(
        &mut self,
        target: ImportedAccountTarget,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let address = self.listed_address(&target.account);
        self.open_private_key_dialog(ExportTarget::Imported(target), address, window, cx);
    }

    pub(in crate::root) fn open_stealth_key_export_dialog(
        &mut self,
        target: StealthAccountTarget,
        address: Address,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let address = address.to_checksum(None);
        self.open_private_key_dialog(ExportTarget::Stealth(target), address, window, cx);
    }

    fn open_private_key_dialog(
        &mut self,
        target: ExportTarget,
        address: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.close_all_dialogs(cx);
        let root = cx.entity();
        let export = Rc::new(PublicExport {
            target,
            key: RefCell::default(),
            error: Cell::default(),
            prompt: RefCell::default(),
        });
        self.key_export.imported = Rc::downgrade(&export);
        // Only this builder owns the export. A rendered button or pending prompt cannot retain it.
        window.open_wallet_dialog(cx, move |dialog, window, cx| {
            let width = (window.viewport_size().width * 0.92).min(KEY_EXPORT_DIALOG_WIDTH);
            export.check(&root, window, cx);
            dialog
                .w(width)
                .max_h(dialog_max_height(window))
                .title(app_strong_text("Export private key"))
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .child(
                    export
                        .render(&root, &address)
                        .w(secondary_dialog_content_width(width)),
                )
        });
    }

    pub(super) fn export_imported_key(
        &self,
        action: ImportedKeyAction,
        password: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Result<(), Arc<str>> {
        let export = self.key_export.imported.upgrade().ok_or(UNAVAILABLE)?;
        if let Err(message) = self.validate_export(&export.target) {
            export.error.set(Some(message));
        } else {
            let result = match &export.target {
                ExportTarget::Imported(target) => self
                    .vault_store
                    .as_ref()
                    .ok_or(PublicKeyExportError::Vault)
                    .and_then(|store| {
                        store.export_imported_account_key(
                            password,
                            &target.session,
                            target.family,
                            &target.account,
                        )
                    }),
                ExportTarget::Stealth(target) => {
                    let seed = self.spend_seed_session()?;
                    target
                        .session()
                        .and_then(|session| session.executor_owner())
                        .ok_or(PublicKeyExportError::Unavailable)
                        .and_then(|owner| {
                            owner.export_private_key(target.operation(), password, seed.as_deref())
                        })
                }
            };
            export.finish(action, result, window, cx)?;
        }
        cx.notify();
        Ok(())
    }
}

pub(super) struct PublicExport {
    target: ExportTarget,
    pub(super) key: RefCell<Option<Zeroizing<String>>>,
    error: Cell<Option<&'static str>>,
    prompt: RefCell<PromptLease>,
}

impl PublicExport {
    pub(super) fn bind_prompt(&self, lease: PromptLease) {
        self.prompt.replace(lease);
    }

    pub(super) fn finish(
        &self,
        action: ImportedKeyAction,
        result: Result<Zeroizing<String>, PublicKeyExportError>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), Arc<str>> {
        match result {
            Ok(key) => match action {
                ImportedKeyAction::Reveal => *self.key.borrow_mut() = Some(key),
                ImportedKeyAction::Copy => copy_secret_with_toast(&key, window, cx),
            },
            Err(error @ PublicKeyExportError::WrongPassword) => {
                return Err(export_error(error).into());
            }
            Err(error) => self.error.set(Some(export_error(error))),
        }
        Ok(())
    }

    pub(super) fn context_changed(&self, window: &Window, cx: &mut App) {
        self.invalidate(CONTEXT_CHANGED, window, cx);
    }

    fn invalidate(&self, message: &'static str, window: &Window, cx: &mut App) {
        self.key.take();
        self.error.set(Some(message));
        if let Some(id) = self.prompt.take().upgrade().and_then(|lease| lease.take()) {
            // Dialog builders run while the overlay stack is borrowed.
            window.defer(cx, move |window, cx| window.close_dialog_by_id(id, cx));
        }
    }

    fn check(&self, root: &Entity<WalletRoot>, window: &Window, cx: &mut App) -> bool {
        if self.error.get().is_none()
            && let Err(message) = root.read(cx).validate_export(&self.target)
        {
            self.invalidate(message, window, cx);
        }
        self.error.get().is_none()
    }

    fn account_details(&self, address: &str) -> gpui::Div {
        let (description, label) = match &self.target {
            ExportTarget::Imported(target) => {
                let family = match target.family {
                    PublicAccountFamily::Evm => "EVM",
                    PublicAccountFamily::Tron => "Tron",
                };
                let scope = if target.account.is_global() {
                    "Global"
                } else {
                    "This wallet"
                };
                (format!("{family} · {scope}"), target.account.label.as_ref())
            }
            ExportTarget::Stealth(_) => ("Stealth account".to_owned(), None),
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(app_muted_text(description.clone()).test_text(description))
                    .children(label.map(|label| {
                        app_strong_text(label.clone())
                            .whitespace_normal()
                            .test_text(label.clone())
                    }))
                    .child(
                        app_text(address.to_owned())
                            .whitespace_normal()
                            .test_text(address.to_owned()),
                    ),
            )
            .child(app_text(WARNING).whitespace_normal().test_text(WARNING))
    }

    fn render(self: &Rc<Self>, root: &Entity<WalletRoot>, address: &str) -> gpui::Div {
        let content = self.account_details(address);
        let key = self.key.borrow();
        let field = key_export_field(
            key.as_ref().map_or_else(
                || MASKED_VALUE.to_owned(),
                |value| value.as_str().to_owned(),
            ),
            key.is_some(),
        );
        if let Some(message) = self.error.get() {
            return content.child(field).child(
                app_strong_text(message)
                    .whitespace_normal()
                    .test_text(message),
            );
        }
        content.child(
            field
                .items_center()
                .child(self.action_button(root, ImportedKeyAction::Reveal, key.is_some()))
                .child(self.action_button(root, ImportedKeyAction::Copy, key.is_some())),
        )
    }

    fn action_button(
        self: &Rc<Self>,
        root: &Entity<WalletRoot>,
        action: ImportedKeyAction,
        revealed: bool,
    ) -> Button {
        let (icon, label) = match action {
            ImportedKeyAction::Reveal if revealed => (IconName::EyeOff, "Hide private key"),
            ImportedKeyAction::Reveal => (IconName::Eye, "Show private key"),
            ImportedKeyAction::Copy => (IconName::Copy, "Copy private key"),
        };
        let kind = KeyExportSecretKind::Imported(action);
        let id = key_export_reveal_button_id(kind);
        let root = root.clone();
        let export = Rc::downgrade(self);
        app_button_base(id)
            .icon(icon)
            .ghost()
            .xsmall()
            .flex_none()
            .accessibility_label(label)
            .tooltip(label)
            .debug_selector(move || id.into())
            .on_click(move |_, window, cx| {
                let Some(export) = export.upgrade() else {
                    return;
                };
                if !export.check(&root, window, cx) {
                    return;
                }
                root.update(cx, |root, cx| match (revealed, action) {
                    (false, _) => {
                        root.open_key_export_password_dialog(kind, window, cx);
                    }
                    (true, ImportedKeyAction::Reveal) => {
                        export.key.take();
                        cx.notify();
                    }
                    (true, ImportedKeyAction::Copy) => {
                        if let Some(key) = export.key.borrow().as_ref() {
                            copy_secret_with_toast(key, window, cx);
                        }
                    }
                });
            })
    }
}
