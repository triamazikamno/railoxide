use super::*;

pub(in crate::root) const PUBLIC_ACTION_RETRY_DEFAULT_FEE_WEI: u128 = 1_000_000_000;

#[derive(Clone)]
pub(in crate::root) struct PublicSendDraft {
    pub(in crate::root) gateway_execution: Option<wallet_ops::gateway::GatewayDraftExecution>,
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) asset: PublicAssetId,
    pub(in crate::root) asset_label: String,
    pub(in crate::root) asset_icon_path: Option<WalletIconSource>,
    pub(in crate::root) asset_decimals: Option<u8>,
    pub(in crate::root) public_account_uuid: Arc<str>,
    pub(in crate::root) public_account_label: String,
    pub(in crate::root) public_account_address: Address,
    pub(in crate::root) public_account_source: PublicAccountSource,
    pub(in crate::root) view_session: Arc<DesktopViewSession>,
    pub(in crate::root) vault_store: Arc<DesktopVaultStore>,
    pub(in crate::root) amount: U256,
    pub(in crate::root) recipient: Address,
    pub(in crate::root) intent: PublicTransactionIntent,
    pub(in crate::root) advanced_estimate: Option<PublicAdvancedTransactionEstimate>,
    /// The gas limit a transfer, wrap or unwrap's maximum fee was reviewed at, which it signs
    /// within. An advanced transaction's estimate bounds it instead.
    pub(in crate::root) reviewed_gas_limit: Option<u64>,
    pub(in crate::root) gas_fee: PublicActionGasFeeSelection,
    /// The editor selection before resolving Auto or a legacy transaction's zero tip.
    pub(in crate::root) selected_gas_fee: PublicActionGasFeeSelection,
    pub(in crate::root) fee_display: PublicActionFeeDisplay,
    /// The owner's operation client, which the submission uses.
    pub(in crate::root) operation: OperationHttpClientSlot,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum AdvancedPublicSendField {
    Destination,
    Value,
    Data,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum PublicSendKind {
    Transfer,
    ContractCall,
    Deploy,
}

impl PublicSendKind {
    pub(in crate::root) const fn is_advanced(self) -> bool {
        !matches!(self, Self::Transfer)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct AdvancedPublicSendValidationError {
    pub(in crate::root) field: AdvancedPublicSendField,
    pub(in crate::root) message: String,
}

pub(in crate::root) fn parse_advanced_public_send_intent(
    kind: PublicSendKind,
    destination: &str,
    value: &str,
    data: &str,
    native_decimals: Option<u8>,
) -> Result<PublicTransactionIntent, AdvancedPublicSendValidationError> {
    let to = match kind {
        PublicSendKind::Transfer => {
            return Err(AdvancedPublicSendValidationError {
                field: AdvancedPublicSendField::Destination,
                message: "Choose Contract call or Deploy.".to_string(),
            });
        }
        PublicSendKind::ContractCall => {
            let destination = destination.trim();
            if destination.is_empty() {
                return Err(AdvancedPublicSendValidationError {
                    field: AdvancedPublicSendField::Destination,
                    message: "Enter a destination address.".to_string(),
                });
            }
            Some(
                parse_address(destination).ok_or_else(|| AdvancedPublicSendValidationError {
                    field: AdvancedPublicSendField::Destination,
                    message: "Enter a valid EVM destination address.".to_string(),
                })?,
            )
        }
        PublicSendKind::Deploy => None,
    };
    let value = if value.trim().is_empty() {
        U256::ZERO
    } else {
        parse_send_amount(value, native_decimals).map_err(|error| {
            AdvancedPublicSendValidationError {
                field: AdvancedPublicSendField::Value,
                message: error.to_string(),
            }
        })?
    };
    let data = data.trim();
    let data = data
        .strip_prefix("0x")
        .or_else(|| data.strip_prefix("0X"))
        .unwrap_or(data);
    let data_label = if kind == PublicSendKind::Deploy {
        "Init code"
    } else {
        "Calldata"
    };
    if !data.len().is_multiple_of(2) {
        return Err(AdvancedPublicSendValidationError {
            field: AdvancedPublicSendField::Data,
            message: format!("{data_label} must contain an even number of hexadecimal characters."),
        });
    }
    let data = alloy::hex::decode(data).map(Bytes::from).map_err(|_| {
        AdvancedPublicSendValidationError {
            field: AdvancedPublicSendField::Data,
            message: format!("{data_label} must contain only hexadecimal characters."),
        }
    })?;
    if kind == PublicSendKind::Deploy && data.is_empty() {
        return Err(AdvancedPublicSendValidationError {
            field: AdvancedPublicSendField::Data,
            message: "Enter the contract init code.".to_string(),
        });
    }
    if kind == PublicSendKind::ContractCall && value.is_zero() && data.is_empty() {
        return Err(AdvancedPublicSendValidationError {
            field: AdvancedPublicSendField::Data,
            message: "Enter calldata or a native value.".to_string(),
        });
    }
    Ok(PublicTransactionIntent::Raw { to, value, data })
}

pub(in crate::root) const fn advanced_public_send_estimate_required_message(
    invalidated: bool,
) -> &'static str {
    if invalidated {
        "The request changed. Estimate gas again before authorizing."
    } else {
        "Estimate gas before you can authorize this transaction."
    }
}

pub(in crate::root) fn authorized_public_action_gas_fee_selection(
    selection: PublicActionGasFeeSelection,
    quote: Option<PublicActionGasFeeQuote>,
    profile: PublicShieldTransactionProfile,
    asset: PublicAssetId,
    chain_id: u64,
) -> Result<PublicActionGasFeeSelection, String> {
    match selection {
        PublicActionGasFeeSelection::Auto => {
            let quote = quote.ok_or_else(|| "Wait for the gas fee quote".to_string())?;
            let (max_fee_per_gas, max_priority_fee_per_gas) =
                if profile.uses_legacy_envelope(chain_id, asset) {
                    (quote.rpc_gas_price, 0)
                } else {
                    (
                        quote.suggested_max_fee_per_gas,
                        quote.suggested_max_priority_fee_per_gas,
                    )
                };
            Ok(PublicActionGasFeeSelection::Custom {
                max_fee_per_gas,
                max_priority_fee_per_gas,
            })
        }
        custom @ PublicActionGasFeeSelection::Custom { .. } => Ok(custom),
    }
}

pub(in crate::root) fn public_action_uses_railway_authorization_ceiling(
    mode: PublicActionMode,
    profile: PublicShieldTransactionProfile,
    asset: PublicAssetId,
    gas_fee_mode: PublicActionGasFeeMode,
) -> bool {
    mode == PublicActionMode::Shield
        && profile == PublicShieldTransactionProfile::Railway
        && matches!(asset, PublicAssetId::Erc20(_))
        && gas_fee_mode == PublicActionGasFeeMode::Auto
}

#[derive(Clone)]
pub(in crate::root) struct PublicShieldDraft {
    pub(in crate::root) gateway_execution: Option<wallet_ops::gateway::GatewayDraftExecution>,
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) asset: PublicAssetId,
    pub(in crate::root) asset_label: String,
    pub(in crate::root) asset_icon_path: Option<WalletIconSource>,
    pub(in crate::root) asset_decimals: Option<u8>,
    pub(in crate::root) public_account_uuid: Arc<str>,
    pub(in crate::root) public_account_label: String,
    pub(in crate::root) public_account_address: Address,
    pub(in crate::root) public_account_source: PublicAccountSource,
    pub(in crate::root) view_session: Arc<DesktopViewSession>,
    pub(in crate::root) vault_store: Arc<DesktopVaultStore>,
    pub(in crate::root) amount: U256,
    pub(in crate::root) profile: PublicShieldTransactionProfile,
    /// The approval mode the profile signs with: the chosen one, or Mimic Railway's own.
    pub(in crate::root) approval_mode: PublicShieldApprovalMode,
    /// Required for a stealth-route native shield, and bound to this draft's inputs. A native
    /// shield without one takes the Railoxide wrap fallback.
    pub(in crate::root) native_preparation: Option<Arc<NativeShieldPreparation>>,
    /// The native shield's stealth-account operation, which a Ledger or Trezor wallet
    /// approves before submission.
    pub(in crate::root) native_operation: Option<wallet_ops::vault::ExecutorOperationId>,
    /// The wrap, approval and Shield gas limits the maximum fee was reviewed at, which each
    /// step signs within. A stealth-route native shield's preparation bounds it instead.
    pub(in crate::root) reviewed_gas_limits: Option<(u64, u64, u64)>,
    pub(in crate::root) gas_fee: PublicActionGasFeeSelection,
    pub(in crate::root) gas_fee_mode: PublicActionGasFeeMode,
    pub(in crate::root) authorized_fee_ceiling: PublicActionGasFeeSelection,
    pub(in crate::root) fee_display: PublicActionFeeDisplay,
    /// The owner's operation client, which the submission uses.
    pub(in crate::root) operation: OperationHttpClientSlot,
}

/// The asset and profile a Shield gas quote was requested for.
pub(in crate::root) type PublicShieldRoute = (PublicAssetId, PublicShieldTransactionProfile);

/// The Shield quote, only when it was admitted for the current route.
pub(in crate::root) fn public_shield_quote_for_route(
    quote: Option<PublicActionGasFeeQuote>,
    quoted_route: Option<PublicShieldRoute>,
    current_route: PublicShieldRoute,
) -> Option<PublicActionGasFeeQuote> {
    quote.filter(|_| quoted_route == Some(current_route))
}

/// The stealth route needs a software payer. A Ledger or Trezor wallet's stealth-account
/// approval admits only a software or imported one, as for a self-broadcast executor unshield.
pub(in crate::root) const fn native_shield_payer(
    source: PublicAccountSource,
    wallet_is_hardware: bool,
) -> NativeShieldPayer {
    match source {
        PublicAccountSource::HardwareDerived => NativeShieldPayer::Hardware,
        PublicAccountSource::ExecutorDerived(_) if wallet_is_hardware => {
            NativeShieldPayer::HardwareWallet
        }
        _ => NativeShieldPayer::Software,
    }
}

/// Expected and maximum cost of a prepared stealth-route native shield: its raw estimate and
/// its buffered signing limit priced with the selected fee in `profile`.
pub(in crate::root) fn native_shield_gas_cost_projection(
    chain_id: u64,
    profile: PublicShieldTransactionProfile,
    raw_gas_limit: u64,
    gas_limit: u64,
    selection: PublicActionGasFeeSelection,
    quote: Option<PublicActionGasFeeQuote>,
) -> Option<Eip1559GasCostProjection> {
    // As in fee resolution, a custom fee without a quote is priced at its own cap.
    let quote = quote.or_else(|| match selection {
        PublicActionGasFeeSelection::Custom {
            max_fee_per_gas, ..
        } => Some(PublicActionGasFeeQuote::from_rpc_gas_price(max_fee_per_gas)),
        PublicActionGasFeeSelection::Auto => None,
    })?;
    let resolved = resolve_public_action_gas_fee(
        chain_id,
        profile,
        PublicAssetId::Native,
        selection,
        Some(quote),
    )
    .ok()?;
    // Decimals only scale the USD values, which are not requested here.
    let projection = project_public_action_fee(
        raw_gas_limit,
        gas_limit,
        quote,
        resolved,
        PublicActionFeeSource::NetworkSimulation,
        None,
        18,
    );
    Some(Eip1559GasCostProjection {
        expected_fee_per_gas: projection.expected_fee_per_gas,
        maximum_fee_per_gas: projection.max_fee_per_gas,
        expected_cost: projection.expected_gas_cost,
        maximum_cost: projection.maximum_gas_cost,
    })
}

/// What a stealth-route native shield preparation is bound to. Any change makes it stale.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct NativeShieldKey {
    pub(in crate::root) wallet_id: Option<Arc<str>>,
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) public_account_uuid: Arc<str>,
    pub(in crate::root) profile: PublicShieldTransactionProfile,
    pub(in crate::root) amount: U256,
}

