use super::*;
use crate::desktop::executors::{IssueRetry, estimate_delegated_gas};
use broadcaster_core::contracts::railgun::Call;

/// Checks a built plan against its request. On the executor route the plan calls `executor`,
/// the reserved account.
pub(super) fn validate_sponsorship_plan_output(
    plan: &MixedPrivateActionPlan,
    authorization: &SponsoredAuthorization,
    executor: Option<Address>,
    expected_wrapped_native_output: Option<(usize, U256)>,
    expected_actions: Option<&CompositeRelayActions>,
) -> std::result::Result<(), SponsorshipError> {
    if let Some((expected_unshield_index, expected_wrapped_native_amount)) =
        expected_wrapped_native_output
    {
        let actual_wrapped_native_amount = sponsored_wrapped_native_output_total(
            &plan.public_outputs,
            expected_unshield_index,
            authorization.wrapped_native_token,
        )?;
        if actual_wrapped_native_amount != expected_wrapped_native_amount {
            return Err(SponsorshipError::SponsoredPlanShapeChangeRequired);
        }
    }
    match executor {
        Some(executor) => validate_executor_plan_output(plan, executor, expected_actions),
        // A direct plan names no adapter.
        None if expected_actions.is_some()
            || plan.action_data.is_some()
            || plan.shape.uses_relay_adapt =>
        {
            Err(SponsorshipError::SponsoredPlanShapeChangeRequired)
        }
        None => Ok(()),
    }
}

/// The plan calls `executor` with exactly the expected actions, all required to succeed.
fn validate_executor_plan_output(
    plan: &MixedPrivateActionPlan,
    executor: Address,
    expected_actions: Option<&CompositeRelayActions>,
) -> std::result::Result<(), SponsorshipError> {
    // With nothing to route, an executor plan still settles through `execute` with no calls.
    let (expected_min_gas_limit, expected_calls) = match expected_actions {
        Some(expected_actions) => {
            let expected = expected_actions
                .action_data(executor, FixedBytes::<31>::ZERO)
                .map_err(|_| SponsorshipError::SponsoredPlanShapeChangeRequired)?;
            (expected.minGasLimit, expected.calls)
        }
        None => (U256::ZERO, Vec::new()),
    };
    let Some(action_data) = plan.action_data.as_ref() else {
        return Err(SponsorshipError::SponsoredPlanShapeChangeRequired);
    };
    if plan.call.to != executor
        || !action_data.requireSuccess
        || action_data.minGasLimit != expected_min_gas_limit
        || !same_relay_calls(&action_data.calls, &expected_calls)
    {
        return Err(SponsorshipError::SponsoredPlanShapeChangeRequired);
    }
    Ok(())
}

/// Whether `actual` makes exactly the `expected` calls, in order.
fn same_relay_calls(actual: &[Call], expected: &[Call]) -> bool {
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            actual.to == expected.to
                && actual.value == expected.value
                && actual.data == expected.data
        })
}

/// Whether the authorized `route` still applies: an executor route keeps the accepted
/// profile's delegate, and only an action without unwrap or a native top-up is direct.
pub(super) fn validate_sponsored_route(
    route: SponsoredRoute,
    profile: Option<settings::ExecutorProfile>,
    needs_executor: bool,
) -> std::result::Result<(), SponsorshipError> {
    match route {
        SponsoredRoute::Executor { delegate }
            if profile.is_some_and(|profile| profile.delegate() == delegate) =>
        {
            Ok(())
        }
        SponsoredRoute::Direct if !needs_executor => Ok(()),
        _ => Err(SponsorshipError::AuthorizationMismatch),
    }
}

/// An executor-route action's reserved executor, with what issuing its plans needs. One
/// `retry` serves both builds, so a larger payment re-signs at the same execution nonce.
struct SponsoredExecutorIssuance<'a> {
    owner: Arc<ExecutorOwner>,
    prepared: Arc<PreparedExecutorOperation>,
    authorization: &'a DesktopPrivateSpendAuthorization,
    client: &'a OperationHttpClient,
    retry: IssueRetry,
}

/// A built plan's outer transaction and its exact gas, before the signer's nonce, fee caps and
/// gas limit are added.
struct SponsoredExactTransaction {
    gas: u64,
    transaction: TransactionRequest,
    executor_payload: Option<(vault::ExecutorOperationId, FixedBytes<32>)>,
}

