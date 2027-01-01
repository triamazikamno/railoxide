use super::*;
use ui::controls::AppNoticeTone;
use wallet_ops::gateway::GatewayDraftExecution;
use zeroize::Zeroizing;

impl WalletRoot {
    fn admit_private_generation(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.has_spending_wallet()
            && !self.confirm_private_input_pin_admission(kind, key, window, cx)
    }

    fn private_draft_view(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        cx: &mut Context<'_, Self>,
    ) -> Option<Arc<DesktopViewSession>> {
        let reason = match self.selected_view_session() {
            Some(view) => match view.require_spending_wallet() {
                Ok(()) => return Some(view.clone()),
                Err(error) => error.to_string(),
            },
            None => "Unlock the selected wallet before spending".to_owned(),
        };
        match kind {
            DeliveryFormKind::Send => self.set_send_form_error(key, reason, cx),
            DeliveryFormKind::Unshield => self.set_unshield_form_error(key, reason, cx),
        }
        None
    }
}

/// A pinned form reached a path off its pinned notes without the user accepting the risk.
const PINNED_FORM_LEFT_BROADCASTER: &str = "An earlier proof for this payment may still go through. Submit again to choose whether to continue.";

pub(super) const SELF_BROADCAST_QUOTE_MISSING: &str =
    "The gas price quote is not available yet. Refresh it or set a custom gas price.";

const SOFTWARE_SELF_BROADCAST_GAS_PAYER_PASSWORD_REQUIRED: &str = concat!(
    "The selected gas payer is a software Public account, so self-broadcast requires the vault ",
    "password. Choose a hardware Public account, manual calldata, or public broadcaster delivery."
);

/// A public broadcaster submission reads a fresh gas price before it reports its first
/// stage, so its progress starts on that step.
fn first_generation_stage(delivery_mode: DeliveryMode) -> TransactionGenerationStage {
    if delivery_mode == DeliveryMode::PublicBroadcaster {
        TransactionGenerationStage::RefreshingGasPrice
    } else {
        TransactionGenerationStage::default()
    }
}

fn gateway_private_estimate_is_ready(
    execution: Option<&GatewayDraftExecution>,
    estimate_is_current: bool,
    estimated_at: Option<std::time::Instant>,
    age_limited: bool,
) -> bool {
    execution.is_none_or(|execution| {
        // Quote age gates entry into approval. Execution recalculates fees after approval,
        // while an invalidated estimate must still stop submission.
        estimate_is_current
            && (!age_limited
                || execution.has_review_approval()
                || estimated_at.is_some_and(|at| at.elapsed() <= Duration::from_secs(30)))
    })
}

/// Only a background refresh retains a submittable estimate. Manual refresh keeps the
/// previous estimate separately for display until its replacement arrives.
pub(in crate::root) const fn broadcaster_estimate_allows_submission(
    estimate: Option<&PublicBroadcasterCostEstimate>,
    _refreshing: bool,
) -> bool {
    estimate.is_some()
}

/// Submitting is how the user reaches the pin override confirmation after a pin conflict.
pub(in crate::root) fn broadcaster_input_pin_conflict_awaits_choice(
    input_pin: Option<&wallet_ops::PublicBroadcasterInputPin>,
    conflict: bool,
    refreshing: bool,
) -> bool {
    conflict && !refreshing && input_pin.is_some_and(|pin| !pin.overridden)
}

pub(in crate::root) fn sponsored_authorization_display(
    chain_id: u64,
    limit: SponsoredAuthorizationLimit,
    token_registry: &EffectiveTokenRegistry,
    anchor_cache: &TokenAnchorRateCache,
) -> SponsoredAuthorizationDisplay {
    let maximum_payment = limit
        .maximum_payment()
        .expect("sponsored authorization limit was validated when quoted");
    let amount_label = |amount| {
        let token_value = format_token_amount_ceiling_for_display(
            chain_id,
            limit.wrapped_native_token,
            amount,
            Some(token_registry),
        );
        let usd_micro_value =
            anchor_cache.cached_token_usd_micro_value(chain_id, limit.wrapped_native_token, amount);
        format!(
            "Up to {}",
            format_value_with_usd_label(
                token_value,
                amount,
                token_display_metadata(
                    Some(token_registry),
                    chain_id,
                    &limit.wrapped_native_token,
                )
                .map(|metadata| metadata.decimals),
                usd_micro_value,
                false,
            )
        )
    };
    SponsoredAuthorizationDisplay {
        gross_wrapped_native_spend: amount_label(maximum_payment.gross_wrapped_native_spend),
        max_fee_per_gas: format!("{} gwei", format_gwei(limit.max_fee_per_gas)),
        max_priority_fee_per_gas: format!("{} gwei", format_gwei(limit.max_priority_fee_per_gas)),
    }
}

