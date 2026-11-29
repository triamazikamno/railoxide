use std::sync::Arc;

use alloy::primitives::TxKind;
use alloy::rpc::types::TransactionRequest;
use eyre::{Result, WrapErr, eyre};

use super::runtime::verified_public_chain_runtime_config;
use super::signer::{
    VaultedPublicSigner, admitted_public_signer_authorized, vaulted_public_signer,
};
use super::submission::{
    emit_public_action_event, emit_refreshed_public_action_hardware_session,
    public_action_preflight_from_rpc_pool_with_reads, sanitize_walletconnect_transaction_request,
    submit_public_action_attempt, validate_walletconnect_reviewed_transaction,
};
use super::types::{
    PublicActionGasLimitStrategy, PublicActionProgressStep, PublicActionSessionEvent,
    PublicAssetId, PublicShieldTransactionProfile, WalletConnectHardwareTypedDataCapabilityRequest,
    WalletConnectHardwareTypedDataCapabilityResult,
    WalletConnectHardwareTypedDataHashFallbackConfirmationRequired,
    WalletConnectPersonalSignRequest, WalletConnectSendTransactionRequest,
    WalletConnectSendTransactionResult, WalletConnectTypedDataSignRequest,
    is_walletconnect_hardware_typed_data_hash_fallback_confirmation_required,
};
use crate::desktop::{ActivitySubmission, PublicActivity};
use crate::hardware::HardwareTypedDataSigningMode;
use crate::hardware_typed_data::HardwareEip712Model;
use crate::vault::{
    ActivityAsset, ActivityCounterparty, ActivityDirection, ActivityKind, ActivityLeg,
    ActivitySource, DesktopVaultStore, DesktopViewSession,
};
use crate::walletconnect::{
    WalletConnectDecodedCallKind, WalletConnectDecodedTransaction, WalletConnectSupportedMethod,
};
use crate::{HttpContext, OperationHttpClient, report_chain_string};

/// A stealth-account signer's admission reads go over `client`.
pub async fn walletconnect_sign_personal_message(
    request: WalletConnectPersonalSignRequest,
    client: &OperationHttpClient,
) -> Result<String> {
    if let Some(control) = request.request_control.as_ref() {
        control.ensure_current()?;
    }
    let signer = admitted_public_signer_authorized(
        &request.vault_store,
        &request.view_session,
        request.authorization.as_ref(),
        &request.public_account_uuid,
        request.trezor_app_passphrase,
        request.trezor_pin_matrix_provider,
        request.executor_owner.as_ref(),
        request.chain_id,
        client,
    )
    .await?
    .with_request_control(request.request_control.clone());
    signer
        .while_active(async {
            let event_tx = request.event_tx.as_ref();
            let requires_device_approval = signer.requires_device_approval();
            if requires_device_approval {
                emit_public_action_event(
                    event_tx,
                    PublicActionSessionEvent::HardwareApprovalStarted,
                );
            }
            if let Some(control) = request.request_control.as_ref() {
                control.ensure_current()?;
            }
            let signature = match signer.sign_personal_message(&request.message).await {
                Ok(signature) => {
                    emit_refreshed_public_action_hardware_session(event_tx, &signer);
                    if requires_device_approval {
                        emit_public_action_event(
                            event_tx,
                            PublicActionSessionEvent::HardwareApprovalCompleted,
                        );
                    }
                    signature
                }
                Err(error) => {
                    if requires_device_approval {
                        let message = report_chain_string(&error);
                        emit_public_action_event(
                            event_tx,
                            PublicActionSessionEvent::HardwareApprovalFailed { message },
                        );
                    }
                    return Err(error).wrap_err("WalletConnect personal_sign");
                }
            };
            if let Some(control) = request.request_control.as_ref() {
                control.ensure_current()?;
            }
            Ok(alloy::hex::encode_prefixed(signature.as_bytes()))
        })
        .await
}