/// `plan`'s outer transaction, estimated on the provider the code preflight pinned. An executor
/// plan is issued first, and the estimate covers its delegation and execution. Neither estimate
/// carries fee fields, since the signer is funded only inside the bundle.
async fn sponsored_exact_transaction(
    provider_handle: &ProviderHandle,
    plan: &MixedPrivateActionPlan,
    executor: Option<&mut SponsoredExecutorIssuance<'_>>,
) -> Result<SponsoredExactTransaction> {
    let Some(executor) = executor else {
        return Ok(SponsoredExactTransaction {
            gas: sponsored_exact_gas_estimate(
                provider_handle,
                plan.call.to,
                plan.call.data.clone(),
            )
            .await?,
            transaction: TransactionRequest::default()
                .to(plan.call.to)
                .input(plan.call.data.clone().into()),
            executor_payload: None,
        });
    };
    let inputs = input_utxos(&plan.inputs);
    let issued = executor
        .owner
        .issue_operation_retrying(
            &executor.prepared,
            &plan.call,
            &inputs,
            executor.authorization,
            &mut executor.retry,
            executor.client,
        )
        .await?;
    let gas = estimate_delegated_gas(&provider_handle.provider, issued.transaction())
        .await
        .map_err(|_| eyre!("exact sponsored executor gas estimation failed"))?;
    Ok(SponsoredExactTransaction {
        gas,
        transaction: issued.transaction().clone(),
        executor_payload: Some((issued.operation(), issued.payload_hash())),
    })
}

/// Reserves the executor of an executor-route action under `authorization`. `signer` sends
/// and pays for its outer transaction.
async fn reserve_sponsored_executor<'a>(
    session: &WalletSession,
    operation: Option<vault::ExecutorOperationId>,
    intent: SponsoredPrivateIntent,
    signer: &vault::PublicAccountMetadata,
    wrapped_native: Address,
    authorization: &'a DesktopPrivateSpendAuthorization,
    client: &'a OperationHttpClient,
) -> Result<SponsoredExecutorIssuance<'a>> {
    let operation =
        operation.ok_or_else(|| eyre!("sponsored executor route needs an executor operation"))?;
    let owner = session
        .executor_owner()
        .ok_or(SponsorshipError::MissingExecutorOwner)?;
    let (token, summary) = match intent {
        SponsoredPrivateIntent::Send { token, .. } => (token, "Sponsored Send"),
        SponsoredPrivateIntent::Unshield { token, .. } => (token, "Sponsored Unshield"),
    };
    // What recovery inspects on the account.
    let mut assets = vec![
        crate::ExecutorAsset::Native,
        crate::ExecutorAsset::Erc20(wrapped_native),
    ];
    if token != wrapped_native {
        assets.push(crate::ExecutorAsset::Erc20(token));
    }
    let prepared = owner
        .prepare_sponsored_operation(
            operation,
            intent.action(),
            signer,
            authorization,
            &assets,
            Some(summary),
            client,
        )
        .await?;
    Ok(SponsoredExecutorIssuance {
        owner,
        prepared: Arc::new(prepared),
        authorization,
        client,
        retry: IssueRetry::default(),
    })
}

pub(super) fn sponsored_wrapped_native_output_total(
    public_outputs: &[MixedPublicPlannedOutput],
    expected_unshield_index: usize,
    wrapped_native: Address,
) -> std::result::Result<U256, SponsorshipError> {
    let mut found_output = false;
    let mut total = U256::ZERO;
    for output in public_outputs.iter().filter(|output| {
        output.role == CompositeUnshieldLegRole::SponsoredWrappedNative
            || output.unshield_index == expected_unshield_index
    }) {
        if output.role != CompositeUnshieldLegRole::SponsoredWrappedNative
            || output.unshield_index != expected_unshield_index
            || output.token_address != wrapped_native
            || output.recipient != CompositeUnshieldRecipient::RelayAdapt
        {
            return Err(SponsorshipError::SponsoredPlanShapeChangeRequired);
        }
        found_output = true;
        total = total
            .checked_add(output.amount)
            .ok_or(SponsorshipError::ArithmeticOverflow)?;
    }
    if !found_output {
        return Err(SponsorshipError::SponsoredPlanShapeChangeRequired);
    }
    Ok(total)
}

pub(super) fn optional_sponsored_wrapped_native_leg_amount(
    request: &MixedPrivateActionRequest,
) -> std::result::Result<Option<(usize, U256)>, SponsorshipError> {
    let mut legs = request
        .public_unshields
        .iter()
        .enumerate()
        .filter(|(_, leg)| leg.role == CompositeUnshieldLegRole::SponsoredWrappedNative);
    let Some((index, leg)) = legs.next() else {
        return Ok(None);
    };
    if legs.next().is_some() || leg.recipient != CompositeUnshieldRecipient::RelayAdapt {
        return Err(SponsorshipError::SponsoredPlanShapeChangeRequired);
    }
    Ok(Some((index, leg.amount)))
}

