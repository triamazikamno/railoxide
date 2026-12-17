#[allow(clippy::wildcard_imports)]
use super::*;

impl WalletRoot {
    /// Counts a spend authorization dialog toward platform attention for as long as the
    /// returned lease lives. The dialog builder holds it, so any way of closing releases it.
    pub(super) fn spend_authorization_attention_lease(
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Rc<()> {
        let lease = Rc::new(());
        let open = Rc::downgrade(&lease);
        cx.defer_in(window, move |root, window, _cx| {
            root.spend_authorization_attention.push(open);
            root.sync_platform_attention_for_window(window);
        });
        lease
    }

    pub(in crate::root) fn open_prepared_spend_review(
        &mut self,
        intent: SpendAuthorizationIntent,
        summary: SpendAuthorizationSummary,
        authorization: DesktopPrivateSpendAuthorization,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(terms) = self.admit_spend(&intent, window, cx) else {
            return;
        };
        intent.private_attention(
            "Review in the desktop app",
            "Review the updated transaction terms before signing.",
        );
        self.open_review_dialog(
            intent,
            summary,
            ReviewStart::Review {
                terms,
                cached: None,
                prepared: Some(Box::new(authorization)),
            },
            window,
            cx,
        );
    }

    pub(super) fn open_review_dialog(
        &self,
        intent: SpendAuthorizationIntent,
        summary: SpendAuthorizationSummary,
        start: ReviewStart,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<SpendAuthorizationDialogContent> {
        let root = cx.entity();
        let initial_lifetime = self.spend_authorization_lifetime;
        let dialog_title = summary.title.to_string();
        let title_network = summary.title_network;
        let device_auth = self.device_auth_prompt_cached();
        let lease = Rc::new(Cell::new(true));
        let identity = Rc::downgrade(&lease);
        let attention = Self::spend_authorization_attention_lease(window, cx);
        let execution = intent.gateway_execution().cloned();
        let content = cx.new(|cx| {
            let mut content = SpendAuthorizationDialogContent::new(
                root,
                intent,
                summary,
                start,
                initial_lifetime,
                identity,
                window,
                cx,
            );

            content.device_auth = device_auth;
            content
        });
        let focus_content = content.clone();
        let dialog_content = content.clone();
        let builder_alive = Self::watch_review_removal(&content, window, cx);
        let id = window.open_wallet_dialog(cx, move |dialog, window, cx| {
            let dialog_width = spend_authorization_dialog_width(window);
            let content_width = secondary_dialog_content_width(dialog_width);
            let close_content = dialog_content.clone();
            let identity = Rc::downgrade(&lease);
            let _ = (&attention, &builder_alive);
            dialog
                .w(dialog_width)
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .max_h(dialog_max_height(window))
                .title(spend_authorization_title(&dialog_title, title_network))
                .on_close(move |_event, window, cx| {
                    if let Some(open) = identity.upgrade() {
                        open.set(false);
                    }
                    close_content.update(cx, |dialog, cx| dialog.removed(window, cx));
                })
                .child(dialog_content.clone())
                // The footer stays in view while the content scrolls.
                .footer(
                    dialog_content
                        .read(cx)
                        .render_footer(&dialog_content, cx)
                        .w(content_width)
                        .max_w_full(),
                )
        });
        content.update(cx, |dialog, _| dialog.dialog_id = Some(id));
        if let Some(execution) = execution {
            self.bind_gateway_review(&execution, id);
        }
        window.defer(cx, move |window, cx| {
            focus_content.update(cx, |content, cx| content.focus_password(window, cx));
        });
        content
    }

    fn watch_review_removal(
        content: &Entity<SpendAuthorizationDialogContent>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<()> {
        // Only the builder owns this marker. Network switches can skip on_close, and
        // rendered controls can retain the dialog entity until the next frame.
        let builder_alive = cx.new(|_| ());
        let released = content.clone();
        window
            .observe_release(&builder_alive, cx, move |(), window, cx| {
                released.update(cx, |dialog, cx| dialog.removed(window, cx));
            })
            .detach();
        builder_alive
    }
}
