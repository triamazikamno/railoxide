use std::rc::Rc;

use gpui::{IntoElement, prelude::FluentBuilder as _, rgb};
use gpui_component::alert::AlertVariant;
use ui::theme;

use super::generation::{
    broadcaster_estimate_allows_submission, broadcaster_input_pin_conflict_awaits_choice,
};
use super::{
    Address, App, BroadcasterChoice, Button, ButtonVariants, DeliveryFormKind, DeliveryMode,
    Disableable, Eip1559GasFeeEditorState, Entity, FeeHandlingMode, FullWidthSelectItems,
    InputState, InteractiveElement, ParentElement, Pixels, PublicBroadcasterCostEstimate,
    PublicBroadcasterFeeTokenOption, RecipientOption, SPONSORED_SIGNER_HIDDEN_NOTE, ScrollHandle,
    SelectState, SelfBroadcastFundingMode, SelfBroadcastGasPayerSelectItem, SendFormState,
    SendResult, SharedString, Sizable, SponsoredFundingEstimateState, SponsoredIncentive, Styled,
    TransactionGenerationStage, U256, UnshieldAsset, UnshieldAssetKey, UnshieldFormState,
    UnshieldResult, WalletRoot, Window, app_button, app_muted_text, app_strong_text,
    deducted_same_token_custom_fee, delivery_element_id, div,
    effective_self_broadcast_funding_mode, fee_policy_eligible_public_broadcasters,
    format_desktop_form_error, is_effective_wrapped_native_token, labeled_field,
    private_action_amount_input, private_action_metric_display_amount,
    private_broadcaster_closed_active_progress, public_broadcaster_cost_status,
    public_broadcaster_fee_token_warning, public_broadcaster_submit_disabled_for_fee_token_options,
    px, render_delivery_selector, render_fee_mode_toggle, render_private_action_amount_field,
    render_private_broadcaster_status_notice, render_private_self_broadcast_status_notice,
    render_private_submission_active_status_notice, render_public_broadcaster_cost_estimate,
    render_public_broadcaster_cost_status, render_public_broadcaster_settings,
    render_recipient_picker, render_self_broadcast_gas_price, render_self_broadcast_settings,
    render_send_result, render_sponsored_funding_estimate, render_unshield_generating_status,
    render_unshield_native_top_up_control, render_unshield_output_toggle, render_unshield_result,
    selected_broadcaster_fee_warning, self_broadcast_gas_payer_accounts_for_funding,
    send_element_id, send_form_max_label, send_form_submitted,
    should_render_public_broadcaster_cost_preview, should_show_fee_mode_toggle,
    sponsored_estimate_allows_submission, sponsored_funding_choice_visible,
    sponsored_funding_enabled, sponsored_self_broadcast_availability_reason, unshield_element_id,
    unshield_form_max_label, unshield_form_submitted,
};
use crate::root::amount_privacy::{FactorsFold, UseAmount, render_amount_privacy_hints};
use crate::root::locked_notes::REVIEW_LOCKED_NOTES_TOOLTIP;
use crate::root::private_broadcaster::self_broadcast_receipt_tone;
use crate::root::public_broadcaster_cost::CostEstimateStatus;

/// One Send or Unshield form, as the shared form sections read it.
struct DeliveryFormView<'a> {
    root: &'a Entity<WalletRoot>,
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    asset: &'a UnshieldAsset,
    generation_ready: bool,
    submitted: bool,
    has_result: bool,
    error: Option<&'a str>,
    delivery_mode: DeliveryMode,
    fee_mode: FeeHandlingMode,
    generating: bool,
    gateway_executing: bool,
    generation_id: u64,
    generation_stage: TransactionGenerationStage,
    /// Public broadcaster lookup flags; always off for Send.
    unwrap: bool,
    native_top_up: bool,
    allow_suspicious_broadcasters: bool,
    favorites_only_broadcasters: bool,
    broadcaster_choice: &'a BroadcasterChoice,
    selected_fee_token: Address,
    cost_estimate: Option<&'a PublicBroadcasterCostEstimate>,
    preview_estimate: Option<&'a PublicBroadcasterCostEstimate>,
    cost_estimate_pending: bool,
    estimating_cost: bool,
    can_edit_broadcaster_fee: bool,
    custom_fee_amount: Option<U256>,
    transaction_fee_breakdown_open: bool,
    pin_conflict_awaits_choice: bool,
    self_broadcast_gas_payer_uuid: Option<&'a str>,
    self_broadcast_gas_payer_select:
        &'a Entity<SelectState<FullWidthSelectItems<SelfBroadcastGasPayerSelectItem>>>,
    self_broadcast_gas_fee: &'a Eip1559GasFeeEditorState,
    self_broadcast_funding: SelfBroadcastFundingMode,
    sponsored_incentive: SponsoredIncentive,
    sponsored_custom_incentive_input: &'a Entity<InputState>,
    sponsored_funding_estimate: Option<&'a SponsoredFundingEstimateState>,
    sponsored_estimate_pending: bool,
    sponsored_funding_breakdown_open: bool,
    recipient_input: &'a Entity<InputState>,
    recipient_value: &'a str,
    recipient_suggestions_open: bool,
    recipient_suggestion_index: Option<usize>,
    recipient_suggestions_scroll: &'a ScrollHandle,
    amount_input: &'a Entity<InputState>,
}