/// The fee a native Max estimate is requested with, by route.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) enum PublicMaxFee {
    /// The editor's selection; under Auto the wrap estimate fetches its own quote.
    Wrap(PublicActionGasFeeSelection),
    /// The stealth preparation's fee cap, resolved from the form quote under Auto.
    Stealth { max_fee_per_gas: u128 },
}

/// What a pending native Max is bound to. Any change means its result no longer applies.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct PublicMaxKey {
    pub(in crate::root) wallet_id: Option<Arc<str>>,
    pub(in crate::root) chain_id: u64,
    pub(in crate::root) mode: PublicActionMode,
    pub(in crate::root) public_account_uuid: Arc<str>,
    pub(in crate::root) profile: PublicShieldTransactionProfile,
    pub(in crate::root) fee: PublicMaxFee,
    /// The native balance the Max computes from.
    pub(in crate::root) balance: U256,
}

/// The stealth-account operation of a native shield of `key`, bound in `bound`. A native
/// shield sent again with the same inputs reuses its stealth account, in either profile.
pub(in crate::root) fn bind_native_shield_operation(
    bound: &mut Option<(NativeShieldKey, wallet_ops::vault::ExecutorOperationId)>,
    key: NativeShieldKey,
) -> Result<wallet_ops::vault::ExecutorOperationId, wallet_ops::vault::ExecutorStoreError> {
    let same_action = |current: &NativeShieldKey| {
        NativeShieldKey {
            profile: key.profile,
            ..current.clone()
        } == key
    };
    let operation = match bound.as_ref().filter(|(current, _)| same_action(current)) {
        Some((_, operation)) => *operation,
        None => wallet_ops::vault::ExecutorOperationId::random()?,
    };
    *bound = Some((key, operation));
    Ok(operation)
}

