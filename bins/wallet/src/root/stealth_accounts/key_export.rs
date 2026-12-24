use gpui::{Context, ParentElement as _, Styled as _, Window, div};
use gpui_component::{Sizable as _, alert::Alert};
use ui::{
    controls::{app_strong_text, app_text},
    dialog::WalletDialogExt as _,
};
use wallet_ops::{DesktopPrivateSpendAuthorization, vault::ExecutorOperationId};

use super::{
    SpendAuthorizationSummary, SpendAuthorizationSummaryRow, StealthAccountsView, StealthAction,
};
use crate::root::{
    dialog_max_height,
    key_export::{KEY_EXPORT_DIALOG_WIDTH, render_key_export_value_field},
    secondary_dialog_content_width,
};

const WARNING: &str = "Anyone with this key can spend from this account wherever the key is accepted. Other apps, clipboard history and sync services may keep a copy.";

impl StealthAccountsView {
    pub(super) fn request_key_export(
        &mut self,
        operation: ExecutorOperationId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.job.is_some() || !self.session_is_current(cx) {
            return;
        }
        let Some(address) = self
            .records
            .iter()
            .find(|record| record.operation() == operation)
            .and_then(|record| record.address())
        else {
            return;
        };
        let summary = SpendAuthorizationSummary::new(
            "Export private key",
            "Shows this account’s private key. This does not sign or submit a transaction.",
            vec![
                SpendAuthorizationSummaryRow::new("Address", address.to_checksum(None))
                    .with_shortened_copyable(),
            ],
        )
        .with_confirm_label("Export");
        self.request_authorization(StealthAction::ExportKey { operation }, summary, window, cx);
    }

    pub(super) fn show_exported_key(
        &mut self,
        operation: ExecutorOperationId,
        authorization: &DesktopPrivateSpendAuthorization,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        cx.notify();
        let (address, key) = match self.owner.export_private_key(operation, authorization) {
            Ok(exported) => exported,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        self.error = None;
        // The builder owns the key, so closing the dialog by any path wipes it.
        window.open_wallet_dialog(cx, move |dialog, window, _| {
            let width = (window.viewport_size().width * 0.92).min(KEY_EXPORT_DIALOG_WIDTH);
            dialog
                .w(width)
                .max_h(dialog_max_height(window))
                .title(app_strong_text("Export private key"))
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .child(
                    div()
                        .w(secondary_dialog_content_width(width))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(Alert::warning("stealth-key-export-warning", WARNING).small())
                        .child(app_text(address.to_checksum(None)).whitespace_normal())
                        .child(render_key_export_value_field(
                            key.as_str().to_owned(),
                            true,
                            "stealth-key-export-copy",
                        )),
                )
        });
    }
}