/// Builds a `DeliveryFormView` from either form state, which name these fields alike. The
/// trailing `field: value` pairs are the per-form rest.
macro_rules! delivery_form_view {
    ($wallet:expr, $root:expr, $key:expr, $form:ident, $($field:ident: $value:expr),+ $(,)?) => {
        DeliveryFormView {
            $($field: $value,)+
            root: $root,
            key: $key,
            asset: &$form.asset,
            generation_ready: $wallet.private_action_generation_ready($form.asset.chain_id),
            has_result: $form.result.is_some(),
            error: $form.error.as_deref(),
            delivery_mode: $form.delivery_mode,
            fee_mode: $form.fee_mode,
            generating: $form.generating,
            gateway_executing: $form.gateway_execution.is_some(),
            generation_id: $form.generation_id,
            generation_stage: $form.generation_stage,
            allow_suspicious_broadcasters: $form.allow_suspicious_broadcasters,
            favorites_only_broadcasters: $form.favorites_only_broadcasters,
            broadcaster_choice: &$form.broadcaster_choice,
            selected_fee_token: $form.selected_fee_token,
            cost_estimate: $form.cost_estimate.as_ref(),
            preview_estimate: $form.preview_estimate(),
            cost_estimate_pending: $form.cost_estimate_pending,
            estimating_cost: $form.estimating_cost,
            can_edit_broadcaster_fee: $form.can_edit_broadcaster_fee(),
            custom_fee_amount: $form.custom_fee_amount,
            transaction_fee_breakdown_open: $form.transaction_fee_breakdown_open,
            pin_conflict_awaits_choice: broadcaster_input_pin_conflict_awaits_choice(
                $form.input_pin.as_ref(),
                $form.input_pin_conflict,
                $form.cost_estimate_pending || $form.estimating_cost,
            ),
            self_broadcast_gas_payer_uuid: $form.self_broadcast_gas_payer_uuid.as_deref(),
            self_broadcast_gas_payer_select: &$form.self_broadcast_gas_payer_select,
            self_broadcast_gas_fee: &$form.self_broadcast_gas_fee,
            self_broadcast_funding: $form.self_broadcast_funding,
            sponsored_incentive: $form.sponsored_incentive,
            sponsored_custom_incentive_input: &$form.sponsored_custom_incentive_input,
            sponsored_funding_estimate: $form.sponsored_funding_estimate.as_ref(),
            sponsored_estimate_pending: $form.sponsored_estimate_pending,
            sponsored_funding_breakdown_open: $form.sponsored_funding_breakdown_open,
            recipient_input: &$form.recipient_input,
            recipient_value: &$form.recipient_value,
            recipient_suggestions_open: $form.recipient_suggestions_open,
            recipient_suggestion_index: $form.recipient_suggestion_index,
            recipient_suggestions_scroll: &$form.recipient_suggestions_scroll,
            amount_input: &$form.amount_input,
        }
    };
}

impl WalletRoot {
    pub(in crate::root) fn render_send_form(
        &self,
        root: Entity<Self>,
        key: UnshieldAssetKey,
        content_width: Pixels,
        cx: &App,
    ) -> gpui::Div {
        let Some(form) = self.send_forms.get(&key) else {
            return div();
        };
        let view = delivery_form_view!(self, &root, key, form,
            kind: DeliveryFormKind::Send,
            submitted: send_form_submitted(form),
            unwrap: false,
            native_top_up: false,
        );
        let mut card = div().w(content_width).flex().flex_col().gap_3();

        if form.asset.total > form.asset.max_batched {
            card = card.child(
                ui::private_action::warning(
                    send_element_id(key, "spend-capacity-warning"),
                    ui::private_action::spend_capacity_warning(false),
                )
                .small(),
            );
        }

        let (card, fee_token_warning) = self.render_send_inputs(&view, form, card, cx);
        let card = self.render_fee_details(&view, card, cx);
        let mut card = self.render_delivery_status(&view, card, fee_token_warning, cx);

        if let Some(result) = form.result.as_ref() {
            card = card.child(match result {
                SendResult::Manual(result) => render_send_result(key, result),
                SendResult::PublicBroadcaster(result) => render_private_broadcaster_status_notice(
                    root,
                    key,
                    DeliveryFormKind::Send,
                    &result.result,
                ),
                SendResult::SelfBroadcast(result) => div().flex().flex_col().gap_2().child(
                    render_private_self_broadcast_status_notice(
                        root,
                        key,
                        DeliveryFormKind::Send,
                        result,
                    ),
                ),
                SendResult::Sponsored(result) => render_sponsored_self_broadcast_result(result),
            });
        }

        card
    }

