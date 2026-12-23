use wallet_ops::unshield_recipient_amount_for_fee_mode;

use super::{
    Address, Context, DesktopNativeTopUpPlan, FeeHandlingMode, PublicAccountMetadata,
    PublicAccountStatus, PublicAssetId, PublicBroadcasterResultKind, U256, UnshieldResult,
    WalletRoot,
};

/// An authorized unshield's inputs, kept until its result arrives. The form may have changed by
/// then.
pub(in crate::root) struct SubmittedUnshield {
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) token: Address,
    pub(in crate::root) amount: U256,
    pub(in crate::root) fee_mode: FeeHandlingMode,
    pub(in crate::root) unwrap: bool,
    pub(in crate::root) native_top_up: Option<DesktopNativeTopUpPlan>,
    pub(in crate::root) recipient: Address,
    pub(in crate::root) gas_payer: Option<Address>,
}

/// What a successful unshield paid its recipient.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::root) struct UnshieldPayout {
    pub(in crate::root) assets: Vec<(PublicAssetId, U256)>,
    /// `None` for a public broadcaster, whose result carries no receipt.
    pub(in crate::root) receipt_block: Option<u64>,
}

impl SubmittedUnshield {
    /// `None` unless `result` is a success.
    pub(in crate::root) fn payout(&self, result: &UnshieldResult) -> Option<UnshieldPayout> {
        let receipt = match result {
            UnshieldResult::PublicBroadcaster(result) => {
                let submitted =
                    matches!(result.result, PublicBroadcasterResultKind::Submitted { .. });
                return submitted.then(|| {
                    self.payout_of(result.recipient_amount, result.native_top_up.as_ref(), None)
                });
            }
            UnshieldResult::SelfBroadcast(result) => result.tx.receipt(),
            UnshieldResult::Sponsored(result) => result.outcome.receipt(),
            UnshieldResult::Manual(_) => None,
        }
        .filter(|receipt| receipt.receipt.status)?;
        let native_top_up = self.native_top_up.as_ref();
        let amount = unshield_recipient_amount_for_fee_mode(
            self.token,
            self.amount,
            self.fee_mode,
            native_top_up,
        );
        Some(self.payout_of(amount, native_top_up, Some(receipt.receipt.block_number)))
    }

    fn payout_of(
        &self,
        amount: U256,
        native_top_up: Option<&DesktopNativeTopUpPlan>,
        receipt_block: Option<u64>,
    ) -> UnshieldPayout {
        let asset = if self.unwrap {
            PublicAssetId::Native
        } else {
            PublicAssetId::Erc20(self.token)
        };
        let mut assets = vec![(asset, amount)];
        assets.extend(native_top_up.map(|top_up| (PublicAssetId::Native, top_up.native_amount)));
        UnshieldPayout {
            assets,
            receipt_block,
        }
    }
}

impl WalletRoot {
    /// Adds the payout to the wallet's accounts at the recipient's address without reading them,
    /// so that no RPC sees that address right after the unshield.
    pub(in crate::root) fn apply_unshield_payout(
        &mut self,
        submitted: &SubmittedUnshield,
        payout: &UnshieldPayout,
        cx: &mut Context<'_, Self>,
    ) {
        let chain_id = submitted.chain_id;
        if self.last_evm_chain != chain_id {
            return;
        }
        let accounts: Vec<PublicAccountMetadata> = self
            .public_accounts
            .iter()
            .filter(|account| {
                account.address == submitted.recipient && account.is_available_on_chain(chain_id)
            })
            .cloned()
            .collect();
        if accounts.is_empty() {
            return;
        }
        self.http.rpc_broker().invalidate_block(chain_id);
        // The RPC has just seen the gas payer's address send the transaction.
        if submitted.gas_payer == Some(submitted.recipient) {
            let active = accounts
                .into_iter()
                .find(|account| account.status == PublicAccountStatus::Active)
                .map(|account| account.public_account_uuid);
            self.schedule_account_public_balance_refresh(chain_id, active, None, cx);
            return;
        }
        self.predict_public_payout(&accounts, &payout.assets, payout.receipt_block, cx);
    }
}