/// A stealth-account signer's admission reads go over `client`.
pub async fn walletconnect_sign_typed_data(
    request: WalletConnectTypedDataSignRequest,
    method: WalletConnectSupportedMethod,
    client: &OperationHttpClient,
) -> Result<String> {
    let operation = match method {
        WalletConnectSupportedMethod::EthSignTypedData
        | WalletConnectSupportedMethod::EthSignTypedDataV4 => method.as_str(),
        _ => {
            return Err(eyre!(
                "WalletConnect {} is not a typed-data signing method",
                method.as_str()
            ));
        }
    };
    if let Some(control) = request.request_control.as_ref() {
        control.ensure_current()?;
    }
    let signer = admitted_public_signer_authorized(
        &request.vault_store,
        &request.view_session,
        request.authorization.as_ref(),
        &request.public_account_uuid,
        request.trezor_app_passphrase,
        request.trezor_pin_matrix_provider,
        request.executor_owner.as_ref(),
        request.chain_id,
        client,
    )
    .await
    .wrap_err_with(|| format!("WalletConnect {operation}"))?
    .with_request_control(request.request_control.clone());
    signer
        .while_active(async {
            let typed_data =
                HardwareEip712Model::from_walletconnect_typed_data_json(request.typed_data)
                    .wrap_err("WalletConnect typed-data payload")
                    .wrap_err_with(|| format!("WalletConnect {operation}"))?;
            ensure_not_executor_own_domain(&signer, &typed_data)
                .wrap_err_with(|| format!("WalletConnect {operation}"))?;
            let event_tx = request.event_tx.as_ref();
            let requires_device_approval = signer.requires_device_approval();
            let hardware_typed_data_mode = signer
                .typed_data_signing_mode()
                .await
                .wrap_err_with(|| format!("WalletConnect {operation}"))?;
            if let Some(control) = request.request_control.as_ref() {
                control.ensure_current()?;
            }
            if let Some(mode) = hardware_typed_data_mode {
                if !mode.is_supported() {
                    return Err(crate::walletconnect::WalletConnectError::UnsupportedMethod(
                        method.as_str().to_owned(),
                    ))
                    .wrap_err_with(|| format!("WalletConnect {operation}"));
                }
                if mode.requires_hash_fallback_warning() && !request.hash_fallback_confirmed {
                    return Err(
                        WalletConnectHardwareTypedDataHashFallbackConfirmationRequired::new(
                            signer
                                .refreshed_hardware_session()
                                .wrap_err_with(|| format!("WalletConnect {operation}"))?,
                        ),
                    )
                    .wrap_err_with(|| format!("WalletConnect {operation}"));
                }
            }
            if requires_device_approval {
                emit_public_action_event(
                    event_tx,
                    PublicActionSessionEvent::HardwareApprovalStarted,
                );
            }
            if let Some(control) = request.request_control.as_ref() {
                control.ensure_current()?;
            }
            let signature =
                match signer
                    .sign_typed_data_v4(
                        &typed_data,
                        hardware_typed_data_mode,
                        request.hash_fallback_confirmed,
                    )
                    .await
                {
                    Ok(signature) => {
                        emit_refreshed_public_action_hardware_session(event_tx, &signer);
                        if requires_device_approval {
                            emit_public_action_event(
                                event_tx,
                                PublicActionSessionEvent::HardwareApprovalCompleted,
                            );
                        }
                        signature
                    }
                    Err(error) => {
                        let error = error.wrap_err(format!("WalletConnect {operation}"));
                        let confirmation_required =
                is_walletconnect_hardware_typed_data_hash_fallback_confirmation_required(&error);
                        if confirmation_required {
                            emit_refreshed_public_action_hardware_session(event_tx, &signer);
                        } else if requires_device_approval {
                            let message = report_chain_string(&error);
                            emit_public_action_event(
                                event_tx,
                                PublicActionSessionEvent::HardwareApprovalFailed { message },
                            );
                        }
                        return Err(error);
                    }
                };
            if let Some(control) = request.request_control.as_ref() {
                control.ensure_current()?;
            }
            Ok(alloy::hex::encode_prefixed(signature.as_bytes()))
        })
        .await
}

/// A stealth account's own domain is its `RelayAdapt7702` delegate's: a signature there
/// authorizes arbitrary calls from the account, which only the wallet itself may sign.
fn ensure_not_executor_own_domain(
    signer: &VaultedPublicSigner,
    typed_data: &HardwareEip712Model,
) -> Result<()> {
    if matches!(signer, VaultedPublicSigner::Executor(..))
        && typed_data.typed_data().domain.verifying_contract == Some(signer.address())
    {
        return Err(eyre!(
            "refused a typed-data signature that would let anyone move all funds out of this Stealth account"
        ));
    }
    Ok(())
}

