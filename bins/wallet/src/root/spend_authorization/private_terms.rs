//! A read-only view of the inputs behind an admitted Send or Unshield. Draft construction
//! also starts services, updates form state and enforces the extension's entry deadline.
use std::sync::Arc;

use alloy::primitives::{Address, U256};
use gpui::{App, Entity, EntityId};
use gpui_component::input::InputState;
use wallet_ops::{
    DesktopNativeTopUpPlan, FeeHandlingMode, SelfBroadcastGasFeeSelection,
    SponsoredAuthorizationLimit, SponsoredIncentive, parse_railgun_recipient, parse_send_amount,
    parse_unshield_amount,
};

use super::SpendAuthorizationIntent;
use crate::root::broadcaster_picker::BroadcasterChoice;
use crate::root::gas_fee::Eip1559GasFeeEditorState;
use crate::root::private_action::{
    SelfBroadcastFundingMode, SponsoredApproval, SponsoredFundingEstimateState, UnshieldFormState,
    effective_delivery_funding_mode, sponsored_incentive_from_text,
};
use crate::root::{
    DeliveryFormKind, DeliveryMode, UnshieldAssetKey, WalletRoot, effective_fee_handling_mode,
    parse_address,
};

#[derive(PartialEq, Eq)]
pub(super) struct PrivateTerms {
    form: EntityId,
    generation: u64,
    asset: UnshieldAssetKey,
    recipient: Recipient,
    amount: U256,
    fee_mode: FeeHandlingMode,
    delivery: Delivery,
}

#[derive(PartialEq, Eq)]
enum Recipient {
    Send(String),
    Unshield {
        address: Address,
        unwrap: bool,
        top_up: Option<DesktopNativeTopUpPlan>,
    },
}

#[derive(PartialEq, Eq)]
enum Delivery {
    External,
    Broadcaster {
        choice: BroadcasterChoice,
        fee_token: Address,
        custom_fee: Option<U256>,
        favorites_only: bool,
        allow_suspicious: bool,
    },
    SelfBroadcast {
        payer: Arc<str>,
        gas_fee: SelfBroadcastGasFeeSelection,
        sponsorship: Option<SponsoredIncentive>,
    },
}

const ACTION_CHANGED: &str = "The private transaction changed. Review it again.";
const ESTIMATE_CHANGED: &str = "Refresh the current fee estimate and review the transaction again.";

// Both form types name these fields alike. Borrow the actual editors so validation
// doesn't depend on an input-change callback having run.
struct FormInputs<'a> {
    kind: DeliveryFormKind,
    id: EntityId,
    generation: u64,
    generating: bool,
    asset: UnshieldAssetKey,
    mode: DeliveryMode,
    fee_mode: FeeHandlingMode,
    fee_token: Address,
    custom_fee: Option<U256>,
    choice: &'a BroadcasterChoice,
    favorites_only: bool,
    allow_suspicious: bool,
    has_cost_estimate: bool,
    payer: Option<&'a Arc<str>>,
    gas_fee: &'a Eip1559GasFeeEditorState,
    funding: SelfBroadcastFundingMode,
    incentive: SponsoredIncentive,
    custom_incentive: &'a Entity<InputState>,
    estimate: Option<&'a SponsoredFundingEstimateState>,
}

macro_rules! form_inputs {
    ($form:ident, $kind:expr) => {
        FormInputs {
            kind: $kind,
            id: $form.recipient_input.entity_id(),
            generation: $form.generation_id,
            generating: $form.generating,
            asset: UnshieldAssetKey::from_asset(&$form.asset),
            mode: $form.delivery_mode,
            fee_mode: $form.fee_mode,
            fee_token: $form.selected_fee_token,
            custom_fee: $form.custom_fee_amount,
            choice: &$form.broadcaster_choice,
            favorites_only: $form.favorites_only_broadcasters,
            allow_suspicious: $form.allow_suspicious_broadcasters,
            has_cost_estimate: $form.cost_estimate.is_some(),
            payer: $form.gas_payer.selected_uuid.as_ref(),
            gas_fee: &$form.self_broadcast_gas_fee,
            funding: $form.self_broadcast_funding,
            incentive: $form.sponsored_incentive,
            custom_incentive: &$form.sponsored_custom_incentive_input,
            estimate: $form.sponsored_funding_estimate.as_ref(),
        }
    };
}

