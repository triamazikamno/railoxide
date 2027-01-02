use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use alloy::eips::BlockNumberOrTag;
use alloy::hex;
use alloy::network::{EthereumWallet, TransactionBuilder as _};
use alloy::primitives::{Address, Bytes, FixedBytes, U256, address, keccak256};
use alloy::providers::Provider;
use alloy::rpc::types::{FeeHistory, TransactionRequest};
use alloy::signers::k256::ecdsa::SigningKey;
use alloy::signers::local::PrivateKeySigner;
use alloy::uint;
pub use broadcaster_core::contracts::executor::AcrossPrivateDelivery;
use broadcaster_core::contracts::shield::derive_shield_private_key;
use broadcaster_core::crypto::railgun::{Address as RailgunAddress, AddressData};
use broadcaster_core::query_rpc_pool::{ProviderHandle, QueryRpcPool};
use broadcaster_core::transact::{
    BroadcasterRawParamsTransact, DEFAULT_TXID_VERSION, EncryptedTransactRequest,
    railgun_txid_leaf_hash,
};
use broadcaster_core::transact_response::DecryptedTransactResponse;
use broadcaster_monitor::FeeRow;
use eyre::{Report, Result, WrapErr, eyre};
use local_db::{
    DbConfig, DbStore, PendingOutputPoiContextRecord, PendingOutputPoiRole, WalletCacheKey,
    WalletMeta,
};
use merkletree::tree::MerkleForest;
pub use poi::SensitiveUrl;
use poi::poi::{PoiRpcClient, default_active_poi_list_keys};
pub use railgun_wallet::WalletUtxo;
use railgun_wallet::artifacts::ArtifactSource;
use railgun_wallet::prover::build_prover_cache_with_progress;
pub use railgun_wallet::prover::{
    ProverCacheBuildProgress, ProverCacheBuildReport, ProverCacheBuildStage,
};
pub use railgun_wallet::tx::SelectedInputIdentity;
use railgun_wallet::tx::{
    BroadcasterFeeOutput, BuildError, CompositeAdapter, CompositePrivateOutputRole,
    CompositePrivateOutputRoleKind, CompositeRelayAction, CompositeRelayActionToken,
    CompositeRelayActions, CompositeUnshieldLeg, CompositeUnshieldLegRole, CompositeUnshieldPlan,
    CompositeUnshieldRecipient, CompositeUnshieldRequest, MAX_BATCH_TRANSACTIONS,
    MixedPrivateActionPlan, MixedPrivateActionRebuildConstraint, MixedPrivateActionRequest,
    MixedPrivateOutputRole, MixedPrivatePlannedOutput, MixedPrivateSend, MixedPrivateSendRole,
    MixedPublicPlannedOutput, PoiMerkleProofSource, PreTransactionPoiGenerationRequest,
    PreTransactionPoiMap, SendPlan, SendRequest as RailgunSendRequest, TransactionPlanChunk,
    UnshieldPlan, UnshieldRequest as RailgunUnshieldRequest, generate_pre_transaction_pois,
    max_broadcaster_fee_token_spendable, max_send_spendable, max_unshield_spendable,
    send_selection_info, send_selection_info_with_broadcaster_fee_token,
    send_selection_info_with_separate_broadcaster_fee_seed, unshield_selection_info,
    unshield_selection_info_with_broadcaster_fee_token,
    unshield_selection_info_with_separate_broadcaster_fee_seed,
};
use railgun_wallet::{
    Note, PoiStatus, ProverService, TransactionBuilder, Utxo, UtxoCommitmentKind, UtxoPoiMetadata,
    UtxoSource, WasmModuleCacheKey,
};
use rand::seq::IndexedRandom;
use reqwest::Url;
use serde::Serialize;
use sync_service::types::WalletPpoiSubmissionStatus;
pub use sync_service::types::{
    WalletObservation, WalletPpoiWorkflowStatus, WalletReadiness, WalletReadinessError,
    WalletReadinessWaitError,
};
pub use sync_service::{
    AmountStatisticsStatus, ChainPublicSyncCacheReset, ChainPublicSyncCacheResetResult,
    GlobalPoiPolicy as PoiReadSource, HeldSiteLists, PersistedPublicSyncCacheKind,
    PersistedPublicSyncCacheResetError, PersistedPublicSyncCacheResetReport, PhishingHostsSnapshot,
    PoiArtifactCacheAttemptId, PoiArtifactCacheFailureKind, PoiArtifactCacheGraphProgress,
    PoiArtifactCacheListProgress, PoiArtifactCachePhase, PoiArtifactCacheProgress,
    PoiArtifactManifestSource, PoiArtifactSourceConfig, PoiProxyFallback, PublicScanSource,
    PublicSyncCachesResetReport, SiteListProvider, SiteListSource, SyncProgressStage,
    SyncProgressUnit, SyncProgressUpdate, WalletIndexedCatchUpSource, WalletIndexedCatchUpStatus,
    reset_persisted_public_sync_caches,
};
use sync_service::{
    ChainConfig, ChainKey, LocalPoiMerkleProofSource, PendingOutputPoiContextIntent,
    PoiArtifactCacheRetry as CorePoiArtifactCacheRetry, PublicDataPlaneHandle, SyncManager,
    SyncProgressSender, WalletConfig, WalletHandle, WalletPendingOverlay, WalletPendingSpent,
    WalletPendingSpentMarkOutcome, WalletViewState,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use waku_relay::msg::ContentTopic;
use zeroize::{Zeroize, Zeroizing};

pub use local_db::DbStore as WalletDbStore;
pub use waku_relay::client::Client as WakuDeliveryClient;

static ACTIVE_PROVER_CACHE_BUILDS: LazyLock<
    Mutex<HashMap<PathBuf, watch::Sender<Option<ProverCacheBuildProgress>>>>,
> = LazyLock::new(|| Mutex::new(HashMap::new()));

mod activity;
mod amount_privacy;
mod amounts;
mod anchors;
mod app_tables;
mod block_observer;
pub mod bridge;
pub mod cow;
pub mod dapp_request;
mod desktop;
pub mod device_auth;
mod display_name;
pub mod gateway;
mod governance;
mod governance_actions;
mod governance_documents;
mod governance_staking_actions;
mod governor_rewards;
pub mod hardware;
mod hardware_typed_data;
mod http;
mod native_topup;
mod poi_contexts;
mod protocol_fee;
mod public_wallet;
pub mod release_check;
mod rpc_broker;
mod signer;
mod site_lists;
mod sponsored_bundle;
mod sponsorship;
mod staking;
mod utxos;
pub mod walletconnect;

pub mod settings;
pub mod tron;
pub mod vault;

pub use activity::{
    ActivityConfirmation, ActivityStatus, ReceivedKind, ReceivedRow, StatusInputs, SwapRow,
    SwapRowRecipient, entry_status, has_unread_received, is_in_flight, owned_hashes, received_rows,
    resolve_counterparty, swap_rows, unconfirmed_private_payments,
};
#[cfg(debug_assertions)]
pub use amount_privacy::wallet_note_for_ui_fixture;
pub use amount_privacy::{
    CommonAmount, NetworkRoute, OwnDeposit, POOL_DEFAULT_MIN_COUNT, POOL_MIN_COUNT_FLOOR,
    PlannedUnshieldLines, PoolBlock, PoolCloseDeposit, PoolLine, PoolMark, PoolMode, PoolNotice,
    PoolOwnAmount, PoolShade, PoolShare, PoolSizeRange, PoolSummary, PoolToken, PoolTokenView,
    PoolTreeTile, PoolView, PoolViewInput, PrivacyFactor, PrivacyFactorKind, PrivacyLevel,
    ResolvedPlannedInput, ResolvedPlannedUnshield, SendHintInput, ShieldHintInput, ShieldHints,
    ShieldLines, StatisticsNotice, TreeDeposits, UnshieldHintInput, UnshieldHints, UnshieldLines,
    UnshieldSender, evaluate_pool_view, evaluate_send_hints, evaluate_shield_hints,
    evaluate_unshield_hints, own_shield_deposits, pool_deposit_edge_amount,
    pool_deposit_transactions, recipient_deposited, resolve_planned_unshields, shield_note_value,
};
pub use amounts::{
    is_wrapped_native_token, parse_railgun_recipient, parse_send_amount, parse_unshield_amount,
};
pub use anchors::{
    AnchorBlock, AnchorBlocked, AnchorObservation, AnchorReadFailure, BroadcasterFeePolicy,
    BroadcasterFeePolicyStatus, FreshAnchorParams, FreshPairAnchor, PairAnchorRate,
    QuoteDeviationError, TokenAnchorRateCache, TokenAnchorRefreshHandle,
    average_non_outlier_anchor_rates, check_quote_against_anchor, fixed_token_anchor_rate,
    known_token_anchor_sources, oracle_answer_to_anchor_rate, probe_native_usd_quote,
    read_fresh_pair_anchor, refresh_token_anchor_rates, spawn_token_anchor_refresh_worker,
};
pub use app_tables::{
    APP_SETTINGS_TABLE, AppSettingsDbExt, AppSettingsRecord, DESKTOP_WALLET_VAULT_TABLE,
    DesktopWalletVaultDbExt, DesktopWalletVaultRecord, WalletDeletionBatch, WalletDeletionReport,
};
pub use desktop::*;
pub use display_name::{is_bidi_control, sanitize_display_name};
pub use governance::{
    GOVERNANCE_SPONSOR_LOCKOUT_TIME_SECONDS, GovernanceAccountSnapshot, GovernanceCallError,
    GovernanceCapacity, GovernanceCapacityError, GovernanceContractRules,
    GovernanceContractSummary, GovernanceContractVersion, GovernanceGuardError,
    GovernanceLastSponsored, GovernanceMajorityResult, GovernanceOverview, GovernanceParticipation,
    GovernanceParticipationError, GovernanceParticipationRow, GovernanceProposal,
    GovernanceProposalAction, GovernanceProposalDeadlines, GovernanceProposalStage,
    GovernanceProposalStatus, GovernanceQuorumBasis, GovernanceTransactionCall,
    build_call_vote_call, build_nay_vote_call, build_sponsor_call, build_unsponsor_call,
    build_vote_call, build_yay_vote_call, calculate_governance_capacity,
    derive_governance_proposal_stage, derive_governance_proposal_status,
    fetch_governance_chain_time, fetch_governance_overview, fetch_governance_page,
    fetch_governance_participation, guard_call_vote, guard_nay_vote, guard_sponsor,
    guard_unsponsor, guard_yay_vote,
};
pub use governance_actions::{
    GovernanceActionContext, GovernanceActionError, GovernanceActionIntent, GovernanceActionReview,
    GovernanceContractKind, GovernancePreflight, GovernanceProgress, GovernanceProgressStatus,
    GovernanceProgressStep, GovernanceResolvedAction, GovernanceSubmissionRequest,
    GovernanceWorkflow, GovernanceWorkflowRequest, GovernanceWorkflowResult,
    estimate_governance_action, estimate_reward_claim_baseline, governance_estimate_request,
    simulate_governance_action, submit_governance_action_with_progress,
    submit_governance_workflow_with_progress, validate_governance_authorization,
    validate_governance_submission, validate_governance_workflow,
};
pub use governance_documents::{GovernanceDocument, resolve_governance_document};
pub use governance_staking_actions::{
    DelegationEvidence, DelegationImpact, DelegationPlan, GovernancePlanningError,
    PrincipalClaimPlan, RewardClaimConfirmedStep, RewardClaimPlan, RewardClaimProgress,
    RewardClaimStepPlan, StakeObservedState, StakePlan, UndelegateFirstPlan, UnlockIntent,
    UnlockPlan, configured_reward_token, confirm_reward_claim_batch_step,
    confirm_reward_claim_step, continue_stake_after_approval, continue_unlock_after_undelegation,
    delegation_evidence_fingerprint, next_reward_claim_batch_step, next_reward_claim_step,
    plan_active_reward_claim, plan_delegate, plan_principal_claim, plan_reward_claim,
    plan_reward_claim_batch, plan_stake, plan_undelegate, plan_unlock, principal_claim_fingerprint,
    rebuild_reward_claim_batch_continuation, rebuild_reward_claim_continuation,
    reward_batch_evidence_fingerprint, reward_batch_plan_fingerprint, reward_evidence_fingerprint,
    reward_plan_fingerprint, stake_position_fingerprint, validate_reward_token_order,
};
pub use governor_rewards::{
    GovernorRewardsIntervalMetadata, RewardBatchAuthorizationState, RewardBatchEvidence,
    RewardBatchIntervalAmount, RewardBatchIntervalSubtotal, RewardClaimStep, RewardEvidence,
    RewardEvidenceResult, RewardIntervalAmount, RewardIntervalSubtotal, decode_claimed_flag,
    fetch_interval_metadata, fetch_latest_block_gas_limit, fetch_reward_batch_authorization_state,
    fetch_reward_batch_claimed_intervals, fetch_reward_batch_evidence,
    fetch_reward_batch_interval_amounts, fetch_reward_evidence, fetch_reward_evidence_multi,
    fetch_reward_interval_amounts, plan_reward_claim_batch_steps, plan_reward_claim_steps,
    reward_batch_authorization_state_match, reward_batch_claimed_intervals_match,
    reward_batch_positive_split_boundary, reward_evidence, reward_positive_split_boundary,
    validate_reward_batch_authorization_state, validate_reward_batch_claimed_intervals,
};
pub use http::{
    HttpContext, OperationHttpClient, OperationHttpClientSlot, OperationNetworkIsolation,
    TorBridgeActivitySnapshot, TorRuntimeHealth, WalletNetworkConfig, WalletNetworkHealth,
    WalletNetworkHealthCause, WalletNetworkHealthState, WalletNetworkMode, WalletNetworkProgress,
    WalletNetworkProgressStage, WalletTorClient, WalletTorClientProvider, build_http_client,
    build_wallet_network_context, build_wallet_network_context_with_progress,
    request_tor_state_reset, resolve_wallet_network_mode,
};
pub use native_topup::{
    DesktopNativeTopUpPlan, DesktopNativeTopUpRequest, NATIVE_TOP_UP_ARBITRUM_AMOUNT,
    NATIVE_TOP_UP_BASE_AMOUNT, NATIVE_TOP_UP_BSC_AMOUNT, NATIVE_TOP_UP_ETHEREUM_AMOUNT,
    NATIVE_TOP_UP_POLYGON_AMOUNT, NativeTopUpPolicy, native_top_up_policy_for_chain,
    native_top_up_primary_recipient_amount_for_fee_mode,
    native_top_up_required_wrapped_native_amount,
    native_top_up_required_wrapped_native_amount_for_fee_mode, native_top_up_wrapped_native_amount,
    sponsored_unshield_additional_wrapped_native_spend, unshield_recipient_amount_for_fee_mode,
};
pub(crate) use native_topup::{
    native_top_up_net_after_protocol_fee, native_top_up_wrapped_native_amount_for_net,
};
pub(crate) use protocol_fee::{FEE_BASIS_POINTS_DENOMINATOR, railgun_protocol_fee_amount};
pub use protocol_fee::{
    RAILGUN_PROTOCOL_FEE_BPS, format_protocol_fee_percentage, read_shield_fee_bps,
    read_unshield_fee_bps,
};
pub use public_wallet::{
    DappRpcReadClient, EvmFeeModel, HardwareTrezorPinMatrixProvider, NativeShieldContracts,
    NativeShieldPayer, NativeShieldPreparation, NativeShieldRoute, NativeShieldUnavailable,
    NativeShieldUndelivered, PUBLIC_NATIVE_UNWRAP_GAS_UNITS, PublicAccountBalance,
    PublicAccountRefresh, PublicActionAttemptInfo, PublicActionCommand, PublicActionCommandKind,
    PublicActionCommandReceiver, PublicActionCommandSender, PublicActionFeeProjection,
    PublicActionFeeSource, PublicActionGasFeeMode, PublicActionGasFeeQuote,
    PublicActionGasFeeQuoteBundle, PublicActionGasFeeSelection, PublicActionKind,
    PublicActionProgressStatus, PublicActionProgressStep, PublicActionProgressUpdate,
    PublicActionResolvedGasFee, PublicActionSessionEvent, PublicActionSessionEventSender,
    PublicActionStepFeePolicy, PublicAdvancedTransactionAuthorization,
    PublicAdvancedTransactionEstimate, PublicAdvancedTransactionEstimateRequest,
    PublicAdvancedTransactionSimulationError, PublicAssetId, PublicBalanceAmount,
    PublicBalanceAsset, PublicBalanceCache, PublicBalanceEntry, PublicBalanceRefreshCompletion,
    PublicBalanceRefreshCoordinator, PublicBalanceRefreshTicket, PublicBalanceScope,
    PublicBalanceSnapshot, PublicSendRequest, PublicSendResult, PublicShieldApprovalMode,
    PublicShieldRequest, PublicShieldTransactionProfile, PublicTransactionIntent,
    PublicTransactionLookup, PublicTransactionTracker, PublicTransactionTrackingContext,
    ShieldSendOutput, TxReceiptOutput, WalletConnectHardwareTypedDataCapabilityRequest,
    WalletConnectHardwareTypedDataCapabilityResult,
    WalletConnectHardwareTypedDataHashFallbackConfirmationRequired,
    WalletConnectPersonalSignRequest, WalletConnectReviewedFee, WalletConnectReviewedTransaction,
    WalletConnectSendTransactionRequest, WalletConnectSendTransactionResult,
    WalletConnectTypedDataSignRequest, estimate_public_action_gas_cost,
    estimate_public_action_gas_cost_with_profile,
    estimate_public_action_gas_cost_with_profile_and_ceiling, estimate_public_advanced_transaction,
    estimate_public_advanced_transaction_with_fee, estimate_public_native_action_gas_reserve,
    estimate_public_native_action_gas_reserve_with_profile,
    estimate_public_native_action_gas_reserve_with_profile_and_ceiling,
    is_walletconnect_hardware_typed_data_hash_fallback_confirmation_required,
    prepare_native_shield, prepare_native_shield_max, project_public_action_fee,
    public_action_maximum_gas_cost_is_significant, public_action_replacement_bumped_fee,
    public_action_reviewed_gas_limits, public_balance_assets_for_chain,
    public_balance_assets_for_chain_with_registry, public_balance_refresh_interval_secs,
    public_native_action_gas_reserve, public_native_action_gas_units,
    public_native_action_gas_units_from_walletconnect_intent, public_shield_protocol_fee_amount,
    public_shield_recipient, public_walletconnect_operation_gas_limit, quote_public_action_gas_fee,
    quote_public_action_gas_fee_bundle_with_profile, quote_public_action_gas_fee_with_profile,
    quote_public_action_gas_fee_with_reads, refresh_public_balances,
    refresh_public_balances_at_least, resolve_public_action_gas_fee, resolve_public_ens_recipient,
    sanitize_walletconnect_transaction_request, select_native_shield_route,
    simulate_dapp_transaction, simulate_public_advanced_transaction_with_fee,
    stealth_native_shield_contracts, submit_public_send, submit_public_send_with_progress,
    submit_public_shield, submit_public_shield_with_progress,
    submit_walletconnect_send_transaction, validate_walletconnect_reviewed_transaction,
    walletconnect_hardware_typed_data_hash_fallback_confirmation_session,
    walletconnect_probe_hardware_typed_data_signing_mode, walletconnect_sign_personal_message,
    walletconnect_sign_typed_data, walletconnect_sign_typed_data_v4,
    walletconnect_transaction_payload_fingerprint,
};
use public_wallet::{VaultedPublicSigner, admitted_public_signer};
pub use rpc_broker::{
    ClassRoute, FailureClass, RpcBroker, RpcBrokerError, RpcBrokerSpawnError, RpcChainRoute,
    RpcClassUnavailable, RpcEndpointRoles, RpcIdentityWarmup, RpcOrigin, RpcOriginError, RpcRead,
    RpcReadValidationError, RpcRemoteError, RpcResult, RpcRevert, RpcRoute, RpcSubmission,
    RpcTrafficClass, RpcTransport, WalletRpcOrigin,
};
pub use site_lists::site_list_provider_names;
pub use sponsored_bundle::*;
pub use sponsorship::*;
pub use staking::{
    AccountSnapshot, AccountStakeResult, DEFAULT_MULTICALL_CHUNK_SIZE, DeploymentValidationError,
    MulticallChunkSize, StakePosition, StakeState, StakingDeploymentValidationError,
    StakingGlobalMetrics, chunk_indices, classify_stake_state, decode_stake_position,
    fetch_account_snapshots, fetch_account_stakes, fetch_governance_token_balance_allowance,
    fetch_staking_global_metrics, reward_staking_interval, snapshot_hint, validate_deployment,
    validate_deployment_relationships, validate_governance_deployment,
};
pub use utxos::{
    ActivityUtxoClassification, BlockedShieldRescueInfo, ListUtxosOutput, TokenTotal, UtxoOutput,
    UtxoPpoiState, max_broadcaster_fee_token_amount_from_outputs, max_send_amount_from_outputs,
    max_unshield_amount_from_outputs,
};
use utxos::{
    apply_pending_overlay_to_outputs, chain_pending_spent_keys,
    poi_verified_unspent_utxos_from_records,
};
pub use walletconnect::{
    WALLETCONNECT_DEFAULT_PROJECT_ID, WALLETCONNECT_EIP155_NAMESPACE,
    WALLETCONNECT_IRN_RELAY_PROTOCOL, WALLETCONNECT_RELAY_RPC_URL,
    WALLETCONNECT_REQUIRED_PAIRING_METHOD, WC_SESSION_PROPOSE, WC_SESSION_PROPOSE_RESPONSE_TAG,
    WC_SESSION_SETTLE, WC_SESSION_SETTLE_REQUEST_TAG, WalletConnectApprovalMessages,
    WalletConnectDecodedCallKind, WalletConnectDecodedTransaction, WalletConnectDisconnectPlan,
    WalletConnectEnvelope, WalletConnectError, WalletConnectEvmTransaction,
    WalletConnectJsonRpcRequest, WalletConnectJsonRpcResponse,
    WalletConnectLifecycleRequestOutcome, WalletConnectNamespaceAccountSupport,
    WalletConnectNamespaceNegotiation, WalletConnectNamespaceProposal, WalletConnectPairingStart,
    WalletConnectPairingUri, WalletConnectParsedRequest, WalletConnectPendingRequest,
    WalletConnectPendingRequestQueue, WalletConnectProposalRejectionReason,
    WalletConnectProposalSummary, WalletConnectRelayClient, WalletConnectRelayClientAuth,
    WalletConnectRelayConfig, WalletConnectRelayLifecycle, WalletConnectRelayRpc,
    WalletConnectRelaySocket, WalletConnectRelayStep, WalletConnectRelaySubscriptionPayload,
    WalletConnectRequestErrorKind, WalletConnectRequestValidation, WalletConnectSessionApproval,
    WalletConnectSessionProposal, WalletConnectSessionRequest, WalletConnectSupportedEvent,
    WalletConnectSupportedMethod, WalletConnectTerminalLifecycleEnd,
    WalletConnectTransactionRequest, WalletConnectUnsupportedNamespaceItem,
    approve_walletconnect_session, approve_walletconnect_session_with_account_support,
    build_walletconnect_disconnect_plan, build_walletconnect_jsonrpc_error,
    build_walletconnect_session_event, decode_walletconnect_message,
    decode_walletconnect_session_proposal, derive_walletconnect_session_sym_key,
    derive_walletconnect_session_topic, encode_walletconnect_message,
    generate_walletconnect_key_pair, handle_walletconnect_lifecycle_request,
    hash_walletconnect_key, negotiate_walletconnect_namespaces,
    negotiate_walletconnect_namespaces_with_account_support, parse_walletconnect_session_request,
    reject_walletconnect_session_proposal, start_walletconnect_pairing,
    validate_walletconnect_session_request,
    validate_walletconnect_session_request_with_account_support,
};

#[cfg(test)]
mod tests;