/// A stealth account's call to itself runs its `RelayAdapt7702` delegate's self-only helpers,
/// which move whole balances without an amount the review could show. An empty call only
/// reaches the delegate's no-op `receive()`.
fn ensure_not_executor_self_call(
    signer: &VaultedPublicSigner,
    tx_req: &TransactionRequest,
) -> Result<()> {
    if !matches!(signer, VaultedPublicSigner::Executor(..)) {
        return Ok(());
    }
    if tx_req.to == Some(TxKind::Call(signer.address()))
        && tx_req.input.input().is_some_and(|input| !input.is_empty())
    {
        return Err(eyre!(
            "refused a transaction that would let the dapp move all funds out of this Stealth account"
        ));
    }
    Ok(())
}

pub async fn walletconnect_sign_typed_data_v4(
    request: WalletConnectTypedDataSignRequest,
    client: &OperationHttpClient,
) -> Result<String> {
    walletconnect_sign_typed_data(
        request,
        WalletConnectSupportedMethod::EthSignTypedDataV4,
        client,
    )
    .await
}

pub async fn walletconnect_probe_hardware_typed_data_signing_mode(
    request: WalletConnectHardwareTypedDataCapabilityRequest,
) -> Result<WalletConnectHardwareTypedDataCapabilityResult> {
    let signer = vaulted_public_signer(
        &request.vault_store,
        &request.view_session,
        None,
        &request.public_account_uuid,
        None,
        request.trezor_app_passphrase,
        request.trezor_pin_matrix_provider,
    )?;
    let VaultedPublicSigner::Hardware(signer) = &signer else {
        return Ok(WalletConnectHardwareTypedDataCapabilityResult {
            mode: HardwareTypedDataSigningMode::Unsupported,
            refreshed_hardware_session: None,
        });
    };
    let mode = signer
        .typed_data_signing_mode()
        .await
        .wrap_err("probe hardware typed-data capability")?;
    Ok(WalletConnectHardwareTypedDataCapabilityResult {
        mode,
        refreshed_hardware_session: Some(signer.hardware_session()?),
    })
}

pub async fn submit_walletconnect_send_transaction(
    request: WalletConnectSendTransactionRequest,
    http: &HttpContext,
    client: &OperationHttpClient,
) -> Result<WalletConnectSendTransactionResult> {
    if let Some(control) = request.request_control.as_ref() {
        control.ensure_current()?;
    }
    let chain = verified_public_chain_runtime_config(
        request.chain_id,
        &request.effective_chain,
        http,
        request.rpc_reads.as_ref(),
    )
    .await?;
    let pools = super::submission::public_action_pools(&chain.rpc_route, http, client)?;
    let signer = admitted_public_signer_authorized(
        &request.vault_store,
        &request.view_session,
        request.authorization.as_ref(),
        &request.public_account_uuid,
        request.trezor_app_passphrase,
        request.trezor_pin_matrix_provider,
        request.executor_owner.as_ref(),
        request.chain_id,
        client,
    )
    .await?
    .with_request_control(request.request_control.clone());
    signer
        .while_active(async {
            let from_address = signer.address();
            let tx_req = sanitize_walletconnect_transaction_request(
                request.tx_req,
                request.chain_id,
                from_address,
            );
            ensure_not_executor_self_call(&signer, &tx_req)
                .wrap_err("WalletConnect eth_sendTransaction")?;
            let activity = walletconnect_activity(
                &request.vault_store,
                &request.view_session,
                &request.public_account_uuid,
                request.chain_id,
                &request.dapp_name,
                &tx_req,
                request.decoded_transaction.as_ref(),
            );
            let operation_gas_limit =
                request
                    .decoded_transaction
                    .as_ref()
                    .and_then(|transaction| {
                        super::gas::public_walletconnect_operation_gas_limit(
                            &transaction.kind,
                            chain.gas.gas_limit_buffer,
                        )
                    });
            let gas_fee = request.reviewed_fee.map_or(request.gas_fee, |fee| {
                super::types::PublicActionGasFeeSelection::Custom {
                    max_fee_per_gas: fee.max_fee_per_gas,
                    max_priority_fee_per_gas: fee.max_priority_fee_per_gas,
                }
            });
            let reviewed_gas_limit = if operation_gas_limit.is_none() {
                match request.reviewed_transaction {
                    Some(reviewed) => {
                        validate_walletconnect_reviewed_transaction(
                            request.chain_id,
                            from_address,
                            &tx_req,
                            reviewed.payload_fingerprint,
                            reviewed.gas_limit,
                        )?;
                        Some(reviewed.gas_limit)
                    }
                    None => None,
                }
            } else {
                None
            };
            let preflight = public_action_preflight_from_rpc_pool_with_reads(
                &pools.observe,
                http,
                &pools.route,
                request.chain_id,
                from_address,
                tx_req,
                gas_fee,
                &chain.gas,
                PublicShieldTransactionProfile::Railoxide,
                PublicAssetId::Native,
                PublicActionGasLimitStrategy::ChainBuffer,
                reviewed_gas_limit,
                None,
                operation_gas_limit,
                None,
                false,
                request.rpc_reads.as_ref(),
                None,
            )
            .await
            .map_err(super::submission::PublicActionPreflightError::into_report)
            .wrap_err("WalletConnect eth_sendTransaction preflight")?;
            if let Some(control) = request.request_control.as_ref() {
                control.ensure_current()?;
            }
            let mut observation = match request.transaction_tracking.as_ref() {
                Some(context) => {
                    let observer = crate::block_observer::BlockObserver::establish(
                        pools.observe.clone(),
                        chain.finality_depth,
                        http.rpc_broker(),
                        &pools.route,
                    )
                    .await?;
                    Some(context.admit_observer(observer)?)
                }
                None => None,
            };
            if let Some(guard) = observation.as_ref() {
                guard.ensure_open()?;
            }
            let mut handed_off = false;
            emit_public_action_event(
                request.event_tx.as_ref(),
                PublicActionSessionEvent::AttemptHandoff {
                    step: PublicActionProgressStep::Send,
                },
            );
            if let Some(control) = request.request_control.as_ref() {
                control.ensure_current()?;
            }
            let attempt = submit_public_action_attempt(
                PublicActionProgressStep::Send,
                preflight,
                &pools.submit,
                http.network_mode(),
                &signer,
                "WalletConnect eth_sendTransaction",
                request.event_tx.as_ref(),
                request.expiry_timestamp,
                request.request_control.is_none(),
                &mut |attempt, _| {
                    if let Some(guard) = observation.as_mut() {
                        guard.ensure_open()?;
                    }
                    if let Some(control) = request.request_control.as_ref() {
                        control.before_broadcast()?;
                    }
                    activity.add_attempt(attempt.tx_hash);
                    if let Some(guard) = observation.as_mut() {
                        guard.observer_mut().register(attempt.tx_hash, 0);
                    }
                    handed_off = true;
                    Ok(())
                },
            )
            .await;
            if handed_off && let Some(guard) = observation {
                guard.handoff()?;
            }
            let attempt = attempt.map_err(|error| {
                if request.request_control.is_some() {
                    error.into_report()
                } else {
                    eyre!(error.message())
                }
            })?;

            Ok(WalletConnectSendTransactionResult {
                tx_hash: attempt.info.tx_hash,
            })
        })
        .await
}

