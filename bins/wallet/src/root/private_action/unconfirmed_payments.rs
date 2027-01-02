//! The spend review's warning that an earlier payment to the same recipient may still execute.

use std::sync::Arc;

use super::{
    ChainUtxoState, SendSpendDraft, SpendAuthorizationSummary, UnshieldAsset, UnshieldAssetKey,
    UnshieldSpendDraft, WalletRoot, private_amount_label,
};
use crate::root::wallet_activity::relative_age;
use alloy::primitives::U256;
use wallet_ops::vault::{
    ActivityCounterparty, ActivityEntry, ActivityInput, ActivityJournal, ActivityNetwork,
    ActivityOwner, DesktopVaultStore, DesktopViewSession, ExecutorOperationId,
};
use wallet_ops::{PublicBroadcasterInputPin, SelectedInputIdentity, unconfirmed_private_payments};

impl WalletRoot {
    /// Warns, and requires a review even with a remembered approval, when an earlier payment of
    /// the draft's token to its recipient may execute alongside it. `key` is the form's, which
    /// stays the same when the user switches the token.
    pub(super) fn with_unconfirmed_send_warning(
        &self,
        summary: SpendAuthorizationSummary,
        key: UnshieldAssetKey,
        draft: &SendSpendDraft,
    ) -> SpendAuthorizationSummary {
        let pin = self
            .send_forms
            .get(&key)
            .and_then(|form| form.input_pin.as_ref());
        self.with_unconfirmed_payment_warning(
            summary,
            &draft.vault_store,
            &draft.view_session,
            &draft.asset,
            &ActivityCounterparty::Private(draft.recipient.clone()),
            |_, inputs| pin_excludes(pin, inputs),
        )
    }

    /// [`Self::with_unconfirmed_send_warning`] for an unshield, which runs as `operation` when
    /// it goes through a stealth account.
    pub(super) fn with_unconfirmed_unshield_warning(
        &self,
        summary: SpendAuthorizationSummary,
        key: UnshieldAssetKey,
        draft: &UnshieldSpendDraft,
        operation: Option<ExecutorOperationId>,
    ) -> SpendAuthorizationSummary {
        // A form that leaves its pinned notes for a stealth account drops the pin first.
        let pin = self
            .unshield_forms
            .get(&key)
            .and_then(|form| form.input_pin.as_ref());
        // The operation's next payload takes the same account nonce as its earlier ones, and
        // preparation refuses it once that nonce is used, so only one can execute. Records that
        // can't be read exclude nothing.
        let reused = operation.and_then(|id| {
            let records = draft.session.executor_owner()?.records().ok()?;
            records.into_iter().find(|record| record.operation() == id)
        });
        self.with_unconfirmed_payment_warning(
            summary,
            &draft.vault_store,
            &draft.view_session,
            &draft.asset,
            &ActivityCounterparty::Evm(draft.recipient),
            |entry, inputs| {
                pin_excludes(pin, inputs)
                    || reused
                        .as_ref()
                        .is_some_and(|record| record.may_have_journaled(entry.created_at, inputs))
            },
        )
    }

    /// `excludes` tells whether this payment can't execute alongside the given entry, which
    /// spends the given notes.
    fn with_unconfirmed_payment_warning(
        &self,
        summary: SpendAuthorizationSummary,
        store: &DesktopVaultStore,
        view: &Arc<DesktopViewSession>,
        asset: &UnshieldAsset,
        recipient: &ActivityCounterparty,
        excludes: impl Fn(&ActivityEntry, &[ActivityInput]) -> bool,
    ) -> SpendAuthorizationSummary {
        let owner = ActivityOwner::Wallet(view.wallet_id().to_owned());
        let network = ActivityNetwork::Evm(asset.chain_id);
        // `wallet_activity_entries` can be empty or out of date, which would hide a real payment.
        // This blocks on purpose: the form or session could change during a background read.
        let entries = match ActivityJournal::new(store.db(), Arc::clone(view))
            .and_then(|journal| journal.list_for_network(&owner, network))
        {
            Ok(entries) => entries,
            Err(error) => {
                tracing::warn!(
                    error = %error.redacted(),
                    "earlier payments can't be read; the review can't warn about them"
                );
                return summary;
            }
        };
        let utxos = self
            .chain_states
            .get(&asset.chain_id)
            .and_then(ChainUtxoState::snapshot)
            .map_or(&[][..], |snapshot| &snapshot.utxos);
        let earlier =
            unconfirmed_private_payments(&entries, utxos, asset.token, recipient, excludes);
        match unconfirmed_payment_warning(recipient, asset, &earlier) {
            Some(warning) => summary.with_warning(warning).requiring_explicit_review(),
            None => summary,
        }
    }
}

/// Whether an attempt under `pin` can't execute alongside a payment that spends `inputs`. The
/// attempt may share any one pinned note, so the payment must spend them all.
fn pin_excludes(pin: Option<&PublicBroadcasterInputPin>, inputs: &[ActivityInput]) -> bool {
    PublicBroadcasterInputPin::active(pin).is_some_and(|pinned| {
        pinned
            .iter()
            .all(|&SelectedInputIdentity { tree, position }| {
                inputs.contains(&ActivityInput { tree, position })
            })
    })
}

fn unconfirmed_payment_warning(
    recipient: &ActivityCounterparty,
    asset: &UnshieldAsset,
    earlier: &[&ActivityEntry],
) -> Option<String> {
    // A payment to a private address is a send, to a public one an unshield.
    let send = matches!(recipient, ActivityCounterparty::Private(_));
    let noun = if send { "send" } else { "unshield" };
    let total = earlier
        .iter()
        .flat_map(|entry| &entry.legs)
        .fold(U256::ZERO, |total, leg| total.saturating_add(leg.amount));
    let amount = private_amount_label(total, asset, send);
    match earlier {
        [] => None,
        [entry] => Some(format!(
            "An earlier {noun} of {amount} to this recipient, {}, isn't confirmed. If it still goes through, the recipient could be paid twice.",
            relative_age(entry.created_at),
        )),
        _ => Some(format!(
            "{} earlier {noun}s to this recipient, {amount} in total, aren't confirmed. If they still go through, the recipient could be paid more than once.",
            earlier.len(),
        )),
    }
}
