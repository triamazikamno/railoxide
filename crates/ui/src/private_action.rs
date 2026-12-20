//! Portable private-action presentation. Callers own amounts, eligibility and commands.
pub mod self_broadcast;
use gpui::{
    App, Div, ElementId, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
    relative, rems, rgb,
};
use gpui_component::{
    Disableable, Sizable,
    button::{ButtonGroup, ButtonVariants},
    popover::Popover,
    switch::Switch,
};

use crate::controls::{app_muted_text, app_segment_button, app_strong_text};
use crate::theme::{self, APP_MONO_FONT_FAMILY, APP_TEXT_LINE_HEIGHT, APP_TEXT_SIZE};

#[must_use]
pub fn asset_row(label: impl Into<SharedString>, icon: Option<gpui::ImageSource>) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .size_4()
                .flex_none()
                .children(icon.map(|icon| gpui::img(icon).size_full().rounded_full())),
        )
        .child(div().min_w_0().truncate().child(label.into()))
}

#[must_use]
pub fn broadcaster_count_label(count: usize) -> String {
    match count {
        0 => "no broadcasters yet".into(),
        1 => "1 broadcaster".into(),
        count => format!("{count} broadcasters"),
    }
}

#[must_use]
pub fn fee_token_row(label: &str, icon: Option<gpui::ImageSource>, count: usize) -> Div {
    asset_row(
        format!("{label} · {}", broadcaster_count_label(count)),
        icon,
    )
}

#[must_use]
pub fn fee_token_control(control: impl IntoElement) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(app_muted_text("Fee token"))
        .child(control)
}

#[must_use]
pub fn asset_select<D>(
    state: &gpui::Entity<gpui_component::select::SelectState<D>>,
    disabled: bool,
) -> gpui_component::select::Select<D>
where
    D: gpui_component::select::SelectDelegate + 'static,
    <D::Item as gpui_component::select::SelectItem>::Value: PartialEq + Clone,
{
    gpui_component::select::Select::new(state)
        .w_full()
        .placeholder("Select asset")
        .disabled(disabled)
}

#[must_use]
pub fn amount_input(
    state: &gpui::Entity<gpui_component::input::InputState>,
    disabled: bool,
    submit_enabled: bool,
    submit: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    use gpui::InteractiveElement as _;
    div()
        .on_action(move |_: &gpui_component::input::Enter, window, cx| {
            if submit_enabled {
                submit(window, cx);
            }
        })
        .child(crate::controls::app_input(state).disabled(disabled))
}

pub struct BroadcasterSettings {
    pub allow_out_of_range: bool,
    pub favorites_only: bool,
    pub random_selected: bool,
    pub specific_label: String,
    pub candidate_count: usize,
    pub disabled: bool,
}

#[derive(Clone, Copy)]
pub enum BroadcasterSettingsEvent {
    Random,
    ChooseSpecific,
    AllowOutOfRange(bool),
    FavoritesOnly(bool),
}

/// Toggles the `Favorites only` broadcaster filter of the enclosing [`broadcaster_settings`].
#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(namespace = private_action, no_json)]
pub struct ToggleFavoritesOnly;

/// Toggles the `Allow out-of-range fees` broadcaster filter of the enclosing
/// [`broadcaster_settings`].
#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(namespace = private_action, no_json)]
pub struct ToggleAllowOutOfRange;

