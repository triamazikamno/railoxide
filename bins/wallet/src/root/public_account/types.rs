use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, Window};
use gpui_component::input::{InputState, TextareaState};
use wallet_ops::{
    PublicActionAttemptInfo, PublicActionCommandSender, PublicActionGasFeeSelection,
    PublicActionProgressStep, PublicAdvancedTransactionEstimate, PublicAssetId,
};

use crate::assets::WalletIconSource;
use crate::root::gas_fee::Eip1559GasFeeEditorState;
use crate::root::public_action::{
    NativeShieldKey, NativeShieldPreparationState, PublicActionFeeAuthorizationReview,
    PublicActionMode, PublicActionProgressLifecycle, PublicActionStepState, PublicMaxKey,
    PublicSendKind, PublicShieldRoute,
};
use crate::root::{WalletRoot, new_masked_input, new_text_input};

use super::derive_preview::DerivePreviewState;

pub(in crate::root) struct PublicAccountFormState {
    pub(in crate::root) add_password_input: Entity<InputState>,
    pub(in crate::root) import_label_input: Entity<InputState>,
    pub(in crate::root) import_private_key_input: Entity<InputState>,
    pub(in crate::root) import_password_input: Entity<InputState>,
    pub(in crate::root) edit_label_input: Entity<InputState>,
    pub(in crate::root) search_input: Entity<InputState>,
    pub(in crate::root) send_recipient_input: Entity<InputState>,
    pub(in crate::root) send_amount_input: Entity<InputState>,
    pub(in crate::root) advanced_send_to_input: Entity<InputState>,
    pub(in crate::root) advanced_send_value_input: Entity<InputState>,
    pub(in crate::root) advanced_send_data_input: Entity<TextareaState>,
    pub(in crate::root) shield_amount_input: Entity<InputState>,
    pub(in crate::root) send_gas_fee: Eip1559GasFeeEditorState,
    pub(in crate::root) shield_gas_fee: Eip1559GasFeeEditorState,
    pub(in crate::root) wrap_gas_fee: Eip1559GasFeeEditorState,
    pub(in crate::root) unwrap_gas_fee: Eip1559GasFeeEditorState,
    pub(in crate::root) shield_gas_fee_authorization_ceiling: Option<PublicActionGasFeeSelection>,
    /// The route the Shield quote was admitted for.
    pub(in crate::root) shield_gas_fee_route: Option<PublicShieldRoute>,
    pub(in crate::root) native_shield_preparation: NativeShieldPreparationState,
    /// The inputs of the latest native Max while it estimates its gas reserve. The Max button
    /// spins only while they still match the form.
    pub(in crate::root) max_key: Option<PublicMaxKey>,
    /// Identifies the latest Max request, so an older one's completion leaves the spinner alone.
    pub(in crate::root) max_generation: u64,
    /// The stealth preparation generation a native Shield Max started with; `None` for a
    /// wrap-route Max.
    pub(in crate::root) max_preparation: Option<u64>,
    /// The stealth account operation of the last stealth-route native shield submitted, which
    /// a retry with the same inputs reuses.
    pub(in crate::root) native_shield_operation:
        Option<(NativeShieldKey, wallet_ops::vault::ExecutorOperationId)>,
    pub(in crate::root) import_global: bool,
    /// The Import dialog adds a Tron account, not an EVM one.
    pub(in crate::root) import_tron: bool,
    /// The selected EVM account; Tron's selection is `WalletRoot::tron_public.selected`.
    pub(in crate::root) selected_account_uuid: Option<Arc<str>>,
    pub(in crate::root) editing_account_uuid: Option<Arc<str>>,
    pub(in crate::root) search_query: Arc<str>,
    pub(in crate::root) selected_asset: Option<PublicAssetId>,
    pub(in crate::root) mimic_railway_shield: bool,
    /// The approval mode chosen for the Railoxide profile.
    pub(in crate::root) shield_approval_mode: wallet_ops::PublicShieldApprovalMode,
    pub(in crate::root) action_mode: PublicActionMode,
    pub(in crate::root) action_progress_mode: PublicActionMode,
    pub(in crate::root) public_send_kind: PublicSendKind,
    pub(in crate::root) advanced_send_estimate: Option<PublicAdvancedTransactionEstimate>,
    pub(in crate::root) advanced_send_estimate_invalidated: bool,
    pub(in crate::root) advanced_send_estimate_pending: bool,
    pub(in crate::root) advanced_send_estimate_generation: u64,
    pub(in crate::root) advanced_send_to_error: Option<Arc<str>>,
    pub(in crate::root) advanced_send_value_error: Option<Arc<str>>,
    pub(in crate::root) advanced_send_data_error: Option<Arc<str>>,
    pub(in crate::root) action_generation: u64,
    pub(in crate::root) action_progress: Vec<PublicActionStepState>,
    pub(in crate::root) action_progress_lifecycle: PublicActionProgressLifecycle,
    pub(in crate::root) action_fee_authorization_review: Option<PublicActionFeeAuthorizationReview>,
    pub(in crate::root) expanded_action_error_steps: BTreeSet<PublicActionProgressStep>,
    pub(in crate::root) action_progress_dialog_open: bool,
    pub(in crate::root) action_requires_device_approval: bool,
    pub(in crate::root) action_progress_title_override: Option<Arc<str>>,
    pub(in crate::root) action_progress_asset_label: Arc<str>,
    pub(in crate::root) action_progress_icon_path: Option<WalletIconSource>,
    pub(in crate::root) action_task_abort_handle: Option<tokio::task::AbortHandle>,
    pub(in crate::root) action_stop_available: bool,
    pub(in crate::root) action_stopped: bool,
    pub(in crate::root) action_command_tx: Option<PublicActionCommandSender>,
    pub(in crate::root) action_attempts: Vec<PublicActionAttemptInfo>,
    pub(in crate::root) action_current_gas_fee: Option<(u128, u128)>,
    pub(in crate::root) action_fees_authorized: bool,
    pub(in crate::root) action_action_error: Option<Arc<str>>,
    /// The failed step's concise summary when the action states one itself, in place of the
    /// summary derived from its message, which then shows under Details.
    pub(in crate::root) action_error_summary: Option<Arc<str>>,
    pub(in crate::root) action_contract_address: Option<Arc<str>>,
    pub(in crate::root) next_derived_index: Option<u32>,
    /// The Derive dialog's authorization and address preview.
    pub(in crate::root) derive_preview: DerivePreviewState,
    pub(in crate::root) next_account_label_number: u32,
    pub(in crate::root) error: Option<Arc<str>>,
    pub(in crate::root) send_error: Option<Arc<str>>,
    pub(in crate::root) shield_error: Option<Arc<str>>,
    pub(in crate::root) importing_account: bool,
    pub(in crate::root) sending: bool,
    pub(in crate::root) shielding: bool,
    pub(in crate::root) list_scroll: gpui::ScrollHandle,
    /// Window bounds of the selected row from its last paint; keyboard
    /// selection scrolls it into view from here.
    pub(in crate::root) selected_row_bounds: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub(in crate::root) list_focus: gpui::FocusHandle,
    pub(in crate::root) focused_asset_index: Option<usize>,
    pub(in crate::root) asset_menu:
        Option<(PublicAssetId, Entity<gpui_component::menu::PopupMenu>)>,
    pub(in crate::root) asset_menu_subscription: Option<gpui::Subscription>,
    pub(in crate::root) open_section: wallet_ops::vault::PublicAccountStatus,
    /// Whether the "How balances are read" popover is open, which drops its hover tooltip.
    pub(in crate::root) refresh_help_open: bool,
    /// The Public action dialog's operation client and the account it was opened for.
    pub(in crate::root) operation: Option<(Arc<str>, wallet_ops::OperationHttpClientSlot)>,
}

