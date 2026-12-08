#[allow(clippy::wildcard_imports)]
use super::*;

use alloy::primitives::Address;
use wallet_ops::settings::{SwapTokenEligibility, SwapTokenRole};
use wallet_ops::vault::{
    ExecutorOperationId, ExecutorRecord, SwapAccountRole, SwapAccountUse, SwapAdmissionEvidence,
    swap_account_refusal,
};

use crate::root::DeliveryFormKind;

/// How the Gas step of a blocked Shield's refund dialog can fund its origin's gas from the
/// private balance. `target` is the funding target in wei.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::root) enum BlockedShieldRefundFunding {
    /// Unshield `target` of private wrapped native to the origin, unwrapped.
    Unshield { target: U256 },
    /// Swap another private token for `target` of native, delivered to the origin. `reuse` is
    /// the origin's stealth account, by operation and index, when the swap reuses it.
    Swap {
        target: U256,
        reuse: Option<(ExecutorOperationId, u32)>,
    },
}

/// The funding a blocked Shield's Gas step offers, as computed when its gas check result
/// arrived or its dialog opened or returned, so the dialog reads no records while it draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::root) struct BlockedShieldRefundFundingState {
    pub(in crate::root) funding: BlockedShieldRefundFunding,
    /// Why the last press couldn't open the funding form.
    pub(in crate::root) failure: Option<&'static str>,
}

/// Unshield when the wrapped native Unshield preparation can spend covers `target` and the
/// chain can unwrap through an executor. Otherwise a swap when another private token is
/// spendable and private swaps are available, reusing what `reuse` picks.
fn refund_funding(
    target: U256,
    spendable_wrapped_native: U256,
    executor_route: bool,
    swap_available: bool,
    reuse: impl FnOnce() -> Option<(ExecutorOperationId, u32)>,
) -> Option<BlockedShieldRefundFunding> {
    if target.is_zero() {
        None
    } else if executor_route && spendable_wrapped_native >= target {
        Some(BlockedShieldRefundFunding::Unshield { target })
    } else if swap_available {
        Some(BlockedShieldRefundFunding::Swap {
            target,
            reuse: reuse(),
        })
    } else {
        None
    }
}

/// The origin's stealth account, when a funding swap reuses it: a recorded stealth account
/// outside Public whose record passes source reuse admission on recorded evidence. A stealth
/// account in Public or a saved Public account gets a fresh account. Signing still admits the
/// account on fresh evidence.
fn refund_swap_reuse(
    blocker: Option<&BlockedShieldRescueBlocker>,
    records: &[ExecutorRecord],
    chain_id: u64,
) -> Option<(ExecutorOperationId, u32)> {
    let Some(&BlockedShieldRescueBlocker::OriginStealth { operation, index }) = blocker else {
        return None;
    };
    records
        .iter()
        .find(|record| record.operation() == operation)
        .filter(|record| {
            swap_account_refusal(
                record,
                chain_id,
                SwapAccountRole::Source,
                SwapAccountUse::New,
                SwapAdmissionEvidence::Recorded,
            )
            .is_none()
        })
        .map(|_| (operation, index))
}

impl WalletRoot {
    /// How the blocked Shield `utxo_id`'s origin can be funded from the private balance, from
    /// its last gas check and local wallet data only. `None` before a gas check, once the
    /// origin has enough gas, or when neither Unshield nor a swap applies.
    pub(in crate::root) fn blocked_shield_refund_funding(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) -> Option<BlockedShieldRefundFunding> {
        let target = self
            .blocked_shield_refund_gas
            .get(&utxo_id)?
            .last_check()?
            .readiness
            .funding_target();
        let row = self.blocked_shield_rescue_rows.get(&utxo_id)?;
        let chain_id = self.last_evm_chain;
        let wrapped = self
            .effective_chain_configs
            .get(chain_id)?
            .wrapped_native_token?;
        let session = self.stealth_session()?;
        let owner = session.executor_owner()?;
        let mut tokens = vec![wrapped];
        if let Some(profile) = self.private_swap_profile() {
            tokens.extend(
                self.private_action_asset_options(DeliveryFormKind::Unshield, chain_id)
                    .into_iter()
                    .map(|asset| asset.token)
                    .filter(|token| {
                        *token != wrapped
                            && profile.token_eligibility(*token, &SwapTokenRole::Sell)
                                == SwapTokenEligibility::Eligible
                    }),
            );
        }
        // The notes Unshield preparation and swaps select from, without those executor
        // operations such as an open swap reserve.
        let spendable = owner.max_swap_amounts(&session, None, &tokens).ok()?;
        let (spendable_wrapped_native, others) = spendable.split_first()?;
        refund_funding(
            target,
            *spendable_wrapped_native,
            self.unshield_executor_route(chain_id).is_ok(),
            others.iter().any(|amount| !amount.is_zero()),
            || refund_swap_reuse(row.blocker.as_ref(), &owner.records().ok()?, chain_id),
        )
    }