/// Payment to sign when the first plan needs no rebuild. The request and calldata depend only on
/// `builder_payment`, so when it is unchanged a higher exact gas limit is signed with gas and
/// funding fields recomputed for that limit.
pub(super) fn sponsored_payment_without_rebuild(
    provisional: &SponsorshipPayment,
    required: &SponsorshipPayment,
) -> SponsorshipPayment {
    if required.outer_gas_limit > provisional.outer_gas_limit
        && required.builder_payment == provisional.builder_payment
    {
        *required
    } else {
        *provisional
    }
}

/// Any sender can execute an issued executor payload, so none may exceed the reviewed ceiling.
const fn ensure_reviewed_gas_limit(
    limit: &SponsoredAuthorizationLimit,
    transaction_gas_limit: u64,
) -> std::result::Result<(), SponsorshipError> {
    if limit.allows_transaction_gas_limit(transaction_gas_limit) {
        Ok(())
    } else {
        Err(SponsorshipError::AuthorizationLimitExceeded)
    }
}

pub(super) fn sponsored_rebuild_error(error: BuildError) -> Report {
    match error {
        BuildError::PinnedInputUnavailable { .. }
        | BuildError::PinnedInputsInsufficient(_)
        | BuildError::PinnedInputsChanged { .. }
        | BuildError::CompositePlanShapeChanged { .. } => {
            SponsorshipError::SponsoredPlanShapeChangeRequired.into()
        }
        error => error.into(),
    }
}

/// The Sensitive route of one sponsored self-broadcast, isolated over `client`, with a pool over
/// its endpoints that passed the chain ID check. Preparation, submission and observation all read
/// through this one route.
pub(in crate::desktop) async fn sponsored_sensitive_route(
    chain_id: u64,
    effective_chain: &settings::EffectiveChainConfig,
    http: &HttpContext,
    client: &OperationHttpClient,
) -> Result<(ClassRoute, Arc<QueryRpcPool>)> {
    if railgun_ui::is_testnet_chain(chain_id) {
        return Err(eyre!(
            "Sponsored self-broadcast is unavailable on testnets."
        ));
    }
    let chain = effective_desktop_chain_config(chain_id, effective_chain)?;
    isolated_sensitive_route(&chain.rpc_route, http, client).await
}