impl PrivateTerms {
    pub(super) fn reviewed_payer<'a>(
        &self,
        root: &'a WalletRoot,
        key: UnshieldAssetKey,
    ) -> Result<Option<&'a wallet_ops::vault::PublicAccountMetadata>, String> {
        let Some(uuid) = self.payer() else {
            return Ok(None);
        };
        let kind = match self.recipient {
            Recipient::Send(_) => DeliveryFormKind::Send,
            Recipient::Unshield { .. } => DeliveryFormKind::Unshield,
        };
        let account = root
            .form_gas_payer_account(kind, key)
            .filter(|account| account.public_account_uuid == uuid)
            .ok_or("The selected gas payer is unavailable. Select it again.")?;
        let view = root.view_session.as_ref().ok_or(ACTION_CHANGED)?;
        if !account.is_scoped_to_wallet(view.wallet_id()) {
            root.vault_store
                .as_ref()
                .ok_or(ACTION_CHANGED)?
                .validate_self_broadcast_payer(view, account, self.asset.chain_id)
                .map_err(|_| "The selected gas payer is no longer available. Select it again.")?;
        }
        Ok(Some(account))
    }

    fn payer(&self) -> Option<&str> {
        match &self.delivery {
            Delivery::SelfBroadcast { payer, .. } => Some(payer),
            Delivery::External | Delivery::Broadcaster { .. } => None,
        }
    }

    pub(super) fn check(
        &self,
        intent: &SpendAuthorizationIntent,
        root: &WalletRoot,
        cx: &App,
    ) -> Result<(), String> {
        let current = Self::capture(intent, root, cx)?.ok_or(ACTION_CHANGED)?;
        if self.payer() != current.payer() {
            return Err("The selected gas payer changed. Review the transaction again.".into());
        }
        if self.delivery != current.delivery {
            return Err(
                "The delivery or fee settings changed. Review the transaction again.".into(),
            );
        }
        if *self != current {
            return Err(ACTION_CHANGED.into());
        }
        Ok(())
    }

    pub(super) fn capture(
        intent: &SpendAuthorizationIntent,
        root: &WalletRoot,
        cx: &App,
    ) -> Result<Option<Self>, String> {
        let (form, recipient, amount) = match intent {
            SpendAuthorizationIntent::PrivateSend(key, ..) => {
                let form = root.send_forms.get(key).ok_or(ACTION_CHANGED)?;
                let recipient = form.recipient_input.read(cx).value();
                parse_railgun_recipient(recipient.trim()).map_err(|error| error.to_string())?;
                let amount = parse_send_amount(
                    form.amount_input.read(cx).value().as_ref(),
                    form.asset.decimals,
                )
                .map_err(|error| error.to_string())?;
                (
                    form_inputs!(form, DeliveryFormKind::Send),
                    Recipient::Send(recipient.trim().to_owned()),
                    amount,
                )
            }
            SpendAuthorizationIntent::PrivateUnshield(key, ..)
            | SpendAuthorizationIntent::PrepareExecutorUnshield(key, ..)
            | SpendAuthorizationIntent::ExecutorUnshield(key, ..) => {
                let form = root.unshield_forms.get(key).ok_or(ACTION_CHANGED)?;
                let amount = parse_unshield_amount(
                    form.amount_input.read(cx).value().as_ref(),
                    form.asset.decimals,
                )
                .map_err(|error| error.to_string())?;
                (
                    form_inputs!(form, DeliveryFormKind::Unshield),
                    unshield_recipient(root, form, amount, cx)?,
                    amount,
                )
            }
            _ => return Ok(None),
        };
        if form.generating {
            return Err("This transaction is already in progress.".into());
        }
        Ok(Some(Self {
            form: form.id,
            generation: form.generation,
            asset: form.asset,
            recipient,
            amount,
            fee_mode: effective_fee_handling_mode(
                form.kind,
                form.asset.token,
                form.fee_token,
                form.fee_mode,
            ),
            delivery: form.delivery(intent, root, cx)?,
        }))
    }
}

