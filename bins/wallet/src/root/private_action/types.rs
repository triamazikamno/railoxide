use super::{
    Address, App, Arc, BLOCK_BUILDER_SPONSORSHIP_LABEL, BroadcasterChoice, BroadcasterFeePolicy,
    DesktopNativeTopUpPlan, DesktopSelfBroadcastResult, DesktopSponsoredSelfBroadcastResult,
    DesktopVaultStore, DesktopViewSession, Eip1559GasFeeEditorState, Entity, FeeHandlingMode,
    FeeRow, GasPayerState, InputState, IntoElement, PreparedSendCall, PreparedUnshieldCall,
    PublicAccountMetadata, PublicBroadcasterCostEstimate, PublicBroadcasterResultKind,
    PublicBroadcasterSubmissionResult, ScrollHandle, SearchableVec, SelectItem, SelectState,
    SelfBroadcastGasFeeSelection, SharedString, SpendAuthorizationSummary,
    SpendAuthorizationSummaryRow, SponsoredAuthorizationLimit, SponsoredFundingEstimateState,
    SponsoredIncentive, TransactionGenerationStage, U256, WalletIconSource, WalletRoot,
    WalletSession, Window, format_gwei, format_send_amount_input, format_unshield_amount_input,
    native_top_up_primary_recipient_amount_for_fee_mode, private_action_asset_select_row,
    self_broadcast_gas_payer_fields_match, self_broadcast_gas_payer_select_menu_row,
    self_broadcast_gas_payer_select_trigger_row, short_address,
};

#[cfg(test)]
pub(in crate::root) const SEND_AUTHORIZATION_FAILED_ERROR: &str =
    "authorize public broadcaster send spend: unlock failed";
#[cfg(test)]
pub(in crate::root) const UNSHIELD_AUTHORIZATION_FAILED_ERROR: &str =
    "authorize public broadcaster unshield spend: unlock failed";
pub(in crate::root) const SELF_BROADCAST_ZERO_GAS_PAYER_WARNING: &str = "Selected gas payer has 0 native balance on this chain. Choose another Public account or fund this account before self-broadcasting.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::root) enum DeliveryMode {
    ManualCalldata,
    #[default]
    PublicBroadcaster,
    SelfBroadcast,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::root) enum SelfBroadcastFundingMode {
    #[default]
    PublicBalance,
    PrivateSponsorship,
}

impl DeliveryMode {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::ManualCalldata => "External wallet",
            Self::PublicBroadcaster => "Public broadcaster",
            Self::SelfBroadcast => "Self-broadcast",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum DeliveryFormKind {
    Send,
    Unshield,
}

pub(in crate::root) struct PrivateActionFormState {
    pub(in crate::root) dialog: gpui::WeakEntity<()>,
    pub(in crate::root) focus: gpui::FocusHandle,
    /// The locked-notes line's Review button. It outlives the button, so focus left on it
    /// after the line hides can be moved back to the form.
    pub(in crate::root) review_locked_notes_focus: gpui::FocusHandle,
    pub(in crate::root) kind: DeliveryFormKind,
    pub(in crate::root) key: UnshieldAssetKey,
    /// The user opened the folded list of only good privacy factors.
    pub(in crate::root) privacy_factors_open: bool,
}

#[derive(Clone)]
pub(in crate::root) struct SelfBroadcastGasPayerSelectItem {
    pub(in crate::root) public_account_uuid: Arc<str>,
    pub(in crate::root) label: Arc<str>,
    pub(in crate::root) owner: Option<Arc<str>>,
    pub(in crate::root) owner_id: Option<Arc<str>>,
    pub(in crate::root) address: Address,
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) root: gpui::WeakEntity<WalletRoot>,
}

impl SelfBroadcastGasPayerSelectItem {
    fn account_label(&self) -> String {
        self.owner.as_ref().map_or_else(
            || self.label.to_string(),
            |owner| format!("{owner} · {}", self.label),
        )
    }
}