/// Requires a review, even with a remembered approval, when the fee is above the allowance over
/// `last_attempt_fee`. After an attempt the form or its retry can submit a quote it never showed.
pub(super) fn with_fee_rise_warning(
    summary: SpendAuthorizationSummary,
    chain_id: u64,
    quote: &PublicBroadcasterCostEstimate,
    last_attempt_fee: Option<(Address, U256)>,
    token_registry: &EffectiveTokenRegistry,
) -> SpendAuthorizationSummary {
    let label = |amount| {
        super::fee_editor::custom_fee_label(chain_id, quote.fee_token, amount, token_registry)
    };
    match last_attempt_fee {
        Some((token, last_fee))
            if token == quote.fee_token
                && quote.fee_amount > default_public_broadcaster_fee_limit(last_fee) =>
        {
            summary
                .with_warning(format!(
                    "The transaction fee rose from {} on the last attempt to {}.",
                    label(last_fee),
                    label(quote.fee_amount),
                ))
                .requiring_explicit_review()
        }
        _ => summary,
    }
}

impl WalletRoot {
    pub(super) fn last_attempt_fee(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> Option<(Address, U256)> {
        match kind {
            DeliveryFormKind::Send => self.send_forms.get(&key)?.last_attempt_fee,
            DeliveryFormKind::Unshield => self.unshield_forms.get(&key)?.last_attempt_fee,
        }
    }
}

/// Shows the automatic broadcaster fee and the ceiling submission enforces for it.
fn with_broadcaster_fee_rows(
    summary: SpendAuthorizationSummary,
    chain_id: u64,
    review: Option<&PrivateFeeReview>,
    fee_mode: FeeHandlingMode,
    last_attempt_fee: Option<(Address, U256)>,
    token_registry: &EffectiveTokenRegistry,
) -> SpendAuthorizationSummary {
    let Some(review) = review else {
        return summary;
    };
    let label = |amount| {
        super::fee_editor::custom_fee_label(
            chain_id,
            review.quote.fee_token,
            amount,
            token_registry,
        )
    };
    let summary = summary.with_broadcaster_fee(
        label(review.quote.fee_amount),
        match fee_mode {
            FeeHandlingMode::DeductFromAmount => "Maximum transaction fee (deducted from amount)",
            FeeHandlingMode::AddToAmount => "Maximum transaction fee (added to amount)",
        },
        label(review.bounds.maximum_fee()),
    );
    with_fee_rise_warning(
        summary,
        chain_id,
        &review.quote,
        last_attempt_fee,
        token_registry,
    )
}

const INPUT_PIN_CONFLICT_MESSAGE: &str =
    "This retry would spend different notes than the earlier attempt, so nothing was sent.";

/// A failed submission's message, and whether it stopped on the form's note pin.
fn submission_error_message(error: &eyre::Report) -> (String, bool) {
    if error
        .downcast_ref::<wallet_ops::PublicBroadcasterInputPinUnavailable>()
        .is_some()
    {
        (INPUT_PIN_CONFLICT_MESSAGE.to_owned(), true)
    } else {
        (format_report_chain(error), false)
    }
}

/// The form's note pin after a published attempt.
fn input_pin_after_attempt(
    pin: Option<wallet_ops::PublicBroadcasterInputPin>,
    result: &PublicBroadcasterSubmissionResult,
) -> Option<wallet_ops::PublicBroadcasterInputPin> {
    let may_still_execute = matches!(
        result.result,
        PublicBroadcasterResultKind::Failed { .. } | PublicBroadcasterResultKind::TimedOut
    );
    input_pin_transition(pin, may_still_execute, result.payload_inputs.as_deref())
}

/// A refused, unanswered or abandoned attempt with one payload transaction narrows the pin
/// to the notes it shares with that transaction, so a later attempt conflicts with both
/// proofs. Without shared notes, such as after an override, it pins that transaction's
/// notes. An override covered only that attempt.
fn input_pin_transition(
    pin: Option<wallet_ops::PublicBroadcasterInputPin>,
    may_still_execute: bool,
    payload_inputs: Option<&[wallet_ops::SelectedInputIdentity]>,
) -> Option<wallet_ops::PublicBroadcasterInputPin> {
    match payload_inputs {
        Some(inputs) if may_still_execute && !inputs.is_empty() => {
            let shared = pin
                .map(|pin| {
                    pin.inputs
                        .into_iter()
                        .filter(|input| inputs.contains(input))
                        .collect::<Vec<_>>()
                })
                .filter(|shared| !shared.is_empty());
            Some(wallet_ops::PublicBroadcasterInputPin {
                inputs: shared.unwrap_or_else(|| inputs.to_vec()),
                overridden: false,
            })
        }
        _ => pin.map(|pin| wallet_ops::PublicBroadcasterInputPin {
            overridden: false,
            ..pin
        }),
    }
}

/// Review text for a batch of several plain transactions, which a broadcaster can split.
/// It informs only; the note pin never depends on this estimate.
fn unbundling_disclosure(
    estimate: &PublicBroadcasterCostEstimate,
    action_symbol: &str,
) -> Option<String> {
    if estimate.transaction_count < 2 || estimate.uses_relay_adapt {
        return None;
    }
    // Same-token fees ride in the first proof, so a payment that fits one proof is atomic.
    Some(if estimate.fee_token == estimate.action_token {
        "Your private balance is spread across many smaller amounts, so a malicious broadcaster could collect the fee without delivering part of this payment. Sending a smaller amount at a time avoids this; a trusted broadcaster reduces the risk.".to_owned()
    } else {
        format!(
            "A malicious broadcaster could collect the fee without delivering some or all of this payment. Using a trusted broadcaster or paying the fee in {action_symbol} reduces this risk."
        )
    })
}

/// The broadcaster fee review for a draft; it pins the shown broadcaster for custom fees too.
fn broadcaster_fee_review(
    delivery_mode: DeliveryMode,
    custom_fee_amount: Option<U256>,
    cost_estimate: Option<&PublicBroadcasterCostEstimate>,
) -> eyre::Result<Option<Arc<PrivateFeeReview>>> {
    cost_estimate
        .filter(|_| delivery_mode == DeliveryMode::PublicBroadcaster)
        .map(|estimate| PrivateFeeReview::new(estimate.clone(), custom_fee_amount).map(Arc::new))
        .transpose()
}

fn payer_password(
    payer: Option<&PublicAccountMetadata>,
    authorization: &DesktopPrivateSpendAuthorization,
    separate_password: Option<Zeroizing<String>>,
) -> Result<Option<Zeroizing<String>>, String> {
    let Some(payer) = payer else { return Ok(None) };
    if payer.source == PublicAccountSource::HardwareDerived
        || matches!(authorization, DesktopPrivateSpendAuthorization::HardwareExecutor(hardware)
            if hardware.is_gas_payment_for(&payer.public_account_uuid))
    {
        return Ok(None);
    }
    if let Some(password) = separate_password {
        return Ok(Some(password));
    }
    match authorization {
        DesktopPrivateSpendAuthorization::VaultPassword(password)
        | DesktopPrivateSpendAuthorization::ProtectedSoftwareSeed { password, .. } => {
            Ok(Some(password.clone()))
        }
        DesktopPrivateSpendAuthorization::HardwareExecutor(hardware) => hardware
            .gas_payer_password(payer)
            .map(Some)
            .map_err(|error| error.to_string()),
        DesktopPrivateSpendAuthorization::PreauthorizedSigner(_)
        | DesktopPrivateSpendAuthorization::HardwarePublic => {
            Err(SOFTWARE_SELF_BROADCAST_GAS_PAYER_PASSWORD_REQUIRED.to_owned())
        }
    }
}

fn payer_account_label(account: &PublicAccountMetadata) -> String {
    let address = short_address(&account.address);
    public_account_display_label(account)
        .map_or_else(|| address.clone(), |label| format!("{label} · {address}"))
}

/// The desktop approval always identifies the owner. Progress published to the
/// extension keeps its account-only format, even for a draft without an origin.
fn payer_progress_label(
    gateway: Option<&GatewayDraftExecution>,
    payer: Option<&PublicAccountMetadata>,
    review_label: Option<String>,
) -> Option<String> {
    if gateway.is_some() {
        payer.map(payer_account_label)
    } else {
        review_label
    }
}

impl WalletRoot {
    fn payer_review_label(&self, account: &PublicAccountMetadata) -> String {
        let label = payer_account_label(account);
        match self.gas_payer_owner_label(account) {
            Some(owner) => format!("{owner} · {label}"),
            None => label,
        }
    }

