//! Wallet dialog openers.

use gpui::{
    Action, App, AppContext as _, Div, ElementId, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyBinding, NoAction, ParentElement, RenderOnce, Stateful, Styled, WeakEntity,
    Window, WindowId, div, prelude::FluentBuilder as _,
};
use gpui_component::{
    WindowExt,
    button::Button,
    dialog::{AlertDialog, Cancel, Confirm, Dialog, DialogEntrance, DialogFooter, DialogId},
};

use crate::menu_overlay::MenuOverlay;

const ENTER_ACTIVATES_KEY_CONTEXT: &str = "WalletEnterActivates";

/// Popover triggers open through their own Enter binding, so it stays in force there.
const ENTER_ACTIVATES_PREDICATE: &str = "(Dialog > WalletEnterActivates) && !Popover";

/// Marks that [`enter_activates`]'s key binding is installed in this app.
struct EnterActivatesBinding;

impl gpui::Global for EnterActivatesBinding {}

fn ensure_enter_activates_binding(cx: &mut App) {
    if !cx.has_global::<EnterActivatesBinding>() {
        cx.bind_keys([KeyBinding::new(
            "enter",
            NoAction,
            Some(ENTER_ACTIVATES_PREDICATE),
        )]);
        cx.set_global(EnterActivatesBinding);
    }
}

/// Enter goes to the focused control in `element` instead of running the dialog's Confirm.
/// [`app_button_base`](crate::controls::app_button_base) buttons already have this.
#[must_use]
pub fn enter_activates<E: InteractiveElement>(element: E) -> E {
    element.key_context(ENTER_ACTIVATES_KEY_CONTEXT)
}

/// A focus handle kept while `key` stays on screen, and the handle that locates it: `anchored`
/// gives a separate one for [`focus_anchor`], otherwise the handle itself. With `focus`, the
/// handle takes focus when it appears, unless focus is in a focus trap that doesn't contain it,
/// such as a popover above the dialog.
fn appearing_handle(
    key: impl Into<ElementId>,
    focus: bool,
    anchored: bool,
    window: &mut Window,
    cx: &mut App,
) -> (FocusHandle, FocusHandle) {
    window
        .use_keyed_state(key, cx, |window, cx| {
            let handle = cx.focus_handle();
            let anchor = if anchored {
                cx.focus_handle()
            } else {
                handle.clone()
            };
            if focus {
                let (handle, anchor) = (handle.clone(), anchor.clone());
                window.defer(cx, move |window, cx| {
                    if gpui_kit::base::active_focus_trap(window, cx)
                        .is_none_or(|trap| trap.contains(&anchor, window))
                    {
                        handle.focus(window, cx);
                    }
                });
            }
            (handle, anchor)
        })
        .read(cx)
        .clone()
}

/// Locates a button in the focus tree, which leaves the button's own handle out while disabled.
/// Absolute and zero-size, it takes no space, no hover and no tab stop. As a child it would cost
/// an icon-only button its square sizing, and every button that takes focus has a label.
fn focus_anchor(anchor: &FocusHandle) -> Div {
    div().absolute().size_0().track_focus(anchor)
}

#[derive(IntoElement)]
struct FocusedButton {
    key: ElementId,
    button: Button,
}

impl RenderOnce for FocusedButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (handle, anchor) = appearing_handle(self.key, true, true, window, cx);
        self.button
            .track_focus(&handle)
            .child(focus_anchor(&anchor))
    }
}

/// Focuses `button` each time it appears. For the default action of a screen or stage that
/// replaces the control that had focus, and of a dialog whose body has earlier tab stops.
#[must_use]
pub fn focus_on_appear(key: impl Into<ElementId>, button: Button) -> impl IntoElement {
    FocusedButton {
        key: key.into(),
        button,
    }
}

#[derive(IntoElement)]
struct FocusedContent<E: InteractiveElement + IntoElement + 'static> {
    key: ElementId,
    content: E,
    tab_stop: bool,
}

impl<E: InteractiveElement + IntoElement + 'static> RenderOnce for FocusedContent<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (handle, _) = appearing_handle(self.key, true, false, window, cx);
        let handle = handle.tab_stop(self.tab_stop);
        self.content.track_focus(&handle)
    }
}

/// [`focus_on_appear`] for a clickable row that isn't a [`Button`].
#[must_use]
pub fn focus_row_on_appear(key: impl Into<ElementId>, row: Stateful<Div>) -> impl IntoElement {
    FocusedContent {
        key: key.into(),
        content: row,
        tab_stop: true,
    }
}

/// Gives a dialog's content the initial focus instead of its first button, for a dialog whose
/// first button can be a destructive one such as Stop.
#[must_use]
pub fn neutral_focus(content: Div) -> impl IntoElement {
    FocusedContent {
        key: "wallet-dialog-neutral-focus".into(),
        content,
        tab_stop: false,
    }
}

/// A footer button that dispatches on its own dialog, whatever holds focus when it's clicked.
#[derive(IntoElement)]
struct DialogActionButton {
    /// Distinct per button: OK and Cancel render as siblings in one scope.
    key: &'static str,
    button: Button,
    action: Box<dyn Action>,
    /// Takes focus when the dialog opens, even after earlier tab stops in the body.
    focus: bool,
}

