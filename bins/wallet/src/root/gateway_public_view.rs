use gpui::{Context, Window};
use wallet_ops::{
    PublicAssetId, PublicBalanceEntry,
    gateway::{
        GatewayAccountBalances, GatewayAssetBalance, GatewayPublicCommand, GatewayPublicView,
    },
    vault::PublicAccountStatus,
};

use super::{
    WalletRoot,
    public_balances::{
        public_account_predicted, public_account_usd_total_label_for_chain, public_asset_icon_path,
        public_balance_amount_label, public_balance_usd_label,
    },
};

/// The extension fills an ERC-20 Max from this, so a predicted amount isn't offered.
fn gateway_max_amount(entry: &PublicBalanceEntry, predicted: bool) -> Option<String> {
    let PublicAssetId::Erc20(_) = entry.asset.id else {
        return None;
    };
    let amount = entry.amount.amount().filter(|_| !predicted)?;
    Some(super::format_send_amount_input(
        amount,
        Some(entry.asset.decimals),
    ))
}

impl WalletRoot {
    pub(super) fn gateway_public_view(&self) -> GatewayPublicView {
        let Some(view) = self.view_session.as_ref() else {
            return GatewayPublicView::default();
        };
        let mut presentation = GatewayPublicView::default();
        presentation.mimic_railway_shields_by_default = self.mimic_railway_shields_by_default;
        presentation.drafts = self.gateway.drafts.borrow().views(self);
        presentation.selected_account = self.gateway_selected_public_account();
        presentation.selected_chain = Some(self.last_evm_chain);
        // The extension shows and refreshes only the selected account, so other accounts'
        // refreshes and failures stay out of its status.
        if let Some(selected) = presentation.selected_account.as_ref() {
            presentation.refreshing = self.public_refreshing_accounts().contains(selected);
            presentation.balance_error = self.public_failed_accounts().contains(selected);
        }
        let snapshot = self
            .public_balance_snapshot
            .as_deref()
            .filter(|snapshot| snapshot.chain_id == self.last_evm_chain);
        for account in self.public_accounts.iter().filter(|account| {
            account.is_active_for_wallet(view.wallet_id())
                && account.is_available_on_chain(self.last_evm_chain)
        }) {
            let mut balances = GatewayAccountBalances::default();
            balances
                .account_uuid
                .clone_from(&account.public_account_uuid);
            balances.total = public_account_usd_total_label_for_chain(
                snapshot,
                self.last_evm_chain,
                &account.public_account_uuid,
                PublicAccountStatus::Active,
                Some(&self.public_broadcaster_anchor_cache),
            );
            balances.predicted = public_account_predicted(
                snapshot,
                self.last_evm_chain,
                &account.public_account_uuid,
            );
            if let Some(observation) = snapshot.and_then(|snapshot| {
                snapshot
                    .accounts
                    .iter()
                    .find(|value| value.account == *account)
            }) {
                balances.assets = observation
                    .balances
                    .iter()
                    .filter(|entry| !entry.amount.is_zero())
                    .map(|entry| {
                        let mut asset = GatewayAssetBalance::default();
                        asset.asset = match entry.asset.id {
                            PublicAssetId::Native => "native".to_owned(),
                            PublicAssetId::Erc20(address) => address.to_string(),
                        };
                        asset.symbol.clone_from(&entry.asset.symbol);
                        asset.amount =
                            public_balance_amount_label(&entry.amount, entry.asset.decimals);
                        asset.max_amount = gateway_max_amount(entry, balances.predicted);
                        asset.usd = public_balance_usd_label(
                            self.last_evm_chain,
                            entry.asset.id,
                            &entry.amount,
                            Some(&self.public_broadcaster_anchor_cache),
                        );
                        asset.icon = match public_asset_icon_path(
                            self.last_evm_chain,
                            entry.asset.id,
                            Some(&self.effective_token_registry),
                        ) {
                            Some(crate::assets::WalletIconSource::Embedded(path))
                                if path.starts_with("railgun-ui/") =>
                            {
                                Some(path)
                            }
                            _ => None,
                        };
                        asset
                    })
                    .collect();
            }
            presentation.balances.push(balances);
        }
        presentation
    }

    /// The extension's active account: the selected Public account when it is active here.
    fn gateway_selected_public_account(&self) -> Option<String> {
        let view = self.view_session.as_ref()?;
        self.selected_public_account()
            .filter(|account| {
                account.is_active_for_wallet(view.wallet_id())
                    && account.is_available_on_chain(self.last_evm_chain)
            })
            .map(|account| account.public_account_uuid.clone())
    }

    /// The extension may have sent this before it saw a new selection or a prediction.
    fn refresh_gateway_balances(
        &self,
        public_account_uuid: String,
        chain_id: u64,
        automatic: bool,
        cx: &mut Context<'_, Self>,
    ) {
        let selected = chain_id == self.last_evm_chain
            && self.gateway_selected_public_account().as_ref() == Some(&public_account_uuid);
        if !selected || (automatic && self.selected_public_account_predicted()) {
            return;
        }
        // A request during a refresh queues a follow-up read of the account.
        self.schedule_account_public_balance_refresh(chain_id, [public_account_uuid], None, cx);
    }

    pub(super) fn apply_gateway_public_command(
        &mut self,
        peer_id: &str,
        command: GatewayPublicCommand,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(view) = self.view_session.as_ref() else {
            return;
        };
        match command {
            GatewayPublicCommand::Draft { command } => {
                self.apply_gateway_draft_command(peer_id, *command, window, cx);
                return;
            }
            GatewayPublicCommand::SelectAccount {
                public_account_uuid,
            } => {
                if self.public_accounts.iter().any(|account| {
                    account.public_account_uuid == public_account_uuid
                        && (account.is_active_for_wallet(view.wallet_id())
                            && account.is_available_on_chain(self.last_evm_chain))
                }) {
                    self.set_public_selected_balance(
                        public_account_uuid.into(),
                        PublicAssetId::Native,
                        window,
                        cx,
                    );
                }
            }
            GatewayPublicCommand::SelectChain { chain_id } => {
                if self.effective_chain_configs.get(chain_id).is_some() {
                    self.select_chain(chain_id, window, cx);
                }
            }
            GatewayPublicCommand::RefreshBalances {
                public_account_uuid,
                chain_id,
                automatic,
            } => self.refresh_gateway_balances(public_account_uuid, chain_id, automatic, cx),
            _ => return,
        }
        self.publish_gateway_desktop_state();
    }
}