#[allow(clippy::too_many_arguments)]
async fn prepare_desktop_sponsored_calldata(
    chain_id: u64,
    effective_chain: &settings::EffectiveChainConfig,
    view_session: &vault::DesktopViewSession,
    session: &WalletSession,
    vault_store: &vault::DesktopVaultStore,
    spend_authorization: &DesktopPrivateSpendAuthorization,
    signer_account: &vault::PublicAccountMetadata,
    intent: SponsoredPrivateIntent,
    native_top_up_requested: bool,
    verify_proof: bool,
    gas_fee: SelfBroadcastGasFeeSelection,
    incentive: SponsoredIncentive,
    authorization_limit: &SponsoredAuthorizationLimit,
    executor_operation: Option<vault::ExecutorOperationId>,
    progress_tx: Option<&TransactionGenerationProgressSender>,
    http: &HttpContext,
    client: &OperationHttpClient,
    sensitive_route: &ClassRoute,
    query_rpc_pool: &QueryRpcPool,
) -> Result<(
    PreparedSponsoredCall,
    Option<Arc<PreparedExecutorOperation>>,
)> {
    if session.chain_id != chain_id {
        return Err(eyre!(
            "selected wallet session is for chain {}, not {}",
            session.chain_id,
            chain_id
        ));
    }
    if effective_chain.chain_id != chain_id {
        return Err(eyre!(
            "effective chain config is for chain {}, not {chain_id}",
            effective_chain.chain_id
        ));
    }
    let chain = effective_desktop_chain_config(chain_id, effective_chain)?;
    let wrapped_native = chain
        .wrapped_native_token
        .ok_or(SponsorshipError::MissingWrappedNativeToken)?;
    let payer = effective_chain
        .require_railgun()?
        .coinbase_payer
        .ok_or(SponsorshipError::MissingCoinbasePayer)?;
    let signer_address = signer_account.address;

    let provider_handle =
        sponsored_code_preflight_from_rpc_pool(query_rpc_pool, payer, signer_address).await?;
    // A fresh reservation holds no inputs, so these match its executor-aware notes.
    let available_utxos = session.unspent_utxos();
    let native_top_up = if native_top_up_requested {
        let SponsoredPrivateIntent::Unshield {
            token,
            amount,
            recipient,
            unwrap,
        } = intent
        else {
            return Err(eyre!(
                "native top-up is available only for sponsored Unshield"
            ));
        };
        Some(desktop_native_top_up_plan_from_unshield_fields(
            chain_id,
            &chain,
            token,
            recipient,
            unwrap,
            amount,
            None,
            U256::ZERO,
            &available_utxos,
        )?)
    } else {
        None
    };
    let poi_spendable_wrapped_native =
        poi_spendable_token_balance(&available_utxos, wrapped_native);
    let profile = effective_chain.accepted_executor_profile();
    // Admission requires wrapped native for the approved ceiling, so it may refuse sends whose
    // exact cost would fit.
    validate_sponsored_admission(SponsoredAdmission {
        action: intent.action(),
        delivery: PrivateDeliveryMode::SelfBroadcast,
        has_relays: !effective_chain
            .require_railgun()?
            .sponsored_bundle_relays
            .is_empty(),
        wrapped_native_token: Some(wrapped_native),
        coinbase_payer: Some(payer),
        executor_profile: profile.is_some(),
        executor_owner: session.executor_owner().is_some(),
        payer_verified: true,
        signer_eligible: sponsored_signer_eligible(&signer_account.source),
        poi_spendable_wrapped_native,
        required_wrapped_native: authorization_limit.max_total_wrapped_native_spend,
    })?;

    let quote = match gas_fee {
        SelfBroadcastGasFeeSelection::Auto => {
            self_broadcast_gas_fee_quote_from_route(http, sensitive_route)
                .await
                .wrap_err("fetch sponsored self-broadcast gas price")?
        }
        SelfBroadcastGasFeeSelection::Custom {
            max_fee_per_gas, ..
        } => SelfBroadcastGasFeeQuote::from_rpc_gas_price(max_fee_per_gas),
    };
    let resolved_fee = resolve_self_broadcast_gas_fee(gas_fee, quote)?;
    let action_fingerprint = match intent {
        SponsoredPrivateIntent::Send {
            token,
            amount,
            recipient,
        } => sponsored_send_action_fingerprint(chain_id, token, amount, &recipient),
        SponsoredPrivateIntent::Unshield {
            token,
            amount,
            recipient,
            unwrap,
        } => sponsored_unshield_action_fingerprint(
            chain_id,
            token,
            amount,
            recipient,
            unwrap,
            native_top_up.as_ref(),
        ),
    };
    if authorization_limit.action_fingerprint != action_fingerprint
        || authorization_limit.action != intent.action()
        || authorization_limit.wrapped_native_token != wrapped_native
        || authorization_limit.coinbase_payer != payer
        || authorization_limit.max_fee_per_gas != resolved_fee.max_fee_per_gas
        || authorization_limit.max_priority_fee_per_gas != resolved_fee.max_priority_fee_per_gas
        || authorization_limit.incentive != incentive
        || authorization_limit.delivery != PrivateDeliveryMode::SelfBroadcast
    {
        return Err(SponsorshipError::AuthorizationMismatch.into());
    }
    let route = authorization_limit.route;
    validate_sponsored_route(
        route,
        profile,
        intent.needs_executor(native_top_up_requested),
    )?;

    // The executor is reserved once, after every authorization binding has been checked.
    let mut executor = match route {
        SponsoredRoute::Direct => None,
        SponsoredRoute::Executor { .. } => Some(
            reserve_sponsored_executor(
                session,
                executor_operation,
                intent,
                signer_account,
                wrapped_native,
                spend_authorization,
                client,
            )
            .await?,
        ),
    };
    let executor_context = executor
        .as_ref()
        .map(|executor| executor.prepared.context());
    let executor_address = executor_context.map(|context| context.executor);
    // `unspent_utxos` leaves out the operation's own reserved notes once it has issued.
    let utxos = match &executor {
        Some(executor) => session.unspent_utxos_for_executor(&executor.prepared)?,
        None => available_utxos,
    };
    let provisional_payment = sponsored_provisional_payment_for_intent(
        chain_id,
        &chain,
        &utxos,
        wrapped_native,
        payer,
        route,
        executor_context,
        signer_address,
        intent,
        native_top_up.as_ref(),
        resolved_fee.max_fee_per_gas,
        resolved_fee.max_priority_fee_per_gas,
        authorization_limit.signer_native_balance_snapshot,
        incentive,
        GasEstimateMode::Expected,
    )?;
    ensure_reviewed_gas_limit(authorization_limit, provisional_payment.outer_gas_limit)?;
    let provisional_authorization = sponsored_authorization(
        intent.action(),
        wrapped_native,
        payer,
        route,
        provisional_payment,
        resolved_fee.max_fee_per_gas,
        resolved_fee.max_priority_fee_per_gas,
        signer_address,
    );

    let artifact_source = artifact_source(http, session.db.as_ref())?;
    let prover = session.prover_service(&artifact_source);
    let chain_handle = session
        .sync_manager
        .chain_handle(&session.chain_key)
        .await
        .ok_or_else(|| eyre!("chain handle not found for chain {chain_id}"))?;
    let mut forest = chain_handle.forest.read().await.clone();
    forest.compute_roots();
    // Borrowed, so the same approval also issues the executor's payloads.
    let signer =
        spend_authorization.signer(vault_store, view_session, "sponsored private action")?;
    let tx_builder = TransactionBuilder {
        chain_type: 0,
        chain_id,
        railgun_contract: chain.railgun_contract,
    };
    update_transaction_generation_stage(
        progress_tx,
        TransactionGenerationStage::ProvingTransaction,
    );
    let first_request = intent.mixed_request(
        &provisional_authorization,
        native_top_up.as_ref(),
        verify_proof,
        None,
        executor_context,
    )?;
    let first_expected_wrapped_native_output =
        optional_sponsored_wrapped_native_leg_amount(&first_request)?;
    let first_expected_actions = first_request.relay_actions.clone();
    let first_plan = tx_builder
        .build_mixed_private_action_plan_with_signer(
            &view_session.scan_keys(),
            &signer,
            &forest,
            &utxos,
            first_request,
            &prover,
        )
        .await
        .map_err(Report::new)?;
    validate_sponsorship_plan_output(
        &first_plan,
        &provisional_authorization,
        executor_address,
        first_expected_wrapped_native_output,
        first_expected_actions.as_ref(),
    )?;
    let first_exact =
        sponsored_exact_transaction(&provider_handle, &first_plan, executor.as_mut()).await?;
    let first_gas_limit =
        sponsored_gas_limit_with_buffer(first_exact.gas, chain.gas.gas_limit_buffer)?;
    // Checked before the rebuild issues a payload for this limit.
    ensure_reviewed_gas_limit(authorization_limit, first_gas_limit)?;
    let first_required_payment = sponsorship_payment(
        first_gas_limit,
        resolved_fee.max_fee_per_gas,
        authorization_limit.signer_native_balance_snapshot,
        incentive,
    )?;

    let (plan, authorization, exact) =
        if sponsored_payment_requires_rebuild(provisional_payment, first_required_payment) {
            let required_authorization = sponsored_authorization(
                intent.action(),
                wrapped_native,
                payer,
                route,
                first_required_payment,
                resolved_fee.max_fee_per_gas,
                resolved_fee.max_priority_fee_per_gas,
                signer_address,
            );
            // The rebuild keeps the reserved executor, its execution nonce and pinned inputs.
            let rebuild = MixedPrivateActionRebuildConstraint {
                selected_inputs: first_plan.selected_inputs.clone(),
                expected_shape: first_plan.shape,
            };
            let rebuilt_request = intent.mixed_request(
                &required_authorization,
                native_top_up.as_ref(),
                verify_proof,
                Some(rebuild),
                executor_context,
            )?;
            let rebuilt_expected_wrapped_native_output =
                optional_sponsored_wrapped_native_leg_amount(&rebuilt_request)?;
            let rebuilt_expected_actions = rebuilt_request.relay_actions.clone();
            let rebuilt_plan = tx_builder
                .build_mixed_private_action_plan_with_signer(
                    &view_session.scan_keys(),
                    &signer,
                    &forest,
                    &utxos,
                    rebuilt_request,
                    &prover,
                )
                .await
                .map_err(sponsored_rebuild_error)?;
            validate_sponsorship_plan_output(
                &rebuilt_plan,
                &required_authorization,
                executor_address,
                rebuilt_expected_wrapped_native_output,
                rebuilt_expected_actions.as_ref(),
            )?;
            let rebuilt_exact =
                sponsored_exact_transaction(&provider_handle, &rebuilt_plan, executor.as_mut())
                    .await?;
            let rebuilt_gas_limit =
                sponsored_gas_limit_with_buffer(rebuilt_exact.gas, chain.gas.gas_limit_buffer)?;
            let final_required_payment = sponsorship_payment(
                rebuilt_gas_limit,
                resolved_fee.max_fee_per_gas,
                authorization_limit.signer_native_balance_snapshot,
                incentive,
            )?;
            validate_final_sponsorship_payment(first_required_payment, final_required_payment)?;
            (rebuilt_plan, required_authorization, rebuilt_exact)
        } else {
            let payment =
                sponsored_payment_without_rebuild(&provisional_payment, &first_required_payment);
            let authorization = sponsored_authorization(
                intent.action(),
                wrapped_native,
                payer,
                route,
                payment,
                resolved_fee.max_fee_per_gas,
                resolved_fee.max_priority_fee_per_gas,
                signer_address,
            );
            (first_plan, authorization, first_exact)
        };
    drop(signer);
    let prepared_executor = executor.map(|executor| executor.prepared);

    let public_wrapped_native_spend = plan
        .public_outputs
        .iter()
        .filter(|output| output.token_address == wrapped_native)
        .try_fold(U256::ZERO, |total, output| {
            total
                .checked_add(output.amount)
                .ok_or(SponsorshipError::ArithmeticOverflow)
        })?;
    let total_wrapped_native_spend =
        sponsored_total_wrapped_native_spend(intent, public_wrapped_native_spend, wrapped_native)?;
    let action_fingerprint = match intent {
        SponsoredPrivateIntent::Send {
            token,
            amount,
            recipient,
        } => sponsored_send_action_fingerprint(chain_id, token, amount, &recipient),
        SponsoredPrivateIntent::Unshield {
            token,
            amount,
            recipient,
            unwrap,
        } => sponsored_unshield_action_fingerprint(
            chain_id,
            token,
            amount,
            recipient,
            unwrap,
            native_top_up.as_ref(),
        ),
    };
    validate_sponsored_authorization_limit(
        *authorization_limit,
        action_fingerprint,
        authorization,
        total_wrapped_native_spend,
    )?;

    update_transaction_generation_stage(
        progress_tx,
        TransactionGenerationStage::GeneratingPoiProofs,
    );
    let (pending_poi_list_keys, pending_pois) = active_list_pre_transaction_pois(
        &plan.chunks,
        session,
        chain_id,
        &prover,
        verify_proof,
        http,
        "generate sponsored private pending output pre-transaction POI",
    )
    .await?;
    persist_pending_mixed_output_poi_contexts(
        session,
        &plan.chunks,
        &plan.private_outputs,
        &pending_pois,
        &pending_poi_list_keys,
    )
    .await?;
    Ok((
        PreparedSponsoredCall {
            payer: Arc::new(signer_account.clone()),
            chain_id,
            action: intent.action(),
            authorization,
            transaction_count: plan.shape.transaction_count,
            input_count: plan.shape.input_count,
            private_output_count: plan.shape.private_output_count,
            public_output_count: plan.shape.public_output_count,
            relay_call_count: plan.shape.relay_call_count,
            uses_relay_adapt: plan.shape.uses_relay_adapt,
            selected_inputs: plan.selected_inputs,
            native_top_up,
            total_wrapped_native_spend,
            transaction: exact.transaction,
            executor_payload: exact.executor_payload,
        },
        prepared_executor,
    ))
}

