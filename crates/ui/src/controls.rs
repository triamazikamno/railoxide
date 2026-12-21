use gpui::{
    AnyElement, App, Div, ElementId, Entity, FontWeight, Hsla, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px, relative, rgb,
    transparent_black, transparent_white,
};
use gpui_component::input::{Input, InputGroup, InputState, Textarea, TextareaState};
use gpui_component::native_menu::NativeMenu;
use gpui_component::{
    ActiveTheme as _, Colorize as _, Disableable, Icon, IconName, IndexPath, Selectable, Sizable,
    alert::{Alert, AlertVariant},
    button::{Button, ButtonGroup, ButtonVariants},
    list::{List, ListDelegate, ListState},
    select::{SearchableVec, SelectDelegate, SelectItem},
    shimmer::ShimmerText,
};
use gpui_kit::base::input::{InputBaseState, InputModeKind};

use crate::dialog::enter_activates;
use crate::menu_overlay::MenuOverlay;
use crate::theme::{self, AMOUNT_PANEL_TEXT_SIZE, APP_TEXT_LINE_HEIGHT, APP_TEXT_SIZE};

/// Searchable items whose custom rows fill the menu width.
///
/// Uses the delegate hook to bypass the default `SelectItem` content-sized wrapper.
pub struct FullWidthSelectItems<T: SelectItem + 'static>(SearchableVec<T>);

impl<T: SelectItem + 'static> FullWidthSelectItems<T> {
    #[must_use]
    pub fn new(items: Vec<T>) -> Self {
        Self(SearchableVec::new(items))
    }
}

impl<T: SelectItem + 'static> SelectDelegate for FullWidthSelectItems<T> {
    type Item = T;

    fn items_count(&self, section: usize) -> usize {
        self.0.items_count(section)
    }

    fn item(&self, ix: IndexPath) -> Option<&Self::Item> {
        self.0.item(ix)
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        Self::Item: SelectItem<Value = V>,
        V: PartialEq,
    {
        self.0.position(value)
    }

    fn perform_search(&mut self, query: &str, window: &mut Window, cx: &mut App) -> gpui::Task<()> {
        self.0.perform_search(query, window, cx)
    }

    fn render_item(
        &self,
        _: IndexPath,
        item: &Self::Item,
        checked: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        Some(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap_1()
                .child(item.render(window, cx))
                .child(
                    Icon::new(IconName::Check)
                        .xsmall()
                        .when(!checked, Styled::invisible),
                )
                .into_any_element(),
        )
    }
}

/// Kit 1.1 draws Linux's fallback text menu at the window root, behind dialogs.
/// Use the field's own layer when it sits above a dialog, otherwise the dialog's.
fn text_menu<M: InputModeKind>(
    state: &Entity<InputBaseState<M>>,
    local: Option<Entity<Option<MenuOverlay>>>,
) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + use<M> {
    use gpui_component::{input, menu::PopupMenu};

    let state = state.downgrade();
    move |native, window, cx| {
        let Some(state) = state.upgrade() else {
            return native;
        };
        let field = state.read(cx);
        let caps = field.context_menu_capabilities();
        let Some(owner) = crate::dialog::active_dialog_menu(window, cx) else {
            let word = field.context_menu_misspelling(cx);
            return input::default_context_menu(
                input::spelling_context_menu(native, word.as_ref()),
                caps,
            );
        };
        let focus = gpui::Focusable::focus_handle(field, cx);
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            menu.action_context(focus)
                .menu_with_enable(
                    "Cut",
                    Box::new(input::Cut),
                    caps.is_editable() && caps.is_copyable(),
                )
                .menu_with_enable("Copy", Box::new(input::Copy), caps.is_copyable())
                .menu_with_enable("Paste", Box::new(input::Paste), caps.is_editable())
                .separator()
                .menu("Select All", Box::new(input::SelectAll))
        });
        MenuOverlay::show(local.as_ref().unwrap_or(&owner), menu, window, cx);
        native
    }
}

/// A searchable list with the same editing menu as `app_input_base`.
#[must_use]
pub fn app_searchable_list<D: ListDelegate>(
    state: &Entity<ListState<D>>,
    placeholder: impl Into<SharedString>,
) -> Div {
    let pane = div().child(List::new(state).small().search_placeholder(placeholder));
    #[cfg(target_os = "linux")]
    let pane = {
        use gpui::{Focusable as _, InteractiveElement as _, MouseButton};

        // Kit owns the input and publishes it as the list's focus handle. Let
        // the editor hit-test its whole frame. Install the menu on release
        // because a render after the press can reset the input's handler.
        let list = state.clone();
        pane.capture_any_mouse_up(move |event, window, cx| {
            if event.button == MouseButton::Right && list.focus_handle(cx).is_focused(window) {
                install_list_search_menu(window, cx);
            }
        })
    };
    pane
}