impl RenderOnce for DialogActionButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (handle, anchor) = appearing_handle(self.key, self.focus, self.focus, window, cx);
        let action = self.action;
        self.button
            .track_focus(&handle)
            .when(self.focus, |button| button.child(focus_anchor(&anchor)))
            .on_click(move |_, window, cx| handle.dispatch_action(&*action, window, cx))
    }
}

fn confirm_action_button(ok: Button, focus: bool) -> DialogActionButton {
    DialogActionButton {
        key: "wallet-dialog-ok",
        button: ok,
        action: Box::new(Confirm { secondary: false }),
        focus,
    }
}

fn cancel_action_button(cancel: Button, focus: bool) -> DialogActionButton {
    DialogActionButton {
        key: "wallet-dialog-cancel",
        button: enter_activates(cancel),
        action: Box::new(Cancel),
        focus,
    }
}

/// `ok` dispatching Confirm on its own dialog, for a footer without Cancel.
#[must_use]
pub fn confirm_button(ok: Button) -> impl IntoElement {
    confirm_action_button(ok, false)
}

fn button_row() -> Div {
    div().flex().items_center().gap_2()
}

/// Cancel left of `action`, with the action ahead of it in tab order. Tab order follows element
/// order, so the row is built action first and laid out reversed.
#[must_use]
pub fn action_first(cancel: impl IntoElement, action: impl IntoElement) -> Div {
    button_row().flex_row_reverse().child(action).child(cancel)
}

/// Dispatches Cancel on its own dialog, so its `on_close` runs. Enter on it, focused, cancels.
#[must_use]
pub fn cancel_button(cancel: Button) -> impl IntoElement {
    cancel_action_button(cancel, false)
}

/// Footer for a destructive confirmation: Cancel takes focus when the dialog opens, even when
/// the body has controls. Enter on the focused Cancel cancels.
#[must_use]
pub fn confirm_footer(cancel: Button, ok: Button) -> DialogFooter {
    DialogFooter::new().child(
        button_row()
            .child(cancel_action_button(cancel, true))
            .child(confirm_button(ok)),
    )
}

/// Footer for a confirmation whose action isn't destructive: the action is the first tab stop,
/// so Enter confirms when the dialog opens.
#[must_use]
pub fn action_first_footer(cancel: Button, ok: Button) -> DialogFooter {
    DialogFooter::new().child(action_first(cancel_button(cancel), confirm_button(ok)))
}

/// [`action_first_footer`] whose action takes focus even when the body has controls, for a
/// review.
#[must_use]
pub fn focused_action_footer(cancel: Button, ok: Button) -> DialogFooter {
    DialogFooter::new().child(action_first(
        cancel_button(cancel),
        confirm_action_button(ok, true),
    ))
}

/// GPUI registers hitboxes one deferred round at a time, but paints by global priority.
/// From the dialog layer, match both a popover and its nested selector before taking
/// priority over them. This also keeps these controls above earlier top-priority toasts.
pub fn above_dialog_popovers(child: impl IntoElement) -> impl IntoElement {
    gpui::deferred(gpui::deferred(child).with_priority(gpui_kit::base::TOP_PRIORITY))
}

/// The wallet dialogs open in each window, oldest first. Closing a dialog drops its builder, and
/// its menu with it.
#[derive(Default)]
struct OpenDialogs(Vec<(WindowId, WeakEntity<Option<MenuOverlay>>)>);

impl gpui::Global for OpenDialogs {}

pub(crate) fn active_dialog_menu(window: &Window, cx: &App) -> Option<Entity<Option<MenuOverlay>>> {
    let id = window.window_handle().window_id();
    cx.try_global::<OpenDialogs>()?
        .0
        .iter()
        .rev()
        .filter(|(window, _)| *window == id)
        .find_map(|(_, menu)| menu.upgrade())
}

/// The builder owns its menu slot. Its lifetime also tells us which dialog is on top.
fn track_dialog<D: Styled + ParentElement>(
    window: &Window,
    cx: &mut App,
) -> impl Fn(D, &Window, &App) -> D + use<D> {
    let menu = cx.new(|_| None);
    let open = &mut cx.default_global::<OpenDialogs>().0;
    open.retain(|(_, marker)| marker.upgrade().is_some());
    open.push((window.window_handle().window_id(), menu.downgrade()));
    move |dialog, window, cx| {
        if active_dialog_menu(window, cx).as_ref() == Some(&menu) {
            dialog.children(menu.read(cx).clone())
        } else {
            dialog.invisible()
        }
    }
}

/// Opens dialogs without an exit transition: dismissal guards need the builder dropped on close.
///
/// A dialog covered by a later one stays open but isn't painted, since gpui-component paints its
/// backdrop below every open dialog.
pub trait WalletDialogExt {
    /// [`WindowExt::open_dialog`] with [`DialogEntrance::None`].
    fn open_wallet_dialog<F>(&mut self, cx: &mut App, build: F) -> DialogId
    where
        F: Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static;

