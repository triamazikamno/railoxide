use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use alloy::primitives::Address;
use broadcaster_monitor::{EventRx, Shared};
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Pixels, Render, Styled, Window, div,
    px, rgb,
};
use gpui_component::{
    IndexPath,
    input::{InputEvent, InputState},
    resizable::{ResizableState, h_resizable, resizable_panel},
    select::{SearchableVec, SelectEvent, SelectState},
    table::{DataTable, TableState},
};
use ui::theme;

use crate::fees_view::{
    BroadcasterPreferenceHooks, FeeAnchorLookup, FeesChainFilterItem, FeesDelegate, FeesFilter,
    FeesTokenFilterItem,
};
use crate::peers_view::{self, PeersDelegate};

/// Lower bound between UI re-renders when events are arriving.
const UI_REFRESH_THROTTLE: Duration = Duration::from_millis(100);

/// Periodic wakeup that updates relative timestamp cells at a bounded rate.
const UI_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

const MONITOR_PANE_GUTTER: Pixels = px(8.0);
const MONITOR_SPLIT_GUTTER: Pixels = px(6.0);

pub struct BroadcasterMonitorPane {
    shared: Shared,
    top_split: Entity<ResizableState>,
    fees_table: Entity<TableState<FeesDelegate>>,
    peers_table: Entity<TableState<PeersDelegate>>,
}

impl BroadcasterMonitorPane {
    pub fn set_chain_filter(
        &mut self,
        chain_id: u64,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.fees_table.update(cx, |state, cx| {
            state
                .delegate_mut()
                .set_chain_filter(FeesFilter::One(chain_id));
            state.delegate_mut().sync_filter_selects(window, cx);
            cx.notify();
        });
    }

    pub fn set_preference_hooks(
        &mut self,
        hooks: Option<BroadcasterPreferenceHooks>,
        cx: &mut Context<'_, Self>,
    ) {
        self.fees_table.update(cx, |state, cx| {
            state.delegate_mut().set_preference_hooks(hooks);
            state.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn refresh_preference_status(&self, cx: &mut Context<'_, Self>) {
        self.fees_table.update(cx, |_state, cx| {
            cx.notify();
        });
    }

    pub fn new(
        shared: Shared,
        mut event_rx: EventRx,
        chain_ids: &[u64],
        initial_chain_id: u64,
        default_fee_tokens: Vec<(u64, Address)>,
        fee_anchor_lookup: FeeAnchorLookup,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let top_split = cx.new(|_| ResizableState::default());
        let broadcaster_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("search broadcaster"));
        let chain_select_items: Vec<_> = std::iter::once(FeesChainFilterItem::all())
            .chain(chain_ids.iter().copied().map(FeesChainFilterItem::chain))
            .collect();
        let initial_chain_index = chain_ids
            .iter()
            .position(|chain_id| *chain_id == initial_chain_id)
            .map_or(0, |ix| ix + 1);
        let initial_chain_filter = if initial_chain_index == 0 {
            FeesFilter::All
        } else {
            FeesFilter::One(initial_chain_id)
        };
        let chain_select = cx.new(|cx| {
            SelectState::new(
                chain_select_items,
                Some(IndexPath::default().row(initial_chain_index)),
                window,
                cx,
            )
        });
        let token_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec![FeesTokenFilterItem::all(false)]),
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
            .searchable(true)
        });
        let fees_table = cx.new(|cx| {
            let mut state = TableState::new(
                FeesDelegate::new(
                    broadcaster_input.clone(),
                    chain_select.clone(),
                    initial_chain_filter,
                    token_select.clone(),
                    default_fee_tokens,
                    fee_anchor_lookup,
                ),
                window,
                cx,
            );
            state.delegate_mut().sync_filter_selects(window, cx);
            state
        });
        let peers_table = cx.new(|cx| TableState::new(PeersDelegate::new(), window, cx));