#[cfg(target_os = "linux")]
fn install_list_search_menu(window: &mut Window, cx: &mut App) {
    use gpui_component::{WindowExt as _, input::AnyInputState};

    if let Some(AnyInputState::Input(field)) = window.focused_input(cx) {
        let menu = text_menu(&field, None);
        field.update(cx, |state, _| {
            state.on_context_menu(std::rc::Rc::new(move |_, _, position, window, cx| {
                menu(NativeMenu::new(), window, cx).show(position, window, cx);
            }));
        });
    }
}

#[must_use]
pub fn app_input_base(state: &Entity<InputState>) -> Input {
    Input::new(state).when(cfg!(target_os = "linux"), |input| {
        input.context_menu(text_menu(state, None))
    })
}

#[must_use]
pub fn app_textarea(state: &Entity<TextareaState>) -> Textarea {
    Textarea::new(state)
        .when(cfg!(target_os = "linux"), |input| {
            input.context_menu(text_menu(state, None))
        })
        .w_full()
        .px(px(8.0))
        .bg(rgb(theme::SURFACE))
}

#[must_use]
pub fn app_input(state: &Entity<InputState>) -> Input {
    app_input_base(state)
        .w_full()
        .px(px(8.0))
        .bg(rgb(theme::SURFACE))
}

/// Mount the editing menu beside the search field so it shares the field's
/// focus trap, even when the Logs panel is above a dialog.
pub fn search_input(
    state: &Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) -> (Input, Option<impl IntoElement + use<>>) {
    let input = app_input(state);
    if cfg!(target_os = "linux") && crate::dialog::active_dialog_menu(window, cx).is_some() {
        let owner = window.use_keyed_state("search-input-menu", cx, |_, _| None);
        let menu = owner.read(cx).clone();
        (input.context_menu(text_menu(state, Some(owner))), menu)
    } else {
        (input, None)
    }
}

/// The same input contract inside an [`InputGroup`] frame, which owns the
/// surface and border so the control paints none of its own.
#[must_use]
pub fn app_input_group(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    label: impl Into<SharedString>,
) -> InputGroup {
    InputGroup::new(id)
        .bg(rgb(theme::SURFACE))
        .input(app_input_base(state).px(px(8.0)).aria_label(label))
}

/// Recipient field shared by Unshield and browser Send, with integrated trailing actions.
#[must_use]
pub fn recipient_input(state: &Entity<InputState>, actions: impl IntoElement) -> Input {
    app_input(state)
        .px_3()
        .aria_label("Recipient")
        .suffix(actions)
}

#[must_use]
pub fn recipient_book_button(id: impl Into<ElementId>) -> Button {
    app_button_base(id)
        .icon(Icon::empty().path("ui/icons/book-user.svg"))
        .outline()
        .small()
        .compact()
        .accessibility_label("Select recipient")
        .tooltip("Select recipient")
}

#[must_use]
pub fn app_masked_input(state: &Entity<InputState>, disabled: bool) -> Div {
    div().w_full().child(
        app_input(state)
            .role(gpui::accesskit::Role::PasswordInput)
            .disabled(disabled),
    )
}

#[must_use]
pub fn app_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    let label: SharedString = label.into();
    app_button_base(id)
        .accessibility_label(label.clone())
        .child(app_button_label(label))
}

#[must_use]
pub fn amount_max_button(id: impl Into<ElementId>, amount: Option<String>) -> Button {
    app_button(
        id,
        amount.map_or_else(|| "Max".to_owned(), |amount| format!("Max: {amount}")),
    )
    .link()
    .xsmall()
    .compact()
}

/// Enter on it clicks it, also inside a dialog, where Enter otherwise runs the dialog's Confirm.
#[must_use]
pub fn app_button_base(id: impl Into<ElementId>) -> Button {
    enter_activates(Button::new(id).secondary())
}