/// The current stealth-route native shield preparation of the Shield form. Every start or
/// invalidation advances the generation, so a late completion of an earlier request is ignored.
pub(in crate::root) struct NativeShieldPreparationState<T = Arc<NativeShieldPreparation>> {
    pub(in crate::root) generation: u64,
    pub(in crate::root) pending: bool,
    outcome: Option<(NativeShieldKey, Result<T, Arc<str>>)>,
}

impl<T> Default for NativeShieldPreparationState<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            pending: false,
            outcome: None,
        }
    }
}

impl<T> NativeShieldPreparationState<T> {
    pub(in crate::root) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = false;
        self.outcome = None;
    }

    pub(in crate::root) fn begin(&mut self) -> u64 {
        self.invalidate();
        self.pending = true;
        self.generation
    }

    /// Admits `result` only for the latest request and only while `key` is still the form's.
    pub(in crate::root) fn complete(
        &mut self,
        generation: u64,
        key: NativeShieldKey,
        current: Option<&NativeShieldKey>,
        result: Result<T, Arc<str>>,
    ) -> bool {
        if generation != self.generation || current != Some(&key) {
            return false;
        }
        self.pending = false;
        self.outcome = Some((key, result));
        true
    }

    pub(in crate::root) fn prepared(&self, current: Option<&NativeShieldKey>) -> Option<&T> {
        match &self.outcome {
            Some((key, Ok(prepared))) if Some(key) == current => Some(prepared),
            _ => None,
        }
    }

    pub(in crate::root) fn error(&self, current: Option<&NativeShieldKey>) -> Option<&Arc<str>> {
        match &self.outcome {
            Some((key, Err(error))) if Some(key) == current => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct PublicActionFeeDisplay {
    pub(in crate::root) gas_limit: Option<u64>,
    pub(in crate::root) expected_gas_cost: Option<String>,
    pub(in crate::root) maximum_gas_cost: Option<String>,
    pub(in crate::root) show_maximum_gas_cost: bool,
    pub(in crate::root) protocol_fee: Option<String>,
}

impl PublicActionFeeDisplay {
    pub(in crate::root) fn from_estimate(
        chain: Option<&wallet_ops::settings::EffectiveChainConfig>,
        gas_cost: Option<Eip1559GasCostProjection>,
        gas_limit: Option<u64>,
        protocol_fee: Option<(PublicAssetId, U256)>,
        registry: &wallet_ops::settings::EffectiveTokenRegistry,
        anchors: &wallet_ops::TokenAnchorRateCache,
    ) -> Self {
        let Some(chain) = chain else {
            return Self {
                gas_limit: None,
                expected_gas_cost: None,
                maximum_gas_cost: None,
                show_maximum_gas_cost: false,
                protocol_fee: None,
            };
        };
        let chain_id = chain.chain_id;
        let format_gas_cost = |cost| {
            format_value_with_usd_label(
                chain.native_currency.format_amount(cost),
                cost,
                Some(chain.native_currency.decimals),
                anchors.cached_native_usd_micro_value(chain_id, cost),
                false,
            )
        };
        Self {
            gas_limit,
            expected_gas_cost: gas_cost.map(|cost| format_gas_cost(cost.expected_cost)),
            maximum_gas_cost: gas_cost.map(|cost| format_gas_cost(cost.maximum_cost)),
            show_maximum_gas_cost: gas_cost.is_some_and(|cost| {
                public_action_maximum_gas_cost_is_significant(cost.expected_cost, cost.maximum_cost)
            }),
            protocol_fee: protocol_fee.map(|(asset, amount)| {
                let (token_value, usd_micro_value) = match asset {
                    PublicAssetId::Native => (
                        chain.native_currency.format_amount(amount),
                        anchors.cached_native_usd_micro_value(chain_id, amount),
                    ),
                    PublicAssetId::Erc20(token) => (
                        format_token_amount_for_display(chain_id, token, amount, Some(registry)),
                        anchors.cached_token_usd_micro_value(chain_id, token, amount),
                    ),
                };
                format_value_with_usd_label(
                    token_value,
                    amount,
                    public_asset_decimals(Some(chain), asset, Some(registry)),
                    usd_micro_value,
                    false,
                )
            }),
        }
    }

    pub(in crate::root) fn visible_maximum_gas_cost(&self) -> Option<&str> {
        self.show_maximum_gas_cost
            .then_some(self.maximum_gas_cost.as_deref())
            .flatten()
    }
}

pub(in crate::root) fn public_send_authorization_summary(
    draft: &PublicSendDraft,
) -> SpendAuthorizationSummary {
    if let Some(metadata) = advanced_public_send_review_metadata(&draft.intent) {
        let payload_label = if metadata.action_type == "Contract creation" {
            "init code"
        } else {
            "calldata"
        };
        let full_data = metadata.full_data.clone();
        let estimate = draft
            .advanced_estimate
            .as_ref()
            .expect("advanced Public Send draft has an estimate");
        let mut rows = vec![
            SpendAuthorizationSummaryRow::new("Type", metadata.action_type),
            SpendAuthorizationSummaryRow::new("From", draft.public_account_label.clone()),
            SpendAuthorizationSummaryRow::new("Destination", metadata.destination),
            SpendAuthorizationSummaryRow::new(
                "Native value",
                format!(
                    "{} {}",
                    railgun_ui::group_thousands(&format_send_amount_input(
                        metadata.value,
                        draft.asset_decimals
                    )),
                    draft.asset_label
                ),
            )
            .with_icon(draft.asset_icon_path.clone()),
            SpendAuthorizationSummaryRow::new(
                "Data length",
                format_advanced_data_length(metadata.data_length),
            ),
        ];
        if let Some(selector) = metadata.selector {
            rows.push(SpendAuthorizationSummaryRow::new("Selector", selector));
        }
        rows.extend([
            SpendAuthorizationSummaryRow::new("Data hash", metadata.data_hash),
            SpendAuthorizationSummaryRow::new("Gas limit", format_gas_limit(estimate.gas_limit)),
            SpendAuthorizationSummaryRow::new(
                "Expected gas cost",
                draft
                    .fee_display
                    .expected_gas_cost
                    .clone()
                    .expect("advanced Public Send draft has an expected gas-cost display"),
            ),
        ]);
        if let Some(maximum_gas_cost) = draft.fee_display.visible_maximum_gas_cost() {
            rows.push(SpendAuthorizationSummaryRow::new(
                "Maximum gas cost",
                maximum_gas_cost,
            ));
        }
        return SpendAuthorizationSummary::new(
            "Advanced public transaction",
            public_send_authorization_detail(draft.public_account_source, "public send"),
            rows,
        )
        .with_warnings(advanced_public_send_warnings(draft.public_account_source))
        .with_payload(payload_label, full_data)
        .requiring_explicit_review();
    }
    let (title, action, address_label) = match draft.intent {
        PublicTransactionIntent::WrapNative { .. } => ("Public wrap", "public wrap", "Contract"),
        PublicTransactionIntent::UnwrapNative { .. } => {
            ("Public unwrap", "public unwrap", "Contract")
        }
        PublicTransactionIntent::Transfer { .. } | PublicTransactionIntent::Raw { .. } => {
            ("Public send", "public send", "Recipient")
        }
    };
    // A wrap or unwrap draft's recipient is the wrapped native contract it calls.
    let mut rows = vec![
        SpendAuthorizationSummaryRow::new("Amount", public_action_amount_label(draft))
            .with_icon(draft.asset_icon_path.clone()),
        SpendAuthorizationSummaryRow::new("From", draft.public_account_label.clone()),
        SpendAuthorizationSummaryRow::new(address_label, draft.recipient.to_checksum(None))
            .with_shortened_copyable(),
    ];
    rows.extend(public_action_authorization_fee_rows(&draft.fee_display));
    SpendAuthorizationSummary::new(
        title,
        public_send_authorization_detail(draft.public_account_source, action),
        rows,
    )
}

pub(in crate::root) fn format_advanced_data_length(data_length: usize) -> String {
    let unit = if data_length == 1 { "byte" } else { "bytes" };
    format!("{data_length} {unit}")
}

pub(in crate::root) fn format_gas_limit(gas_limit: u64) -> String {
    let mut formatted = gas_limit.to_string();
    let mut separator_index = formatted.len().saturating_sub(3);
    while separator_index > 0 {
        formatted.insert(separator_index, ',');
        separator_index = separator_index.saturating_sub(3);
    }
    formatted
}

pub(in crate::root) fn advanced_public_send_warnings(source: PublicAccountSource) -> Vec<Arc<str>> {
    let mut warnings = vec![Arc::from(
        "Arbitrary transaction data can transfer assets, grant allowances, or execute unknown code. Verify the destination and full payload independently.",
    )];
    if source == PublicAccountSource::HardwareDerived {
        warnings.push(Arc::from(
            "Your hardware wallet may require blind signing and may not display or decode the complete transaction data.",
        ));
    }
    warnings
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct AdvancedPublicSendReviewMetadata {
    pub(in crate::root) action_type: &'static str,
    pub(in crate::root) destination: String,
    pub(in crate::root) value: U256,
    pub(in crate::root) data_length: usize,
    pub(in crate::root) selector: Option<String>,
    pub(in crate::root) data_hash: String,
    pub(in crate::root) full_data: String,
}

pub(in crate::root) fn advanced_public_send_review_metadata(
    intent: &PublicTransactionIntent,
) -> Option<AdvancedPublicSendReviewMetadata> {
    let PublicTransactionIntent::Raw { to, value, data } = intent else {
        return None;
    };
    let selector =
        (to.is_some() && data.len() >= 4).then(|| alloy::hex::encode_prefixed(&data[..4]));
    Some(AdvancedPublicSendReviewMetadata {
        action_type: if to.is_some() {
            "Contract call"
        } else {
            "Contract creation"
        },
        destination: to.map_or_else(|| "New contract".to_string(), |to| to.to_checksum(None)),
        value: *value,
        data_length: data.len(),
        selector,
        data_hash: alloy::hex::encode_prefixed(keccak256(data)),
        full_data: alloy::hex::encode_prefixed(data),
    })
}

pub(in crate::root) fn public_shield_authorization_summary(
    draft: &PublicShieldDraft,
) -> SpendAuthorizationSummary {
    let mut rows = Vec::new();
    if let Some(gas_limit) = draft.fee_display.gas_limit {
        rows.push(SpendAuthorizationSummaryRow::new(
            "Gas limit",
            format_gas_limit(gas_limit),
        ));
    }
    rows.extend([
        SpendAuthorizationSummaryRow::new("Amount", public_shield_amount_label(draft))
            .with_icon(draft.asset_icon_path.clone()),
        SpendAuthorizationSummaryRow::new("From", draft.public_account_label.clone()),
    ]);
    // Only an ERC-20 shield or a native wrap fallback may sign an approval.
    if draft.asset != PublicAssetId::Native || draft.native_preparation.is_none() {
        rows.push(SpendAuthorizationSummaryRow::new(
            "Approval",
            public_shield_approval_label(draft.approval_mode),
        ));
    }
    rows.extend(public_action_authorization_fee_rows(&draft.fee_display));
    SpendAuthorizationSummary::new(
        "Public shield",
        public_shield_authorization_detail(draft.public_account_source),
        rows,
    )
}

const fn public_shield_approval_label(mode: PublicShieldApprovalMode) -> &'static str {
    match mode {
        PublicShieldApprovalMode::Exact => "Exact amount",
        PublicShieldApprovalMode::UnlimitedWhenShort => "Unlimited, only if the allowance is short",
    }
}

fn public_action_authorization_fee_rows(
    display: &PublicActionFeeDisplay,
) -> Vec<SpendAuthorizationSummaryRow> {
    let mut rows = vec![SpendAuthorizationSummaryRow::new(
        "Expected gas cost",
        display
            .expected_gas_cost
            .as_deref()
            .unwrap_or("Unavailable"),
    )];
    if let Some(maximum_gas_cost) = display.visible_maximum_gas_cost() {
        rows.push(SpendAuthorizationSummaryRow::new(
            "Maximum gas cost",
            maximum_gas_cost,
        ));
    }
    if let Some(protocol_fee) = display.protocol_fee.as_deref() {
        rows.push(SpendAuthorizationSummaryRow::new(
            public_action_protocol_fee_label(RAILGUN_PROTOCOL_FEE_BPS),
            protocol_fee,
        ));
    }
    rows
}

pub(in crate::root) fn public_send_authorization_detail(
    source: PublicAccountSource,
    action: &str,
) -> String {
    match source {
        PublicAccountSource::HardwareDerived => format!(
            "Connect your hardware wallet and approve the {action} transaction on the device. No EVM private key is stored in the vault."
        ),
        PublicAccountSource::Derived
        | PublicAccountSource::Imported
        | PublicAccountSource::ExecutorDerived(_) => {
            format!("Review this {action} before authorizing it.")
        }
    }
}

pub(in crate::root) const fn public_shield_authorization_detail(
    source: PublicAccountSource,
) -> &'static str {
    match source {
        PublicAccountSource::HardwareDerived => {
            "Connect your hardware wallet and approve the shield key message plus public shield transactions on the device. No EVM private key is stored in the vault."
        }
        PublicAccountSource::Derived
        | PublicAccountSource::Imported
        | PublicAccountSource::ExecutorDerived(_) => {
            "Review this public shield before authorizing it."
        }
    }
}

pub(in crate::root) fn public_action_amount_label(draft: &PublicSendDraft) -> String {
    format!(
        "{} {}",
        railgun_ui::group_thousands(&format_send_amount_input(
            draft.amount,
            draft.asset_decimals
        )),
        draft.asset_label
    )
}

pub(in crate::root) fn public_shield_amount_label(draft: &PublicShieldDraft) -> String {
    format!(
        "{} {}",
        railgun_ui::group_thousands(&format_send_amount_input(
            draft.amount,
            draft.asset_decimals
        )),
        draft.asset_label
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum PublicActionMode {
    Shield,
    Send,
    Wrap,
    Unwrap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum PublicActionStepStatus {
    NotStarted,
    Pending,
    Done,
    Warning,
    Error,
    Stopped,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum PublicActionProgressLifecycle {
    Clear,
    Active,
    DialogReplacedWhileConfirmedHistoryRemains,
}

pub(in crate::root) const fn public_action_progress_handoff_lifecycle(
    confirmed_history_remains: bool,
) -> Option<PublicActionProgressLifecycle> {
    if confirmed_history_remains {
        Some(PublicActionProgressLifecycle::DialogReplacedWhileConfirmedHistoryRemains)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) struct PublicActionStepInterval {
    pub(in crate::root) start: U256,
    pub(in crate::root) end: U256,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct PublicActionStepState {
    pub(in crate::root) step: PublicActionProgressStep,
    pub(in crate::root) status: PublicActionStepStatus,
    pub(in crate::root) tx_hash: Option<Arc<str>>,
    pub(in crate::root) message: Option<Arc<str>>,
    pub(in crate::root) interval: Option<PublicActionStepInterval>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct PublicActionFeeAuthorizationReview {
    pub(in crate::root) step: PublicActionProgressStep,
    pub(in crate::root) max_fee_per_gas: u128,
    pub(in crate::root) max_priority_fee_per_gas: u128,
    pub(in crate::root) message: Arc<str>,
}

pub(in crate::root) fn public_action_fee_authorization_review(
    step: PublicActionProgressStep,
    max_fee_per_gas: u128,
    max_priority_fee_per_gas: u128,
    message: String,
) -> PublicActionFeeAuthorizationReview {
    PublicActionFeeAuthorizationReview {
        step,
        max_fee_per_gas,
        max_priority_fee_per_gas,
        message: Arc::from(message),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum ProgressFooterAction {
    Stop,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum ProgressDialogCloseBehavior {
    TopOnly,
    TopAndClear,
    AllAndClear,
}

pub(in crate::root) const STOPPED_PROGRESS_MESSAGE: &str =
    "Stopped locally. Already-submitted network work may continue.";

pub(in crate::root) const fn progress_footer_action(
    stop_available: bool,
    terminal: bool,
) -> ProgressFooterAction {
    if stop_available && !terminal {
        ProgressFooterAction::Stop
    } else {
        ProgressFooterAction::Close
    }
}

pub(in crate::root) const fn progress_dialog_close_behavior(
    successful: bool,
    stopped: bool,
) -> ProgressDialogCloseBehavior {
    if successful {
        ProgressDialogCloseBehavior::AllAndClear
    } else if stopped {
        ProgressDialogCloseBehavior::TopAndClear
    } else {
        ProgressDialogCloseBehavior::TopOnly
    }
}

pub(in crate::root) const fn public_action_step_is_final_handoff(
    mode: PublicActionMode,
    step: PublicActionProgressStep,
) -> bool {
    matches!(
        step,
        PublicActionProgressStep::Sponsor
            | PublicActionProgressStep::Unsponsor
            | PublicActionProgressStep::CallVote
            | PublicActionProgressStep::Vote
            | PublicActionProgressStep::Stake
            | PublicActionProgressStep::Delegate
            | PublicActionProgressStep::Unlock
            | PublicActionProgressStep::PrincipalClaim
            | PublicActionProgressStep::RewardClaim(_)
    ) || match mode {
        PublicActionMode::Shield => matches!(step, PublicActionProgressStep::Shield),
        PublicActionMode::Send => matches!(step, PublicActionProgressStep::Send),
        PublicActionMode::Wrap => matches!(step, PublicActionProgressStep::Wrap),
        PublicActionMode::Unwrap => matches!(step, PublicActionProgressStep::Unwrap),
    }
}

pub(in crate::root) fn public_action_step_is_final_handoff_for_steps(
    mode: PublicActionMode,
    step: PublicActionProgressStep,
    steps: &[PublicActionStepState],
) -> bool {
    steps.last().map_or_else(
        || public_action_step_is_final_handoff(mode, step),
        |last| last.step == step,
    )
}

pub(in crate::root) const fn public_action_accepts_update(
    current_generation: u64,
    update_generation: u64,
    stopped: bool,
) -> bool {
    current_generation == update_generation && !stopped
}

pub(in crate::root) fn public_action_progress_footer_action(
    stop_available: bool,
    command_available: bool,
    steps: &[PublicActionStepState],
) -> ProgressFooterAction {
    // A failed attempt can still be waiting for a retry command. Keep Stop available
    // until the final handoff, just as for a pending step.
    let retry_pending = steps
        .iter()
        .any(|step| public_action_discard_attempt_available(command_available, step));
    progress_footer_action(
        stop_available,
        public_action_progress_is_terminal(steps) && !retry_pending,
    )
}

pub(in crate::root) fn public_action_progress_is_terminal(steps: &[PublicActionStepState]) -> bool {
    !steps.is_empty()
        && (steps
            .iter()
            .all(|step| step.status == PublicActionStepStatus::Done)
            || steps.iter().any(|step| {
                matches!(
                    step.status,
                    PublicActionStepStatus::Error | PublicActionStepStatus::Stopped
                )
            }))
}

pub(in crate::root) fn public_action_progress_is_successful(
    steps: &[PublicActionStepState],
) -> bool {
    !steps.is_empty()
        && steps
            .iter()
            .all(|step| step.status == PublicActionStepStatus::Done)
}

pub(in crate::root) const fn public_action_discard_attempt_available(
    command_available: bool,
    step: &PublicActionStepState,
) -> bool {
    command_available && matches!(step.status, PublicActionStepStatus::Error)
}

pub(in crate::root) fn mark_public_action_active_step_stopped(
    steps: &mut [PublicActionStepState],
) -> bool {
    let step_index = steps
        .iter()
        .position(|step| step.status == PublicActionStepStatus::Pending)
        .or_else(|| {
            steps
                .iter()
                .position(|step| step.status == PublicActionStepStatus::Error)
        })
        .or_else(|| {
            steps
                .iter()
                .rposition(|step| step.status == PublicActionStepStatus::NotStarted)
        });
    let Some(step_index) = step_index else {
        return false;
    };
    let step = &mut steps[step_index];
    step.status = PublicActionStepStatus::Stopped;
    step.message = Some(Arc::from(STOPPED_PROGRESS_MESSAGE));
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum PublicActionGasRetryKind {
    RetryStep,
    RetryEstimate,
    SpeedUp,
    FeeAuthorization,
}

pub(in crate::root) struct PublicActionGasRetryDialogContent {
    pub(in crate::root) root: Entity<WalletRoot>,
    pub(in crate::root) generation: u64,
    pub(in crate::root) retry_kind: PublicActionGasRetryKind,
    pub(in crate::root) gas_inputs: GasRetryInputs,
    pub(in crate::root) error: Option<Arc<str>>,
}

impl PublicActionGasRetryDialogContent {
    pub(in crate::root) fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (max_fee, max_tip) = match self.gas_inputs.parse(cx) {
            Ok(values) => values,
            Err(error) => {
                self.error = Some(Arc::from(error));
                cx.notify();
                return;
            }
        };
        self.root.update(cx, |root, cx| {
            root.submit_public_action_gas_retry(
                self.generation,
                self.retry_kind,
                max_fee,
                max_tip,
                cx,
            );
        });
        window.close_dialog(cx);
    }

    pub(in crate::root) fn new(
        root: Entity<WalletRoot>,
        generation: u64,
        retry_kind: PublicActionGasRetryKind,
        initial_max_fee_per_gas: u128,
        initial_max_priority_fee_per_gas: u128,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let gas_inputs = GasRetryInputs::new(
            initial_max_fee_per_gas,
            initial_max_priority_fee_per_gas,
            window,
            cx,
        );
        cx.observe(&root, |_this, _root, cx| cx.notify()).detach();
        gas_inputs.subscribe_clear_error(cx, |this, cx| {
            this.error = None;
            cx.notify();
        });
        Self {
            root,
            generation,
            retry_kind,
            gas_inputs,
            error: None,
        }
    }
}

impl gpui::Render for PublicActionGasRetryDialogContent {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let title = match self.retry_kind {
            PublicActionGasRetryKind::RetryStep => "Retry step",
            PublicActionGasRetryKind::RetryEstimate => "Retry with custom gas",
            PublicActionGasRetryKind::SpeedUp => "Speed up transaction",
            PublicActionGasRetryKind::FeeAuthorization => "Authorize and continue",
        };
        let detail = match self.retry_kind {
            PublicActionGasRetryKind::RetryStep => {
                "Retry this Public action step using the current gas fee values."
            }
            PublicActionGasRetryKind::RetryEstimate => {
                "Retry this Public action step using these EIP-1559 fee values."
            }
            PublicActionGasRetryKind::SpeedUp => {
                "Uses the same nonce to replace the pending transaction. Values are prefilled +12.5%."
            }
            PublicActionGasRetryKind::FeeAuthorization => {
                "Network fees changed. Review the updated Railway Standard fee to continue."
            }
        };
        let retry_kind = self.retry_kind;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(app_strong_text(title))
            .child(app_muted_text(detail).whitespace_normal())
            .child(self.gas_inputs.render_fields())
            .when_some(self.error.as_ref(), |this, error| {
                this.child(app_muted_text(error.to_string()).text_color(rgb(theme::DANGER)))
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        app_button("public-action-gas-retry-cancel", "Cancel")
                            .flex_none()
                            .on_click(move |_event, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        app_button(
                            "public-action-gas-retry-confirm",
                            if retry_kind == PublicActionGasRetryKind::FeeAuthorization {
                                "Authorize and continue"
                            } else {
                                "Submit"
                            },
                        )
                        .primary()
                        .flex_none()
                        .on_click(cx.listener(
                            |this, _event, window, cx| {
                                this.submit(window, cx);
                            },
                        )),
                    ),
            )
    }
}