        cx.subscribe(&broadcaster_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query: Arc<str> = Arc::from(input.read(cx).value().to_ascii_lowercase());
                this.fees_table.update(cx, |state, cx| {
                    state.delegate_mut().set_broadcaster_query(query);
                    cx.notify();
                });
            }
        })
        .detach();

        cx.subscribe_in(
            &chain_select,
            window,
            |this, _select, event: &SelectEvent<Vec<FeesChainFilterItem>>, window, cx| {
                let SelectEvent::Confirm(Some(filter)) = event else {
                    return;
                };
                this.fees_table.update(cx, |state, cx| {
                    state.delegate_mut().set_chain_filter(*filter);
                    state.delegate_mut().sync_filter_selects(window, cx);
                    cx.notify();
                });
                cx.defer_in(window, |_this, window, cx| window.blur(cx));
            },
        )
        .detach();
        cx.subscribe_in(
            &token_select,
            window,
            |this, _select, event: &SelectEvent<SearchableVec<FeesTokenFilterItem>>, window, cx| {
                let SelectEvent::Confirm(Some(filter)) = event else {
                    return;
                };
                this.fees_table.update(cx, |state, cx| {
                    state.delegate_mut().set_token_filter(*filter);
                    state.delegate_mut().sync_filter_selects(window, cx);
                    cx.notify();
                });
                cx.defer_in(window, |_this, window, cx| window.blur(cx));
            },
        )
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let mut last_rev: u64 = 0;
            loop {
                let tick = cx.background_executor().timer(UI_REFRESH_INTERVAL);
                tokio::select! {
                    changed = event_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    () = tick => {}
                }

                let notified = this.update_in(cx, |root, window, cx| {
                    let state = root.shared.read();
                    let current = state.rev();
                    let changed = current != last_rev;
                    let fees = changed.then(|| state.fee_rows());
                    let peers = changed.then(|| state.peer_rows());
                    last_rev = current;
                    drop(state);

                    root.fees_table.update(cx, |s, cx| {
                        if let Some(fees) = fees {
                            s.delegate_mut().set_rows(fees);
                            s.delegate_mut().sync_filter_selects(window, cx);
                        } else {
                            s.delegate_mut().refresh_anchor_values();
                        }
                        cx.notify();
                    });
                    if let Some(peers) = peers {
                        root.peers_table.update(cx, |s, cx| {
                            s.delegate_mut().set_rows(peers);
                            cx.notify();
                        });
                    }
                    cx.notify();
                    true
                });
                match notified {
                    Err(_) => break,
                    Ok(false) => {}
                    Ok(true) => {
                        cx.background_executor().timer(UI_REFRESH_THROTTLE).await;
                    }
                }
            }
        })
        .detach();

        Self {
            shared,
            top_split,
            fees_table,
            peers_table,
        }
    }
}

impl Render for BroadcasterMonitorPane {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        let peer_summary = self.shared.read().peer_summary();

        div()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(rgb(theme::SURFACE_ELEVATED))
            .p(MONITOR_PANE_GUTTER)
            .child(
                h_resizable("broadcaster-monitor-top")
                    .with_state(&self.top_split)
                    // Leave the gutter clear while keeping the resize cursor and drag area.
                    .with_handle_appearance(Rc::new(|_, _, _| Some(gpui::Empty.into_any_element())))
                    .child(
                        resizable_panel().child(
                            div()
                                .size_full()
                                .min_w(px(0.0))
                                .min_h(px(0.0))
                                .pr(MONITOR_SPLIT_GUTTER)
                                .child(DataTable::new(&self.fees_table)),
                        ),
                    )
                    .child(
                        resizable_panel().child(
                            div()
                                .size_full()
                                .min_w(px(0.0))
                                .min_h(px(0.0))
                                .pl(MONITOR_SPLIT_GUTTER)
                                .child(peers_view::render_pane(&peer_summary, &self.peers_table)),
                        ),
                    ),
            )
    }
}
