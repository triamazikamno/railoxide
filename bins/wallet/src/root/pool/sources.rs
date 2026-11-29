//! What the Pool tab reads: the chain's wrapped native token, the held amount statistics, the
//! chain's Merkle forest and the selected wallet's notes, all from memory. Every read is in
//! [`WalletRoot::pool_sources`], so a stand-in can take their place.

use std::collections::BTreeMap;
use std::sync::Arc;

use alloy::primitives::Address;
use gpui::SharedString;
use wallet_ops::{AmountStatisticsStatus, WalletUtxo};

use crate::root::{ChainUtxoState, WalletRoot};

#[derive(Clone)]
pub(in crate::root) struct PoolSources {
    pub(in crate::root) chain_id: u64,
    /// The chain's wrapped native token, which the tab shows until the user picks a token.
    pub(in crate::root) wrapped_native: Option<Address>,
    pub(in crate::root) statistics: AmountStatisticsStatus,
    /// Each tree's leaves in the chain's Merkle forest, by tree: `None` until the wallet has
    /// synced the chain, and empty while the forest is being written.
    pub(in crate::root) leaf_counts: Option<BTreeMap<u32, u64>>,
    /// The selected wallet has synced the chain, which makes the wallet data switch available.
    pub(in crate::root) wallet_synced: bool,
    /// The selected wallet's notes, spent or not, read only while the switch is on and the wallet
    /// has synced the chain.
    pub(in crate::root) notes: Option<Arc<[WalletUtxo]>>,
    /// The selected wallet's label, which the switch names.
    pub(in crate::root) wallet_name: SharedString,
}

impl WalletRoot {
    /// The Pool tab's inputs on the selected chain: a stand-in's when one is installed for it,
    /// otherwise the session's. The wallet's data counts once it has synced the chain, which a
    /// catch-up with newer blocks keeps, and its notes are read only while the wallet data switch
    /// is on. Makes no request.
    pub(in crate::root) fn pool_sources(&self) -> PoolSources {
        let chain_id = self.last_evm_chain;
        let wallet_data = self.pool.wallet_data;
        if let Some(stand_in) = self
            .pool
            .stand_in
            .as_ref()
            .filter(|stand_in| stand_in.chain_id == chain_id)
        {
            let mut sources = stand_in.clone();
            sources.notes = sources.notes.filter(|_| wallet_data);
            return sources;
        }
        let session = self
            .chain_states
            .get(&chain_id)
            .and_then(ChainUtxoState::synced_session);
        PoolSources {
            chain_id,
            wrapped_native: self
                .effective_chain_configs
                .get(chain_id)
                .and_then(|chain| chain.wrapped_native_token),
            statistics: self.amount_statistics(chain_id),
            leaf_counts: session.map(|session| session.merkle_forest_tree_leaf_counts()),
            wallet_synced: session.is_some(),
            notes: session
                .filter(|_| wallet_data)
                .and_then(|session| session.held_notes()),
            wallet_name: self.selected_wallet_label(),
        }
    }

    pub(in crate::root) fn selected_wallet_label(&self) -> SharedString {
        let selected = self.selected_wallet_id.as_deref();
        self.wallet_metadata
            .iter()
            .find(|wallet| Some(wallet.wallet_uuid.as_str()) == selected)
            .map_or_else(SharedString::default, |wallet| wallet.label.clone().into())
    }
}