impl PublicAccountFormState {
    pub(in crate::root) fn new(
        search_input: Entity<InputState>,
        mimic_railway_shield: bool,
        window: &mut Window,
        cx: &mut Context<'_, WalletRoot>,
    ) -> Self {
        let public_list_scroll = gpui::ScrollHandle::new();
        Self {
            add_password_input: new_masked_input(window, cx, "vault password"),
            import_label_input: new_text_input(window, cx, "account label"),
            import_private_key_input: new_masked_input(window, cx, "private key hex"),
            import_password_input: new_masked_input(window, cx, "vault password"),
            edit_label_input: new_text_input(window, cx, "account label"),
            search_input,
            send_recipient_input: new_text_input(window, cx, "0x recipient"),
            send_amount_input: new_text_input(window, cx, "amount"),
            advanced_send_to_input: new_text_input(window, cx, "0x…"),
            advanced_send_value_input: new_text_input(window, cx, "0"),
            advanced_send_data_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(4, 12)
                    .placeholder("0x…")
            }),
            shield_amount_input: new_text_input(window, cx, "amount"),
            send_gas_fee: Eip1559GasFeeEditorState::new(window, cx),
            shield_gas_fee: Eip1559GasFeeEditorState::new(window, cx),
            wrap_gas_fee: Eip1559GasFeeEditorState::new(window, cx),
            unwrap_gas_fee: Eip1559GasFeeEditorState::new(window, cx),
            shield_gas_fee_authorization_ceiling: None,
            shield_gas_fee_route: None,
            native_shield_preparation: NativeShieldPreparationState::default(),
            max_key: None,
            max_generation: 0,
            max_preparation: None,
            native_shield_operation: None,
            import_global: false,
            import_tron: false,
            selected_account_uuid: None,
            editing_account_uuid: None,
            search_query: Arc::from(""),
            selected_asset: None,
            mimic_railway_shield,
            shield_approval_mode: wallet_ops::PublicShieldApprovalMode::Exact,
            action_mode: PublicActionMode::Shield,
            action_progress_mode: PublicActionMode::Shield,
            public_send_kind: PublicSendKind::Transfer,
            advanced_send_estimate: None,
            advanced_send_estimate_invalidated: false,
            advanced_send_estimate_pending: false,
            advanced_send_estimate_generation: 0,
            advanced_send_to_error: None,
            advanced_send_value_error: None,
            advanced_send_data_error: None,
            action_generation: 0,
            action_progress: Vec::new(),
            action_progress_lifecycle: PublicActionProgressLifecycle::Clear,
            action_fee_authorization_review: None,
            expanded_action_error_steps: BTreeSet::new(),
            action_progress_dialog_open: false,
            action_requires_device_approval: false,
            action_progress_title_override: None,
            action_progress_asset_label: Arc::from(""),
            action_progress_icon_path: None,
            action_task_abort_handle: None,
            action_stop_available: false,
            action_stopped: false,
            action_command_tx: None,
            action_attempts: Vec::new(),
            action_current_gas_fee: None,
            action_fees_authorized: false,
            action_action_error: None,
            action_error_summary: None,
            action_contract_address: None,
            next_derived_index: None,
            derive_preview: DerivePreviewState::new(window, cx),
            next_account_label_number: 1,
            error: None,
            send_error: None,
            shield_error: None,
            importing_account: false,
            sending: false,
            shielding: false,
            list_scroll: public_list_scroll,
            selected_row_bounds: std::rc::Rc::new(std::cell::Cell::new(None)),
            list_focus: cx.focus_handle().tab_stop(true),
            focused_asset_index: None,
            asset_menu: None,
            asset_menu_subscription: None,
            open_section: wallet_ops::vault::PublicAccountStatus::Active,
            refresh_help_open: false,
            operation: None,
        }
    }

    pub(in crate::root) const fn gas_fee(
        &self,
        mode: PublicActionMode,
    ) -> &Eip1559GasFeeEditorState {
        match mode {
            PublicActionMode::Shield => &self.shield_gas_fee,
            PublicActionMode::Send => &self.send_gas_fee,
            PublicActionMode::Wrap => &self.wrap_gas_fee,
            PublicActionMode::Unwrap => &self.unwrap_gas_fee,
        }
    }

    pub(in crate::root) const fn gas_fee_mut(
        &mut self,
        mode: PublicActionMode,
    ) -> &mut Eip1559GasFeeEditorState {
        match mode {
            PublicActionMode::Shield => &mut self.shield_gas_fee,
            PublicActionMode::Send => &mut self.send_gas_fee,
            PublicActionMode::Wrap => &mut self.wrap_gas_fee,
            PublicActionMode::Unwrap => &mut self.unwrap_gas_fee,
        }
    }
}
