#[allow(clippy::wildcard_imports)]
use super::*;

use wallet_ops::SelfBroadcastTxOutcome;

/// What the closing state of a refund names, captured at submission, since the Shield's row is
/// gone once it is spent.
#[derive(Clone, Debug)]
pub(super) struct BlockedShieldRefundClosingLabels {
    /// The Shield's amount and token, as "25 USDC".
    pub(super) amount: String,
    /// The origin account, as "#38" for a stealth account or "\"Savings\"".
    pub(super) origin: String,
}

/// The closing state of a refund, from its transaction's outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::root) struct BlockedShieldRefundClosingText {
    pub(super) mark: PublicActionStepStatus,
    pub(super) headline: &'static str,
    pub(super) detail: String,
    pub(super) tx_hash: String,
}

/// A submitted refund's record: its labels, the refund dialog's steps as they were drawn when
/// it went in flight, and where it stands.
#[derive(Clone, Debug)]
pub(in crate::root) struct BlockedShieldRefundClosing {
    labels: BlockedShieldRefundClosingLabels,
    /// The origin's Public account, which Open in Public selects.
    pub(super) public_account_uuid: Option<String>,
    /// The Shield's row changes once the refund is submitted, so the dialog keeps these.
    pub(super) steps: BlockedShieldRefundSteps,
    pub(super) progress: BlockedShieldRefundProgress,
}

/// The closing state of a refund whose transaction ended with `outcome`. Only a successful
/// receipt says that the tokens are in the origin account.
pub(super) fn blocked_shield_refund_closing_text(
    outcome: &SelfBroadcastTxOutcome,
    labels: &BlockedShieldRefundClosingLabels,
) -> BlockedShieldRefundClosingText {
    let tx_hash = outcome.tx_hash().to_owned();
    match outcome.receipt() {
        Some(receipt) if receipt.receipt.status => BlockedShieldRefundClosingText {
            mark: PublicActionStepStatus::Done,
            headline: "Confirmed",
            detail: format!("{} was refunded to {}.", labels.amount, labels.origin),
            tx_hash,
        },
        Some(_) => BlockedShieldRefundClosingText {
            mark: PublicActionStepStatus::Error,
            headline: "Reverted",
            detail: "The refund transaction reverted, so nothing was refunded.".to_owned(),
            tx_hash,
        },
        None => BlockedShieldRefundClosingText {
            mark: PublicActionStepStatus::Error,
            headline: "Inclusion wasn't observed",
            detail: "Check this transaction before trying again.".to_owned(),
            tx_hash,
        },
    }
}

impl WalletRoot {
    /// Record the refund of `utxo_id` to the Public account `public_account_uuid` as being
    /// submitted, with what its closing state names and the dialog's steps as drawn now.
    pub(in crate::root) fn capture_blocked_shield_refund_closing(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        public_account_uuid: &str,
        cx: &App,
    ) {
        let row = self.active_blocked_shield_rescue_display_row(utxo_id);
        let account = self
            .public_accounts
            .iter()
            .find(|account| account.public_account_uuid == public_account_uuid);
        let stealth_index = account.and_then(|account| {
            if let PublicAccountSource::ExecutorDerived(source) = account.source {
                Some(source.index())
            } else {
                None
            }
        });
        let origin = match (
            stealth_index,
            account.and_then(|account| account.label.as_deref()),
        ) {
            (Some(index), _) => format!("#{index}"),
            (None, Some(label)) => format!("\"{label}\""),
            (None, None) => "the origin account".to_owned(),
        };
        let labels = BlockedShieldRefundClosingLabels {
            amount: row.map_or_else(
                || "The Shield".to_owned(),
                |row| format!("{} {}", row.amount, row.token),
            ),
            origin,
        };
        let closing = BlockedShieldRefundClosing {
            labels,
            public_account_uuid: Some(public_account_uuid.to_owned()),
            steps: self.blocked_shield_refund_dialog_steps(utxo_id, cx),
            progress: BlockedShieldRefundProgress::Submitting {
                device: self.selected_wallet_source().is_hardware_derived(),
            },
        };
        self.blocked_shield_refund_closings.insert(utxo_id, closing);
    }

    /// Move the recorded refund of `utxo_id` to `progress`.
    pub(in crate::root) fn set_blocked_shield_refund_progress(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        progress: BlockedShieldRefundProgress,
    ) {
        if let Some(closing) = self.blocked_shield_refund_closings.get_mut(&utxo_id) {
            closing.progress = progress;
        }
    }