    pub(in crate::root) fn render_unshield_form(
        &self,
        root: Entity<Self>,
        key: UnshieldAssetKey,
        content_width: Pixels,
        cx: &App,
    ) -> gpui::Div {
        let Some(form) = self.unshield_forms.get(&key) else {
            return div();
        };
        let view = delivery_form_view!(self, &root, key, form,
            kind: DeliveryFormKind::Unshield,
            submitted: unshield_form_submitted(form),
            unwrap: form.unwrap,
            native_top_up: form.native_top_up_enabled && form.native_top_up.is_some(),
        );
        let mut card = div().w(content_width).flex().flex_col().gap_3();

        if form.asset.total > form.asset.max_batched {
            card = card.child(
                ui::private_action::warning(
                    unshield_element_id(key, "spend-capacity-warning"),
                    ui::private_action::spend_capacity_warning(true),
                )
                .small(),
            );
        }

        let (card, fee_token_warning) = self.render_unshield_inputs(&view, form, card, cx);
        let card = self.render_fee_details(&view, card, cx);
        let mut card = self.render_delivery_status(&view, card, fee_token_warning, cx);

        if let Some(result) = form.result.as_ref() {
            card = card.child(match result {
                UnshieldResult::Manual(result) => render_unshield_result(key, &form.asset, result),
                UnshieldResult::PublicBroadcaster(result) => {
                    render_private_broadcaster_status_notice(
                        root,
                        key,
                        DeliveryFormKind::Unshield,
                        &result.result,
                    )
                }
                UnshieldResult::SelfBroadcast(result) => div().flex().flex_col().gap_2().child(
                    render_private_self_broadcast_status_notice(
                        root,
                        key,
                        DeliveryFormKind::Unshield,
                        result,
                    ),
                ),
                UnshieldResult::Sponsored(result) => render_sponsored_self_broadcast_result(result),
            });
        }

        card
    }

    /// Delivery controls, then Send's recipient and amount row, the fee-mode toggle beside the
    /// submit button, and privacy hints. Submit sits above the hints so their height doesn't
    /// move it. Also returns the fee-token warning.
    fn render_send_inputs(
        &self,
        view: &DeliveryFormView<'_>,
        form: &SendFormState,
        card: gpui::Div,
        cx: &App,
    ) -> (gpui::Div, Option<&'static str>) {
        let (card, submit_disabled, fee_token_warning) = self.render_delivery_controls(view, card);
        let card = card
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_3()
                    .child(view.recipient_field(
                        "Recipient 0zk address",
                        &self.private_send_recipient_options(),
                    ))
                    .child(view.amount_field(send_form_max_label(form), submit_disabled)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_3()
                    .children(
                        (view.delivery_mode == DeliveryMode::PublicBroadcaster
                            && should_show_fee_mode_toggle(
                                view.kind,
                                view.asset.token,
                                view.selected_fee_token,
                            ))
                        .then(|| {
                            render_fee_mode_toggle(
                                view.root.clone(),
                                view.key,
                                view.kind,
                                view.delivery_mode,
                                view.fee_mode,
                                view.generating,
                            )
                        }),
                    )
                    .child(view.submit_button(submit_disabled)),
            )
            .children(
                self.send_privacy_presentation(view.key)
                    .map(|presentation| {
                        render_amount_privacy_hints(
                            &send_element_id(view.key, "privacy"),
                            &presentation,
                            None,
                            self.privacy_factors_fold(view),
                            cx,
                        )
                    }),
            );
        (card, fee_token_warning)
    }

