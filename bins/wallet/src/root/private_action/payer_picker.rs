//! The desktop picker keeps the search and scope checkbox in the same popover.
//! Kit's Combobox dismisses on focus leaving the list and resizes below its trigger.
use super::*;
use gpui::{EventEmitter, FocusHandle, RenderOnce, StyleRefinement, Task};
use gpui_component::{
    ActiveTheme as _,
    checkbox::Checkbox,
    list::{ListDelegate, ListEvent, ListItem, ListState},
};
use std::cell::Cell;
use ui::controls::app_searchable_list;

pub(in crate::root) enum PayerEvent {
    Select(Arc<str>),
    Expand(bool),
}

pub(in crate::root) struct PayerPicker {
    list: Entity<ListState<PayerRows>>,
    trigger_focus: FocusHandle,
    selected: Option<SelfBroadcastGasPayerSelectItem>,
    expanded: bool,
    show_footer: bool,
    open: bool,
    available_space: Cell<(Pixels, Pixels)>,
}

impl EventEmitter<PayerEvent> for PayerPicker {}

impl Focusable for PayerPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.trigger_focus.clone()
    }
}

impl PayerPicker {
    pub(in crate::root) fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let list = cx.new(|cx| ListState::new(PayerRows::default(), window, cx).searchable(true));
        cx.subscribe_in(&list, window, |this, list, event, window, cx| {
            if let ListEvent::Confirm(index) = event
                && let Some(item) = list.read(cx).delegate().item(*index)
            {
                let uuid = item.public_account_uuid.clone();
                this.open = false;
                this.trigger_focus.focus(window, cx);
                cx.emit(PayerEvent::Select(uuid));
                cx.notify();
            }
        })
        .detach();
        Self {
            list,
            trigger_focus: cx.focus_handle(),
            selected: None,
            expanded: false,
            show_footer: false,
            open: false,
            available_space: Cell::default(),
        }
    }

    pub(in crate::root) fn set_items(
        &mut self,
        items: Vec<SelfBroadcastGasPayerSelectItem>,
        selected_uuid: Option<&str>,
        expanded: bool,
        can_expand: bool,
        cx: &mut Context<'_, Self>,
    ) {
        self.expanded = expanded;
        self.show_footer = can_expand || expanded;
        self.selected = items
            .iter()
            .find(|item| Some(item.public_account_uuid.as_ref()) == selected_uuid)
            .cloned();
        self.list.update(cx, |list, cx| {
            let rows = list.delegate_mut();
            rows.items = items;
            rows.selected = self
                .selected
                .as_ref()
                .map(|item| item.public_account_uuid.clone());
            rows.offer_expansion = !expanded && can_expand;
            rows.filter();
            cx.notify();
        });
        cx.notify();
    }

    #[cfg(test)]
    pub(in crate::root) fn selected_value(&self) -> Option<&Arc<str>> {
        self.selected.as_ref().map(|item| &item.public_account_uuid)
    }

    pub(in crate::root) fn trigger(
        state: &Entity<Self>,
        sponsored: bool,
        missing: bool,
        zero: bool,
        disabled: bool,
    ) -> impl IntoElement + use<> {
        PickerTrigger {
            state: state.clone(),
            sponsored,
            missing,
            zero,
            disabled,
        }
    }

    fn footer(&self, state: Entity<Self>, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let count = self.list.read(cx).delegate().items.len();
        div()
            .debug_selector(|| "payer-scope-footer".into())
            .border_t_1()
            .border_color(cx.theme().border)
            .p_2()
            .flex()
            .items_center()
            .justify_between()
            .child(
                Checkbox::new("include-wallets")
                    .checked(self.expanded)
                    .label("Include accounts from other wallets")
                    .on_change(move |expanded, _, cx| {
                        state.update(cx, |_, cx| cx.emit(PayerEvent::Expand(*expanded)));
                    }),
            )
            .when(
                window.viewport_size().width >= window.rem_size() * 28.,
                |row| row.child(app_muted_text(format!("{count}")).text_sm()),
            )
    }
}

#[derive(IntoElement)]
struct PickerTrigger {
    state: Entity<PayerPicker>,
    sponsored: bool,
    missing: bool,
    zero: bool,
    disabled: bool,
}

impl PickerTrigger {
    fn button(&self, cx: &App) -> Button {
        let picker = self.state.read(cx);
        let rows = picker.list.read(cx).delegate();
        let placeholder = if rows.items.is_empty() && rows.offer_expansion {
            "Choose from other wallets…"
        } else if !self.missing {
            "Please select"
        } else if self.sponsored {
            "Transaction signer required"
        } else {
            "Gas payer required"
        };
        Button::new("payer-trigger")
            .track_focus(&picker.trigger_focus)
            .outline()
            .w_full()
            .min_w_0()
            .when(self.missing || self.zero, |button| {
                button.border_color(rgb(theme::DANGER))
            })
            .accessibility_label(
                picker
                    .selected
                    .as_ref()
                    .map_or_else(|| placeholder.into(), SelectItem::title),
            )
            .child(
                div().min_w_0().flex_1().truncate().child(
                    picker
                        .selected
                        .as_ref()
                        .and_then(SelectItem::display_title)
                        .unwrap_or_else(|| {
                            div()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(placeholder)
                                .into_any_element()
                        }),
                ),
            )
            .dropdown_caret(true)
            .disabled(self.disabled)
    }
}