impl SelectItem for SelfBroadcastGasPayerSelectItem {
    type Value = Arc<str>;

    fn title(&self) -> SharedString {
        format!(
            "{} · {}",
            self.account_label(),
            short_address(&self.address)
        )
        .into()
    }

    fn display_title(&self) -> Option<gpui::AnyElement> {
        Some(
            self_broadcast_gas_payer_select_trigger_row(&self.account_label(), &self.address)
                .into_any_element(),
        )
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self_broadcast_gas_payer_select_menu_row(self, cx)
    }

    fn value(&self) -> &Self::Value {
        &self.public_account_uuid
    }

    fn matches(&self, query: &str) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|owner| owner.to_lowercase().contains(&query.trim().to_lowercase()))
            || self_broadcast_gas_payer_fields_match(Some(&self.label), &self.address, query)
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(in crate::root) struct PrivateActionAssetSelectItem {
    pub(in crate::root) token: Address,
    pub(in crate::root) label: Arc<str>,
    pub(in crate::root) icon_path: Option<WalletIconSource>,
}

impl SelectItem for PrivateActionAssetSelectItem {
    type Value = Address;

    fn title(&self) -> SharedString {
        SharedString::from(self.label.to_string())
    }

    fn display_title(&self) -> Option<gpui::AnyElement> {
        Some(
            private_action_asset_select_row(&self.label, self.icon_path.clone()).into_any_element(),
        )
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        private_action_asset_select_row(&self.label, self.icon_path.clone())
    }

    fn value(&self) -> &Self::Value {
        &self.token
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_ascii_lowercase();
        query.is_empty()
            || self.label.to_ascii_lowercase().contains(&query)
            || self
                .token
                .to_checksum(None)
                .to_ascii_lowercase()
                .contains(&query)
    }
}

pub(in crate::root) enum SendResult {
    Manual(PreparedSendCall),
    PublicBroadcaster(Box<PublicBroadcasterSubmissionResult>),
    SelfBroadcast(Box<DesktopSelfBroadcastResult>),
    Sponsored(Box<DesktopSponsoredSelfBroadcastResult>),
}

pub(in crate::root) enum UnshieldResult {
    Manual(Box<PreparedUnshieldCall>),
    PublicBroadcaster(Box<PublicBroadcasterSubmissionResult>),
    SelfBroadcast(Box<DesktopSelfBroadcastResult>),
    Sponsored(Box<DesktopSponsoredSelfBroadcastResult>),
}

// The self-broadcast flows differ: a plain one is submitted by any result, a sponsored one only
// by a successful outer receipt, also while its executor payload is still pending.
pub(in crate::root) fn send_form_submitted(form: &SendFormState) -> bool {
    matches!(
        form.result.as_ref(),
        Some(SendResult::PublicBroadcaster(result))
            if matches!(result.result, PublicBroadcasterResultKind::Submitted { .. })
    ) || matches!(form.result.as_ref(), Some(SendResult::SelfBroadcast(_)))
        || matches!(
            form.result.as_ref(),
            Some(SendResult::Sponsored(result))
                if result.outcome.receipt().is_some_and(|receipt| receipt.receipt.status)
        )
}

pub(in crate::root) fn unshield_form_submitted(form: &UnshieldFormState) -> bool {
    matches!(
        form.result.as_ref(),
        Some(UnshieldResult::PublicBroadcaster(result))
            if matches!(result.result, PublicBroadcasterResultKind::Submitted { .. })
    ) || matches!(form.result.as_ref(), Some(UnshieldResult::SelfBroadcast(_)))
        || matches!(
            form.result.as_ref(),
            Some(UnshieldResult::Sponsored(result))
                if result.outcome.receipt().is_some_and(|receipt| receipt.receipt.status)
        )
}

#[derive(Clone, Eq, PartialEq)]
pub(in crate::root) struct UnshieldAsset {
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) token: Address,
    pub(in crate::root) label: String,
    pub(in crate::root) decimals: Option<u8>,
    pub(in crate::root) total: U256,
    pub(in crate::root) poi_verified_total: U256,
    pub(in crate::root) max_batched: U256,
    pub(in crate::root) icon_path: Option<WalletIconSource>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::root) struct UnshieldAssetKey {
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) token: Address,
}