/// Shared Public action mode control. The caller owns the selected mode.
#[must_use]
pub fn public_action_mode_group(
    id: impl Into<ElementId>,
    shield_selected: bool,
    disabled: bool,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> ButtonGroup {
    action_mode_group(
        id,
        shield_selected,
        disabled,
        [
            ("shield", "Shield", "ui/icons/shield.svg"),
            ("send", "Send", "ui/icons/arrow-big-right-dash.svg"),
        ],
        on_change,
    )
}

/// Two action modes with the same selection and keyboard behavior on both surfaces.
#[must_use]
pub fn action_mode_group(
    id: impl Into<ElementId>,
    first_selected: bool,
    disabled: bool,
    choices: [(&'static str, &'static str, &'static str); 2],
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> ButtonGroup {
    let on_change = std::rc::Rc::new(on_change);
    let segment = |id, label, icon, shield| {
        let on_change = on_change.clone();
        let selected = shield == first_selected;
        app_button(id, label)
            .flex_1()
            .min_w_0()
            .icon(Icon::empty().path(icon).small())
            .selected(selected)
            .when(selected, ButtonVariants::primary)
            .on_click(move |_, window, cx| on_change(&shield, window, cx))
    };
    ButtonGroup::new(id)
        .w_full()
        .outline()
        .disabled(disabled)
        .child(segment(choices[0].0, choices[0].1, choices[0].2, true))
        .child(
            segment(choices[1].0, choices[1].1, choices[1].2, false)
                // The selected segment owns the shared one-pixel border, as on desktop.
                .when(!first_selected, |button| button.border_l_1().ml(-px(1.0))),
        )
}

#[must_use]
pub fn app_segment_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    disabled: bool,
    accessory: Option<AnyElement>,
) -> Button {
    let label: SharedString = label.into();
    app_button_base(id)
        .accessibility_label(label.clone())
        .selected(selected)
        .disabled(disabled)
        .when(!disabled, |button| {
            button
                .bg(if selected {
                    rgb(theme::SURFACE_HOVER)
                } else {
                    gpui::transparent_black().into()
                })
                .text_color(rgb(if selected {
                    theme::PRIMARY
                } else {
                    theme::TEXT_MUTED
                }))
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .child(app_button_label(label))
                .children(accessory),
        )
}

#[must_use]
pub fn app_inline_control_row(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(div().min_w(px(0.0)).child(app_muted_text(label)))
        .child(div().flex_none().child(control))
}

/// Inherits the control's font size while keeping shared proportional leading.
#[must_use]
pub fn app_button_label(label: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(APP_TEXT_SIZE)
        .font_weight(FontWeight::NORMAL)
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .child(label.into())
}

/// Body text owns its font size and line height; control labels inherit their size.
#[must_use]
pub fn app_text(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(APP_TEXT_SIZE)
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .child(label.into())
}

/// A borderless input for an amount panel's leading amount. Its height follows the shared line
/// height at the panel text size, so the text and the control scale together.
#[must_use]
pub fn app_amount_input(state: &Entity<InputState>) -> Input {
    let input = app_input_base(state)
        .appearance(false)
        .px_0()
        .text_size(AMOUNT_PANEL_TEXT_SIZE)
        .line_height(relative(APP_TEXT_LINE_HEIGHT));
    // `Input::h` sizes multi-line inputs only; the frame height goes through `Styled`.
    Styled::h(input, AMOUNT_PANEL_TEXT_SIZE * APP_TEXT_LINE_HEIGHT)
}

/// Read-only text at the amount panel size, on the same line box as [`app_amount_input`].
#[must_use]
pub fn app_amount_text(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(AMOUNT_PANEL_TEXT_SIZE)
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .child(label.into())
}

#[must_use]
pub fn app_muted_text(label: impl Into<SharedString>) -> Div {
    app_text(label).text_color(rgb(theme::TEXT_MUTED))
}

/// The colour of an [`app_notice`] rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppNoticeTone {
    Info,
    Warning,
}

/// Body text behind a toned left rule, for something worth noticing but less urgent than an Alert.
#[must_use]
pub fn app_notice(tone: AppNoticeTone, label: impl Into<SharedString>, cx: &App) -> Div {
    let color = match tone {
        AppNoticeTone::Info => cx.theme().info,
        AppNoticeTone::Warning => cx.theme().warning,
    };
    app_text(label)
        .whitespace_normal()
        .border_l_3()
        .border_color(color)
        .pl_3()
}

/// A small `variant` [`Alert`] as a frame that can hold more than text, such as an action
/// button. The frame takes the Alert's border, background, radius and padding, and the message
/// keeps its icon. `aside`, such as a button, sits at the message's right. Callers add their
/// other children under the message.
#[must_use]
pub fn alert_frame(
    id: impl Into<ElementId>,
    variant: AlertVariant,
    message: impl Into<SharedString>,
    aside: Option<AnyElement>,
    cx: &App,
) -> Div {
    let toned = |color: Hsla| {
        (
            color.mix_oklab(transparent_white(), 0.3),
            color.mix_oklab(transparent_white(), 0.04),
        )
    };
    let (id, message) = (id.into(), message.into());
    // The variant constructors also set the variant's icon.
    let ((border, background), alert) = match variant {
        AlertVariant::Default => (
            (cx.theme().border, cx.theme().background),
            Alert::new(id, message),
        ),
        AlertVariant::Info => (toned(cx.theme().info), Alert::info(id, message)),
        AlertVariant::Success => (toned(cx.theme().success), Alert::success(id, message)),
        AlertVariant::Warning => (toned(cx.theme().warning), Alert::warning(id, message)),
        AlertVariant::Error => (toned(cx.theme().danger), Alert::error(id, message)),
    };
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(border)
        .bg(background)
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(alert.small().p_0().border_0().bg(transparent_black())),
                )
                .children(aside),
        )
}

/// Loading shimmer with the app's highlight; inherits the parent's text style.
#[must_use]
pub fn app_shimmer(label: impl Into<SharedString>) -> ShimmerText {
    // The theme default only mixes 20% toward the foreground, which barely shows on muted text.
    ShimmerText::new(label)
        .highlight_color(rgb(0xffffff))
        .duration(std::time::Duration::from_secs(3))
}

/// [`app_text`] with a loading shimmer, for a wait under way.
#[must_use]
pub fn app_shimmer_text(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(APP_TEXT_SIZE)
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .child(app_shimmer(label))
}

/// [`app_amount_text`], muted with a loading shimmer, for an amount being updated. The
/// highlight can't show on full-strength text.
#[must_use]
pub fn app_amount_shimmer_text(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(AMOUNT_PANEL_TEXT_SIZE)
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .text_color(rgb(theme::TEXT_MUTED))
        .child(app_shimmer(label))
}

/// [`app_muted_text`] with a loading shimmer, for a wait under way.
#[must_use]
pub fn app_muted_shimmer_text(label: impl Into<SharedString>) -> Div {
    app_shimmer_text(label).text_color(rgb(theme::TEXT_MUTED))
}

#[must_use]
pub fn app_strong_text(label: impl Into<SharedString>) -> Div {
    app_text(label)
        .text_color(rgb(theme::TEXT))
        .font_weight(FontWeight::MEDIUM)
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{
        AppContext as _, ClipboardItem, Context, Entity, Focusable as _, IntoElement,
        ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div,
    };
    use gpui_component::input::{
        Copy, Cut, Delete, InputState, MoveToPreviousWord, SelectAll, SelectToPreviousWordStart,
    };

    use super::app_masked_input;

    struct MaskedInputProbe {
        input: Entity<InputState>,
    }

    impl Render for MaskedInputProbe {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<'_, Self>,
        ) -> impl IntoElement {
            div().w_full().child(app_masked_input(&self.input, false))
        }
    }

    #[gpui::test]
    fn masked_input_blocks_secret_export_and_word_boundaries(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let input_slot = Rc::new(RefCell::new(None));
        let input_slot_for_window = Rc::clone(&input_slot);
        let window = cx.add_window(|window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).masked(true));
            input.update(cx, |input, cx| input.set_value("secret value", window, cx));
            *input_slot_for_window.borrow_mut() = Some(input.clone());
            let probe = cx.new(|_| MaskedInputProbe { input });
            gpui_component::Root::new(probe, window, cx)
        });
        let input = input_slot.borrow_mut().take().expect("masked input entity");
        let cx = VisualTestContext::from_window(*window, cx).into_mut();

        cx.update(|window, app| {
            input.read(app).focus_handle(app).focus(window, app);
        });
        cx.refresh().expect("refresh masked input test window");
        cx.run_until_parked();

        cx.dispatch_action(SelectAll);
        cx.write_to_clipboard(ClipboardItem::new_string("keep me".to_owned()));
        cx.dispatch_action(Copy);
        assert_eq!(
            cx.read_from_clipboard()
                .expect("clipboard item")
                .text()
                .as_deref(),
            Some("keep me")
        );
        cx.dispatch_action(Cut);
        let value = cx.update(|_, app| input.read(app).value());
        assert_eq!(value.as_ref(), "secret value");
        assert_eq!(
            cx.read_from_clipboard()
                .expect("clipboard item")
                .text()
                .as_deref(),
            Some("keep me")
        );

        cx.update(|window, app| {
            input.update(app, |input, cx| input.set_value("aaa bbb", window, cx));
        });
        cx.run_until_parked();
        cx.dispatch_action(MoveToPreviousWord);
        let cursor = cx.update(|_, app| input.read(app).cursor_position());
        assert_eq!(cursor.character, 0);

        cx.update(|window, app| {
            input.update(app, |input, cx| input.set_value("aaa bbb", window, cx));
        });
        cx.run_until_parked();
        cx.dispatch_action(SelectToPreviousWordStart);
        cx.dispatch_action(Delete);
        let value = cx.update(|_, app| input.read(app).value());
        assert_eq!(value.as_ref(), "");
    }
}