impl RenderOnce for PickerTrigger {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let trigger = self.button(cx);
        let state = self.state;
        let picker = state.read(cx);
        let outer = div()
            .w_full()
            .min_w_0()
            .debug_selector(|| "self-broadcast-signer-select".into());
        if self.disabled {
            return outer.child(trigger);
        }

        // Prefer below when the full list fits. Keep the side and height through
        // search and scope changes so the footer stays put.
        let rem = window.rem_size();
        let (above, below) = picker.available_space.get();
        let footer_and_gap = rem * 4.;
        let height = (above.max(below) - footer_and_gap).clamp(rem * 5., rem * 22.);
        let anchor = if above > below && below < height + footer_and_gap {
            gpui::Anchor::BottomLeft
        } else {
            gpui::Anchor::TopLeft
        };
        let width = (window.viewport_size().width - rem * 2.).min(rem * 27.);
        let toggle = state.clone();
        let popup = Popover::new(("payer-popup", state.entity_id()))
            .anchor(anchor)
            .trigger_style(StyleRefinement::default().w_full())
            .trigger(trigger)
            .track_focus(&picker.list.focus_handle(cx))
            .open(picker.open)
            .on_open_change(move |open, window, cx| {
                toggle.update(cx, |picker, cx| {
                    picker.open = *open;
                    if *open {
                        picker
                            .list
                            .update(cx, |list, cx| list.set_query("", window, cx));
                    } else {
                        picker.trigger_focus.focus(window, cx);
                    }
                    cx.notify();
                });
            })
            .w(width)
            .p_0()
            .child(app_searchable_list(&picker.list, "Search wallet, account or address").h(height))
            .when(picker.show_footer, |popup| {
                popup.child(picker.footer(state.clone(), window, cx))
            });
        outer
            .child(popup)
            .on_children_prepainted(move |children, window, cx| {
                let picker = state.read(cx);
                if !picker.open
                    && let Some(trigger) = children.first()
                {
                    let frame = gpui_component::window_paddings(window);
                    let above = trigger.top() - frame.top;
                    let below = window.viewport_size().height
                        - frame.bottom
                        - crate::root::status_bar::STATUS_BAR_HEIGHT
                        - trigger.bottom();
                    picker.available_space.set((above, below));
                }
            })
    }
}

#[derive(Default)]
struct PayerRows {
    items: Vec<SelfBroadcastGasPayerSelectItem>,
    groups: Vec<Vec<usize>>,
    query: String,
    selected: Option<Arc<str>>,
    offer_expansion: bool,
}

impl PayerRows {
    fn filter(&mut self) {
        self.groups.clear();
        // The form already groups the retained records by owner. Search only changes
        // the list's indices. Selection, Random and the footer count use the original set.
        let mut start = 0;
        for group in self.items.chunk_by(|a, b| a.owner_id == b.owner_id) {
            let end = start + group.len();
            let matches: Vec<_> = (start..end)
                .filter(|&i| self.query.is_empty() || self.items[i].matches(&self.query))
                .collect();
            if !matches.is_empty() {
                self.groups.push(matches);
            }
            start = end;
        }
    }

    fn item(&self, index: IndexPath) -> Option<&SelfBroadcastGasPayerSelectItem> {
        self.items
            .get(*self.groups.get(index.section)?.get(index.row)?)
    }
}

impl ListDelegate for PayerRows {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) -> Task<()> {
        query.clone_into(&mut self.query);
        self.filter();
        Task::ready(())
    }

    fn sections_count(&self, _: &App) -> usize {
        self.groups.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.groups.get(section).map_or(0, Vec::len)
    }

    #[allow(clippy::needless_pass_by_ref_mut)]
    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let owner = self
            .item(IndexPath::default().section(section))?
            .owner
            .as_ref()?;
        Some(
            app_muted_text(owner.to_string())
                .debug_selector(|| "payer-wallet-group".into())
                .px_2()
                .py_1()
                .truncate(),
        )
    }

    #[allow(clippy::needless_pass_by_ref_mut)]
    fn render_item(
        &mut self,
        index: IndexPath,
        window: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<Self::Item> {
        let item = self.item(index)?;
        Some(
            ListItem::new(index)
                .py_0()
                .px_2()
                .check_icon(IconName::Check)
                .confirmed(self.selected.as_ref() == Some(&item.public_account_uuid))
                .child(item.render(window, cx)),
        )
    }

    fn item_accessibility_label(&self, index: IndexPath, _: &App) -> Option<SharedString> {
        self.item(index).map(SelectItem::title)
    }

    #[allow(clippy::needless_pass_by_ref_mut)]
    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) -> impl IntoElement {
        app_muted_text(if self.items.is_empty() && self.offer_expansion {
            "No eligible accounts here. Include other wallets below."
        } else {
            "No matching accounts"
        })
        .p_3()
        .whitespace_normal()
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) {
    }
}