    /// Compute the funding the blocked Shield `utxo_id`'s Gas step offers and keep it for the
    /// dialog. This reads local records and starts no network read.
    pub(super) fn store_blocked_shield_refund_funding(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) {
        match self.blocked_shield_refund_funding(utxo_id) {
            Some(funding) => {
                self.blocked_shield_refund_funding_options.insert(
                    utxo_id,
                    BlockedShieldRefundFundingState {
                        funding,
                        failure: None,
                    },
                );
            }
            None => {
                self.blocked_shield_refund_funding_options.remove(&utxo_id);
            }
        }
    }

    /// Show in the blocked Shield `utxo_id`'s Gas step why its funding form didn't open.
    fn fail_blocked_shield_refund_funding(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        reason: &'static str,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(state) = self.blocked_shield_refund_funding_options.get_mut(&utxo_id) {
            state.failure = Some(reason);
        }
        cx.notify();
    }

    /// Open the prefilled Unshield or swap form that funds the blocked Shield `utxo_id`'s
    /// origin, as [`Self::blocked_shield_refund_funding`] offers it now. The form replaces the
    /// refund dialog, which returns when the form closes. When the form can't open, the dialog
    /// stays and its Gas step says why. When the offer is no longer the `displayed` one, the
    /// step shows the new offer and opens nothing, so a press opens only what the step named.
    pub(in crate::root) fn open_blocked_shield_refund_funding(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        displayed: BlockedShieldRefundFunding,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // The debug UI fixture's synthesized Shield funds from its stand-ins.
        #[cfg(debug_assertions)]
        if self.open_ui_fixture_refund_funding(utxo_id, window, cx) {
            return;
        }
        self.store_blocked_shield_refund_funding(utxo_id);
        cx.notify();
        let Some(funding) = self
            .blocked_shield_refund_funding_options
            .get(&utxo_id)
            .map(|state| state.funding)
            .filter(|funding| *funding == displayed)
        else {
            return;
        };
        let Some(origin) = self
            .blocked_shield_rescue_rows
            .get(&utxo_id)
            .and_then(|state| state.info().origin_address.as_deref())
            .and_then(|address| address.parse::<Address>().ok())
        else {
            return;
        };
        match funding {
            BlockedShieldRefundFunding::Unshield { target } => {
                self.open_refund_funding_unshield(utxo_id, origin, target, window, cx);
            }
            BlockedShieldRefundFunding::Swap { target, reuse } => {
                let reuse = reuse.map(|(operation, _)| operation);
                self.open_refund_funding_swap(utxo_id, origin, target, reuse, window, cx);
            }
        }
    }

    /// Open the Unshield form that sends `target` wei of wrapped native, unwrapped, to `origin`.
    fn open_refund_funding_unshield(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        origin: Address,
        target: U256,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let chain_id = self.last_evm_chain;
        let Some(asset) = self
            .effective_chain_configs
            .get(chain_id)
            .and_then(|chain| chain.wrapped_native_token)
            .and_then(|wrapped| {
                self.private_action_asset_options(DeliveryFormKind::Unshield, chain_id)
                    .into_iter()
                    .find(|asset| asset.token == wrapped)
            })
        else {
            self.fail_blocked_shield_refund_funding(
                utxo_id,
                "Private wrapped native isn't available now",
                cx,
            );
            return;
        };
        self.open_funding_unshield_form(asset, origin, target, window, cx);
    }

    /// Open the swap form that buys `target` wei of native for `origin`, reusing the stealth
    /// account `reuse` when it is one.
    fn open_refund_funding_swap(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        origin: Address,
        target: U256,
        reuse: Option<ExecutorOperationId>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(view) = self.private_swaps_view() else {
            self.fail_blocked_shield_refund_funding(
                utxo_id,
                "Private swaps aren't available now",
                cx,
            );
            return;
        };
        let root = cx.entity().downgrade();
        // The swap view reads the root while it opens its form.
        window.defer(cx, move |window, cx| {
            let opened = view.update(cx, |view, cx| {
                view.open_refund_gas_form(origin, target, reuse, window, cx)
            });
            if let Err(reason) = opened {
                let _ = root.update(cx, |root, cx| {
                    root.fail_blocked_shield_refund_funding(utxo_id, reason, cx);
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use alloy::eips::BlockNumHash;
    use alloy::primitives::{B256, Bytes};
    use wallet_ops::vault::{
        ExecutorNonceObservation, ExecutorNonceWatermark, ExecutorPayloadContext,
        ExecutorPayloadPurpose, IssuedExecutorPayload,
    };

    use super::*;

    const CHAIN_ID: u64 = 1;

    fn wei(amount: u64) -> U256 {
        U256::from(amount)
    }

    fn no_reuse() -> Option<(ExecutorOperationId, u32)> {
        None
    }

    /// A set-up stealth account #38 with no other work, registered in Public under
    /// `public_account_uuid` when it has one.
    fn stealth_record(
        operation: ExecutorOperationId,
        public_account_uuid: Option<&str>,
    ) -> ExecutorRecord {
        let delegate = broadcaster_core::deployment::RailgunDeployment::for_chain(CHAIN_ID)
            .unwrap()
            .relay_adapt_7702_delegates[0]
            .address;
        // Its setup at nonce 0 is behind the watermark, so the setup executed.
        let setup = IssuedExecutorPayload::new(
            U256::ZERO,
            delegate,
            B256::repeat_byte(1),
            ExecutorPayloadPurpose::Operation,
            ExecutorPayloadContext::new(
                Bytes::new(),
                ExecutorNonceObservation::new(
                    BlockNumHash::new(90, B256::repeat_byte(2)),
                    U256::ZERO,
                ),
                Vec::new(),
            ),
        );
        serde_json::from_value(serde_json::json!({
            "version": 1, "derivation": "Railgun7702V1", "origin": "Reserved",
            "operation": operation, "index": 38, "address": Address::repeat_byte(0x38),
            "delegate": delegate, "retired": false, "issued": [setup],
            "nonce_watermark": ExecutorNonceWatermark::new(U256::ONE, 100),
            "public_account_uuid": public_account_uuid,
        }))
        .unwrap()
    }

    #[test]
    fn unshield_is_offered_only_when_spendable_wrapped_native_covers_the_target_with_a_route() {
        let target = wei(900);
        assert_eq!(
            refund_funding(target, wei(900), true, true, no_reuse),
            Some(BlockedShieldRefundFunding::Unshield { target }),
            "spendable wrapped native that covers the target"
        );
        let swap = Some(BlockedShieldRefundFunding::Swap {
            target,
            reuse: None,
        });
        assert_eq!(
            refund_funding(target, wei(899), true, true, no_reuse),
            swap,
            "below the target"
        );
        assert_eq!(
            refund_funding(target, wei(5_000), false, true, no_reuse),
            swap,
            "no executor route to unwrap"
        );
        assert_eq!(
            refund_funding(target, wei(899), true, false, no_reuse),
            None,
            "nothing else to swap"
        );
    }

    #[test]
    fn a_swap_reuses_only_an_admissible_stealth_origin_outside_public() {
        let operation = ExecutorOperationId::random().unwrap();
        let stealth = BlockedShieldRescueBlocker::OriginStealth {
            operation,
            index: 38,
        };
        let outside = [stealth_record(operation, None)];
        assert_eq!(
            refund_swap_reuse(Some(&stealth), &outside, CHAIN_ID),
            Some((operation, 38)),
            "an eligible stealth origin"
        );
        let in_public = [stealth_record(operation, Some("public-account"))];
        assert_eq!(
            refund_swap_reuse(Some(&stealth), &in_public, CHAIN_ID),
            None,
            "a stealth account already in Public"
        );
        let public = BlockedShieldRescueBlocker::OriginInactive {
            public_account_uuid: "public-account".to_owned(),
            label: None,
        };
        assert_eq!(
            refund_swap_reuse(Some(&public), &outside, CHAIN_ID),
            None,
            "an inactive Public origin"
        );
        assert_eq!(
            refund_swap_reuse(None, &outside, CHAIN_ID),
            None,
            "an active Public origin"
        );
    }
}