async fn prepare_desktop_sponsored_send_calldata(
    request: &DesktopSponsoredSendCalldataRequest,
    http: &HttpContext,
    client: &OperationHttpClient,
    sensitive_route: &ClassRoute,
    query_rpc_pool: &QueryRpcPool,
) -> Result<(
    PreparedSponsoredCall,
    Option<Arc<PreparedExecutorOperation>>,
)> {
    let recipient = parse_railgun_recipient(request.recipient.trim())?;
    prepare_desktop_sponsored_calldata(
        request.chain_id,
        &request.effective_chain,
        request.view_session.as_ref(),
        request.session.as_ref(),
        request.vault_store.as_ref(),
        &request.spend_authorization,
        &request.payer,
        SponsoredPrivateIntent::Send {
            token: request.token,
            amount: request.amount,
            recipient,
        },
        false,
        request.verify_proof,
        request.gas_fee,
        request.incentive,
        &request.authorization_limit,
        request.executor_operation,
        request.progress_tx.as_ref(),
        http,
        client,
        sensitive_route,
        query_rpc_pool,
    )
    .await
}

async fn prepare_desktop_sponsored_unshield_calldata(
    request: &DesktopSponsoredUnshieldCalldataRequest,
    http: &HttpContext,
    client: &OperationHttpClient,
    sensitive_route: &ClassRoute,
    query_rpc_pool: &QueryRpcPool,
) -> Result<(
    PreparedSponsoredCall,
    Option<Arc<PreparedExecutorOperation>>,
)> {
    let chain = effective_desktop_chain_config(request.chain_id, &request.effective_chain)?;
    if request.unwrap && !is_effective_wrapped_native_token(request.chain_id, request.token, &chain)
    {
        return Err(eyre!("selected token does not support unwrap-to-native"));
    }
    let amount = unshield_receiver_amount_for_fee_mode(request.amount, request.fee_mode)?;
    prepare_desktop_sponsored_calldata(
        request.chain_id,
        &request.effective_chain,
        request.view_session.as_ref(),
        request.session.as_ref(),
        request.vault_store.as_ref(),
        &request.spend_authorization,
        &request.payer,
        SponsoredPrivateIntent::Unshield {
            token: request.token,
            amount,
            recipient: request.recipient,
            unwrap: request.unwrap,
        },
        request.native_top_up.is_some(),
        request.verify_proof,
        request.gas_fee,
        request.incentive,
        &request.authorization_limit,
        request.executor_operation,
        request.progress_tx.as_ref(),
        http,
        client,
        sensitive_route,
        query_rpc_pool,
    )
    .await
}