    /// Delivery controls, then Unshield's recipient, output and amount row, gas top-up and
    /// fee-mode toggle beside the submit button, executor reason and privacy hints. Also returns
    /// the fee-token warning.
    fn render_unshield_inputs(
        &self,
        view: &DeliveryFormView<'_>,
        form: &UnshieldFormState,
        card: gpui::Div,
        cx: &App,
    ) -> (gpui::Div, Option<&'static str>) {
        let unwrap_supported = is_effective_wrapped_native_token(
            &self.effective_chain_configs,
            form.asset.chain_id,
            form.asset.token,
        );
        // Without an executor route, unwrap and top-up can't be turned on. One already on stays
        // switchable off.
        let executor_unavailable = self.unshield_form_executor_unavailable(form);
        let top_up_unavailable = self.unshield_native_top_up_unavailable_text(form, cx);
        let top_up_supported = form.native_top_up.is_some() || top_up_unavailable.is_some();
        let executor_reason = executor_unavailable
            .filter(|_| unwrap_supported || top_up_supported)
            .map(|reason| app_muted_text(reason.to_string()).whitespace_normal());
        let (card, submit_disabled, fee_token_warning) = self.render_delivery_controls(view, card);
        let card = card
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_3()
                    .child(
                        view.recipient_field(
                            "Recipient",
                            &self.private_unshield_recipient_options(),
                        ),
                    )
                    .children(unwrap_supported.then(|| {
                        render_unshield_output_toggle(
                            view.root.clone(),
                            view.key,
                            form.asset.chain_id,
                            form.unwrap,
                            form.generating || (executor_unavailable.is_some() && !form.unwrap),
                        )
                    }))
                    .child(view.amount_field(unshield_form_max_label(form), submit_disabled)),
            )
            .child(self.render_top_up_and_submit(
                view,
                form,
                top_up_unavailable,
                executor_unavailable.is_some(),
                submit_disabled,
            ))
            .children(executor_reason)
            .children(self.render_unshield_privacy_hints(view, cx));
        (card, fee_token_warning)
    }

    /// The gas top-up switch, where the chain offers one, then the fee-mode toggle and the submit
    /// button at the trailing edge. The row wraps when narrow.
    fn render_top_up_and_submit(
        &self,
        view: &DeliveryFormView<'_>,
        form: &UnshieldFormState,
        top_up_unavailable: Option<String>,
        executor_unavailable: bool,
        submit_disabled: bool,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_3()
            .child(
                render_unshield_native_top_up_control(
                    view.root.clone(),
                    view.key,
                    form.native_top_up.as_ref(),
                    top_up_unavailable,
                    form.native_top_up_enabled,
                    form.generating
                        || form.native_top_up.is_none()
                        || (executor_unavailable && !form.native_top_up_enabled),
                    Some(&self.effective_token_registry),
                )
                .unwrap_or_else(div)
                .mr_auto(),
            )
            .child(render_fee_mode_toggle(
                view.root.clone(),
                view.key,
                DeliveryFormKind::Unshield,
                form.delivery_mode,
                form.fee_mode,
                form.generating,
            ))
            .child(view.submit_button(submit_disabled))
    }

    /// Whether the `kind` form of `key` shows its locked-notes line: the last lock read is for
    /// its chain and holds notes of a token the form spends.
    pub(in crate::root) fn spend_form_shows_locked_notes(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> bool {
        let Some((chain_id, locked)) = &self.locked_note_amounts else {
            return false;
        };
        let locked_token = |token: Address| locked.contains_key(&token);
        *chain_id == key.chain_id
            && match kind {
                DeliveryFormKind::Send => self.send_forms.get(&key).is_some_and(|form| {
                    spend_tokens(
                        form.asset.token,
                        form.delivery_mode,
                        form.selected_fee_token,
                        form.sponsored_funding_estimate.as_ref(),
                    )
                    .any(locked_token)
                }),
                DeliveryFormKind::Unshield => self.unshield_forms.get(&key).is_some_and(|form| {
                    let top_up = form
                        .native_top_up
                        .as_ref()
                        .filter(|_| form.native_top_up_enabled)
                        .map(|plan| plan.wrapped_native_token);
                    spend_tokens(
                        form.asset.token,
                        form.delivery_mode,
                        form.selected_fee_token,
                        form.sponsored_funding_estimate.as_ref(),
                    )
                    .chain(top_up)
                    .any(locked_token)
                }),
            }
    }

    /// A "Some notes are locked." warning shaped like the form error, with Review inside it,
    /// which opens the locked notes dialog.
    fn render_locked_notes_line(&self, view: &DeliveryFormView<'_>, cx: &App) -> Option<gpui::Div> {
        if !self.spend_form_shows_locked_notes(view.kind, view.key) {
            return None;
        }
        let selector = view.selector("send-review-locked-notes", "unshield-review-locked-notes");
        let root = view.root.clone();
        let (kind, key) = (view.kind, view.key);
        let review_focus = self
            .private_action_form
            .as_ref()
            .filter(|form| form.kind == kind && form.key == key)
            .map(|form| &form.review_locked_notes_focus);
        let review = app_button(view.element_id("review-locked-notes"), "Review")
            .outline()
            .small()
            .flex_none()
            .when_some(review_focus, Button::track_focus)
            .tooltip(REVIEW_LOCKED_NOTES_TOOLTIP)
            .debug_selector(move || selector.into())
            .on_click(move |_, window, cx| {
                root.update(cx, |root, cx| {
                    root.open_locked_notes_from_form(kind, key, window, cx);
                });
            });
        Some(action_alert(
            view.element_id("locked-notes"),
            AlertVariant::Warning,
            "Some notes are locked.",
            Some(review),
            cx,
        ))
    }

    /// The Unshield form's privacy hints, `None` without a form for its key, whose common exit
    /// amounts are offered until generation starts. With fees added on top the list is
    /// browse-only.
    fn render_unshield_privacy_hints(
        &self,
        view: &DeliveryFormView<'_>,
        cx: &App,
    ) -> Option<gpui::Div> {
        let key = view.key;
        self.unshield_privacy_presentation(key).map(|presentation| {
            let root = view.root.clone();
            let use_amount: UseAmount = Rc::new(move |amount, window, cx| {
                root.update(cx, |root, cx| {
                    root.use_unshield_amount(key, amount, window, cx);
                });
            });
            render_amount_privacy_hints(
                &unshield_element_id(key, "privacy"),
                &presentation,
                (!view.generating).then_some(use_amount),
                self.privacy_factors_fold(view),
                cx,
            )
        })
    }

    /// The fold of the form's privacy factors, open once the user opens it until the form
    /// closes; `None` without the open form's state.
    fn privacy_factors_fold(&self, view: &DeliveryFormView<'_>) -> Option<FactorsFold> {
        let (kind, key) = (view.kind, view.key);
        let open = self
            .private_action_form
            .as_ref()
            .filter(|form| form.kind == kind && form.key == key)?
            .privacy_factors_open;
        let root = view.root.clone();
        Some(FactorsFold {
            open,
            on_toggle: Rc::new(move |open, _window, cx| {
                root.update(cx, |root, cx| {
                    if let Some(form) = root
                        .private_action_form
                        .as_mut()
                        .filter(|form| form.kind == kind && form.key == key)
                    {
                        form.privacy_factors_open = open;
                    }
                    cx.notify();
                });
            }),
        })
    }

    /// Delivery selector, then the selected mode's settings. Also returns whether submit is
    /// disabled and the fee-token warning, which the status below Submit shows.
    fn render_delivery_controls(
        &self,
        view: &DeliveryFormView<'_>,
        card: gpui::Div,
    ) -> (gpui::Div, bool, Option<&'static str>) {
        let self_broadcast_accounts = self.active_self_broadcast_gas_payer_accounts();
        let effective_chain = self.effective_chain_configs.get(view.asset.chain_id);
        let show_sponsored_funding_choice = sponsored_funding_choice_visible(effective_chain);
        // The signer doesn't gate the choice: under sponsorship an ineligible one blocks submit.
        let sponsorship_unavailable_reason = show_sponsored_funding_choice
            .then(|| sponsored_self_broadcast_availability_reason(effective_chain, None))
            .flatten();
        let signer_accounts = self_broadcast_gas_payer_accounts_for_funding(
            self_broadcast_accounts.clone(),
            effective_self_broadcast_funding_mode(effective_chain, view.self_broadcast_funding),
        );
        let signer_note = (signer_accounts.len() < self_broadcast_accounts.len())
            .then_some(SPONSORED_SIGNER_HIDDEN_NOTE);
        let sponsorship_enabled = sponsored_funding_enabled(
            show_sponsored_funding_choice,
            sponsorship_unavailable_reason,
        );
        let card = card.child(render_delivery_selector(
            view.root.clone(),
            view.key,
            view.kind,
            view.delivery_mode,
            view.generating || view.gateway_executing,
            !self_broadcast_accounts.is_empty(),
            sponsorship_enabled,
        ));
        let base_submit_disabled = !view.generation_ready || view.generating || view.submitted;
        match view.delivery_mode {
            DeliveryMode::PublicBroadcaster => {
                let (card, broadcaster_disabled, fee_token_warning) =
                    self.render_public_broadcaster_controls(view, card);
                (
                    card,
                    base_submit_disabled || broadcaster_disabled,
                    fee_token_warning,
                )
            }
            DeliveryMode::SelfBroadcast => {
                let submit_disabled = base_submit_disabled
                    || self.self_broadcast_submit_disabled(view, effective_chain);
                let card = card.child(render_self_broadcast_settings(
                    view.root.clone(),
                    self,
                    view.key,
                    view.kind,
                    &signer_accounts,
                    view.self_broadcast_gas_payer_uuid,
                    view.self_broadcast_gas_payer_select,
                    view.self_broadcast_funding,
                    view.sponsored_custom_incentive_input,
                    show_sponsored_funding_choice,
                    sponsorship_unavailable_reason,
                    signer_note,
                    view.generating,
                ));
                (card, submit_disabled, None)
            }
            DeliveryMode::ManualCalldata => (card, base_submit_disabled, None),
        }
    }

    /// Broadcaster settings and fee-policy warning. Also returns whether the broadcaster state
    /// disables submit and the fee-token warning. That one renders below Submit, so the
    /// controls don't move when it comes and goes.
    fn render_public_broadcaster_controls(
        &self,
        view: &DeliveryFormView<'_>,
        card: gpui::Div,
    ) -> (gpui::Div, bool, Option<&'static str>) {
        let policy = self.public_broadcaster_fee_policy(view.allow_suspicious_broadcasters);
        let trust_filter = self.public_broadcaster_trust_filter(view.favorites_only_broadcasters);
        let fee_token_options = self.current_public_broadcaster_fee_token_options(
            view.asset.chain_id,
            view.unwrap,
            view.native_top_up,
            view.favorites_only_broadcasters,
            policy,
        );
        let candidates = self.current_public_broadcaster_candidates(
            view.asset.chain_id,
            view.selected_fee_token,
            view.unwrap,
            view.native_top_up,
            view.favorites_only_broadcasters,
            policy,
        );
        let visible_candidates = fee_policy_eligible_public_broadcasters(&candidates, policy);
        let fee_token_warning = public_broadcaster_fee_token_warning(
            &self.monitor_fee_rows(),
            view.asset.chain_id,
            &fee_token_options,
            view.selected_fee_token,
            &trust_filter,
            self.waku.config.network.mode,
        );
        let fee_policy_warning = selected_broadcaster_fee_warning(
            view.broadcaster_choice,
            &candidates,
            view.allow_suspicious_broadcasters,
        );
        let card = card
            .child(render_public_broadcaster_settings(
                view.root.clone(),
                view.key,
                view.kind,
                view.allow_suspicious_broadcasters,
                view.favorites_only_broadcasters,
                view.broadcaster_choice,
                &visible_candidates,
                &fee_token_options,
                view.selected_fee_token,
                view.generating,
            ))
            .children(fee_policy_warning.map(|warning| {
                ui::private_action::warning(view.element_id("fee-policy-warning"), warning).small()
            }));
        (
            card,
            view.public_broadcaster_submit_disabled(&fee_token_options),
            fee_token_warning,
        )
    }

    /// Self-broadcast needs an available gas payer and, when sponsored, an eligible one and a
    /// ready estimate.
    fn self_broadcast_submit_disabled(
        &self,
        view: &DeliveryFormView<'_>,
        effective_chain: Option<&wallet_ops::settings::EffectiveChainConfig>,
    ) -> bool {
        let effective_funding =
            effective_self_broadcast_funding_mode(effective_chain, view.self_broadcast_funding);
        let sponsored_estimate_ready = sponsored_estimate_allows_submission(
            effective_funding,
            view.sponsored_funding_estimate,
            view.sponsored_estimate_pending,
        );
        view.self_broadcast_gas_payer_uuid
            .and_then(|uuid| self.selected_self_broadcast_gas_payer_account(Some(uuid)))
            .is_none_or(|account| {
                effective_funding == SelfBroadcastFundingMode::PrivateSponsorship
                    && !wallet_ops::sponsored_signer_eligible(&account.source)
            })
            || !sponsored_estimate_ready
    }

    /// The self-broadcast fee card with its gas price button, then the estimate's status, and the
    /// custom-fee row.
    fn render_fee_details(
        &self,
        view: &DeliveryFormView<'_>,
        mut card: gpui::Div,
        cx: &App,
    ) -> gpui::Div {
        if view.delivery_mode == DeliveryMode::SelfBroadcast {
            let sponsored = effective_self_broadcast_funding_mode(
                self.effective_chain_configs.get(view.asset.chain_id),
                view.self_broadcast_funding,
            ) == SelfBroadcastFundingMode::PrivateSponsorship;
            let (gas_price, message) = render_self_broadcast_gas_price(
                view.root.clone(),
                view.key,
                view.kind,
                view.self_broadcast_gas_fee,
                sponsored.then_some(view.sponsored_incentive),
                view.sponsored_custom_incentive_input,
                view.generating,
                cx,
            );
            let display = view
                .sponsored_funding_estimate
                .map(|state| self.sponsored_funding_estimate_display(state));
            // Debug UI fixture: `delivery:estimate` shows a stand-in fee display on the card only.
            #[cfg(debug_assertions)]
            let display = display.or_else(|| {
                self.ui_fixture_self_broadcast_fee_display(view.key.chain_id, sponsored)
            });
            card = card.child(render_sponsored_funding_estimate(
                view.root.clone(),
                view.key,
                view.kind,
                display.as_ref(),
                gas_price,
                message,
                view.sponsored_funding_breakdown_open,
            ));
            if view.sponsored_funding_estimate.is_none() && view.sponsored_estimate_pending {
                card = card.child(render_public_broadcaster_cost_status(
                    self.unshield_spinner_tick,
                    CostEstimateStatus::EstimatingSelfBroadcast,
                ));
            }
        }
        if view.custom_fee_row_visible() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(app_muted_text("Custom transaction fee"))
                    .child(super::fee_editor::fee_edit_button(
                        view.root.clone(),
                        view.kind,
                        view.key,
                    )),
            );
        }
        card
    }

    /// Fee-token warning, cost preview or status, submission progress, the form error and the
    /// locked-notes warning.
    fn render_delivery_status(
        &self,
        view: &DeliveryFormView<'_>,
        mut card: gpui::Div,
        fee_token_warning: Option<&'static str>,
        cx: &App,
    ) -> gpui::Div {
        card = card.children(
            fee_token_warning
                .map(|warning| view.fee_token_notice(warning, self.unshield_spinner_tick)),
        );

        if should_render_public_broadcaster_cost_preview(
            view.delivery_mode,
            view.has_result,
            view.error.is_some(),
        ) {
            card = card.children(self.render_cost_preview(view));
        }

        if view.broadcast_generating()
            && let Some(active) = private_broadcaster_closed_active_progress(
                self.private_broadcaster_progress.as_ref(),
                view.kind,
                view.key,
                view.generation_id,
            )
        {
            card = card.child(render_private_submission_active_status_notice(
                view.root.clone(),
                view.key,
                view.kind,
                &active,
            ));
        }

        if view.generating && view.delivery_mode == DeliveryMode::ManualCalldata {
            card = card.child(render_unshield_generating_status(
                self.unshield_spinner_tick,
                view.generation_stage,
            ));
        }

        if let Some(error) = view.error {
            card = card.child(self.render_form_error(view, error, cx));
        }

        card.children(self.render_locked_notes_line(view, cx))
    }

    fn render_cost_preview(&self, view: &DeliveryFormView<'_>) -> Option<gpui::Div> {
        if let Some(estimate) = view.preview_estimate {
            let anchor_rate = self
                .public_broadcaster_anchor_cache
                .cached_rate(view.asset.chain_id, estimate.fee_token);
            Some(render_public_broadcaster_cost_estimate(
                view.root.clone(),
                view.key,
                view.kind,
                view.asset,
                estimate,
                anchor_rate,
                Some(&self.effective_token_registry),
                &self.public_broadcaster_anchor_cache,
                view.transaction_fee_breakdown_open,
                view.estimating_cost,
                view.custom_fee_amount,
                (!view.generating && !view.gateway_executing).then(|| {
                    super::fee_editor::fee_edit_button(view.root.clone(), view.kind, view.key)
                        .disabled(!view.can_edit_broadcaster_fee)
                        .into_any_element()
                }),
            ))
        } else {
            public_broadcaster_cost_status(view.cost_estimate_pending, view.estimating_cost).map(
                |status| render_public_broadcaster_cost_status(self.unshield_spinner_tick, status),
            )
        }
    }

    fn render_form_error(&self, view: &DeliveryFormView<'_>, error: &str, cx: &App) -> gpui::Div {
        action_alert(
            view.element_id("form-error"),
            AlertVariant::Error,
            format_desktop_form_error(
                error,
                view.asset,
                view.selected_fee_token,
                deducted_same_token_custom_fee(
                    view.asset.token,
                    view.selected_fee_token,
                    view.fee_mode,
                    view.custom_fee_amount,
                ),
                Some(&self.effective_token_registry),
            ),
            view.estimate_retry_visible()
                .then(|| view.estimate_retry_button()),
            cx,
        )
    }
}