fn unshield_recipient(
    root: &WalletRoot,
    form: &UnshieldFormState,
    amount: U256,
    cx: &App,
) -> Result<Recipient, String> {
    let address = parse_address(form.recipient_input.read(cx).value().trim())
        .ok_or("Enter a valid public EVM recipient address.")?;
    // Submission refreshes this plan. A balance change can disable it without an edit.
    let top_up = if form.native_top_up_enabled {
        let plan = root
            .unshield_native_top_up_state(
                form.asset.chain_id,
                address,
                form.asset.token,
                form.unwrap,
                amount,
                form.fee_mode,
            )
            .plan;
        if plan.is_none() || plan != form.native_top_up {
            return Err("The recipient gas top-up changed. Review the unshield again.".into());
        }
        plan
    } else {
        None
    };
    Ok(Recipient::Unshield {
        address,
        unwrap: form.unwrap,
        top_up,
    })
}

impl FormInputs<'_> {
    fn delivery(
        &self,
        intent: &SpendAuthorizationIntent,
        root: &WalletRoot,
        cx: &App,
    ) -> Result<Delivery, String> {
        match self.mode {
            DeliveryMode::ManualCalldata => Ok(Delivery::External),
            DeliveryMode::PublicBroadcaster => {
                if !self.has_cost_estimate
                    && !matches!(intent, SpendAuthorizationIntent::ExecutorUnshield(..))
                {
                    return Err(ESTIMATE_CHANGED.into());
                }
                Ok(Delivery::Broadcaster {
                    choice: self.choice.clone(),
                    fee_token: self.fee_token,
                    custom_fee: self.custom_fee,
                    favorites_only: self.favorites_only,
                    allow_suspicious: self.allow_suspicious,
                })
            }
            DeliveryMode::SelfBroadcast => {
                let payer = self
                    .payer
                    .cloned()
                    .ok_or("Choose a Public gas payer before authorizing.")?;
                let sponsorship = self.sponsorship(root, cx)?;
                check_funding(intent, root, sponsorship, self.estimate, cx)?;
                Ok(Delivery::SelfBroadcast {
                    payer,
                    gas_fee: self.gas_fee.selection(cx)?,
                    sponsorship,
                })
            }
        }
    }

    fn sponsorship(
        &self,
        root: &WalletRoot,
        cx: &App,
    ) -> Result<Option<SponsoredIncentive>, String> {
        let funding = effective_delivery_funding_mode(
            self.mode,
            root.effective_chain_configs.get(self.asset.chain_id),
            self.funding,
        );
        if funding != SelfBroadcastFundingMode::PrivateSponsorship {
            return Ok(None);
        }
        Ok(Some(sponsored_incentive_from_text(
            self.incentive,
            self.custom_incentive.read(cx).value().as_ref(),
        )?))
    }
}