impl UnshieldAssetKey {
    pub(in crate::root) const fn new(chain_id: u64, token: Address) -> Self {
        Self { chain_id, token }
    }

    pub(in crate::root) const fn from_asset(asset: &UnshieldAsset) -> Self {
        Self::new(asset.chain_id, asset.token)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct SponsoredAuthorizationDisplay {
    pub(in crate::root) gross_wrapped_native_spend: String,
    pub(in crate::root) max_fee_per_gas: String,
    pub(in crate::root) max_priority_fee_per_gas: String,
}

pub(in crate::root) struct SendSpendDraft {
    pub(in crate::root) custom_fee_amount: Option<U256>,
    pub(in crate::root) asset: UnshieldAsset,
    pub(in crate::root) delivery_mode: DeliveryMode,
    pub(in crate::root) cost_estimate: Option<PublicBroadcasterCostEstimate>,
    pub(in crate::root) fee_token: Address,
    pub(in crate::root) self_broadcast_gas_fee: SelfBroadcastGasFeeSelection,
    pub(in crate::root) self_broadcast_funding: SelfBroadcastFundingMode,
    pub(in crate::root) sponsored_incentive: SponsoredIncentive,
    pub(in crate::root) sponsored_authorization_limit: Option<SponsoredAuthorizationLimit>,
    pub(in crate::root) sponsored_authorization_display: Option<SponsoredAuthorizationDisplay>,
    pub(in crate::root) self_broadcast_initial_gas_fee: Option<(u128, u128)>,
    pub(in crate::root) fee_mode: FeeHandlingMode,
    pub(in crate::root) view_session: Arc<DesktopViewSession>,
    pub(in crate::root) vault_store: Arc<DesktopVaultStore>,
    pub(in crate::root) session: Arc<WalletSession>,
    pub(in crate::root) recipient: String,
    pub(in crate::root) amount: U256,
    pub(in crate::root) self_broadcast_payer: Option<PublicAccountMetadata>,
    pub(in crate::root) self_broadcast_gas_payer_display: Option<String>,
    pub(in crate::root) fee_policy: BroadcasterFeePolicy,
    pub(in crate::root) favorites_only_broadcasters: bool,
}

pub(in crate::root) struct UnshieldSpendDraft {
    pub(in crate::root) custom_fee_amount: Option<U256>,
    pub(in crate::root) executor_review: Option<Arc<super::ExecutorUnshieldReview>>,
    pub(in crate::root) asset: UnshieldAsset,
    pub(in crate::root) unwrap: bool,
    pub(in crate::root) delivery_mode: DeliveryMode,
    pub(in crate::root) broadcaster_choice: BroadcasterChoice,
    pub(in crate::root) cost_estimate: Option<PublicBroadcasterCostEstimate>,
    pub(in crate::root) fee_token: Address,
    pub(in crate::root) self_broadcast_gas_fee: SelfBroadcastGasFeeSelection,
    pub(in crate::root) self_broadcast_funding: SelfBroadcastFundingMode,
    pub(in crate::root) sponsored_incentive: SponsoredIncentive,
    pub(in crate::root) sponsored_authorization_limit: Option<SponsoredAuthorizationLimit>,
    pub(in crate::root) sponsored_authorization_display: Option<SponsoredAuthorizationDisplay>,
    pub(in crate::root) self_broadcast_initial_gas_fee: Option<(u128, u128)>,
    pub(in crate::root) fee_mode: FeeHandlingMode,
    pub(in crate::root) view_session: Arc<DesktopViewSession>,
    pub(in crate::root) vault_store: Arc<DesktopVaultStore>,
    pub(in crate::root) session: Arc<WalletSession>,
    pub(in crate::root) recipient: Address,
    pub(in crate::root) amount: U256,
    pub(in crate::root) native_top_up: Option<DesktopNativeTopUpPlan>,
    pub(in crate::root) self_broadcast_payer: Option<PublicAccountMetadata>,
    pub(in crate::root) self_broadcast_gas_payer_display: Option<String>,
    pub(in crate::root) fee_rows: Vec<FeeRow>,
    pub(in crate::root) fee_policy: BroadcasterFeePolicy,
    pub(in crate::root) favorites_only_broadcasters: bool,
}

pub(in crate::root) fn private_send_authorization_summary(
    draft: &SendSpendDraft,
) -> SpendAuthorizationSummary {
    let mut rows = vec![
        SpendAuthorizationSummaryRow::new(
            "Amount",
            private_amount_label(draft.amount, &draft.asset, true),
        )
        .with_icon(draft.asset.icon_path.clone()),
        SpendAuthorizationSummaryRow::new("Recipient", draft.recipient.clone())
            .with_shortened_copyable(),
        SpendAuthorizationSummaryRow::new("Delivery", draft.delivery_mode.label()),
    ];
    append_sponsorship_authorization_rows(
        &mut rows,
        draft.self_broadcast_funding,
        draft.sponsored_incentive,
        draft.sponsored_authorization_display.as_ref(),
        draft.self_broadcast_gas_payer_display.as_deref(),
    );
    rows.extend(public_balance_maximum_gas_fee_row(
        draft.self_broadcast_funding,
        draft.self_broadcast_gas_fee,
        draft.self_broadcast_initial_gas_fee,
    ));
    let summary = SpendAuthorizationSummary::new(
        "Private send",
        if draft.self_broadcast_funding == SelfBroadcastFundingMode::PrivateSponsorship {
            "Authorize this private action and transaction signer up to the displayed sponsorship maximum. Exact values may be lower; signing fails if the limit is exceeded."
        } else {
            "Review this private send before authorizing it."
        },
        rows,
    );
    apply_sponsored_authorization_review(summary, draft.self_broadcast_funding)
}

pub(in crate::root) fn private_unshield_authorization_summary(
    draft: &UnshieldSpendDraft,
) -> SpendAuthorizationSummary {
    let mut rows = vec![
        SpendAuthorizationSummaryRow::new(
            if draft.native_top_up.is_some() {
                "Recipient receives"
            } else {
                "Amount"
            },
            private_unshield_recipient_amount_label(draft),
        )
        .with_icon(draft.asset.icon_path.clone()),
        SpendAuthorizationSummaryRow::new("Recipient", draft.recipient.to_checksum(None))
            .with_shortened_copyable(),
    ];
    rows.push(SpendAuthorizationSummaryRow::new(
        "Delivery",
        draft.delivery_mode.label(),
    ));
    append_sponsorship_authorization_rows(
        &mut rows,
        draft.self_broadcast_funding,
        draft.sponsored_incentive,
        draft.sponsored_authorization_display.as_ref(),
        draft.self_broadcast_gas_payer_display.as_deref(),
    );
    rows.extend(public_balance_maximum_gas_fee_row(
        draft.self_broadcast_funding,
        draft.self_broadcast_gas_fee,
        draft.self_broadcast_initial_gas_fee,
    ));
    let detail = if draft.self_broadcast_funding == SelfBroadcastFundingMode::PrivateSponsorship {
        "Authorize this private action and transaction signer up to the displayed sponsorship maximum. Exact values may be lower; signing fails if the limit is exceeded."
    } else {
        "Review this unshield before authorizing it."
    };
    let summary = SpendAuthorizationSummary::new("Private unshield", detail, rows);
    apply_sponsored_authorization_review(summary, draft.self_broadcast_funding)
}

pub(in crate::root) fn append_sponsorship_authorization_rows(
    rows: &mut Vec<SpendAuthorizationSummaryRow>,
    funding: SelfBroadcastFundingMode,
    incentive: SponsoredIncentive,
    display: Option<&SponsoredAuthorizationDisplay>,
    signer: Option<&str>,
) {
    if funding != SelfBroadcastFundingMode::PrivateSponsorship {
        if let Some(payer) = signer {
            rows.push(SpendAuthorizationSummaryRow::new("Gas payer", payer));
        }
        return;
    }
    rows.push(SpendAuthorizationSummaryRow::new(
        "Gas funding",
        BLOCK_BUILDER_SPONSORSHIP_LABEL,
    ));
    rows.push(SpendAuthorizationSummaryRow::new(
        "Builder incentive",
        format!("{}%", incentive.percent().unwrap_or_default()),
    ));
    rows.push(SpendAuthorizationSummaryRow::new(
        "Transaction signer",
        signer.unwrap_or("Selected Public account"),
    ));
    rows.push(SpendAuthorizationSummaryRow::new(
        "Gross sponsorship spend",
        display.map_or_else(
            || "Unavailable".to_owned(),
            |display| display.gross_wrapped_native_spend.clone(),
        ),
    ));
    rows.push(SpendAuthorizationSummaryRow::new(
        "Maximum fee per gas",
        display.map_or_else(
            || "Unavailable".to_owned(),
            |display| display.max_fee_per_gas.clone(),
        ),
    ));
    rows.push(SpendAuthorizationSummaryRow::new(
        "Maximum priority fee per gas",
        display.map_or_else(
            || "Unavailable".to_owned(),
            |display| display.max_priority_fee_per_gas.clone(),
        ),
    ));
}

fn public_balance_maximum_gas_fee_row(
    funding: SelfBroadcastFundingMode,
    gas_fee: SelfBroadcastGasFeeSelection,
    shown_gas_fee: Option<(u128, u128)>,
) -> Option<SpendAuthorizationSummaryRow> {
    let (shown_max_fee, _) =
        shown_gas_fee.filter(|_| funding == SelfBroadcastFundingMode::PublicBalance)?;
    Some(maximum_gas_fee_authorization_row(gas_fee, shown_max_fee))
}

/// The highest max fee per gas a Public account paying for gas can sign after this review.
pub(in crate::root) fn maximum_gas_fee_authorization_row(
    gas_fee: SelfBroadcastGasFeeSelection,
    shown_max_fee_per_gas: u128,
) -> SpendAuthorizationSummaryRow {
    let limit = match gas_fee {
        SelfBroadcastGasFeeSelection::Auto => {
            wallet_ops::self_broadcast_auto_max_fee_limit(shown_max_fee_per_gas)
        }
        SelfBroadcastGasFeeSelection::Custom {
            max_fee_per_gas, ..
        } => max_fee_per_gas,
    };
    SpendAuthorizationSummaryRow::new(
        "Maximum fee per gas",
        format!("{} gwei", format_gwei(limit)),
    )
}

pub(in crate::root) fn apply_sponsored_authorization_review(
    summary: SpendAuthorizationSummary,
    funding: SelfBroadcastFundingMode,
) -> SpendAuthorizationSummary {
    if funding == SelfBroadcastFundingMode::PrivateSponsorship {
        summary.requiring_explicit_review()
    } else {
        summary
    }
}

pub(in crate::root) fn private_unshield_recipient_amount_label(
    draft: &UnshieldSpendDraft,
) -> String {
    if let Some(top_up) = draft.native_top_up.as_ref() {
        let recipient_amount = draft
            .cost_estimate
            .as_ref()
            .filter(|estimate| {
                draft.delivery_mode == DeliveryMode::PublicBroadcaster
                    && estimate.native_top_up.as_ref() == Some(top_up)
            })
            .map_or_else(
                || {
                    native_top_up_primary_recipient_amount_for_fee_mode(
                        draft.asset.token,
                        top_up.wrapped_native_token,
                        draft.amount,
                        draft.fee_mode,
                        top_up.native_amount,
                    )
                },
                |estimate| estimate.recipient_amount,
            );
        let amount = private_amount_label(recipient_amount, &draft.asset, false);
        return super::format_recipient_amount_with_native_top_up(
            &amount,
            draft.asset.chain_id,
            top_up.native_amount,
        );
    }
    private_amount_label(draft.amount, &draft.asset, false)
}

pub(in crate::root) fn private_amount_label(
    amount: U256,
    asset: &UnshieldAsset,
    send: bool,
) -> String {
    let formatted = if send {
        format_send_amount_input(amount, asset.decimals)
    } else {
        format_unshield_amount_input(amount, asset.decimals)
    };
    format!(
        "{} {}",
        railgun_ui::group_thousands(&formatted),
        asset.label
    )
}

pub(in crate::root) struct UnshieldFormState {
    pub(in crate::root) custom_fee_amount: Option<U256>,
    pub(in crate::root) executor_operation: Option<super::executor::ExecutorUnshieldOperation>,
    pub(in crate::root) executor_review: Option<Arc<super::ExecutorUnshieldReview>>,
    pub(in crate::root) gateway_execution: Option<wallet_ops::gateway::GatewayDraftExecution>,
    pub(in crate::root) gateway_estimated_at: Option<std::time::Instant>,
    pub(in crate::root) asset: UnshieldAsset,
    pub(in crate::root) recipient_input: Entity<InputState>,
    pub(in crate::root) recipient_value: Arc<str>,
    pub(in crate::root) recipient_suggestions_open: bool,
    pub(in crate::root) recipient_suggestion_index: Option<usize>,
    pub(in crate::root) recipient_suggestions_scroll: ScrollHandle,
    pub(in crate::root) amount_input: Entity<InputState>,
    pub(in crate::root) asset_select:
        Entity<SelectState<SearchableVec<PrivateActionAssetSelectItem>>>,
    pub(in crate::root) asset_select_items: Vec<PrivateActionAssetSelectItem>,
    pub(in crate::root) unwrap: bool,
    pub(in crate::root) native_top_up: Option<DesktopNativeTopUpPlan>,
    pub(in crate::root) native_top_up_enabled: bool,
    pub(in crate::root) delivery_mode: DeliveryMode,
    pub(in crate::root) gas_payer: GasPayerState,
    pub(in crate::root) self_broadcast_gas_fee: Eip1559GasFeeEditorState,
    pub(in crate::root) self_broadcast_funding: SelfBroadcastFundingMode,
    pub(in crate::root) sponsored_incentive: SponsoredIncentive,
    pub(in crate::root) sponsored_custom_incentive_input: Entity<InputState>,
    pub(in crate::root) sponsored_funding_estimate: Option<SponsoredFundingEstimateState>,
    pub(in crate::root) sponsored_funding_breakdown_open: bool,
    pub(in crate::root) sponsored_estimate_id: u64,
    pub(in crate::root) sponsored_estimate_pending: bool,
    /// The unshields a self-broadcast or calldata-only submission of the entered amount would
    /// send, for the amount privacy hints. `None` in broadcaster delivery or while the notes
    /// don't cover the amount.
    pub(in crate::root) self_broadcast_plan: Option<Vec<wallet_ops::ResolvedPlannedUnshield>>,
    /// The token, amount and fee mode `self_broadcast_plan` was selected for.
    pub(in crate::root) self_broadcast_plan_inputs: Option<(Address, U256, FeeHandlingMode)>,
    /// The latest plan selection request; a completion of an older one is dropped.
    pub(in crate::root) self_broadcast_plan_id: u64,
    pub(in crate::root) selected_fee_token: Address,
    pub(in crate::root) broadcaster_choice: BroadcasterChoice,
    pub(in crate::root) fee_mode: FeeHandlingMode,
    pub(in crate::root) allow_suspicious_broadcasters: bool,
    pub(in crate::root) favorites_only_broadcasters: bool,
    pub(in crate::root) transaction_fee_breakdown_open: bool,
    pub(in crate::root) pending_programmatic_amount_input: Option<String>,
    pub(in crate::root) cost_estimate_pending: bool,
    pub(in crate::root) estimating_cost: bool,
    pub(in crate::root) cost_estimate: Option<PublicBroadcasterCostEstimate>,
    /// The latest estimate that succeeded. The Max label keeps its maximum until a newer one
    /// succeeds, also while the form re-estimates or after an attempt fails.
    pub(in crate::root) latest_estimate: Option<PublicBroadcasterCostEstimate>,
    /// Display only during a manual refresh. Submission requires `cost_estimate`.
    pub(in crate::root) replaced_estimate: Option<PublicBroadcasterCostEstimate>,
    /// The Random broadcaster the estimate card showed; re-estimates keep it until a re-roll.
    pub(in crate::root) shown_broadcaster: Option<String>,
    /// Broadcasters that refused this form's submission; Random estimates skip them.
    pub(in crate::root) refused_broadcasters: Vec<String>,
    /// Notes of this form's last refused or unanswered broadcaster proof, which may still
    /// execute. Later attempts spend within them until the form closes or the user accepts
    /// a change that can't.
    pub(in crate::root) input_pin: Option<wallet_ops::PublicBroadcasterInputPin>,
    /// The last estimate found the pinned notes can't make this attempt.
    pub(in crate::root) input_pin_conflict: bool,
    /// Fee token and estimated fee of this form's last broadcaster attempt. A remembered
    /// approval covers later attempts only within the allowance over it.
    pub(in crate::root) last_attempt_fee: Option<(Address, U256)>,
    pub(in crate::root) estimate_id: u64,
    pub(in crate::root) generation_id: u64,
    pub(in crate::root) generating: bool,
    pub(in crate::root) generation_stage: TransactionGenerationStage,
    pub(in crate::root) error: Option<Arc<str>>,
    pub(in crate::root) result: Option<UnshieldResult>,
}

pub(in crate::root) struct SendFormState {
    pub(in crate::root) custom_fee_amount: Option<U256>,
    pub(in crate::root) gateway_execution: Option<wallet_ops::gateway::GatewayDraftExecution>,
    pub(in crate::root) gateway_estimated_at: Option<std::time::Instant>,
    pub(in crate::root) asset: UnshieldAsset,
    pub(in crate::root) recipient_input: Entity<InputState>,
    pub(in crate::root) recipient_value: Arc<str>,
    pub(in crate::root) recipient_suggestions_open: bool,
    pub(in crate::root) recipient_suggestion_index: Option<usize>,
    pub(in crate::root) recipient_suggestions_scroll: ScrollHandle,
    pub(in crate::root) amount_input: Entity<InputState>,
    pub(in crate::root) asset_select:
        Entity<SelectState<SearchableVec<PrivateActionAssetSelectItem>>>,
    pub(in crate::root) asset_select_items: Vec<PrivateActionAssetSelectItem>,
    pub(in crate::root) delivery_mode: DeliveryMode,
    pub(in crate::root) gas_payer: GasPayerState,
    pub(in crate::root) self_broadcast_gas_fee: Eip1559GasFeeEditorState,
    pub(in crate::root) self_broadcast_funding: SelfBroadcastFundingMode,
    pub(in crate::root) sponsored_incentive: SponsoredIncentive,
    pub(in crate::root) sponsored_custom_incentive_input: Entity<InputState>,
    pub(in crate::root) sponsored_funding_estimate: Option<SponsoredFundingEstimateState>,
    pub(in crate::root) sponsored_funding_breakdown_open: bool,
    pub(in crate::root) sponsored_estimate_id: u64,
    pub(in crate::root) sponsored_estimate_pending: bool,
    pub(in crate::root) selected_fee_token: Address,
    pub(in crate::root) broadcaster_choice: BroadcasterChoice,
    pub(in crate::root) fee_mode: FeeHandlingMode,
    pub(in crate::root) allow_suspicious_broadcasters: bool,
    pub(in crate::root) favorites_only_broadcasters: bool,
    pub(in crate::root) transaction_fee_breakdown_open: bool,
    pub(in crate::root) pending_programmatic_amount_input: Option<String>,
    pub(in crate::root) cost_estimate_pending: bool,
    pub(in crate::root) estimating_cost: bool,
    pub(in crate::root) cost_estimate: Option<PublicBroadcasterCostEstimate>,
    /// The latest estimate that succeeded. The Max label keeps its maximum until a newer one
    /// succeeds, also while the form re-estimates or after an attempt fails.
    pub(in crate::root) latest_estimate: Option<PublicBroadcasterCostEstimate>,
    /// Display only during a manual refresh. Submission requires `cost_estimate`.
    pub(in crate::root) replaced_estimate: Option<PublicBroadcasterCostEstimate>,
    /// The Random broadcaster the estimate card showed; re-estimates keep it until a re-roll.
    pub(in crate::root) shown_broadcaster: Option<String>,
    /// Broadcasters that refused this form's submission; Random estimates skip them.
    pub(in crate::root) refused_broadcasters: Vec<String>,
    /// Notes of this form's last refused or unanswered broadcaster proof, which may still
    /// execute. Later attempts spend within them until the form closes or the user accepts
    /// a change that can't.
    pub(in crate::root) input_pin: Option<wallet_ops::PublicBroadcasterInputPin>,
    /// The last estimate found the pinned notes can't make this attempt.
    pub(in crate::root) input_pin_conflict: bool,
    /// Fee token and estimated fee of this form's last broadcaster attempt. A remembered
    /// approval covers later attempts only within the allowance over it.
    pub(in crate::root) last_attempt_fee: Option<(Address, U256)>,
    pub(in crate::root) estimate_id: u64,
    pub(in crate::root) generation_id: u64,
    pub(in crate::root) generating: bool,
    pub(in crate::root) generation_stage: TransactionGenerationStage,
    pub(in crate::root) error: Option<Arc<str>>,
    pub(in crate::root) result: Option<SendResult>,
}

macro_rules! impl_estimate_preview {
    ($form:ty) => {
        impl $form {
            /// Both the shortcut and the card button refresh only a visible, idle estimate.
            pub(in crate::root) fn take_estimate_for_refresh(
                &mut self,
            ) -> Option<PublicBroadcasterCostEstimate> {
                if self.generating
                    || self.estimating_cost
                    || !super::should_render_public_broadcaster_cost_preview(
                        self.delivery_mode,
                        self.result.is_some(),
                        self.error.is_some(),
                    )
                {
                    return None;
                }
                let estimate = self.cost_estimate.take()?;
                self.shown_broadcaster = None;
                Some(estimate)
            }

            /// Only the matching request may retire the preview. A later retry also sets
            /// `estimating_cost`, but must never bring back the quote this refresh replaced.
            pub(in crate::root) fn finish_broadcaster_estimate(
                &mut self,
                estimate_id: u64,
            ) -> bool {
                if self.estimate_id != estimate_id {
                    return false;
                }
                self.cost_estimate_pending = false;
                self.estimating_cost = false;
                self.replaced_estimate = None;
                true
            }

            /// During a manual Random refresh the preview belongs to the previous broadcaster.
            /// A separate editor estimate would make its own random choice.
            pub(super) fn can_edit_broadcaster_fee(&self) -> bool {
                let rerolling = self.broadcaster_choice == BroadcasterChoice::Random
                    && self.estimating_cost
                    && self.replaced_estimate.is_some();
                self.delivery_mode == DeliveryMode::PublicBroadcaster
                    && !self.generating
                    && self.gateway_execution.is_none()
                    && !rerolling
            }

            /// The card, fee editor and privacy hints follow the same displayed estimate.
            pub(in crate::root) fn preview_estimate(
                &self,
            ) -> Option<&PublicBroadcasterCostEstimate> {
                self.cost_estimate.as_ref().or_else(|| {
                    self.replaced_estimate
                        .as_ref()
                        .filter(|_| self.estimating_cost)
                })
            }
        }
    };
}

impl_estimate_preview!(SendFormState);
impl_estimate_preview!(UnshieldFormState);
