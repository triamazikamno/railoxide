#[allow(clippy::wildcard_imports)]
use super::*;
use crate::root::dialogs::scroll_for_more_hint;
use gpui_component::{
    ActiveTheme as _, dialog::DialogTitle, scroll::ScrollableElement as _, window_paddings,
};
use std::cell::Cell;

impl WalletRoot {
    fn track_private_action_dialog(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        cx: &mut Context<'_, Self>,
    ) -> Entity<()> {
        // Only the builder owns this marker. Covering the form keeps it alive, but any
        // removal (including close_all_dialogs without on_close) ends payer reads.
        let dialog_alive = cx.new(|_| ());
        self.private_action_form = Some(PrivateActionFormState {
            dialog: dialog_alive.downgrade(),
            focus: cx.focus_handle(),
            review_locked_notes_focus: cx.focus_handle(),
            kind,
            key,
            privacy_factors_open: false,
        });
        cx.observe_release(&dialog_alive, |root, (), _| root.reconcile_payer_balances())
            .detach();
        dialog_alive
    }

    pub(in crate::root) fn open_private_action_dialog(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let dialog_alive = self.track_private_action_dialog(kind, key, cx);
        let root = cx.entity();
        let show_hint = Rc::new(Cell::new(false));
        window.open_wallet_dialog(cx, move |dialog, window, cx| {
            let _ = &dialog_alive;
            let dialog_width = (window.viewport_size().width * 0.92).min(PRIVATE_ASSET_LIST_WIDTH);
            let content_width = secondary_dialog_content_width(dialog_width);
            let close_root = root.clone();
            let show_hint = show_hint.clone();
            root.update(cx, |root, cx| {
                root.sync_private_action_asset_select_for_dialog(kind, key, window, cx);
                root.focus_form_after_locked_notes_line_hides(kind, key, window, cx);
            });
            let root = root.clone();
            dialog
                .w(dialog_width)
                // Keep the bottom padding inside the content for the floating hint.
                .pb_0()
                .on_ok(crate::root::ui_helpers::confirm_focused_control)
                .on_close(move |_event, _window, cx| {
                    close_root.update(cx, |root, cx| match kind {
                        DeliveryFormKind::Send => root.close_send_form(key, cx),
                        DeliveryFormKind::Unshield => root.close_unshield_form(key, cx),
                    });
                })
                .content(move |content, window, cx| {
                    let insets = window_paddings(window);
                    let height = window.viewport_size().height - insets.top - insets.bottom;
                    let padding = cx.theme().spacing_tokens().lg;
                    // Dialog replaces its own max_h. Bound the title and scrolling body
                    // together, leaving the default 10% margin above and below the surface.
                    let max_height = height * 0.8 - padding - px(2.0);
                    let wallet = root.read(cx);
                    let (asset_label, icon_path) =
                        wallet.private_action_dialog_asset(kind, key).map_or_else(
                            || ("asset".to_string(), None),
                            |asset| (asset.label.clone(), asset.icon_path.clone()),
                        );
                    let (asset_select, asset_select_disabled) =
                        wallet.private_action_dialog_asset_select(kind, key);
                    let title = private_action_title_row(
                        private_action_dialog_title(kind),
                        &asset_label,
                        icon_path,
                        asset_select,
                        asset_select_disabled,
                    );
                    let body = wallet
                        .private_action_dialog_body(root.clone(), kind, key, content_width, cx)
                        .px(padding)
                        .py_1();
                    content
                        .px_0()
                        .pb(padding)
                        .gap_1()
                        .max_h(max_height)
                        .child(DialogTitle::new().flex_none().px(padding).child(title))
                        .child(scrollable_form(body, show_hint.clone()))
                        .when(show_hint.get(), |this| {
                            this.child(scroll_for_more_hint().absolute().left(padding).bottom_0())
                        })
                })
        });
    }

    fn private_action_dialog_body(
        &self,
        root: Entity<Self>,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        content_width: Pixels,
        cx: &App,
    ) -> gpui::Div {
        let child = match kind {
            DeliveryFormKind::Send => self.render_send_form(root.clone(), key, content_width, cx),
            DeliveryFormKind::Unshield => {
                self.render_unshield_form(root.clone(), key, content_width, cx)
            }
        };
        div()
            .key_context(PRIVATE_ACTION_FORM_KEY_CONTEXT)
            .on_action(move |_: &RefreshBroadcasterEstimate, _, cx| {
                root.update(cx, |root, cx| {
                    root.reroll_public_broadcaster_cost_estimate(kind, key, cx);
                });
            })
            .when_some(self.private_action_form.as_ref(), |this, form| {
                this.track_focus(&form.focus)
            })
            .child(child)
    }

    /// Move focus left on the `kind` form's Review button to the form once its locked-notes line
    /// stops rendering, so the dialog's keys reach the form again. Any other focus stays.
    fn focus_form_after_locked_notes_line_hides(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = self
            .private_action_form
            .as_ref()
            .filter(|form| form.kind == kind && form.key == key)
        else {
            return;
        };
        if form.review_locked_notes_focus.is_focused(window)
            && !self.spend_form_shows_locked_notes(kind, key)
        {
            form.focus.focus(window, cx);
        }
    }

    pub(in crate::root) fn private_action_dialog_asset(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> Option<&UnshieldAsset> {
        match kind {
            DeliveryFormKind::Send => self.send_forms.get(&key).map(|form| &form.asset),
            DeliveryFormKind::Unshield => self.unshield_forms.get(&key).map(|form| &form.asset),
        }
    }

    pub(in crate::root) fn private_action_dialog_asset_select(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> (
        Option<Entity<SelectState<SearchableVec<PrivateActionAssetSelectItem>>>>,
        bool,
    ) {
        match kind {
            DeliveryFormKind::Send => {
                let Some(form) = self.send_forms.get(&key) else {
                    return (None, false);
                };
                let show = self
                    .private_action_asset_options(kind, form.asset.chain_id)
                    .len()
                    > 1;
                let disabled = form.generating || send_form_submitted(form);
                (show.then(|| form.asset_select.clone()), disabled)
            }
            DeliveryFormKind::Unshield => {
                let Some(form) = self.unshield_forms.get(&key) else {
                    return (None, false);
                };
                let show = self
                    .private_action_asset_options(kind, form.asset.chain_id)
                    .len()
                    > 1;
                let disabled = form.generating || unshield_form_submitted(form);
                (show.then(|| form.asset_select.clone()), disabled)
            }
        }
    }
}

const fn private_action_dialog_title(kind: DeliveryFormKind) -> &'static str {
    match kind {
        DeliveryFormKind::Send => "Send",
        DeliveryFormKind::Unshield => "Unshield",
    }
}

fn scrollable_form(body: gpui::Div, show_hint: Rc<Cell<bool>>) -> impl IntoElement {
    // The form's bounds include the scroll offset and the mask is the visible area.
    body.on_children_prepainted(move |children, window, _| {
        let bottom = window.content_mask().bounds.bottom();
        let more = children
            .iter()
            .any(|child| child.bottom() > bottom + px(1.0));
        if show_hint.replace(more) != more {
            window.request_animation_frame();
        }
    })
    .overflow_y_scrollbar()
}
