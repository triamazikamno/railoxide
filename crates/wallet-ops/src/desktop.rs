use super::*;

mod activity_journal;
mod blocked_shield_rescue;
mod chain_rpc;
mod executor_discovery;
mod executor_observation;
pub(crate) mod executors;
mod fee_mode;
mod generation_progress;
mod local_cache;
mod native_balance;
mod private_plan;
mod private_tx;
mod prover_cache;
mod public_broadcaster;
mod public_broadcaster_node;
mod public_broadcaster_submit;
mod requests;
mod self_broadcast;
mod sessions;
mod sync_helpers;

pub async fn initialize_created_wallet_chain_metadata_for_session(
    view_session: Arc<vault::DesktopViewSession>,
    effective_chains: settings::EffectiveChainRegistry,
    db: Arc<DbStore>,
    http: HttpContext,
    skip_chain_id: Option<u64>,
    init_policy: CreatedWalletChainInitPolicy,
) {
    let report = initialize_new_wallet_chain_metadata_for_session(
        view_session,
        effective_chains,
        db,
        http,
        skip_chain_id,
        init_policy,
    )
    .await;
    tracing::info!(
        initialized = report.initialized,
        skipped_disabled = report.skipped_disabled,
        skipped_unavailable = report.skipped_unavailable,
        skipped_selected = report.skipped_selected,
        skipped_existing = report.skipped_existing,
        failed = report.failed,
        "new wallet chain metadata initialization complete"
    );
}

pub(crate) use activity_journal::{
    ActivitySubmission, PrivateActivity, PublicActivity, activity_inputs, is_swap_step,
    observe_activity_inclusion, observe_activity_rollback,
};
pub use activity_journal::{running_activity_entries, subscribe_activity_journal_failures};
pub use blocked_shield_rescue::*;
pub use chain_rpc::start_rpc_identity_warmup;
pub(crate) use chain_rpc::*;
pub use executor_discovery::*;
pub use executors::*;
pub use fee_mode::*;
pub use generation_progress::*;
pub use local_cache::*;
pub use native_balance::{check_native_balance, check_native_balance_on};
pub use private_plan::*;
pub use private_tx::*;
pub use prover_cache::*;
#[cfg(test)]
pub(crate) use public_broadcaster::random_eligible_public_broadcasters;
pub use public_broadcaster::*;
pub use public_broadcaster_node::{
    PublicBroadcasterWaku, SUBMISSION_ROUTE_RECOVERY_LIMIT, SubmissionNodeScope,
};
#[cfg(test)]
pub(crate) use public_broadcaster_node::{
    SubmissionNode, SubmissionNodeSpec, SubmissionRouteHealth,
};
pub(crate) use public_broadcaster_submit::*;
pub use requests::*;
pub use self_broadcast::SelfBroadcastResolvedGasFee;
pub(crate) use self_broadcast::*;
pub use self_broadcast::{
    DesktopSelfBroadcastResult, DesktopSponsoredSelfBroadcastResult, Finalization,
    SelfBroadcastExecution, SelfBroadcastReceipt, SelfBroadcastTxOutcome,
    SponsoredSelfBroadcastCommand, SponsoredSelfBroadcastCommandSender,
    SponsoredSelfBroadcastSessionOutcome, SponsoredSelfBroadcastSessionRequest,
    SponsoredSelfBroadcastStopReason, sponsored_self_broadcast_head_poll_interval,
};
pub use sessions::*;
pub use sync_helpers::fetch_current_safe_head;
pub(crate) use sync_helpers::*;
