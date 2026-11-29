//! The Pool tab: a token's amounts from the held amount-statistics snapshot, per commitment
//! tree, with the selected wallet's deposits and balances only while its switch is on. The tab
//! reads its inputs through `WalletRoot::pool_sources`, and the token list's USD values from the
//! rates the wallet already holds; it sends no request and has no refresh.
//! The chart's pure scale, model and hover helpers sit beside the chart that paints them; the tab
//! owns the controls and the visible range.

mod chart;
mod chart_hover;
mod chart_labels;
mod chart_model;
mod chart_scale;
mod controls;
mod gestures;
mod panel;
mod sources;
mod tab;
#[cfg(test)]
mod test_view;
#[cfg(test)]
mod tests;
mod token_items;
mod view;
mod words;

pub(in crate::root) use controls::new_tab;
#[cfg(any(test, debug_assertions))]
pub(in crate::root) use sources::PoolSources;
#[cfg(test)]
pub(in crate::root) use tab::ChartFrame;
pub(in crate::root) use tab::PoolTab;
#[cfg(test)]
pub(in crate::root) use test_view::{test_registry, test_sources, test_statistics};
