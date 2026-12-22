use super::*;

const SELF_BROADCAST_PLAN_DEBOUNCE: Duration = Duration::from_millis(200);

pub(in crate::root) fn private_action_input(state: &Entity<InputState>) -> Input {
    ui::controls::app_input_base(state)
        .px(px(12.0))
        .py(px(8.0))
        .bg(rgb(theme::SURFACE))
}

pub(in crate::root) fn private_action_amount_input(
    state: &Entity<InputState>,
    generating: bool,
    submit_enabled: bool,
    submit: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    ui::private_action::amount_input(state, generating, submit_enabled, submit)
}

pub(in crate::root) fn set_programmatic_amount_input_value(
    input: &Entity<InputState>,
    value: String,
    window: &mut Window,
    cx: &mut Context<'_, WalletRoot>,
) {
    input.update(cx, |input, cx| {
        input.set_value(value, window, cx);
        input.set_cursor_position(Position::new(0, 0), window, cx);
    });
}

pub(in crate::root) fn private_action_title_row(
    action: &'static str,
    label: &str,
    icon_path: Option<WalletIconSource>,
    asset_select: Option<Entity<SelectState<SearchableVec<PrivateActionAssetSelectItem>>>>,
    asset_select_disabled: bool,
) -> gpui::Div {
    let row = div().flex().items_center().gap_1().child(action);
    if let Some(asset_select) = asset_select {
        row.child(private_action_asset_title_select(
            &asset_select,
            asset_select_disabled,
        ))
    } else {
        row.child(token_label_row(
            SharedString::from(label.to_owned()),
            icon_path,
            px(20.0),
        ))
    }
}

pub(in crate::root) fn send_element_id(key: UnshieldAssetKey, action: &str) -> SharedString {
    SharedString::from(format!(
        "wallet-send-{}-{}-{action}",
        key.chain_id,
        key.token.to_checksum(None)
    ))
}

pub(in crate::root) fn unshield_element_id(key: UnshieldAssetKey, action: &str) -> SharedString {
    SharedString::from(format!(
        "wallet-unshield-{}-{}-{action}",
        key.chain_id,
        key.token.to_checksum(None)
    ))
}

pub(in crate::root) fn delivery_element_id(
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    action: &str,
) -> SharedString {
    match kind {
        DeliveryFormKind::Send => send_element_id(key, action),
        DeliveryFormKind::Unshield => unshield_element_id(key, action),
    }
}

pub(in crate::root) fn format_form_error_for_asset(
    error: &str,
    asset: &UnshieldAsset,
    fee_token: Address,
    registry: Option<&EffectiveTokenRegistry>,
) -> String {
    if let Some(balance_error) = form_error_public_broadcaster_fee_token_balance(error) {
        let available = format_exact_token_amount_for_display(
            asset.chain_id,
            fee_token,
            balance_error.max_spendable,
            registry,
        );
        if let Some(required_fee) = balance_error.required_fee {
            let required = format_exact_token_amount_for_display(
                asset.chain_id,
                fee_token,
                required_fee,
                registry,
            );
            let shortfall = format_exact_token_amount_for_display(
                asset.chain_id,
                fee_token,
                required_fee.saturating_sub(balance_error.max_spendable),
                registry,
            );
            return format!(
                "Transaction fee exceeds available fee-token balance. Required fee: {required}; available: {available}; short by: {shortfall}. Choose a fee token with more spendable balance or a lower-fee broadcaster."
            );
        }
        return format!(
            "Transaction fee exceeds available fee-token balance: {available}. Choose a fee token with more spendable balance or a lower-fee broadcaster."
        );
    }

    if let Some(max_spendable) = form_error_public_broadcaster_max_entered_amount(error) {
        return format!(
            "Max POI-verified entered amount for public broadcaster: {}. Try a smaller amount or switch fee mode.",
            format_exact_asset_amount_for_display(max_spendable, asset)
        );
    }

    if let Some(max_spendable) = form_error_max_immediately_spendable(error) {
        return format!(
            "Amount exceeds max POI-verified amount for public broadcaster: {}. Try a smaller amount or switch fee mode.",
            format_exact_asset_amount_for_display(max_spendable, asset)
        );
    }

    match error {
        "entered amount must be greater than the broadcaster fee" => format!(
            "Entered amount must be greater than the transaction fee for {}. Choose add fee on top or enter a larger amount.",
            asset.label
        ),
        _ => error.to_string(),
    }
}