/// A small `variant` alert with its `action` inside, at the message's right.
fn action_alert(
    id: SharedString,
    variant: AlertVariant,
    message: impl Into<SharedString>,
    action: Option<Button>,
    cx: &App,
) -> gpui::Div {
    ui::controls::alert_frame(
        id,
        variant,
        message,
        action.map(gpui::IntoElement::into_any_element),
        cx,
    )
}

impl DeliveryFormView<'_> {
    fn element_id(&self, action: &str) -> SharedString {
        delivery_element_id(self.key, self.kind, action)
    }

    /// The fee-token warning. A search still in progress shows as a status card, like a running
    /// estimate.
    fn fee_token_notice(&self, warning: &'static str, spinner_tick: usize) -> gpui::AnyElement {
        if warning == crate::root::public_broadcaster::SEARCHING_FOR_PUBLIC_BROADCASTERS {
            return gpui::IntoElement::into_any_element(render_public_broadcaster_cost_status(
                spinner_tick,
                CostEstimateStatus::SearchingBroadcasters,
            ));
        }
        gpui::IntoElement::into_any_element(
            ui::private_action::warning(self.element_id("fee-token-warning"), warning).small(),
        )
    }

    /// Debug selectors the routing tests click by.
    const fn selector(&self, send: &'static str, unshield: &'static str) -> &'static str {
        match self.kind {
            DeliveryFormKind::Send => send,
            DeliveryFormKind::Unshield => unshield,
        }
    }

    /// The form's Generate action, shared by the button and the amount's Enter handler.
    fn generate_handler(&self) -> impl Fn(&mut Window, &mut App) + Clone + use<> {
        let root = self.root.clone();
        let (kind, key) = (self.kind, self.key);
        move |window, cx| {
            root.update(cx, |root, cx| match kind {
                DeliveryFormKind::Send => root.generate_send_calldata_from_form(key, window, cx),
                DeliveryFormKind::Unshield => {
                    root.generate_unshield_calldata_from_form(key, window, cx);
                }
            });
        }
    }

    const fn broadcast_generating(&self) -> bool {
        self.generating
            && matches!(
                self.delivery_mode,
                DeliveryMode::PublicBroadcaster | DeliveryMode::SelfBroadcast
            )
    }

    fn recipient_field(&self, label: &'static str, options: &[RecipientOption]) -> gpui::Div {
        labeled_field(
            label,
            render_recipient_picker(
                self.root.clone(),
                self.key,
                self.kind,
                self.recipient_input,
                self.recipient_value,
                self.recipient_suggestions_open,
                self.recipient_suggestion_index,
                self.recipient_suggestions_scroll,
                options,
                self.generating,
            ),
        )
        // Takes the spare width of a row it shares; the amount fills a row of its own.
        .flex_grow(100.0)
        .flex_basis(gpui::rems(15.0))
        .min_w(px(0.0))
    }

    /// `max` is the Max label's amount and whether it is only an upper bound.
    fn amount_field(&self, max: (U256, bool), submit_disabled: bool) -> gpui::Div {
        let (max_amount, upper_bound) = max;
        let max_amount = private_action_metric_display_amount(max_amount, self.asset.decimals);
        let unit_hint = if self.asset.decimals.is_some() {
            format!("{} amount", self.asset.label)
        } else {
            "Raw base units for this unknown token".to_string()
        };
        render_private_action_amount_field(
            self.root.clone(),
            self.key,
            self.kind,
            unit_hint,
            Some(if upper_bound {
                format!("≈ {max_amount}")
            } else {
                max_amount
            }),
            self.generating,
            private_action_amount_input(
                self.amount_input,
                self.generating,
                !submit_disabled,
                self.generate_handler(),
            ),
        )
        .flex_grow_1()
        .flex_basis(px(220.0))
        .min_w(px(0.0))
    }

    /// A pin conflict keeps submit enabled: submitting is how the user reaches the override.
    fn public_broadcaster_submit_disabled(
        &self,
        fee_token_options: &[PublicBroadcasterFeeTokenOption],
    ) -> bool {
        public_broadcaster_submit_disabled_for_fee_token_options(
            fee_token_options,
            self.selected_fee_token,
        ) || (!broadcaster_estimate_allows_submission(
            self.cost_estimate,
            self.cost_estimate_pending || self.estimating_cost,
        ) && !self.pin_conflict_awaits_choice)
    }

    const fn submit_label(&self) -> &'static str {
        if self.generating {
            "Preparing..."
        } else if self.submitted {
            "Submitted"
        } else {
            match self.delivery_mode {
                DeliveryMode::PublicBroadcaster => "Submit",
                DeliveryMode::SelfBroadcast => "Self-broadcast",
                DeliveryMode::ManualCalldata => "Generate calldata",
            }
        }
    }

    fn submit_button(&self, submit_disabled: bool) -> Button {
        let selector = self.selector("send-generate", "unshield-generate");
        let generate = self.generate_handler();
        app_button(self.element_id("generate"), self.submit_label())
            .debug_selector(move || selector.into())
            .primary()
            .loading(self.generating)
            .disabled(submit_disabled)
            .tooltip(if self.generation_ready {
                "Prepare private transaction"
            } else {
                "Generation is available after wallet sync finishes"
            })
            .on_click(move |_event, window, cx| generate(window, cx))
    }

    fn custom_fee_row_visible(&self) -> bool {
        self.delivery_mode == DeliveryMode::PublicBroadcaster
            && self.custom_fee_amount.is_some()
            && (self.preview_estimate.is_none() || self.error.is_some())
            && !self.generating
            && !self.gateway_executing
            && !self.has_result
    }

    /// Nothing else restarts a failed or abandoned estimate until an input changes.
    fn estimate_retry_visible(&self) -> bool {
        self.delivery_mode == DeliveryMode::PublicBroadcaster
            && self.cost_estimate.is_none()
            && !self.cost_estimate_pending
            && !self.estimating_cost
            && !self.generating
            && !self.has_result
            && !self.pin_conflict_awaits_choice
    }

    fn estimate_retry_button(&self) -> Button {
        let selector = self.selector("send-estimate-retry", "unshield-estimate-retry");
        let root = self.root.clone();
        let (kind, key) = (self.kind, self.key);
        app_button(self.element_id("estimate-retry"), "Retry")
            .debug_selector(move || selector.into())
            .outline()
            .small()
            .flex_none()
            .on_click(move |_event, _window, cx| {
                root.update(cx, |root, cx| {
                    root.schedule_public_broadcaster_cost_estimate(kind, key, cx);
                });
            })
    }
}