    /// Give the refund of `utxo_id` the closing state of its transaction's `outcome`. Only a
    /// successful receipt says the Shield is spent, so only it marks the row submitted;
    /// otherwise the snapshot, including a local pending mark, governs the row again.
    pub(in crate::root) fn close_blocked_shield_refund(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        outcome: &SelfBroadcastTxOutcome,
    ) {
        if let Some(closing) = self.blocked_shield_refund_closings.get_mut(&utxo_id) {
            closing.progress = BlockedShieldRefundProgress::Closed(
                blocked_shield_refund_closing_text(outcome, &closing.labels),
            );
        }
        if outcome
            .receipt()
            .is_some_and(|receipt| receipt.receipt.status)
        {
            self.blocked_shield_rescue_rows.insert(
                utxo_id,
                BlockedShieldRescueRowState::from_info(blocked_shield_rescue_submitted_info()),
            );
        } else {
            self.blocked_shield_rescue_rows.remove(&utxo_id);
        }
    }

    /// Forget the outcome of an earlier refund of `utxo_id`, closed or failed, so a new
    /// attempt doesn't show it.
    pub(super) fn forget_ended_blocked_shield_refund(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) {
        if self
            .blocked_shield_refund_closings
            .get(&utxo_id)
            .is_some_and(|closing| {
                matches!(
                    closing.progress,
                    BlockedShieldRefundProgress::Closed(_) | BlockedShieldRefundProgress::Failed(_)
                )
            })
        {
            self.blocked_shield_refund_closings.remove(&utxo_id);
        }
    }

    /// Debug UI fixture: record a refund of `utxo_id` to stealth account `stealth_index` as
    /// submitted in `tx_hash`, closed on `outcome` when there is one, with the dialog's steps
    /// as drawn now. `amount` is the Shield's amount and token.
    #[cfg(debug_assertions)]
    pub(in crate::root) fn record_ui_fixture_blocked_shield_refund(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        amount: &str,
        stealth_index: u32,
        tx_hash: String,
        outcome: Option<&SelfBroadcastTxOutcome>,
        cx: &App,
    ) {
        let labels = BlockedShieldRefundClosingLabels {
            amount: amount.to_owned(),
            origin: format!("#{stealth_index}"),
        };
        let progress = outcome.map_or(
            BlockedShieldRefundProgress::Submitted { tx_hash },
            |outcome| {
                BlockedShieldRefundProgress::Closed(blocked_shield_refund_closing_text(
                    outcome, &labels,
                ))
            },
        );
        let closing = BlockedShieldRefundClosing {
            labels,
            public_account_uuid: None,
            steps: self.blocked_shield_refund_dialog_steps(utxo_id, cx),
            progress,
        };
        self.blocked_shield_refund_closings.insert(utxo_id, closing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> BlockedShieldRefundClosingLabels {
        BlockedShieldRefundClosingLabels {
            amount: "25 USDC".into(),
            origin: "#38".into(),
        }
    }

    fn receipt(status: bool) -> SelfBroadcastTxOutcome {
        SelfBroadcastTxOutcome::Receipt(wallet_ops::SelfBroadcastReceipt {
            receipt: wallet_ops::TxReceiptOutput {
                tx_hash: "0xabc".into(),
                status,
                block_number: 10,
                gas_used: 21_000,
                contract_address: None,
            },
            executor: None,
        })
    }

    /// Only a successful receipt says the amount was refunded and to which account. A revert
    /// and unobserved inclusion keep the hash and never claim the tokens arrived.
    #[test]
    fn closing_state_follows_the_refund_transaction() {
        let confirmed = blocked_shield_refund_closing_text(&receipt(true), &labels());
        assert_eq!(confirmed.mark, PublicActionStepStatus::Done);
        assert_eq!(confirmed.detail, "25 USDC was refunded to #38.");

        let reverted = blocked_shield_refund_closing_text(&receipt(false), &labels());
        let unobserved = blocked_shield_refund_closing_text(
            &SelfBroadcastTxOutcome::InclusionUnobserved {
                tx_hash: "0xdef".into(),
            },
            &labels(),
        );
        assert_eq!(unobserved.tx_hash, "0xdef");
        assert!(unobserved.detail.contains("Check this transaction"));
        for text in [reverted, unobserved] {
            assert_eq!(text.mark, PublicActionStepStatus::Error);
            assert!(!text.detail.contains("refunded to"));
        }
    }
}
