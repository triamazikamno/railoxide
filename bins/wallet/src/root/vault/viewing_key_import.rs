use gpui_component::input::InputEvent;
use wallet_ops::vault::viewing_key_address;

use super::{
    Context, Entity, Focusable, InputState, VaultState, WalletRoot, WalletSetupMode, Window,
    Zeroizing, generate_opaque_id,
};
use crate::root::new_masked_input;

pub(in crate::root) struct ViewingKeyImport {
    pub(in crate::root) input: Entity<InputState>,
    preview: Option<ViewingKeyPreview>,
    pub(in crate::root) proof_maintenance: bool,
}

struct ViewingKeyPreview {
    key: Zeroizing<String>,
    address: String,
}

impl ViewingKeyImport {
    pub(in crate::root) fn address(&self) -> Option<&str> {
        self.preview
            .as_ref()
            .map(|preview| preview.address.as_str())
    }
}

impl WalletRoot {
    pub(in crate::root) fn choose_viewing_key_import(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.clear_add_wallet_password(window, cx);
        let input = new_masked_input(window, cx, "RAILGUN viewing key");
        cx.subscribe_in(
            &input,
            window,
            |root, input, event: &InputEvent, window, cx| {
                let Some(form) = &mut root.vault_inputs.viewing_key_import else {
                    return;
                };
                if &form.input != input {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        form.preview = None;
                        root.vault_error = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => root.preview_viewing_key(window, cx),
                    _ => {}
                }
            },
        )
        .detach();
        self.vault_inputs.viewing_key_import = Some(ViewingKeyImport {
            input,
            preview: None,
            proof_maintenance: false,
        });
        self.vault_error = None;
        self.wallet_setup_mode = WalletSetupMode::ViewOnly;
        cx.notify();
        cx.defer_in(window, |root, window, cx| {
            if let Some(form) = &root.vault_inputs.viewing_key_import {
                form.input.read(cx).focus_handle(cx).focus(window, cx);
            }
        });
    }

    pub(super) fn clear_viewing_key_import(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(form) = self.vault_inputs.viewing_key_import.take() {
            form.input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    pub(in crate::root) fn preview_viewing_key(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = &mut self.vault_inputs.viewing_key_import else {
            return;
        };
        let key = Zeroizing::new(form.input.read(cx).value().to_string());
        match viewing_key_address(&key) {
            Ok(address) => {
                form.preview = Some(ViewingKeyPreview { key, address });
                self.vault_error = None;
                let needs_password = matches!(self.vault_state, VaultState::ViewUnlocked)
                    && self.add_wallet_device_auth_password.is_none();
                if needs_password && !self.device_auth.in_progress {
                    self.vault_inputs
                        .add_wallet_password_input
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                }
                cx.notify();
            }
            Err(error) => {
                form.preview = None;
                self.handle_vault_error(&error, cx);
            }
        }
    }

    pub(in crate::root) fn confirm_viewing_key_import(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.check_wallet_creation_allowed(cx) {
            return;
        }
        let Some(form) = &self.vault_inputs.viewing_key_import else {
            return;
        };
        let Some(preview) = &form.preview else {
            return;
        };
        // Input events can still be queued when the previous frame's button is activated.
        let key = Zeroizing::new(form.input.read(cx).value().to_string());
        let proof_maintenance = form.proof_maintenance;
        if preview.key != key {
            self.preview_viewing_key(window, cx);
            return;
        }
        let Some(password) = self.wallet_creation_password(window, cx) else {
            return;
        };
        let Some(store) = &self.vault_store else {
            self.set_vault_error("Wallet vault storage is unavailable", cx);
            return;
        };
        let label = self.wallet_name_from_input(cx);
        let result = generate_opaque_id().and_then(|wallet_id| {
            store.import_viewing_key(&password, &wallet_id, &label, &key, proof_maintenance)?;
            let view = store.unlock_view(&password)?;
            let metadata = store.list_wallet_metadata_with_view_unlock(&view, true)?;
            let session = store.load_view_session_with_view_unlock(&view, &wallet_id)?;
            Ok((session, metadata))
        });
        match result {
            Ok((session, metadata)) => self.enter_view_unlocked(session, &metadata, window, cx),
            Err(error) => self.handle_vault_error(&error, cx),
        }
    }
}
