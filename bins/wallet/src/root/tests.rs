use super::chain_load::{SyncStatusContext, SyncStatusLabels, sync_status_labels};
use super::private_action::{
    NativeTopUpUnavailable, enabled_native_top_up_plan, native_top_up_refresh_invalidates_estimate,
    native_top_up_unavailable, unshield_native_top_up_state_from_inputs,
};
use super::private_assets::{
    build_send_asset, build_unshield_asset, format_private_asset_rows_from_snapshot,
    private_pending_summary, private_pending_summary_detail, private_pending_summary_title,
    private_pending_summary_with_workflow, private_send_action_tooltip,
    private_unshield_action_tooltip, should_show_pending_amount, should_show_pending_poi_amount,
    total_private_balance_usd_amount,
};
use super::private_broadcaster::{
    PrivateBroadcasterProgressStepState, PrivateSubmissionProgressFlow, SelfBroadcastGasRetryKind,
    private_broadcaster_closed_active_progress, private_broadcaster_closed_active_stage,
    private_broadcaster_progress_is_successful, private_submission_discard_attempt_available,
    self_broadcast_composite_output_rows, self_broadcast_step_retry_kind,
};
use super::public_action::{
    ProgressDialogCloseBehavior, PublicActionProgressLifecycle, progress_dialog_close_behavior,
    public_action_asset_label, public_action_closed_status_step, public_action_max_label,
    public_action_progress_handoff_lifecycle, public_action_progress_is_successful,
};
use super::public_broadcaster_cost::public_broadcaster_cost_status;
use super::shell::balance_sync_issue_detail;
use super::utxo::{
    ppoi_row_state_detail_with_submission, ppoi_workflow_status_detail, ppoi_workflow_status_title,
    should_show_ppoi_submission_age,
};
use super::*;

pub(super) mod activity;
mod address_book;
mod amounts_and_balances;
mod broadcaster_picker;
mod broadcasters;
mod chain_loading;
mod gateway_private_view;
mod helpers;
mod key_export;
mod locked_notes;
mod logs;
mod pool;
mod private_assets;
mod private_display;
mod progress;
pub(super) mod public_accounts;
mod public_actions;
mod settings;
mod sponsored_self_broadcast;
mod utxo_rows;
mod waku_lifecycle;
pub(super) mod wallet_management;

mod executor_approval;

use helpers::*;
pub(super) use helpers::{fee_row, unshield_utxo_output, wallet_view_root};
pub(super) use pool::start_ready_session;
pub(super) use progress::test_self_broadcast_result;

pub(super) fn test_broadcaster_estimate(
    token: Address,
) -> wallet_ops::PublicBroadcasterCostEstimate {
    let candidate = wallet_ops::public_broadcaster_candidates(
        &[fee_row(1, token, "quote")],
        1,
        token,
        SystemTime::now(),
        wallet_ops::BroadcasterFeePolicy::default(),
        None,
    )
    .pop()
    .unwrap();
    public_broadcaster_cost_estimate(candidate)
}

pub(super) fn test_broadcaster_submission(
    estimate: &PublicBroadcasterCostEstimate,
    result: PublicBroadcasterResultKind,
) -> PublicBroadcasterSubmissionResult {
    PublicBroadcasterSubmissionResult {
        broadcaster: estimate.broadcaster.clone(),
        action_token: estimate.action_token,
        fee_token: estimate.fee_token,
        entered_amount: estimate.entered_amount,
        receiver_amount: estimate.receiver_amount,
        recipient_amount: estimate.recipient_amount,
        total_private_spend: estimate.total_private_spend,
        fee_amount: estimate.fee_amount,
        protocol_fee_amount: estimate.protocol_fee_amount,
        protocol_fee_bps: estimate.protocol_fee_bps,
        fee_mode: estimate.fee_mode,
        gas_limit: estimate.gas_limit,
        min_gas_price: estimate.min_gas_price,
        transaction_count: estimate.transaction_count,
        input_count: estimate.input_count,
        private_output_count: estimate.private_output_count,
        public_output_count: estimate.public_output_count,
        relay_call_count: estimate.relay_call_count,
        uses_relay_adapt: estimate.uses_relay_adapt,
        result,
        native_top_up: estimate.native_top_up.clone(),
        payload_inputs: None,
    }
}

#[gpui_kit::test]
fn global_shortcuts_use_secondary_modifier(cx: &mut gpui::TestAppContext) {
    use std::{cell::Cell, rc::Rc};

    use super::actions::{
        LockVault, OpenSettings, ToggleNetworkStatus, install_wallet_action_bindings,
    };

    let settings_dispatches = Rc::new(Cell::new(0));
    let lock_dispatches = Rc::new(Cell::new(0));
    let network_dispatches = Rc::new(Cell::new(0));
    cx.update(|app| {
        install_wallet_action_bindings(app);
        let settings_dispatches = Rc::clone(&settings_dispatches);
        app.on_action(move |_: &OpenSettings, _| {
            settings_dispatches.set(settings_dispatches.get() + 1);
        });
        let lock_dispatches = Rc::clone(&lock_dispatches);
        app.on_action(move |_: &LockVault, _| {
            lock_dispatches.set(lock_dispatches.get() + 1);
        });
        let network_dispatches = Rc::clone(&network_dispatches);
        app.on_action(move |_: &ToggleNetworkStatus, _| {
            network_dispatches.set(network_dispatches.get() + 1);
        });
    });
    let cx = cx.add_empty_window();

    // On Windows and Linux, the Super/Windows key must not dispatch any of these actions.
    #[cfg(not(target_os = "macos"))]
    {
        cx.simulate_keystrokes("super-, super-l super-shift-t");
        assert_eq!(settings_dispatches.get(), 0);
        assert_eq!(lock_dispatches.get(), 0);
        assert_eq!(network_dispatches.get(), 0);
    }

    cx.simulate_keystrokes("secondary-,");
    assert_eq!(settings_dispatches.get(), 1);
    assert_eq!(lock_dispatches.get(), 0);

    cx.simulate_keystrokes("secondary-l");
    assert_eq!(settings_dispatches.get(), 1);
    assert_eq!(lock_dispatches.get(), 1);

    cx.simulate_keystrokes("secondary-shift-t");
    assert_eq!(settings_dispatches.get(), 1);
    assert_eq!(lock_dispatches.get(), 1);
    assert_eq!(network_dispatches.get(), 1);
}