fn check_funding(
    intent: &SpendAuthorizationIntent,
    root: &WalletRoot,
    incentive: Option<SponsoredIncentive>,
    estimate: Option<&SponsoredFundingEstimateState>,
    cx: &App,
) -> Result<(), String> {
    let execution = intent.gateway_execution();
    if !root.gateway_self_broadcast_review_current(execution, cx) {
        return Err("The extension's signer or transaction changed. Review it again.".into());
    }
    let approved = match intent {
        SpendAuthorizationIntent::PrivateSend(_, sponsored, ..)
        | SpendAuthorizationIntent::PrivateUnshield(_, sponsored, ..) => sponsored.as_ref(),
        _ => None,
    };
    match (approved, incentive) {
        (Some(SponsoredApproval { limit, .. }), Some(incentive)) => {
            let current = estimate
                .and_then(SponsoredFundingEstimateState::ready_limit)
                .ok_or(ESTIMATE_CHANGED)?;
            if incentive != limit.incentive || !sponsorship_covers(limit, &current) {
                return Err("The sponsorship terms changed. Review the transaction again.".into());
            }
        }
        (None, None) => check_public_balance_estimate(intent, estimate)?,
        _ => return Err("The gas funding changed. Review the transaction again.".into()),
    }
    Ok(())
}

fn check_public_balance_estimate(
    intent: &SpendAuthorizationIntent,
    estimate: Option<&SponsoredFundingEstimateState>,
) -> Result<(), String> {
    let requires_estimate = intent.gateway_execution().is_some()
        || matches!(
            intent,
            SpendAuthorizationIntent::PrepareExecutorUnshield(..)
        );
    let ready = matches!(
        estimate,
        Some(SponsoredFundingEstimateState::PublicBalanceReady(_))
    );
    if requires_estimate && !ready {
        return Err(ESTIMATE_CHANGED.into());
    }
    Ok(())
}

/// A refreshed projection can fall within the original limits. Submission still uses the
/// original approval, including its signer balance snapshot.
fn sponsorship_covers(
    approved: &SponsoredAuthorizationLimit,
    current: &SponsoredAuthorizationLimit,
) -> bool {
    same_sponsorship(approved, current)
        && approved.allows_transaction_gas_limit(current.max_transaction_gas_limit)
        && current.max_fee_per_gas <= approved.max_fee_per_gas
        && current.max_priority_fee_per_gas <= approved.max_priority_fee_per_gas
        && current.max_total_wrapped_native_spend <= approved.max_total_wrapped_native_spend
}

fn same_sponsorship(
    approved: &SponsoredAuthorizationLimit,
    current: &SponsoredAuthorizationLimit,
) -> bool {
    let identity = |terms: &SponsoredAuthorizationLimit| {
        (
            terms.action,
            terms.delivery,
            terms.action_fingerprint,
            terms.route,
            terms.signer,
            terms.incentive,
            terms.wrapped_native_token,
            terms.coinbase_payer,
        )
    };
    identity(approved) == identity(current)
}

#[cfg(test)]
mod tests {
    use super::super::{ReviewTerms, SpendAuthorizationIntent};
    use crate::root::gas_fee::Eip1559GasFeeMode;
    use crate::root::tests::{start_ready_session, wallet_view_root};
    use std::sync::Arc;
    use wallet_ops::{SelfBroadcastGasFeeQuote, gateway::GatewayDraftExecution};