/// The host's `fee_token` field and the `Broadcaster` field, which share a row where both fit
/// and stack where they don't.
#[must_use]
pub fn broadcaster_settings(
    id: impl Into<ElementId>,
    settings: BroadcasterSettings,
    fee_token: impl IntoElement,
    on_change: impl Fn(BroadcasterSettingsEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    use BroadcasterSettingsEvent as Event;
    use gpui::InteractiveElement as _;
    let on_change = std::rc::Rc::new(on_change);
    let policy = on_change.clone();
    let favorites = on_change.clone();
    let (allow_out_of_range, favorites_only) =
        (settings.allow_out_of_range, settings.favorites_only);
    let filters = broadcaster_filters(&settings);
    div()
        .id(id)
        .min_w_0()
        .flex()
        .flex_wrap()
        .gap_3()
        .on_action(move |_: &ToggleFavoritesOnly, window, cx| {
            favorites(Event::FavoritesOnly(!favorites_only), window, cx);
        })
        .on_action(move |_: &ToggleAllowOutOfRange, window, cx| {
            policy(Event::AllowOutOfRange(!allow_out_of_range), window, cx);
        })
        // The bases decide when the fields stack. Alone on a line, a field still shrinks to fit.
        .child(
            div()
                .flex_grow_1()
                .flex_basis(rems(12.5))
                .min_w_0()
                .flex()
                .flex_col()
                .child(fee_token),
        )
        .child(
            div()
                .flex_grow_1()
                // Fits both segments' labels beside the counted filter button.
                .flex_basis(rems(26.))
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(app_muted_text("Broadcaster"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(broadcaster_choice(settings, on_change).flex_1().min_w_0())
                        .child(filters),
                ),
        )
}

/// The filter button and its menu. While a filter is on, the button is selected and counts
/// them, and its tooltip and accessible name list them.
fn broadcaster_filters(settings: &BroadcasterSettings) -> impl IntoElement + use<> {
    use gpui::{InteractiveElement as _, prelude::FluentBuilder as _};
    use gpui_component::{Selectable as _, menu::DropdownMenu as _};
    let (favorites, out_of_range) = (settings.favorites_only, settings.allow_out_of_range);
    let disabled = settings.disabled;
    let active = [
        (favorites, "Favorites only"),
        (out_of_range, "Allow out-of-range fees"),
    ]
    .into_iter()
    .filter_map(|(on, label)| on.then_some(label))
    .collect::<Vec<_>>();
    let name = if active.is_empty() {
        SharedString::from("Broadcaster filters")
    } else {
        format!("Broadcaster filters: {}", active.join(", ")).into()
    };
    crate::controls::app_button_base("broadcaster-filters")
        .outline()
        .compact()
        .icon(gpui_component::Icon::empty().path(crate::icons::list_filter_icon_path()))
        .when(!active.is_empty(), |button| {
            button.label(active.len().to_string())
        })
        .selected(!active.is_empty())
        .disabled(disabled)
        .accessibility_label(name.clone())
        .tooltip(name)
        .debug_selector(|| "broadcaster-filters".into())
        // The button sits at the trailing edge, so the menu opens toward the fields.
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _window, cx| {
            // A row's action dispatches from the focused element, and Tab can leave an open menu.
            let focus = gpui::Focusable::focus_handle(&menu, cx);
            menu.action_context(focus)
                .menu_with_check_and_disabled(
                    "Favorites only",
                    favorites,
                    Box::new(ToggleFavoritesOnly),
                    disabled,
                )
                .menu_with_check_and_disabled(
                    "Allow out-of-range fees",
                    out_of_range,
                    Box::new(ToggleAllowOutOfRange),
                    disabled,
                )
        })
}

/// Random or a specific broadcaster. Without a candidate it is disabled and a hover hint says
/// why, so the controls below don't move when broadcasters come and go.
fn broadcaster_choice(
    settings: BroadcasterSettings,
    on_change: std::rc::Rc<impl Fn(BroadcasterSettingsEvent, &mut Window, &mut App) + 'static>,
) -> gpui::Stateful<Div> {
    use BroadcasterSettingsEvent as Event;
    use gpui::{InteractiveElement, StatefulInteractiveElement as _, prelude::FluentBuilder as _};
    use gpui_component::tooltip::Tooltip;
    let random = on_change.clone();
    let disabled = settings.disabled || settings.candidate_count == 0;
    div()
        .id("choice-help")
        .when(settings.candidate_count == 0, |this| {
            this.tooltip(|window, cx| {
                Tooltip::new("No eligible broadcaster currently advertises this token.")
                    .build(window, cx)
            })
        })
        .child(
            ButtonGroup::new("choice")
                .outline()
                .compact()
                .w_full()
                .disabled(disabled)
                .child(
                    app_segment_button(
                        "random",
                        "Random",
                        settings.random_selected,
                        disabled,
                        None,
                    )
                    .flex_1()
                    .min_w_0()
                    .on_click(move |_, window, cx| random(Event::Random, window, cx)),
                )
                .child(
                    app_segment_button(
                        "specific",
                        settings.specific_label,
                        !settings.random_selected,
                        disabled,
                        None,
                    )
                    .flex_1()
                    .min_w_0()
                    .on_click(move |_, window, cx| {
                        on_change(Event::ChooseSpecific, window, cx);
                    }),
                ),
        )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayRow {
    pub label: String,
    pub value: String,
    pub suffix: Option<String>,
}

/// What follows the fee rows in [`transaction_fee_breakdown`]: the network gas value and the
/// plan's shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeeBreakdownNotes {
    pub network_gas: String,
    pub shape: String,
}

#[must_use]
pub fn display_row(row: DisplayRow) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_start()
        .justify_between()
        .gap_3()
        .child(app_muted_text(row.label).flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap_1()
                .text_align(gpui::TextAlign::Right)
                .child(app_strong_text(row.value).min_w_0().whitespace_normal())
                .children(
                    row.suffix
                        .map(|suffix| app_strong_text(suffix).min_w_0().whitespace_normal()),
                ),
        )
}