    /// Before the running public broadcaster attempt is abandoned, pins its form to the
    /// payload it already sent, as an unanswered attempt would. Taking the receiver applies
    /// it at most once.
    pub(in crate::root) fn pin_abandoned_private_broadcaster_payload(&mut self) {
        let Some(progress) = self.private_broadcaster_progress.as_mut() else {
            return;
        };
        let Some(Ok(inputs)) = progress
            .payload_inputs_rx
            .take()
            .map(|mut payload_inputs_rx| payload_inputs_rx.try_recv())
        else {
            return;
        };
        let (kind, key, generation_id) = (progress.kind, progress.key, progress.generation_id);
        let pin = match kind {
            DeliveryFormKind::Send => self
                .send_forms
                .get_mut(&key)
                .filter(|form| form.generation_id == generation_id)
                .map(|form| &mut form.input_pin),
            DeliveryFormKind::Unshield => self
                .unshield_forms
                .get_mut(&key)
                .filter(|form| form.generation_id == generation_id)
                .map(|form| &mut form.input_pin),
        };
        if let Some(pin) = pin {
            *pin = input_pin_transition(pin.take(), true, Some(inputs.as_slice()));
        }
    }

    /// A draft's reviewed sponsorship `limit`, bound to a fresh operation on the executor
    /// route. `Err` means the failure is shown on the form.
    fn sponsored_approval_for_form(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        limit: Option<SponsoredAuthorizationLimit>,
        cx: &mut Context<'_, Self>,
    ) -> Result<Option<SponsoredApproval>, ()> {
        limit
            .map(SponsoredApproval::new)
            .transpose()
            .map_err(|error| match kind {
                DeliveryFormKind::Send => self.set_send_form_error(key, error.to_string(), cx),
                DeliveryFormKind::Unshield => {
                    self.set_unshield_form_error(key, error.to_string(), cx);
                }
            })
    }