/// Desktop forms show one message for a maximum the spend can't use, since the reported value
/// doesn't say whether notes, the fee or locks caused it. Browser drafts keep
/// `format_form_error_for_asset`.
pub(in crate::root) fn format_desktop_form_error(
    error: &str,
    asset: &UnshieldAsset,
    fee_token: Address,
    deducted_custom_fee: Option<U256>,
    registry: Option<&EffectiveTokenRegistry>,
) -> String {
    if form_error_public_broadcaster_max_entered_amount(error)
        .is_some_and(|max| unusable_reported_max(max, deducted_custom_fee))
    {
        return "Spendable POI-verified notes can't fund this payment and its broadcaster fee right now.".to_owned();
    }
    format_form_error_for_asset(error, asset, fee_token, registry)
}

/// A reported maximum entered amount that leaves nothing for the payment.
pub(in crate::root) fn unusable_reported_max(max: U256, deducted_custom_fee: Option<U256>) -> bool {
    max.is_zero() || deducted_custom_fee.is_some_and(|fee| max <= fee)
}

/// The custom fee taken out of the entered amount, when it is paid in the action token.
pub(in crate::root) fn deducted_same_token_custom_fee(
    action_token: Address,
    fee_token: Address,
    fee_mode: FeeHandlingMode,
    custom_fee_amount: Option<U256>,
) -> Option<U256> {
    custom_fee_amount
        .filter(|_| action_token == fee_token && fee_mode == FeeHandlingMode::DeductFromAmount)
}

/// The reported maximum entered amount a broadcaster form lowers its amount to, unless the
/// spend can't use it.
fn adjustable_reported_max(
    error: Option<&str>,
    action_token: Address,
    fee_token: Address,
    fee_mode: FeeHandlingMode,
    custom_fee_amount: Option<U256>,
) -> Option<U256> {
    let max = form_error_public_broadcaster_max_entered_amount(error?)?;
    let deducted_fee =
        deducted_same_token_custom_fee(action_token, fee_token, fee_mode, custom_fee_amount);
    (!unusable_reported_max(max, deducted_fee)).then_some(max)
}

struct PublicBroadcasterFeeTokenBalanceError {
    max_spendable: U256,
    required_fee: Option<U256>,
}

pub(in crate::root) fn format_exact_asset_amount_for_display(
    amount: U256,
    asset: &UnshieldAsset,
) -> String {
    asset.decimals.map_or_else(
        || format!("{amount} raw token units"),
        |decimals| {
            format!(
                "{} {}",
                railgun_ui::group_thousands(&format_send_amount_input(amount, Some(decimals))),
                asset.label
            )
        },
    )
}

pub(in crate::root) fn form_error_clears_public_broadcaster_cost_estimate(
    _kind: DeliveryFormKind,
    error: &str,
) -> bool {
    !is_spend_authorization_failure_error(error)
}

pub(in crate::root) fn send_public_broadcaster_estimate_input_error(
    recipient: &str,
    amount_raw: &str,
    asset: &UnshieldAsset,
) -> Option<String> {
    let recipient = recipient.trim();
    if !recipient.is_empty()
        && let Err(error) = parse_railgun_recipient(recipient)
    {
        return Some(error.to_string());
    }
    private_action_amount_input_error(amount_raw, asset, parse_send_amount)
}

pub(in crate::root) fn unshield_public_broadcaster_estimate_input_error(
    recipient: &str,
    amount_raw: &str,
    asset: &UnshieldAsset,
) -> Option<String> {
    let recipient = recipient.trim();
    if !recipient.is_empty() && recipient.parse::<Address>().is_err() {
        return Some("Enter a valid public EVM recipient address".to_string());
    }
    private_action_amount_input_error(amount_raw, asset, parse_unshield_amount)
}

