//! The token control's items: the swap form's asset rows with each token's pool balance and, from
//! the rates the wallet already holds, its USD value. Listing fetches no rate.

use std::cmp::Reverse;
use std::sync::Arc;

use alloy::primitives::{Address, U256};
use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, rems,
};
use gpui_component::h_flex;
use gpui_component::select::SelectItem;
use railgun_ui::format_token_amount;
use ui::theme;
use wallet_ops::settings::EffectiveTokenRegistry;
use wallet_ops::{PoolToken, TokenAnchorRateCache};

use crate::root::private_action::PrivateActionAssetSelectItem;
use crate::root::tokens::token_display_metadata;

use super::view::small_text;
use super::words::compact_usd;

/// The icon and symbol's least width in a row, which fits "WETH" and "USDC" and most others.
const SYMBOL_MIN_WIDTH: f32 = 5.5;

/// A token row: the swap form's asset row with the pool balance, and the USD value when known,
/// at its end. The trigger shows the asset row alone.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::root) struct PoolTokenItem {
    pub(super) asset: PrivateActionAssetSelectItem,
    pub(super) detail: SharedString,
}

impl SelectItem for PoolTokenItem {
    type Value = Address;

    fn title(&self) -> SharedString {
        self.asset.title()
    }

    fn display_title(&self) -> Option<AnyElement> {
        self.asset.display_title()
    }

    /// The list sizes each row to its content, so a minimum symbol width lines the figures up.
    fn render(&self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        h_flex()
            .gap_2()
            .child(
                div()
                    .min_w(rems(SYMBOL_MIN_WIDTH))
                    .child(self.asset.render(window, cx)),
            )
            .child(small_text(self.detail.clone(), theme::TEXT_MUTED).flex_none())
    }

    fn value(&self) -> &Self::Value {
        self.asset.value()
    }

    fn matches(&self, query: &str) -> bool {
        self.asset.matches(query)
    }
}

/// `tokens` on `chain_id` as items: those with a USD value first, largest first, then the others
/// by symbol, ignoring case.
pub(super) fn token_items(
    tokens: &[PoolToken],
    chain_id: u64,
    registry: &EffectiveTokenRegistry,
    rates: &TokenAnchorRateCache,
) -> Vec<PoolTokenItem> {
    let mut valued: Vec<_> = tokens
        .iter()
        .map(|token| {
            let usd =
                rates.cached_token_usd_micro_value(chain_id, token.address, token.pool_balance);
            (usd, token)
        })
        .collect();
    // `None` orders below every value, so reversed it comes last.
    valued.sort_by_cached_key(|(usd, token)| (Reverse(*usd), token.symbol.to_lowercase()));
    valued
        .into_iter()
        .map(|(usd, token)| token_item(token, usd, chain_id, registry))
        .collect()
}

fn token_item(
    token: &PoolToken,
    usd: Option<U256>,
    chain_id: u64,
    registry: &EffectiveTokenRegistry,
) -> PoolTokenItem {
    let balance = format_token_amount(token.pool_balance, token.decimals);
    let detail = match usd {
        Some(usd) => format!("{balance} · {}", compact_usd(usd)),
        None => balance,
    };
    PoolTokenItem {
        asset: PrivateActionAssetSelectItem {
            token: token.address,
            label: Arc::from(token.symbol.as_str()),
            icon_path: token_display_metadata(Some(registry), chain_id, &token.address)
                .and_then(|metadata| metadata.icon_path),
        },
        detail: detail.into(),
    }
}