    pub(in crate::root) fn watch_self_broadcast_session_events(
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        generation_id: u64,
        mut event_rx: mpsc::UnboundedReceiver<SelfBroadcastSessionEvent>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = event_rx.recv().await {
                let _ = this.update_in(cx, |root, window, cx| match event {
                    SelfBroadcastSessionEvent::PendingOutputPoiProofsRequired { required } => {
                        root.set_private_self_broadcast_unshield_poi_step(
                            kind,
                            key,
                            generation_id,
                            required,
                            cx,
                        );
                    }
                    SelfBroadcastSessionEvent::StepFailed { stage, message } => {
                        if root.record_private_broadcaster_progress_step_error(
                            kind,
                            key,
                            generation_id,
                            stage,
                            &message,
                            cx,
                        ) {
                            root.show_private_broadcaster_progress_dialog(window, cx);
                        }
                    }
                    SelfBroadcastSessionEvent::AttemptSubmitted(attempt) => {
                        root.record_private_self_broadcast_attempt(
                            kind,
                            key,
                            generation_id,
                            attempt,
                            cx,
                        );
                    }
                    SelfBroadcastSessionEvent::AttemptRejected { message, .. } => {
                        root.record_private_self_broadcast_attempt_rejected(
                            kind,
                            key,
                            generation_id,
                            message,
                            cx,
                        );
                    }
                    SelfBroadcastSessionEvent::HardwareProfileSessionRefreshed { session } => {
                        #[cfg(feature = "hardware")]
                        root.refresh_active_hardware_profile_session(session, cx);
                        #[cfg(not(feature = "hardware"))]
                        let _ = session;
                    }
                });
            }
        })
        .detach();
    }
}

mod send_generation;
mod unshield_generation;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_quote_age_does_not_expire_an_approved_spend() {
        let execution = GatewayDraftExecution::private("approval-expiry-test".into());
        let estimated_at = std::time::Instant::now();
        assert!(gateway_private_estimate_is_ready(
            Some(&execution),
            true,
            Some(estimated_at),
            true,
        ));
        let expired_at = estimated_at
            .checked_sub(Duration::from_mins(1))
            .expect("earlier quote timestamp");
        assert!(!gateway_private_estimate_is_ready(
            Some(&execution),
            true,
            Some(expired_at),
            true,
        ));

