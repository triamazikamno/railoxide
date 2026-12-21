//! Kit 1.1's window menus paint below dialogs. Keep the popup in the layer
//! of the control that opened it, with Kit handling navigation and dismissal.

use gpui::{
    App, DismissEvent, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, RenderOnce, Styled as _, Window, anchored, div, px,
};
use gpui_component::menu::PopupMenu;

const MENU_CONTEXT: &str = "WalletMenuOverlay";

/// Let Kit restore the menu's owner before another popup saves its return focus.
pub fn dismiss_focused_menu_overlay(window: &Window, cx: &mut App) {
    if window
        .context_stack()
        .iter()
        .any(|ctx| ctx.contains(MENU_CONTEXT))
        && let Some(menu) = window.focused(cx)
    {
        window.defer(cx, move |window, cx| {
            menu.dispatch_action(&gpui_kit::base::actions::Cancel, window, cx);
        });
    }
}

#[derive(Clone, IntoElement)]
pub(crate) struct MenuOverlay {
    menu: Entity<PopupMenu>,
    position: Point<Pixels>,
}

impl MenuOverlay {
    pub(crate) fn show(
        owner: &Entity<Option<Self>>,
        menu: Entity<PopupMenu>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = menu.focus_handle(cx);
        // Dismiss on Tab, but keep the focused menu mounted when the window
        // deactivates. Removing it then can give Enter to the dialog host.
        menu.update(cx, |_, cx| {
            cx.on_focus_out(&focus, window, |_, _, window, cx| {
                if window.is_window_active() {
                    cx.emit(DismissEvent);
                }
            })
            .detach();
        });
        focus.focus(window, cx);
        owner.update(cx, |state, cx| {
            cx.subscribe(&menu, |state, dismissed, _: &DismissEvent, cx| {
                if state.as_ref().is_some_and(|open| open.menu == dismissed) {
                    *state = None;
                    cx.notify();
                }
            })
            .detach();
            *state = Some(Self {
                menu,
                position: window.mouse_position(),
            });
            cx.notify();
        });
    }
}

impl RenderOnce for MenuOverlay {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let menu = anchored()
            .position(self.position)
            .snap_to_window_with_margin(px(8.))
            .child(self.menu);
        let blocker = div()
            .key_context(MENU_CONTEXT)
            .w(window.bounds().size.width)
            .h(window.bounds().size.height)
            .on_scroll(|_, _, cx| cx.stop_propagation());
        // Menus must clear the Logs panel, which stays interactive above dialogs.
        crate::dialog::above_dialog_popovers(anchored().child(blocker.child(menu)))
    }
}