    /// [`WindowExt::open_alert_dialog`] with [`DialogEntrance::None`].
    fn open_wallet_alert_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(AlertDialog, &mut Window, &mut App) -> AlertDialog + 'static;
}

impl WalletDialogExt for Window {
    #[allow(clippy::disallowed_methods, reason = "this is the sanctioned wrapper")]
    fn open_wallet_dialog<F>(&mut self, cx: &mut App, build: F) -> DialogId
    where
        F: Fn(Dialog, &mut Self, &mut App) -> Dialog + 'static,
    {
        ensure_enter_activates_binding(cx);
        let layer = track_dialog(self, cx);
        self.open_dialog(cx, move |dialog, window, cx| {
            let dialog = build(dialog.entrance(DialogEntrance::None), window, cx);
            layer(dialog, window, cx)
        })
    }

    #[allow(clippy::disallowed_methods, reason = "this is the sanctioned wrapper")]
    fn open_wallet_alert_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(AlertDialog, &mut Self, &mut App) -> AlertDialog + 'static,
    {
        ensure_enter_activates_binding(cx);
        let layer = track_dialog(self, cx);
        self.open_alert_dialog(cx, move |dialog, window, cx| {
            let dialog = build(dialog.entrance(DialogEntrance::None), window, cx);
            layer(dialog, window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Focusable as _, Hsla, Render, TestAppContext, VisualTestContext, px, rgb};
    use gpui_component::input::{Input, InputState};

    use super::*;

    const LOWER: u32 = 0x11_22_33;
    const UPPER: u32 = 0x44_55_66;

    struct Page;

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            div()
        }
    }

    /// Whether the lower and the upper dialog's content is painted.
    fn painted(cx: &mut VisualTestContext) -> (bool, bool) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let quads = window.painted_quads();
            let has = |color: u32| {
                let color = Hsla::from(rgb(color));
                quads
                    .iter()
                    .any(|quad| quad.background.as_solid() == Some(color))
            };
            (has(LOWER), has(UPPER))
        })
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn paste_from_the_text_menu_over_a_dialog(cx: &mut TestAppContext) {
        use gpui::{ClipboardItem, Modifiers, MouseButton, point};
        use gpui_kit::test::TestWindowExt as _;

        cx.update(gpui_component::init);
        let window = cx.add_window(|window, cx| {
            let page = cx.new(|_| Page);
            gpui_component::Root::new(page, window, cx)
        });
        let cx = VisualTestContext::from_window(*window, cx).into_mut();
        let input = cx.update(|window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx));
            let field = input.clone();
            window.open_wallet_dialog(cx, move |dialog, _, _| {
                dialog
                    .w(px(480.))
                    .child(crate::controls::app_input(&field))
                    .child(div().h(px(180.)))
            });
            input
        });
        cx.write_to_clipboard(ClipboardItem::new_string("127.0.0.2".into()));
        let draw = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        draw(cx);
        let bounds = cx.update(|_, cx| input.read(cx).input_bounds());
        let at = point(bounds.left() + px(12.), bounds.center().y);
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        draw(cx);
        cx.update(|window, cx| window.within("popup-menu").click(2, cx));
        draw(cx);
        cx.update(|window, cx| {
            assert_eq!(input.read(cx).value(), "127.0.0.2");
            assert!(input.focus_handle(cx).is_focused(window));
            assert!(window.has_active_dialog(cx));
        });
    }

    #[gpui::test]
    fn a_covered_dialog_is_hidden_until_the_one_above_closes(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let window = cx.add_window(|window, cx| {
            let page = cx.new(|_| Page);
            gpui_component::Root::new(page, window, cx)
        });
        let cx = VisualTestContext::from_window(*window, cx).into_mut();
        let input = cx.update(|window, cx| cx.new(|cx| InputState::new(window, cx)));
        let field = input.clone();
        cx.update(|window, cx| {
            window.open_wallet_dialog(cx, move |dialog, _, _| {
                dialog
                    .child(div().size(px(40.)).bg(rgb(LOWER)))
                    .child(Input::new(&field))
            });
            input.focus_handle(cx).focus(window, cx);
        });
        assert_eq!(painted(cx), (true, false));
        cx.simulate_input("draft");

        for alert in [false, true] {
            cx.update(|window, cx| {
                let content = || div().size(px(40.)).bg(rgb(UPPER));
                if alert {
                    window
                        .open_wallet_alert_dialog(cx, move |dialog, _, _| dialog.child(content()));
                } else {
                    window.open_wallet_dialog(cx, move |dialog, _, _| dialog.child(content()));
                }
            });
            assert_eq!(painted(cx), (false, true), "alert: {alert}");

            cx.simulate_keystrokes("escape");
            assert_eq!(painted(cx), (true, false), "alert: {alert}");
            cx.update(|window, cx| {
                assert!(input.focus_handle(cx).is_focused(window), "alert: {alert}");
                assert_eq!(input.read(cx).value().as_ref(), "draft");
            });
        }
    }
}