    #[gpui::test]
    fn self_broadcast_review_binds_payer_and_gas_selection_without_resetting_the_form(
        cx: &mut gpui::TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
        let (store, session) = start_ready_session(&root, directory.path(), &runtime, cx);
        root.update_in(cx, |root, window, cx| {
            let key = root.install_test_send("account-1", window, cx);
            let intent = SpendAuthorizationIntent::PrivateSend(key, None, None, None, None, None);
            let auto = ReviewTerms::capture(root, &intent, cx).unwrap();
            let form = root.send_forms.get_mut(&key).unwrap();
            form.error = Some("prior form error".into());
            let estimate = form.sponsored_funding_estimate.clone();
            form.self_broadcast_gas_fee.quote =
                Some(SelfBroadcastGasFeeQuote::from_rpc_gas_price(150));
            auto.check(root, &intent, cx).unwrap();
            root.send_forms
                .get_mut(&key)
                .unwrap()
                .gas_payer
                .selected_uuid = Some("account-2".into());
            assert!(auto.check(root, &intent, cx).is_err());
            let form = root.send_forms.get_mut(&key).unwrap();
            assert_eq!(form.error.as_deref(), Some("prior form error"));
            assert_eq!(form.sponsored_funding_estimate, estimate);
            form.gas_payer.selected_uuid = Some("account-1".into());
            form.self_broadcast_gas_fee.mode = Eip1559GasFeeMode::Custom;
            // Isolate live editor comparison from the fee estimator's change callbacks.
            let max_fee = crate::root::new_prefilled_input(window, cx, "Max fee", "10");
            let tip = crate::root::new_prefilled_input(window, cx, "Priority fee", "1");
            form.self_broadcast_gas_fee.max_fee_input = max_fee.clone();
            form.self_broadcast_gas_fee.max_priority_fee_input = tip.clone();
            assert!(auto.check(root, &intent, cx).is_err());
            let custom = ReviewTerms::capture(root, &intent, cx).unwrap();
            max_fee.update(cx, |input, cx| input.set_value("11", window, cx));
            assert!(custom.check(root, &intent, cx).is_err());
            max_fee.update(cx, |input, cx| input.set_value("10", window, cx));
            tip.update(cx, |input, cx| input.set_value("2", window, cx));
            assert!(custom.check(root, &intent, cx).is_err());
        });
        cx.update(|window, _| window.remove_window());
        drop(root);
        cx.run_until_parked();
        runtime.block_on(async {
            session.stop().await.unwrap();
            store.shutdown().await;
        });
    }

    #[gpui::test]
    fn extension_send_review_ignores_estimate_age_but_requires_the_estimate(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::time::{Duration, Instant};
        use wallet_ops::vault::{ExecutorOperationId, PublicAccountSource};

        let directory = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
        #[cfg(feature = "hardware")]
        root.update(cx, |root, _| {
            crate::root::spend_authorization::tests::mixed::hardware_wallet(root);
        });
        let (store, session) = start_ready_session(&root, directory.path(), &runtime, cx);
        let execution = GatewayDraftExecution::private("send".into());
        root.update_in(cx, |root, window, cx| {
            root.public_accounts[1].source = PublicAccountSource::ExecutorDerived(
                serde_json::from_value(serde_json::json!({
                    "chain_id": 1,
                    "index": 5,
                    "operation": ExecutorOperationId::random().unwrap(),
                }))
                .unwrap(),
            );
            let key = root.install_gateway_test_send(&execution, "account-1", window, cx);
            root.send_spend_draft(key, cx).expect("fresh draft");
            let intent = SpendAuthorizationIntent::PrivateSend(
                key,
                None,
                Some(execution.clone()),
                None,
                None,
                None,
            );
            let review = ReviewTerms::capture(root, &intent, cx).expect("admitted review");
            #[cfg(feature = "hardware")]
            assert!(review.device().is_some() && review.vault_role().is_none());
            root.send_forms.get_mut(&key).unwrap().gateway_estimated_at =
                Some(Instant::now().checked_sub(Duration::from_secs(31)).unwrap());
            review.check(root, &intent, cx).unwrap();
            assert!(!execution.has_review_approval());
            let replacement = root
                .vault_store
                .as_ref()
                .unwrap()
                .load_view_session("public list test password", "preview")
                .unwrap();
            let original = root.view_session.replace(Arc::new(replacement));
            assert!(review.check(root, &intent, cx).is_err());
            root.view_session = original;
            root.send_forms
                .get_mut(&key)
                .unwrap()
                .sponsored_funding_estimate = None;
            assert!(review.check(root, &intent, cx).is_err());
        });
        cx.update(|window, _| window.remove_window());
        drop(root);
        cx.run_until_parked();
        runtime.block_on(async {
            session.stop().await.unwrap();
            store.shutdown().await;
        });
    }
}