/// The journal entry of a transaction `dapp` requested, by its decoded call: a token or native
/// transfer is a public send to its recipient, anything else a contract call on its target.
pub(crate) fn walletconnect_activity(
    vault_store: &DesktopVaultStore,
    view_session: &Arc<DesktopViewSession>,
    account_uuid: &str,
    chain_id: u64,
    dapp: &str,
    tx_req: &TransactionRequest,
    decoded: Option<&WalletConnectDecodedTransaction>,
) -> ActivitySubmission {
    let out = |asset, amount| ActivityLeg {
        asset,
        amount,
        direction: ActivityDirection::Out,
    };
    let target = decoded.map_or_else(
        || tx_req.to.and_then(|to| to.to().copied()),
        |decoded| decoded.target,
    );
    let value = decoded.map_or_else(
        || tx_req.value.unwrap_or_default(),
        |decoded| decoded.native_value,
    );
    let native = (!value.is_zero()).then(|| out(ActivityAsset::Native, value));
    let (kind, legs, counterparty) = match (decoded.map(|decoded| &decoded.kind), target) {
        (Some(WalletConnectDecodedCallKind::Erc20Transfer { recipient, amount }), Some(token)) => (
            ActivityKind::PublicSend,
            vec![out(ActivityAsset::Token(token), *amount)],
            Some(*recipient),
        ),
        (Some(WalletConnectDecodedCallKind::NativeTransfer), _) => (
            ActivityKind::PublicSend,
            native.into_iter().collect(),
            target,
        ),
        _ => (
            ActivityKind::ContractCall,
            native.into_iter().collect(),
            target,
        ),
    };
    let activity = PublicActivity {
        account_uuid: account_uuid.to_owned(),
        chain_id,
        kind,
        legs,
        counterparty: counterparty.map(ActivityCounterparty::Evm),
    };
    ActivitySubmission::public(vault_store, view_session, activity).with_source(
        ActivitySource::WalletConnect {
            dapp: dapp.to_owned(),
        },
    )
}