pub(in crate::root) fn private_action_amount_input_error(
    amount_raw: &str,
    asset: &UnshieldAsset,
    parse_amount: fn(&str, Option<u8>) -> Result<U256, eyre::Report>,
) -> Option<String> {
    match parse_amount(amount_raw, asset.decimals) {
        Ok(amount) if amount.is_zero() => Some("Enter an amount greater than zero".to_string()),
        Ok(amount) if amount > asset.max_batched => Some(format!(
            "Amount exceeds max POI-verified batched transaction: {}",
            railgun_ui::group_thousands(&format_send_amount_input(
                asset.max_batched,
                asset.decimals
            ))
        )),
        Ok(_) => None,
        Err(error) => Some(error.to_string()),
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::root) struct UnshieldNativeTopUpState {
    pub(in crate::root) plan: Option<DesktopNativeTopUpPlan>,
}

pub(in crate::root) fn native_top_up_request_from_plan(
    plan: Option<&DesktopNativeTopUpPlan>,
) -> Option<DesktopNativeTopUpRequest> {
    plan.map(|_| DesktopNativeTopUpRequest)
}

pub(in crate::root) fn enabled_native_top_up_plan(
    enabled: bool,
    plan: Option<&DesktopNativeTopUpPlan>,
) -> Option<DesktopNativeTopUpPlan> {
    enabled.then(|| plan.cloned()).flatten()
}

pub(in crate::root) const fn native_top_up_refresh_invalidates_estimate(
    was_enabled: bool,
    enabled_after_refresh: bool,
    changed: bool,
) -> bool {
    was_enabled && (changed || !enabled_after_refresh)
}

pub(in crate::root) fn form_error_public_broadcaster_max_entered_amount(
    error: &str,
) -> Option<U256> {
    const MARKER: &str = "public broadcaster max entered amount: ";
    form_error_decimal_after_marker(error, MARKER)
}

fn form_error_public_broadcaster_fee_token_balance(
    error: &str,
) -> Option<PublicBroadcasterFeeTokenBalanceError> {
    const MAX_SPENDABLE_MARKER: &str = "public broadcaster fee-token max spendable: ";
    const REQUIRED_FEE_MARKER: &str = "; required fee: ";
    Some(PublicBroadcasterFeeTokenBalanceError {
        max_spendable: form_error_decimal_after_marker(error, MAX_SPENDABLE_MARKER)?,
        required_fee: form_error_decimal_after_marker(error, REQUIRED_FEE_MARKER),
    })
}

pub(in crate::root) fn form_error_max_immediately_spendable(error: &str) -> Option<U256> {
    const MARKER: &str = "max immediately spendable: ";
    form_error_decimal_after_marker(error, MARKER)
}

pub(in crate::root) fn form_error_decimal_after_marker(error: &str, marker: &str) -> Option<U256> {
    let start = error.find(marker)? + marker.len();
    let digits = error[start..]
        .trim_start()
        .split(|ch: char| !ch.is_ascii_digit())
        .next()?;
    if digits.is_empty() {
        return None;
    }
    U256::from_str_radix(digits, 10).ok()
}

pub(in crate::root) fn private_action_metric_display_amount(
    amount: U256,
    decimals: Option<u8>,
) -> String {
    decimals.map_or_else(
        || amount.to_string(),
        |decimals| format_token_amount(amount, decimals),
    )
}

pub(in crate::root) fn private_action_assets_from_snapshot(
    kind: DeliveryFormKind,
    snapshot: &ListUtxosOutput,
    registry: Option<&EffectiveTokenRegistry>,
    anchor_cache: Option<&TokenAnchorRateCache>,
) -> Vec<UnshieldAsset> {
    format_private_asset_rows_from_snapshot(snapshot, registry, anchor_cache)
        .iter()
        .filter_map(|asset| match kind {
            DeliveryFormKind::Send => build_send_asset(snapshot, asset),
            DeliveryFormKind::Unshield => build_unshield_asset(snapshot, asset),
        })
        .collect()
}

impl WalletRoot {
    pub(in crate::root) fn apply_public_broadcaster_error_amount_adjustments(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut reschedule = Vec::new();

        // Send and Unshield form states name these fields alike.
        macro_rules! adjust_forms {
            ($forms:expr, $kind:expr) => {
                for (key, form) in &mut $forms {
                    if form.delivery_mode != DeliveryMode::PublicBroadcaster || form.generating {
                        continue;
                    }
                    let Some(max_entered_amount) = adjustable_reported_max(
                        form.error.as_deref(),
                        form.asset.token,
                        form.selected_fee_token,
                        form.fee_mode,
                        form.custom_fee_amount,
                    ) else {
                        continue;
                    };
                    if let Some(adjusted) = amount_adjustment_for_max_change(
                        &form.amount_input,
                        &form.asset,
                        None,
                        Some(max_entered_amount),
                        cx,
                    ) {
                        form.pending_programmatic_amount_input = Some(adjusted.clone());
                        set_programmatic_amount_input_value(
                            &form.amount_input,
                            adjusted,
                            window,
                            cx,
                        );
                        form.error = None;
                        form.estimate_id = 0;
                        form.cost_estimate_pending = false;
                        form.estimating_cost = false;
                        reschedule.push(($kind, *key));
                    }
                }
            };
        }
        adjust_forms!(self.send_forms, DeliveryFormKind::Send);
        adjust_forms!(self.unshield_forms, DeliveryFormKind::Unshield);

        for (kind, key) in reschedule {
            if kind == DeliveryFormKind::Unshield {
                self.refresh_unshield_native_top_up_state(key, cx);
            }
            self.schedule_public_broadcaster_cost_estimate(kind, key, cx);
        }
    }

    pub(in crate::root) fn refresh_open_form_assets_for_snapshot(
        &mut self,
        snapshot: &ListUtxosOutput,
        cx: &mut Context<'_, Self>,
    ) {
        // Debug UI fixture: a `delivery:` mode's stand-in asset is not in any snapshot.
        #[cfg(debug_assertions)]
        {
            if crate::root::private_swap::ui_fixture_holds_delivery() {
                return;
            }
        }
        let mut reschedule_estimates = Vec::new();
        let mut reschedule_sponsored_estimates = Vec::new();
        let mut refresh_native_top_up = Vec::new();
        for (key, form) in &mut self.send_forms {
            if key.chain_id != snapshot.chain_id {
                continue;
            }
            if !form.generating {
                reschedule_sponsored_estimates.push((DeliveryFormKind::Send, *key));
            }
            let updated = refresh_form_asset_from_snapshot(
                snapshot,
                &form.asset,
                true,
                Some(&self.effective_token_registry),
            );
            if form.asset == updated {
                continue;
            }
            form.asset = updated;
            if form.delivery_mode == DeliveryMode::PublicBroadcaster && !form.generating {
                reschedule_estimates.push((DeliveryFormKind::Send, *key));
            }
        }
        for (key, form) in &mut self.unshield_forms {
            if key.chain_id != snapshot.chain_id {
                continue;
            }
            if !form.generating {
                reschedule_sponsored_estimates.push((DeliveryFormKind::Unshield, *key));
            }
            refresh_native_top_up.push(*key);
            let updated = refresh_form_asset_from_snapshot(
                snapshot,
                &form.asset,
                false,
                Some(&self.effective_token_registry),
            );
            if form.asset == updated {
                continue;
            }
            form.asset = updated;
            if form.delivery_mode == DeliveryMode::PublicBroadcaster && !form.generating {
                reschedule_estimates.push((DeliveryFormKind::Unshield, *key));
            }
        }
        for key in refresh_native_top_up {
            self.refresh_unshield_native_top_up_state(key, cx);
        }
        // A sync snapshot is background work: keep the shown estimate while it is re-checked.
        for (kind, key) in reschedule_estimates {
            self.revalidate_public_broadcaster_cost_estimate(kind, key, cx);
        }
        for (kind, key) in reschedule_sponsored_estimates {
            self.revalidate_sponsored_funding_estimate(kind, key, cx);
        }
    }

    pub(in crate::root) fn private_action_snapshot(
        &self,
        chain_id: u64,
    ) -> Option<&ListUtxosOutput> {
        match self.chain_states.get(&chain_id) {
            Some(
                ChainUtxoState::Ready { snapshot, .. } | ChainUtxoState::Syncing { snapshot, .. },
            ) => Some(snapshot),
            _ => None,
        }
    }

    pub(in crate::root) fn private_action_generation_ready(&self, chain_id: u64) -> bool {
        self.chain_states
            .get(&chain_id)
            .is_some_and(ChainUtxoState::private_action_generation_ready)
    }

    /// Debug UI fixture: no snapshot holds the `unshield` mode's stand-in asset, which would
    /// fund the top-up, so the fixture supplies the plan `state` lacks.
    #[cfg(debug_assertions)]
    fn ui_fixture_native_top_up_state(
        &self,
        state: UnshieldNativeTopUpState,
        chain_id: u64,
        unwrap: bool,
        recipient: Option<Address>,
        amount: Option<U256>,
    ) -> UnshieldNativeTopUpState {
        if state.plan.is_some() {
            return state;
        }
        UnshieldNativeTopUpState {
            plan: recipient
                .filter(|_| !unwrap && amount.is_some())
                .zip(self.effective_wrapped_native_token(chain_id))
                .and_then(|(recipient, wrapped_native)| {
                    crate::root::private_swap::ui_fixture_native_top_up_plan(
                        chain_id,
                        recipient,
                        wrapped_native,
                    )
                }),
        }
    }

    pub(in crate::root) fn refresh_unshield_native_top_up_state(
        &mut self,
        key: UnshieldAssetKey,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((chain_id, token, unwrap, recipient, amount, fee_mode, generating)) =
            self.unshield_forms.get(&key).map(|form| {
                let (recipient, amount) = unshield_native_top_up_inputs(form, cx);
                (
                    form.asset.chain_id,
                    form.asset.token,
                    form.unwrap,
                    recipient,
                    amount,
                    form.fee_mode,
                    form.generating,
                )
            })
        else {
            return;
        };
        if generating {
            return;
        }
        let state = recipient.zip(amount).map_or_else(
            UnshieldNativeTopUpState::default,
            |(recipient, amount)| {
                self.unshield_native_top_up_state(
                    chain_id, recipient, token, unwrap, amount, fee_mode,
                )
            },
        );
        #[cfg(debug_assertions)]
        let state = self.ui_fixture_native_top_up_state(state, chain_id, unwrap, recipient, amount);
        let Some(form) = self.unshield_forms.get_mut(&key) else {
            return;
        };
        let was_enabled = form.native_top_up_enabled;
        let changed = form.native_top_up != state.plan;
        form.native_top_up = state.plan;
        form.native_top_up_enabled &= form.native_top_up.is_some();
        let active_shape_changed = native_top_up_refresh_invalidates_estimate(
            was_enabled,
            form.native_top_up_enabled,
            changed,
        );
        let should_reschedule =
            form.delivery_mode == DeliveryMode::PublicBroadcaster && active_shape_changed;
        if active_shape_changed {
            form.result = None;
            form.cost_estimate = None;
            form.estimate_id = 0;
            form.cost_estimate_pending = false;
            form.estimating_cost = false;
        }
        if was_enabled != form.native_top_up_enabled {
            self.sync_payer_choices(DeliveryFormKind::Unshield, key, cx);
        }
        if changed || active_shape_changed {
            cx.notify();
        }
        if should_reschedule {
            self.schedule_public_broadcaster_cost_estimate(DeliveryFormKind::Unshield, key, cx);
        }
        // After the top-up normalization above, which can make the form eligible.
        self.refresh_unshield_self_broadcast_plan(key, cx);
    }

    /// Selects, off the UI thread and after a debounce, the notes a self-broadcast or
    /// calldata-only Unshield of the entered amount would spend, as its generation selects
    /// them, for the amount privacy hints. A broadcaster form's estimate carries its own plan.
    /// The shown plan stays while a recomputation for the same inputs runs.
    pub(in crate::root) fn refresh_unshield_self_broadcast_plan(
        &mut self,
        key: UnshieldAssetKey,
        cx: &mut Context<'_, Self>,
    ) {
        let inputs = self.unshield_self_broadcast_plan_inputs(key, cx);
        self.cost_estimate_seq = self.cost_estimate_seq.wrapping_add(1);
        let plan_id = self.cost_estimate_seq;
        let Some(form) = self.unshield_forms.get_mut(&key) else {
            return;
        };
        // A new id also drops a pending selection when the form is no longer eligible.
        form.self_broadcast_plan_id = plan_id;
        if form.self_broadcast_plan_inputs != inputs {
            form.self_broadcast_plan_inputs = None;
            if form.self_broadcast_plan.take().is_some() {
                cx.notify();
            }
        }
        let Some(inputs) = inputs else {
            return;
        };
        cx.spawn(async move |this, cx| {
            tokio::time::sleep(SELF_BROADCAST_PLAN_DEBOUNCE).await;
            let _ = this.update(cx, |root, cx| {
                root.start_unshield_self_broadcast_plan(key, plan_id, inputs, cx);
            });
        })
        .detach();
    }

    fn start_unshield_self_broadcast_plan(
        &self,
        key: UnshieldAssetKey,
        plan_id: u64,
        inputs: (Address, U256, FeeHandlingMode),
        cx: &Context<'_, Self>,
    ) {
        if !self.unshield_self_broadcast_plan_current(key, plan_id, inputs, cx) {
            return;
        }
        let Some(ChainUtxoState::Ready { session, .. }) = self.chain_states.get(&key.chain_id)
        else {
            return;
        };
        let session = Arc::clone(session);
        let (token, amount, fee_mode) = inputs;
        // `unspent_utxos` decrypts the wallet's executor records from the vault.
        let join = self.runtime.spawn_blocking(move || {
            wallet_ops::desktop_unshield_self_broadcast_plan(
                &session.unspent_utxos(),
                token,
                amount,
                fee_mode,
            )
        });
        cx.spawn(async move |this, cx| {
            let plan = join.await.ok().flatten();
            let _ = this.update(cx, |root, cx| {
                if !root.unshield_self_broadcast_plan_current(key, plan_id, inputs, cx) {
                    return;
                }
                let Some(form) = root.unshield_forms.get_mut(&key) else {
                    return;
                };
                form.self_broadcast_plan_inputs = Some(inputs);
                if form.self_broadcast_plan != plan {
                    form.self_broadcast_plan = plan;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether `plan_id` is still the form's latest plan request and the form still selects a
    /// plan for `inputs`.
    fn unshield_self_broadcast_plan_current(
        &self,
        key: UnshieldAssetKey,
        plan_id: u64,
        inputs: (Address, U256, FeeHandlingMode),
        cx: &App,
    ) -> bool {
        self.unshield_forms
            .get(&key)
            .is_some_and(|form| form.self_broadcast_plan_id == plan_id)
            && self.unshield_self_broadcast_plan_inputs(key, cx) == Some(inputs)
    }

    /// The token, amount and fee mode the form's plan is selected for, or `None` when the
    /// hints don't use a self-broadcast plan: the same conditions as
    /// `unshield_privacy_presentation`, plus synced notes and a non-zero amount.
    fn unshield_self_broadcast_plan_inputs(
        &self,
        key: UnshieldAssetKey,
        cx: &App,
    ) -> Option<(Address, U256, FeeHandlingMode)> {
        let form = self.unshield_forms.get(&key)?;
        let funding = effective_delivery_funding_mode(
            form.delivery_mode,
            self.effective_chain_configs.get(form.asset.chain_id),
            form.self_broadcast_funding,
        );
        let eligible = matches!(
            form.delivery_mode,
            DeliveryMode::SelfBroadcast | DeliveryMode::ManualCalldata
        ) && !form.native_top_up_enabled
            && funding == SelfBroadcastFundingMode::PublicBalance
            && matches!(
                self.chain_states.get(&key.chain_id),
                Some(ChainUtxoState::Ready { .. })
            );
        if !eligible {
            return None;
        }
        let amount = parse_unshield_amount(
            form.amount_input.read(cx).value().as_ref(),
            form.asset.decimals,
        )
        .ok()
        .filter(|amount| !amount.is_zero())?;
        Some((form.asset.token, amount, form.fee_mode))
    }

    pub(in crate::root) fn unshield_native_top_up_state(
        &self,
        chain_id: u64,
        recipient: Address,
        token: Address,
        unwrap: bool,
        amount: U256,
        fee_mode: FeeHandlingMode,
    ) -> UnshieldNativeTopUpState {
        unshield_native_top_up_state_from_inputs(
            chain_id,
            token,
            unwrap,
            recipient,
            amount,
            fee_mode,
            self.private_action_snapshot(chain_id),
            self.effective_wrapped_native_token(chain_id),
        )
    }

    fn effective_wrapped_native_token(&self, chain_id: u64) -> Option<Address> {
        self.effective_chain_configs
            .get(chain_id)
            .and_then(|chain| chain.wrapped_native_token)
    }

    /// Why the form's gas top-up can't be switched on; `None` when it has a plan or the chain
    /// offers no top-up.
    pub(in crate::root) fn unshield_native_top_up_unavailable_text(
        &self,
        form: &UnshieldFormState,
        cx: &App,
    ) -> Option<String> {
        if form.native_top_up.is_some() {
            return None;
        }
        let chain_id = form.asset.chain_id;
        let policy = native_top_up_policy_for_chain(chain_id)?;
        let wrapped_native = self.effective_wrapped_native_token(chain_id)?;
        let (recipient, amount) = unshield_native_top_up_inputs(form, cx);
        let reason = native_top_up_unavailable(
            form.asset.token,
            wrapped_native,
            form.unwrap,
            recipient.and(amount),
            form.fee_mode,
            policy.top_up_amount,
        );
        Some(native_top_up_unavailable_text(
            reason,
            chain_id,
            wrapped_native,
            Some(&self.effective_token_registry),
        ))
    }

    pub(in crate::root) fn set_unshield_native_top_up_enabled(
        &mut self,
        key: UnshieldAssetKey,
        enabled: bool,
        cx: &mut Context<'_, Self>,
    ) {
        self.refresh_unshield_native_top_up_state(key, cx);
        let route_unavailable = self
            .unshield_forms
            .get(&key)
            .is_some_and(|form| self.unshield_form_executor_unavailable(form).is_some());
        let Some(form) = self.unshield_forms.get_mut(&key) else {
            return;
        };
        if form.generating
            || form.native_top_up_enabled == enabled
            || (enabled && (form.native_top_up.is_none() || route_unavailable))
        {
            return;
        }
        form.native_top_up_enabled = enabled;
        form.error = None;
        form.result = None;
        form.cost_estimate = None;
        form.estimate_id = 0;
        form.cost_estimate_pending = false;
        form.estimating_cost = false;
        let delivery_mode = form.delivery_mode;
        self.sync_payer_choices(DeliveryFormKind::Unshield, key, cx);
        cx.notify();
        if delivery_mode == DeliveryMode::PublicBroadcaster {
            self.schedule_public_broadcaster_cost_estimate(DeliveryFormKind::Unshield, key, cx);
        }
        self.debounce_sponsored_funding_estimate(DeliveryFormKind::Unshield, key, cx);
        self.refresh_unshield_self_broadcast_plan(key, cx);
    }

    /// The visible Public account an unshield to `recipient` pays out to, if any.
    pub(in crate::root) fn unshield_delivery_visible_public_account(
        &self,
        chain_id: u64,
        recipient: Address,
    ) -> Option<String> {
        if self.last_evm_chain != chain_id {
            return None;
        }
        self.public_accounts
            .iter()
            .find(|account| {
                account.status == PublicAccountStatus::Active && account.address == recipient
            })
            .map(|account| account.public_account_uuid.clone())
    }

    pub(in crate::root) fn private_action_asset_options(
        &self,
        kind: DeliveryFormKind,
        chain_id: u64,
    ) -> Vec<UnshieldAsset> {
        self.private_action_snapshot(chain_id)
            .map_or_else(Vec::new, |snapshot| {
                private_action_assets_from_snapshot(
                    kind,
                    snapshot,
                    Some(&self.effective_token_registry),
                    Some(&self.public_broadcaster_anchor_cache),
                )
            })
    }

    pub(in crate::root) fn sync_private_action_asset_select_for_dialog(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((chain_id, selected_token, select, current_items)) = (match kind {
            DeliveryFormKind::Send => self.send_forms.get(&key).map(|form| {
                (
                    form.asset.chain_id,
                    form.asset.token,
                    form.asset_select.clone(),
                    form.asset_select_items.clone(),
                )
            }),
            DeliveryFormKind::Unshield => self.unshield_forms.get(&key).map(|form| {
                (
                    form.asset.chain_id,
                    form.asset.token,
                    form.asset_select.clone(),
                    form.asset_select_items.clone(),
                )
            }),
        }) else {
            return;
        };
        let assets = self.private_action_asset_options(kind, chain_id);
        let items = private_action_asset_select_items(&assets);
        let selected_matches = select.read(cx).selected_value().copied() == Some(selected_token);
        if items == current_items && selected_matches {
            return;
        }
        match kind {
            DeliveryFormKind::Send => {
                if let Some(form) = self.send_forms.get_mut(&key) {
                    form.asset_select_items.clone_from(&items);
                }
            }
            DeliveryFormKind::Unshield => {
                if let Some(form) = self.unshield_forms.get_mut(&key) {
                    form.asset_select_items.clone_from(&items);
                }
            }
        }
        sync_private_action_asset_select_entity(&select, &assets, selected_token, window, cx);
    }
}

pub(in crate::root) fn unshield_native_top_up_state_from_inputs(
    chain_id: u64,
    token: Address,
    unwrap: bool,
    recipient: Address,
    amount: U256,
    fee_mode: FeeHandlingMode,
    private_action_snapshot: Option<&ListUtxosOutput>,
    wrapped_native_token: Option<Address>,
) -> UnshieldNativeTopUpState {
    let Some(policy) = native_top_up_policy_for_chain(chain_id) else {
        return UnshieldNativeTopUpState::default();
    };
    let Some(wrapped_native_token) = wrapped_native_token else {
        return UnshieldNativeTopUpState::default();
    };
    if unwrap {
        return UnshieldNativeTopUpState::default();
    }
    let wrapped_native_amount = native_top_up_wrapped_native_amount(policy.top_up_amount);
    let required_wrapped_native = native_top_up_required_wrapped_native_amount_for_fee_mode(
        token,
        wrapped_native_token,
        amount,
        fee_mode,
        policy.top_up_amount,
    );
    let max_wrapped_native = private_action_snapshot.map_or(U256::ZERO, |snapshot| {
        max_unshield_amount_from_snapshot(snapshot, wrapped_native_token)
    });
    if max_wrapped_native < required_wrapped_native {
        return UnshieldNativeTopUpState::default();
    }

    UnshieldNativeTopUpState {
        plan: Some(DesktopNativeTopUpPlan {
            recipient,
            wrapped_native_token,
            native_amount: policy.top_up_amount,
            wrapped_native_amount,
        }),
    }
}

/// The form's recipient and amount as top-up planning reads them.
pub(in crate::root) fn unshield_native_top_up_inputs(
    form: &UnshieldFormState,
    cx: &App,
) -> (Option<Address>, Option<U256>) {
    let recipient = parse_address(form.recipient_value.trim());
    let amount = parse_unshield_amount(
        form.amount_input.read(cx).value().as_ref(),
        form.asset.decimals,
    )
    .ok();
    (recipient, amount)
}

pub(in crate::root) fn adjusted_amount_for_max_change(
    current_amount: U256,
    old_max: Option<U256>,
    new_max: U256,
) -> Option<U256> {
    if current_amount > new_max {
        return Some(new_max);
    }
    if let Some(old_max) = old_max
        && current_amount == old_max
        && new_max > old_max
    {
        return Some(new_max);
    }
    None
}

pub(in crate::root) fn amount_adjustment_for_max_change(
    input: &Entity<InputState>,
    asset: &UnshieldAsset,
    old_max: Option<U256>,
    new_max: Option<U256>,
    cx: &Context<'_, WalletRoot>,
) -> Option<String> {
    let new_max = new_max?;
    let current_value = input.read(cx).value().to_string();
    let Ok(current_amount) = parse_send_amount(current_value.as_str(), asset.decimals) else {
        return None;
    };
    let adjusted_amount = adjusted_amount_for_max_change(current_amount, old_max, new_max)?;
    Some(format_send_amount_input(adjusted_amount, asset.decimals))
}

pub(in crate::root) fn render_private_action_amount_field(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    label: String,
    max_label: Option<String>,
    disabled: bool,
    input: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(app_muted_text(label))
                .child(
                    amount_max_button(delivery_element_id(key, kind, "amount-max"), max_label)
                        .disabled(disabled)
                        .on_click(move |_event, window, cx| {
                            root.update(cx, |root, cx| {
                                root.set_private_action_amount_to_max(kind, key, window, cx);
                            });
                        }),
                ),
        )
        .child(input)
}

pub(in crate::root) fn render_unshield_generating_status(
    _tick: usize,
    stage: TransactionGenerationStage,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::SURFACE_ELEVATED))
        .border_1()
        .border_color(rgb(theme::INFO))
        .child(
            Spinner::new()
                .icon(IconName::LoaderCircle)
                .color(rgb(theme::INFO).into())
                .with_size(px(18.0)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_color(rgb(theme::TEXT))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(stage.label()),
                )
                .child(app_muted_text(stage.detail())),
        )
}

#[cfg(test)]
mod amount_enter_tests {
    use super::*;

    struct AmountEnterProbe {
        input: Entity<InputState>,
        focus: gpui::FocusHandle,
        width: Pixels,
        submit_enabled: bool,
        submissions: usize,
        dialog_confirmations: usize,
        dialog_closes: usize,
    }

    impl gpui::Render for AmountEnterProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
            let submit_probe = cx.entity();
            let confirm_probe = cx.entity();
            let close_probe = cx.entity();
            gpui_kit::base::Dialog::new(cx)
                .focus_handle(self.focus.clone())
                .on_ok(move |_, _, cx| {
                    confirm_probe.update(cx, |probe, _| probe.dialog_confirmations += 1);
                    true
                })
                .on_close(move |_, _, cx| {
                    close_probe.update(cx, |probe, _| probe.dialog_closes += 1);
                })
                .popup(
                    div().w(self.width).child(
                        private_action_amount_input(
                            &self.input,
                            false,
                            self.submit_enabled,
                            move |_, cx| {
                                submit_probe.update(cx, |probe, _| probe.submissions += 1);
                            },
                        )
                        .debug_selector(|| "amount-enter-input".to_owned()),
                    ),
                )
        }
    }

    #[gpui::test]
    fn amount_enter_submits_once_when_enabled_without_confirming_dialog(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        cx.update(ui::theme::apply_zenburn_component_theme);
        let (probe, cx) = cx.add_window_view(|window, cx| AmountEnterProbe {
            input: cx.new(|cx| InputState::new(window, cx)),
            focus: cx.focus_handle(),
            width: px(400.0),
            submit_enabled: true,
            submissions: 0,
            dialog_confirmations: 0,
            dialog_closes: 0,
        });
        let mut expected_submissions = 0;
        for width in [400.0, 280.0] {
            for enabled in [true, false] {
                probe.update(cx, |probe, cx| {
                    probe.width = px(width);
                    probe.submit_enabled = enabled;
                    cx.notify();
                });
                cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    let focus = probe.read(cx).input.read(cx).focus_handle(cx);
                    focus.focus(window, cx);
                });
                let input = cx.debug_bounds("amount-enter-input").expect("amount input");
                assert!((input.size.width - px(width)).abs() < px(1.0));
                let keystroke = gpui::Keystroke::parse("enter").expect("Enter key");
                cx.simulate_event(gpui::KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                });
                cx.simulate_event(gpui::KeyUpEvent { keystroke });
                cx.run_until_parked();
                expected_submissions += usize::from(enabled);
                cx.update(|_, cx| {
                    let probe = probe.read(cx);
                    assert_eq!(probe.submissions, expected_submissions);
                    assert_eq!(probe.dialog_confirmations, 0);
                    assert_eq!(probe.dialog_closes, 0);
                });
            }
        }
    }
}