pub async fn submit_prepared_desktop_sponsored_self_broadcast(
    request: DesktopPreparedSponsoredSelfBroadcastRequest,
    http: &HttpContext,
    client: &OperationHttpClient,
) -> Result<SponsoredSelfBroadcastSessionOutcome> {
    request
        .session
        .require_private_spend(&request.view_session)?;
    let (sensitive_route, query_rpc_pool) =
        sponsored_sensitive_route(request.chain_id, &request.effective_chain, http, client).await?;
    submit_prepared_sponsored_self_broadcast(
        request,
        None,
        http,
        client,
        sensitive_route,
        query_rpc_pool,
    )
    .await
}

impl WalletSession {
    /// Check both wallet roles before opening the sponsored route for a new action.
    fn admit_sponsored_spend(
        &self,
        vault: &vault::DesktopVaultStore,
        view: &Arc<vault::DesktopViewSession>,
        payer: &vault::PublicAccountMetadata,
        chain_id: u64,
        gateway_origin: Option<&str>,
        signer: Address,
    ) -> Result<()> {
        self.require_private_spend(view)?;
        validate_sponsored_payer(vault, view, payer, chain_id, gateway_origin, signer)?;
        Ok(())
    }
}

pub async fn submit_desktop_sponsored_send_self_broadcast(
    request: DesktopSponsoredSendSelfBroadcastRequest,
    http: &HttpContext,
    client: &OperationHttpClient,
) -> Result<DesktopSponsoredSelfBroadcastResult> {
    request.session.admit_sponsored_spend(
        &request.vault_store,
        &request.view_session,
        &request.payer,
        request.chain_id,
        request.gateway_origin.as_deref(),
        request.authorization_limit.signer,
    )?;
    let (sensitive_route, query_rpc_pool) =
        sponsored_sensitive_route(request.chain_id, &request.effective_chain, http, client).await?;
    let calldata_request = DesktopSponsoredSendCalldataRequest {
        chain_id: request.chain_id,
        effective_chain: request.effective_chain.clone(),
        view_session: Arc::clone(&request.view_session),
        session: Arc::clone(&request.session),
        vault_store: Arc::clone(&request.vault_store),
        spend_authorization: request.spend_authorization,
        payer: request.payer,
        token: request.token,
        amount: request.amount,
        recipient: request.recipient.clone(),
        verify_proof: request.verify_proof,
        gas_fee: request.gas_fee,
        incentive: request.incentive,
        authorization_limit: request.authorization_limit,
        executor_operation: request.executor_operation,
        progress_tx: request.progress_tx.clone(),
    };
    let (prepared, executor) = Box::pin(prepare_desktop_sponsored_send_calldata(
        &calldata_request,
        http,
        client,
        &sensitive_route,
        &query_rpc_pool,
    ))
    .await?;
    let gas_payer_authorization =
        hardware_gas_payer_authorization(calldata_request.spend_authorization);
    let activity = sponsored_activity(
        &request.vault_store,
        &request.view_session,
        &prepared,
        vault::ActivityKind::PrivateSend,
        request.token,
        request.amount,
        vault::ActivityCounterparty::Private(request.recipient.trim().to_owned()),
    )
    .with_gateway_origin(request.gateway_origin);
    let outcome = submit_prepared_sponsored_self_broadcast(
        DesktopPreparedSponsoredSelfBroadcastRequest {
            transaction_tracking: request.transaction_tracking,
            chain_id: request.chain_id,
            effective_chain: request.effective_chain,
            view_session: request.view_session,
            session: request.session,
            vault_store: request.vault_store,
            gas_payer_authorization,
            vault_password: request.vault_password,
            protected_software_seed_session: request.protected_software_seed_session,
            trezor_pin_matrix_provider: request.trezor_pin_matrix_provider,
            prepared: prepared.clone(),
            executor,
            progress_tx: request.progress_tx,
            command_rx: request.command_rx,
            event_tx: request.event_tx,
        },
        Some(&activity),
        http,
        client,
        sensitive_route,
        query_rpc_pool,
    )
    .await?;
    Ok(DesktopSponsoredSelfBroadcastResult { prepared, outcome })
}