#[must_use]
pub fn fee_mode_toggle(
    id: impl Into<ElementId>,
    unshield: bool,
    broadcaster: bool,
    add_on_top: bool,
    disabled: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Div {
    let (deduct_help, add_help) = match (unshield, broadcaster) {
        (false, _) => (
            "Use the entered amount as the token spend. Recipient receives less after the broadcaster fee.",
            "Recipient receives the entered amount. The wallet adds the broadcaster fee on top.",
        ),
        (true, true) => (
            "Use the entered amount as the token spend. Recipient receives less after the RAILGUN fee, and after broadcaster fee if paid in this token.",
            "Recipient receives the entered amount. The wallet adds the RAILGUN fee, and broadcaster fee if paid in this token.",
        ),
        (true, false) => (
            "Use the entered amount as the token spend. Recipient receives less after the RAILGUN fee.",
            "Recipient receives the entered amount. The wallet adds the RAILGUN fee on top.",
        ),
    };
    let on_change = std::rc::Rc::new(on_change);
    let deduct = on_change.clone();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(app_muted_text("Fees"))
        .child(
            ButtonGroup::new(id)
                .outline()
                .compact()
                .disabled(disabled)
                .child(
                    app_segment_button("deduct", "Deduct", !add_on_top, disabled, None)
                        .tooltip(deduct_help)
                        .on_click(move |_, window, cx| deduct(false, window, cx)),
                )
                .child(
                    app_segment_button("add", "Add on top", add_on_top, disabled, None)
                        .tooltip(add_help)
                        .on_click(move |_, window, cx| on_change(true, window, cx)),
                ),
        )
}

#[must_use]
pub fn native_top_up_control(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    funding_detail: String,
    enabled: bool,
    disabled: bool,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
    use gpui_component::tooltip::Tooltip;

    div().child(
        div()
            .id(id)
            .tooltip(move |window, cx| {
                let detail = funding_detail.clone();
                let width = (window.viewport_size().width - window.rem_size() * 3.0)
                    .min(window.rem_size() * 20.0);
                Tooltip::element(move |_, _| {
                    div()
                        .max_w(width)
                        .whitespace_normal()
                        .line_height(relative(APP_TEXT_LINE_HEIGHT))
                        .child(detail.clone())
                })
                .build(window, cx)
            })
            .child(
                Switch::new("native-top-up")
                    .label(label.into())
                    .checked(enabled)
                    .disabled(disabled)
                    .on_click(on_change),
            ),
    )
}

#[must_use]
pub fn unshield_output_toggle(
    id: impl Into<ElementId>,
    native_label: impl Into<SharedString>,
    wrapped_label: impl Into<SharedString>,
    unwrap: bool,
    disabled: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Div {
    let on_change = std::rc::Rc::new(on_change);
    let native = on_change.clone();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(app_muted_text("Output"))
        .child(
            ButtonGroup::new(id)
                .outline()
                .disabled(disabled)
                .child(
                    app_segment_button("native", native_label, unwrap, disabled, None)
                        .on_click(move |_, window, cx| native(true, window, cx)),
                )
                .child(
                    app_segment_button("wrapped", wrapped_label, !unwrap, disabled, None)
                        .on_click(move |_, window, cx| on_change(false, window, cx)),
                ),
        )
}

#[must_use]
pub fn outcome(rows: impl IntoIterator<Item = DisplayRow>) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .children(rows.into_iter().map(display_row))
}

/// The estimate card: the title, an info control with the caveat, the broadcaster and the refresh
/// button on one header row, then the outcome rows and the fee breakdown.
#[must_use]
pub fn estimated_outcome(
    broadcaster: String,
    rows: Vec<DisplayRow>,
    fee_breakdown: impl IntoElement,
    refresh_id: impl Into<ElementId>,
    refreshing: bool,
    on_refresh: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER_STRONG))
        .bg(rgb(theme::SURFACE_ELEVATED))
        .child(estimated_outcome_header(
            broadcaster,
            refresh_id.into(),
            refreshing,
            on_refresh,
        ))
        .child(outcome(rows))
        .child(fee_breakdown)
}

