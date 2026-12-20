//! The fold that a list of only good privacy factors sits behind on the Unshield and Send forms:
//! one line with their number that opens them, carrying the common amounts' button while folded.

use std::rc::Rc;

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window, div,
    relative, rgb,
};
use gpui_component::{
    Icon, IconName, Sizable as _, button::ButtonVariants as _, collapsible::Collapsible,
};
use ui::controls::app_button_base;
use ui::theme::{self, APP_TEXT_LINE_HEIGHT, APP_TEXT_SIZE};
use wallet_ops::PrivacyLevel;

use super::{AmountPrivacyPresentation, level_style};

/// Called with whether a list of only good factors is now open.
pub(in crate::root) type SetFactorsOpen = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Whether the user opened a list of only good factors, and what sets that.
pub(in crate::root) struct FactorsFold {
    pub(in crate::root) open: bool,
    pub(in crate::root) on_toggle: SetFactorsOpen,
}

/// `fold` when `presentation` has factors and all of them are good, the only list that folds.
pub(super) fn foldable(
    fold: Option<FactorsFold>,
    presentation: &AmountPrivacyPresentation,
) -> Option<FactorsFold> {
    fold.filter(|_| {
        !presentation.factors.is_empty()
            && presentation
                .factors
                .iter()
                .all(|factor| factor.level == PrivacyLevel::Good)
    })
}

/// `list` behind `line`, open when `open`.
pub(super) fn render_fold(open: bool, line: gpui::Div, list: impl IntoElement) -> Collapsible {
    Collapsible::new()
        .open(open)
        .w_full()
        .min_w_0()
        .gap_2()
        .child(line)
        .content(list)
}

/// The line that `count` good factors fold behind: the good level's icon, their number and a
/// chevron, which opens or folds them, then `common` at its trailing edge.
pub(super) fn render_fold_line(
    id: &str,
    count: usize,
    fold: &FactorsFold,
    common: Option<gpui::Div>,
    cx: &App,
) -> gpui::Div {
    let (icon, color) = level_style(PrivacyLevel::Good, cx);
    let text = if count == 1 {
        "1 privacy factor, good".to_string()
    } else {
        format!("{count} privacy factors, all good")
    };
    let (open, on_toggle) = (fold.open, fold.on_toggle.clone());
    let selector = format!("{id}-fold");
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            app_button_base(SharedString::from(selector.clone()))
                .ghost()
                .min_w_0()
                .h_auto()
                .px_0()
                .text_size(APP_TEXT_SIZE)
                .line_height(relative(APP_TEXT_LINE_HEIGHT))
                .accessibility_label(text.clone())
                .aria_expanded(open)
                .debug_selector(move || selector)
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        // Spaced from the text as a factor row's icon is.
                        .child(icon.small().text_color(color).mr_1())
                        .child(div().min_w_0().whitespace_normal().child(text))
                        .child(
                            Icon::new(if open {
                                IconName::ChevronUp
                            } else {
                                IconName::ChevronDown
                            })
                            .xsmall()
                            .flex_none()
                            .text_color(rgb(theme::TEXT_MUTED)),
                        ),
                )
                .on_click(move |_, window, cx| on_toggle(!open, window, cx)),
        )
        .children(common.map(Styled::ml_auto))
}