/// The authorization that admits the outer signer after preparation: only a hardware wallet's
/// executor approval, which carries its reviewed payer. Any other one ends with preparation.
fn hardware_gas_payer_authorization(
    authorization: DesktopPrivateSpendAuthorization,
) -> Option<DesktopPrivateSpendAuthorization> {
    match authorization {
        hardware @ DesktopPrivateSpendAuthorization::HardwareExecutor(_) => Some(hardware),
        _ => None,
    }
}

/// A sponsored private action's journal entry. Gas is paid by the authorized signer, and the
/// builder payment is the fee.
fn sponsored_activity(
    vault_store: &vault::DesktopVaultStore,
    view_session: &Arc<vault::DesktopViewSession>,
    prepared: &PreparedSponsoredCall,
    kind: vault::ActivityKind,
    token: Address,
    amount: U256,
    counterparty: vault::ActivityCounterparty,
) -> ActivitySubmission {
    ActivitySubmission::private(
        vault_store,
        view_session,
        PrivateActivity {
            chain_id: prepared.chain_id,
            kind,
            token,
            amount,
            counterparty,
            fee: Some(vault::ActivityFee {
                asset: vault::ActivityAsset::Token(prepared.authorization.wrapped_native_token),
                amount: prepared.authorization.builder_payment,
            }),
            gas_payer: Some(prepared.authorization.signer),
            inputs: prepared
                .selected_inputs
                .iter()
                .map(|input| vault::ActivityInput {
                    tree: input.tree,
                    position: input.position,
                })
                .collect(),
        },
        false,
    )
}