/// The tokens a Send or Unshield form spends, besides Unshield's gas top-up: its own, the
/// broadcaster fee token in broadcaster delivery, and wrapped native when a self-broadcast's
/// sponsorship lacks it.
fn spend_tokens(
    token: Address,
    delivery_mode: DeliveryMode,
    fee_token: Address,
    sponsorship: Option<&SponsoredFundingEstimateState>,
) -> impl Iterator<Item = Address> {
    let fee_token = (delivery_mode == DeliveryMode::PublicBroadcaster).then_some(fee_token);
    let wrapped_native = match sponsorship {
        Some(
            SponsoredFundingEstimateState::InsufficientWrappedNative { token: wrapped, .. }
            | SponsoredFundingEstimateState::InsufficientWrappedNativeForQuote {
                token: wrapped, ..
            },
        ) if delivery_mode == DeliveryMode::SelfBroadcast => *wrapped,
        _ => None,
    };
    [Some(token), fee_token, wrapped_native]
        .into_iter()
        .flatten()
}

fn render_sponsored_self_broadcast_result(
    result: &wallet_ops::DesktopSponsoredSelfBroadcastResult,
) -> gpui::Div {
    let authorization = result.prepared.authorization;
    let (status, border) = match result.outcome.receipt() {
        Some(receipt) => (
            if receipt.receipt.status {
                "Sponsored transaction confirmed"
            } else {
                "Sponsored transaction reverted"
            },
            self_broadcast_receipt_tone(receipt),
        ),
        None => ("Sponsored retries stopped locally", theme::WARNING),
    };
    let mut content = div()
        .flex()
        .flex_col()
        .gap_1()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::SURFACE_ELEVATED))
        .border_1()
        .border_color(rgb(border))
        .child(app_strong_text(status))
        .child(app_muted_text(format!(
            "Builder payment: {} native base units",
            authorization.builder_payment
        )))
        .child(app_muted_text(format!(
            "Private wrapped-native spend: {} (protocol fee {})",
            authorization.gross_wrapped_native_spend, authorization.protocol_fee
        )))
        .child(app_muted_text(format!(
            "Outer gas limit: {} · signer: {}",
            authorization.transaction_gas_limit,
            authorization.signer.to_checksum(None)
        )))
        .child(app_muted_text(
            "Priority fee is paid to the block builder in addition to the private builder payment.",
        ));
    if let Some(receipt) = result.outcome.receipt() {
        content = content
            .child(app_muted_text(format!(
                "Transaction: {}",
                receipt.receipt.tx_hash
            )))
            .child(app_muted_text(format!(
                "Block: {}",
                receipt.receipt.block_number
            )));
    }
    content
}