        assert!(gateway_private_estimate_is_ready(
            Some(&execution),
            true,
            Some(expired_at),
            false
        ));
        assert!(!gateway_private_estimate_is_ready(
            Some(&execution),
            false,
            Some(expired_at),
            false
        ));
        assert!(execution.approve_review());
        assert!(gateway_private_estimate_is_ready(
            Some(&execution),
            true,
            Some(expired_at),
            true,
        ));
        assert!(!gateway_private_estimate_is_ready(
            Some(&execution),
            false,
            Some(expired_at),
            true,
        ));
    }

    #[test]
    fn refused_or_unanswered_single_payload_attempts_narrow_the_note_pin() {
        use wallet_ops::{PublicBroadcasterInputPin, SelectedInputIdentity};
        let broadcaster = wallet_ops::public_broadcaster_candidates_for_asset(
            &[crate::root::tests::fee_row(1, Address::ZERO, "pin")],
            1,
            Address::ZERO,
            BroadcasterFeePolicy::default(),
            None,
        )
        .unwrap()
        .remove(0);
        let attempt = |result, payload_inputs| PublicBroadcasterSubmissionResult {
            broadcaster: broadcaster.clone(),
            action_token: Address::ZERO,
            fee_token: Address::ZERO,
            entered_amount: U256::from(100),
            receiver_amount: U256::from(99),
            recipient_amount: U256::from(99),
            total_private_spend: U256::from(100),
            fee_amount: U256::ONE,
            protocol_fee_amount: U256::ZERO,
            protocol_fee_bps: U256::ZERO,
            fee_mode: FeeHandlingMode::DeductFromAmount,
            gas_limit: 1,
            min_gas_price: 1,
            transaction_count: 1,
            input_count: 1,
            private_output_count: 1,
            public_output_count: 0,
            relay_call_count: 0,
            uses_relay_adapt: false,
            result,
            native_top_up: None,
            payload_inputs,
        };
        let note = |position| SelectedInputIdentity { tree: 0, position };
        let pin = |positions: &[u64], overridden| PublicBroadcasterInputPin {
            inputs: positions.iter().copied().map(note).collect(),
            overridden,
        };
        let refused = || PublicBroadcasterResultKind::Failed {
            error: "refused".into(),
        };
        for outcome in [refused(), PublicBroadcasterResultKind::TimedOut] {
            assert_eq!(
                input_pin_after_attempt(None, &attempt(outcome, Some(vec![note(1), note(2)]))),
                Some(pin(&[1, 2], false))
            );
        }
        // A payload of several transactions can't be pinned and installs nothing.
        assert_eq!(
            input_pin_after_attempt(None, &attempt(refused(), None)),
            None
        );
        // A pinned retry shares some of the pinned notes; only those conflict with both proofs.
        assert_eq!(
            input_pin_after_attempt(
                Some(pin(&[1, 2], false)),
                &attempt(PublicBroadcasterResultKind::TimedOut, Some(vec![note(1)])),
            ),
            Some(pin(&[1], false))
        );
        assert_eq!(
            input_pin_after_attempt(
                Some(pin(&[1, 2], false)),
                &attempt(refused(), Some(vec![note(2), note(3)])),
            ),
            Some(pin(&[2], false))
        );
        // An overridden attempt that shared no note replaces the pin with its own notes.
        assert_eq!(
            input_pin_after_attempt(
                Some(pin(&[1, 2], true)),
                &attempt(refused(), Some(vec![note(3)])),
            ),
            Some(pin(&[3], false))
        );
        // Otherwise the pin stays, and an override covered only the attempt it was given for.
        for (outcome, payload) in [
            (refused(), None),
            (
                PublicBroadcasterResultKind::Submitted {
                    tx_hash: alloy::primitives::B256::repeat_byte(0xab),
                },
                Some(vec![note(3)]),
            ),
        ] {
            assert_eq!(
                input_pin_after_attempt(Some(pin(&[1, 2], true)), &attempt(outcome, payload)),
                Some(pin(&[1, 2], false))
            );
        }
    }
}