/// The estimate card's header row: the title, the caveat's info control, the broadcaster and the
/// refresh button.
fn estimated_outcome_header(
    broadcaster: String,
    refresh_id: ElementId,
    refreshing: bool,
    on_refresh: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let caveat_id = |name: &'static str| {
        ElementId::NamedChild(std::sync::Arc::new(refresh_id.clone()), name.into())
    };
    let caveat = Popover::new(caveat_id("caveat"))
        .trigger(
            crate::controls::app_button_base(caveat_id("caveat-button"))
                .ghost()
                .small()
                // The other info icons' 14px icon in an 18px box, in their colour.
                .size(px(18.0))
                .text_color(rgb(theme::TEXT_MUTED))
                .icon(gpui_component::IconName::Info)
                .accessibility_label(ESTIMATE_CAVEAT_TITLE),
        )
        .content(|_, window, _| {
            crate::hint::hint_card(ESTIMATE_CAVEAT_TITLE, theme::INFO, window).child(
                div().whitespace_normal().child(
                    "Proof is not generated yet; the final fee may move slightly before publish.",
                ),
            )
        });
    div()
        .flex()
        .items_start()
        .gap_2()
        .child(app_strong_text("Estimated outcome").flex_none())
        // One text line high, so the info button centres on the title.
        .child(
            div()
                .flex_none()
                .h(APP_TEXT_SIZE * APP_TEXT_LINE_HEIGHT)
                .flex()
                .items_center()
                .child(caveat),
        )
        .child(
            app_muted_text(broadcaster)
                .flex_1()
                .min_w_0()
                .font_family(APP_MONO_FONT_FAMILY)
                .text_align(gpui::TextAlign::Right)
                .whitespace_normal(),
        )
        .child(
            crate::controls::app_button_base(refresh_id)
                .ghost()
                .xsmall()
                .compact()
                .flex_none()
                .icon(gpui_component::Icon::empty().path(crate::icons::refresh_ccw_icon_path()))
                .accessibility_label("Refresh estimate")
                .tooltip("Refresh estimate")
                .loading(refreshing)
                .disabled(refreshing)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_refresh(window, cx);
                }),
        )
}

/// The info control's title and accessibility label.
const ESTIMATE_CAVEAT_TITLE: &str = "About this estimate";

fn estimate_detail_text(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_size(rems(0.875))
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .text_color(rgb(theme::TEXT_SUBTLE))
        .whitespace_normal()
        .child(text.into())
}

/// The transaction fee row, which opens the fee rows and `notes`.
#[must_use]
pub fn transaction_fee_breakdown(
    id: impl Into<ElementId>,
    total: String,
    rows: Vec<DisplayRow>,
    notes: FeeBreakdownNotes,
    open: bool,
    edit_action: Option<gpui::AnyElement>,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    gpui_component::collapsible::Collapsible::new()
        .open(open)
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    crate::controls::app_button_base(id)
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .h_auto()
                        .min_h_8()
                        .px_0()
                        .py_1()
                        .text_size(APP_TEXT_SIZE)
                        .line_height(relative(APP_TEXT_LINE_HEIGHT))
                        .accessibility_label("Transaction fee")
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(div().flex_none().child("Transaction fee"))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap_2()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_align(gpui::TextAlign::Right)
                                                .whitespace_normal()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .child(total),
                                        )
                                        .child(
                                            gpui_component::Icon::new(if open {
                                                gpui_component::IconName::ChevronUp
                                            } else {
                                                gpui_component::IconName::ChevronDown
                                            })
                                            .xsmall()
                                            .flex_none()
                                            .text_color(rgb(theme::TEXT_MUTED)),
                                        ),
                                ),
                        )
                        .on_click(move |_, window, cx| on_toggle(!open, window, cx)),
                )
                .children(edit_action),
        )
        .content(transaction_fee_breakdown_content(rows, notes))
}

fn transaction_fee_breakdown_content(rows: Vec<DisplayRow>, notes: FeeBreakdownNotes) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .py_2()
        .border_t_1()
        .border_color(rgb(theme::BORDER))
        .children(
            rows.into_iter()
                .map(|row| transaction_fee_row(row.label, row.value, false)),
        )
        .child(transaction_fee_row(
            "Network gas".into(),
            notes.network_gas,
            true,
        ))
        .child(estimate_detail_text(notes.shape))
}

fn transaction_fee_row(label: String, value: String, muted: bool) -> Div {
    div()
        .flex()
        .items_start()
        .justify_between()
        .gap_3()
        .text_size(rems(0.875))
        .line_height(relative(APP_TEXT_LINE_HEIGHT))
        .text_color(rgb(if muted {
            theme::TEXT_SUBTLE
        } else {
            theme::TEXT
        }))
        .child(div().flex_none().child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_align(gpui::TextAlign::Right)
                .whitespace_normal()
                .child(value),
        )
}

#[must_use]
pub fn warning(
    id: impl Into<ElementId>,
    message: impl Into<SharedString>,
) -> gpui_component::alert::Alert {
    gpui_component::alert::Alert::warning(id, message.into()).small()
}

#[must_use]
pub const fn spend_capacity_warning(unshield: bool) -> &'static str {
    if unshield {
        "Spend capacity is limited by private note fragmentation and POI verification status."
    } else {
        "Spend capacity is limited by private note fragmentation and POI verification status. One send can spend up to 8 proof chunks."
    }
}

pub const NATIVE_TOP_UP_LINKAGE_WARNING: &str = "The token unshield and native gas top-up are public outputs to the same recipient and can be linked.";