pub async fn submit_desktop_sponsored_unshield_self_broadcast(
    request: DesktopSponsoredUnshieldSelfBroadcastRequest,
    http: &HttpContext,
    client: &OperationHttpClient,
) -> Result<DesktopSponsoredSelfBroadcastResult> {
    request.session.admit_sponsored_spend(
        &request.vault_store,
        &request.view_session,
        &request.payer,
        request.chain_id,
        request.gateway_origin.as_deref(),
        request.authorization_limit.signer,
    )?;
    let (sensitive_route, query_rpc_pool) =
        sponsored_sensitive_route(request.chain_id, &request.effective_chain, http, client).await?;
    let calldata_request = DesktopSponsoredUnshieldCalldataRequest {
        chain_id: request.chain_id,
        effective_chain: request.effective_chain.clone(),
        view_session: Arc::clone(&request.view_session),
        session: Arc::clone(&request.session),
        vault_store: Arc::clone(&request.vault_store),
        spend_authorization: request.spend_authorization,
        payer: request.payer,
        token: request.token,
        amount: request.amount,
        fee_mode: request.fee_mode,
        recipient: request.recipient,
        unwrap: request.unwrap,
        native_top_up: request.native_top_up,
        verify_proof: request.verify_proof,
        gas_fee: request.gas_fee,
        incentive: request.incentive,
        authorization_limit: request.authorization_limit,
        executor_operation: request.executor_operation,
        progress_tx: request.progress_tx.clone(),
    };
    let (prepared, executor) = Box::pin(prepare_desktop_sponsored_unshield_calldata(
        &calldata_request,
        http,
        client,
        &sensitive_route,
        &query_rpc_pool,
    ))
    .await?;
    let gas_payer_authorization =
        hardware_gas_payer_authorization(calldata_request.spend_authorization);
    let activity = sponsored_activity(
        &request.vault_store,
        &request.view_session,
        &prepared,
        vault::ActivityKind::Unshield,
        request.token,
        request.amount,
        vault::ActivityCounterparty::Evm(request.recipient),
    )
    .with_gateway_origin(request.gateway_origin);
    let outcome = submit_prepared_sponsored_self_broadcast(
        DesktopPreparedSponsoredSelfBroadcastRequest {
            transaction_tracking: request.transaction_tracking,
            chain_id: request.chain_id,
            effective_chain: request.effective_chain,
            view_session: request.view_session,
            session: request.session,
            vault_store: request.vault_store,
            gas_payer_authorization,
            vault_password: request.vault_password,
            protected_software_seed_session: request.protected_software_seed_session,
            trezor_pin_matrix_provider: request.trezor_pin_matrix_provider,
            prepared: prepared.clone(),
            executor,
            progress_tx: request.progress_tx,
            command_rx: request.command_rx,
            event_tx: request.event_tx,
        },
        Some(&activity),
        http,
        client,
        sensitive_route,
        query_rpc_pool,
    )
    .await?;
    Ok(DesktopSponsoredSelfBroadcastResult { prepared, outcome })
}
