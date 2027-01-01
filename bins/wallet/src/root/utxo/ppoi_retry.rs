use std::rc::Rc;

use gpui::{Context, Subscription, Window};
use gpui_component::{
    WindowExt as _,
    notification::{Notification, NotificationDelivery},
};

use super::{ChainUtxoState, WalletRoot};
use crate::root::ui_helpers::network_name;

#[derive(PartialEq, Eq)]
pub(in crate::root) struct PoiRetryContext {
    wallet_generation: u64,
    network: crate::root::SelectedNetwork,
    observer: Option<crate::root::chain_load::InstalledObserverToken>,
}

impl WalletRoot {
    pub(super) fn poi_retry_controls(&self) -> (bool, bool) {
        #[cfg(debug_assertions)]
        if crate::root::private_swap::ui_fixture_ppoi() {
            return (true, true);
        }
        let state = self.chain_states.get(&self.last_evm_chain);
        (
            state.is_some_and(ChainUtxoState::poi_refreshing),
            self.proof_maintenance_enabled() && self.selected_chain_session().is_some(),
        )
    }

    pub(in crate::root) fn retry_poi_submissions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        #[cfg(debug_assertions)]
        if crate::root::private_swap::ui_fixture_ppoi() {
            self.show_poi_retry(Some(std::future::ready(true)), window, cx);
            return;
        }
        if !self.proof_maintenance_enabled() {
            return;
        }
        let request = self
            .selected_chain_session()
            .map(|session| async move { session.refresh_poi_statuses().await });
        self.show_poi_retry(request, window, cx);
    }

    pub(in crate::root) fn poi_retry_scope(&self) -> PoiRetryContext {
        PoiRetryContext {
            wallet_generation: self.active_wallet_generation,
            network: self.selected_network,
            observer: self
                .chain_states
                .get(&self.last_evm_chain)
                .and_then(ChainUtxoState::installed_observer_token)
                .cloned(),
        }
    }

    pub(in crate::root) fn clear_poi_retry(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.poi_retry_notice.take().is_some() {
            window.remove_notification::<PoiRetryContext>(cx);
        }
    }

    fn watch_poi_retry(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> Subscription {
        let scope = self.poi_retry_scope();
        cx.observe_in(&cx.entity(), window, move |root, _, window, cx| {
            if scope != root.poi_retry_scope() {
                root.clear_poi_retry(window, cx);
            }
        })
    }

    pub(in crate::root) fn show_poi_retry(
        &mut self,
        request: Option<impl Future<Output = bool> + 'static>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // Replacing the subscription invalidates the previous send without cancelling it.
        let watch = Rc::new(self.watch_poi_retry(window, cx));
        let current = Rc::downgrade(&watch);
        self.poi_retry_notice = Some(watch);
        let root = cx.weak_entity();
        let show = move |notice: Notification, window: &mut Window, cx: &mut gpui::App| {
            if current.upgrade().is_none() {
                return;
            }
            let current = current.clone();
            let root = root.clone();
            window.push_notification(
                notice
                    .id::<PoiRetryContext>()
                    .delivery(NotificationDelivery::InApp)
                    .on_close(move |_, cx| {
                        if current.upgrade().is_some() {
                            let _ = root.update(cx, |root, _| root.poi_retry_notice = None);
                        }
                    }),
                cx,
            );
        };
        let Some(request) = request else {
            show(retry_failed(), window, cx);
            return;
        };
        show(
            Notification::info("Requesting PPOI retry…").autohide(false),
            window,
            cx,
        );
        let chain = self.last_evm_chain;
        cx.spawn_in(window, async move |_, cx| {
            let result = if request.await {
                Notification::info(format!(
                    "PPOI retry requested for this wallet on {}",
                    network_name(chain)
                ))
            } else {
                retry_failed()
            };
            let _ = cx.update(|window, cx| show(result, window, cx));
        })
        .detach();
    }
}

fn retry_failed() -> Notification {
    Notification::error("Couldn’t request a PPOI retry. Try again.")
}
