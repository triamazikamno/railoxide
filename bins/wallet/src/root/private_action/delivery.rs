use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum SelfBroadcastPrivacyIconPlacement {
    DeliverySelector,
    PublicFunding,
}

pub(in crate::root) const fn self_broadcast_privacy_icon_placement(
    sponsorship_enabled: bool,
) -> SelfBroadcastPrivacyIconPlacement {
    if sponsorship_enabled {
        SelfBroadcastPrivacyIconPlacement::PublicFunding
    } else {
        SelfBroadcastPrivacyIconPlacement::DeliverySelector
    }
}

pub(in crate::root) fn render_delivery_selector(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    mode: DeliveryMode,
    generating: bool,
    self_broadcast_available: bool,
    sponsorship_enabled: bool,
) -> gpui::Div {
    use ui::private_action::self_broadcast::{DeliveryChoice, delivery_selector};
    delivery_selector(
        delivery_element_id(key, kind, "mode-toggle"),
        match mode {
            DeliveryMode::PublicBroadcaster => DeliveryChoice::Broadcaster,
            DeliveryMode::SelfBroadcast => DeliveryChoice::SelfBroadcast,
            DeliveryMode::ManualCalldata => DeliveryChoice::ExternalWallet,
        },
        self_broadcast_available,
        true,
        self_broadcast_privacy_icon_placement(sponsorship_enabled)
            == SelfBroadcastPrivacyIconPlacement::DeliverySelector,
        generating,
        move |choice, window, cx| {
            let mode = match choice {
                DeliveryChoice::Broadcaster => DeliveryMode::PublicBroadcaster,
                DeliveryChoice::SelfBroadcast => DeliveryMode::SelfBroadcast,
                DeliveryChoice::ExternalWallet => DeliveryMode::ManualCalldata,
            };
            root.update(cx, |root, cx| match kind {
                DeliveryFormKind::Send => root.set_send_delivery_mode(key, mode, window, cx),
                DeliveryFormKind::Unshield => {
                    root.set_unshield_delivery_mode(key, mode, window, cx);
                }
            });
        },
    )
}

pub(in crate::root) fn render_public_broadcaster_settings(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    allow_suspicious_broadcasters: bool,
    favorites_only_broadcasters: bool,
    choice: &BroadcasterChoice,
    candidates: &[PublicBroadcasterCandidate],
    fee_token_options: &[PublicBroadcasterFeeTokenOption],
    selected_fee_token: Address,
    generating: bool,
) -> gpui::Stateful<gpui::Div> {
    use ui::private_action::{BroadcasterSettings, BroadcasterSettingsEvent};
    let fee_token = render_fee_token_selector(
        root.clone(),
        key,
        kind,
        fee_token_options,
        selected_fee_token,
        generating,
    );
    ui::private_action::broadcaster_settings(
        delivery_element_id(key, kind, "broadcaster-settings"),
        BroadcasterSettings {
            allow_out_of_range: allow_suspicious_broadcasters,
            favorites_only: favorites_only_broadcasters,
            random_selected: matches!(choice, BroadcasterChoice::Random),
            specific_label: selected_broadcaster_label(choice, candidates),
            candidate_count: candidates.len(),
            disabled: generating,
        },
        fee_token,
        move |event, window, cx| {
            root.update(cx, |root, cx| match event {
                BroadcasterSettingsEvent::AllowOutOfRange(checked) => {
                    root.set_allow_suspicious_broadcasters(kind, key, checked, cx);
                }
                BroadcasterSettingsEvent::FavoritesOnly(checked) => {
                    root.set_favorites_only_broadcasters(kind, key, checked, cx);
                }
                BroadcasterSettingsEvent::ChooseSpecific => {
                    root.open_broadcaster_picker(kind, key, window, cx);
                }
                BroadcasterSettingsEvent::Random => match kind {
                    DeliveryFormKind::Send => {
                        root.set_send_broadcaster_choice(key, BroadcasterChoice::Random, cx);
                    }
                    DeliveryFormKind::Unshield => {
                        root.set_unshield_broadcaster_choice(key, BroadcasterChoice::Random, cx);
                    }
                },
            });
        },
    )
}

pub(in crate::root) fn render_self_broadcast_settings(
    root: Entity<WalletRoot>,
    wallet: &WalletRoot,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    accounts: &[PublicAccountMetadata],
    selected_uuid: Option<&str>,
    gas_payer_select: &Entity<SelectState<FullWidthSelectItems<SelfBroadcastGasPayerSelectItem>>>,
    funding: SelfBroadcastFundingMode,
    custom_incentive_input: &Entity<InputState>,
    show_sponsored_funding_choice: bool,
    sponsorship_unavailable_reason: Option<&'static str>,
    signer_note: Option<&'static str>,
    generating: bool,
) -> gpui::Div {
    use ui::private_action::self_broadcast::{self as shared, FundingChoice};
    let balance_snapshot = wallet.public_balance_snapshot.as_deref();
    let funding = if show_sponsored_funding_choice {
        funding
    } else {
        SelfBroadcastFundingMode::PublicBalance
    };
    let sponsored = funding == SelfBroadcastFundingMode::PrivateSponsorship;
    let missing = !accounts.is_empty()
        && !accounts
            .iter()
            .any(|account| Some(account.public_account_uuid.as_str()) == selected_uuid);
    let zero = !sponsored
        && selected_uuid.is_some_and(|uuid| {
            self_broadcast_native_balance_state(balance_snapshot, key.chain_id, uuid)
                == SelfBroadcastNativeBalanceState::Zero
        });
    let random_enabled = accounts.iter().any(|account| {
        if sponsored {
            Some(account.public_account_uuid.as_str()) != selected_uuid
        } else {
            self_broadcast_gas_payer_random_candidate(
                account,
                selected_uuid,
                key.chain_id,
                balance_snapshot,
            )
        }
    });
    // The first line of the picker's list text: the amount, or a fetch state.
    let signer_balance = selected_uuid.filter(|_| !missing).and_then(|uuid| {
        let (balance, _, _) = wallet.gas_payer_balance(key.chain_id, uuid);
        balance.lines().next().map(str::to_owned)
    });
    shared::settings(
        delivery_element_id(key, kind, "self-broadcast-settings"),
        shared::Settings {
            funding: if sponsored {
                FundingChoice::Sponsorship
            } else {
                FundingChoice::PublicBalance
            },
            show_sponsorship: show_sponsored_funding_choice,
            sponsorship_unavailable: sponsorship_unavailable_reason.map(str::to_owned),
            no_signers: accounts.is_empty(),
            signer_note: signer_note.map(str::to_owned),
            signer_error: zero.then(|| SELF_BROADCAST_ZERO_GAS_PAYER_WARNING.to_owned()),
            signer_balance,
            random_enabled,
            disabled: generating,
            sponsorship_disclosure: false,
        },
        shared::signer_select(
            gas_payer_select,
            sponsored,
            missing,
            zero,
            generating || accounts.is_empty(),
        ),
        self_broadcast_settings_handler(root, key, kind, custom_incentive_input.clone()),
    )
}

/// Applies a settings or incentive event to the `kind` form of `key`.
fn self_broadcast_settings_handler(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    custom_input: Entity<InputState>,
) -> impl Fn(ui::private_action::self_broadcast::SettingsEvent, &mut Window, &mut App) + 'static {
    use ui::private_action::self_broadcast::{FundingChoice, IncentiveChoice, SettingsEvent};
    move |event, window, cx| {
        root.update(cx, |root, cx| match event {
            SettingsEvent::Funding(funding) => root.set_self_broadcast_funding_mode(
                kind,
                key,
                if funding == FundingChoice::Sponsorship {
                    SelfBroadcastFundingMode::PrivateSponsorship
                } else {
                    SelfBroadcastFundingMode::PublicBalance
                },
                window,
                cx,
            ),
            SettingsEvent::Incentive(incentive) => {
                let selected = match incentive {
                    IncentiveChoice::Economy => SponsoredIncentive::Economy,
                    IncentiveChoice::Standard => SponsoredIncentive::Standard,
                    IncentiveChoice::Priority => SponsoredIncentive::Priority,
                    IncentiveChoice::Custom => {
                        let Ok(percent) = custom_input.read(cx).value().trim().parse::<u8>() else {
                            return;
                        };
                        SponsoredIncentive::Custom(percent)
                    }
                };
                root.set_sponsored_incentive(kind, key, selected, cx);
            }
            SettingsEvent::RandomSigner => {
                root.choose_random_self_broadcast_gas_payer(kind, key, window, cx);
            }
        });
    }
}

/// The fee card's gas price button for the `kind` form of `key`, whose popover holds the
/// incentive controls under sponsorship and the gas editor, and the card's message: the custom
/// incentive's problem, otherwise the gas editor's first.
pub(in crate::root) fn render_self_broadcast_gas_price(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    gas_fee: &Eip1559GasFeeEditorState,
    incentive: Option<SponsoredIncentive>,
    custom_incentive_input: &Entity<InputState>,
    generating: bool,
    cx: &App,
) -> (
    gpui_component::popover::Popover,
    Option<(String, ui::private_action::self_broadcast::MessageTone)>,
) {
    use ui::private_action::self_broadcast as shared;
    let custom = gas_fee.mode == Eip1559GasFeeMode::Custom;
    let incentive = self_broadcast_incentive(incentive, custom_incentive_input, cx);
    let message = self_broadcast_gas_message(incentive.and_then(|(_, _, error)| error), gas_fee);
    let button = shared::gas_price_button(
        delivery_element_id(key, kind, "gas-price"),
        shared::GasPrice {
            custom,
            max_fee: self_broadcast_max_fee(gas_fee, custom, cx),
            incentive: incentive.map(|(choice, percent, _)| (choice, percent)),
            disabled: generating,
        },
        self_broadcast_gas_popover(
            root,
            key,
            kind,
            incentive,
            custom_incentive_input.clone(),
            generating,
        ),
    );
    (button, message)
}

/// The max fee in gwei for the gas price button: the custom input's, otherwise the quote's.
fn self_broadcast_max_fee(
    gas_fee: &Eip1559GasFeeEditorState,
    custom: bool,
    cx: &App,
) -> Option<String> {
    use crate::root::gas_fee::{format_gwei, parse_gwei_to_wei};
    if custom {
        parse_gwei_to_wei(gas_fee.max_fee_input.read(cx).value().as_ref())
            .ok()
            .map(format_gwei)
    } else {
        gas_fee
            .quote
            .map(|quote| format_gwei(quote.suggested_max_fee_per_gas))
    }
}

/// While sponsored, the selected incentive, a valid custom incentive's percent and the custom
/// input's problem.
fn self_broadcast_incentive(
    incentive: Option<SponsoredIncentive>,
    custom_incentive_input: &Entity<InputState>,
    cx: &App,
) -> Option<(
    ui::private_action::self_broadcast::IncentiveChoice,
    Option<u8>,
    Option<&'static str>,
)> {
    use ui::private_action::self_broadcast::IncentiveChoice;
    // Derived from the input, as the sponsored estimate is: `form.error` clears on any edit.
    incentive.map(|incentive| {
        let parsed = sponsored_incentive_from_text(
            incentive,
            custom_incentive_input.read(cx).value().as_ref(),
        );
        let choice = match incentive {
            SponsoredIncentive::Economy => IncentiveChoice::Economy,
            SponsoredIncentive::Standard => IncentiveChoice::Standard,
            SponsoredIncentive::Priority => IncentiveChoice::Priority,
            SponsoredIncentive::Custom(_) => IncentiveChoice::Custom,
        };
        let percent = match &parsed {
            Ok(SponsoredIncentive::Custom(percent)) => Some(*percent),
            _ => None,
        };
        (choice, percent, parsed.err())
    })
}

/// The fee card's message: the incentive's problem, otherwise the gas editor's error, otherwise
/// its quote error, a warning while a quote is still held.
fn self_broadcast_gas_message(
    incentive_error: Option<&str>,
    gas_fee: &Eip1559GasFeeEditorState,
) -> Option<(String, ui::private_action::self_broadcast::MessageTone)> {
    use ui::private_action::self_broadcast::MessageTone;
    let gas_message = gas_fee
        .error
        .as_ref()
        .map(|error| (error.to_string(), MessageTone::Danger))
        .or_else(|| {
            gas_fee.quote_error.as_ref().map(|error| {
                let tone = if gas_fee.quote.is_some() {
                    MessageTone::Warning
                } else {
                    MessageTone::Danger
                };
                (error.to_string(), tone)
            })
        });
    incentive_error
        .map(|error| (error.to_owned(), MessageTone::Danger))
        .or(gas_message)
}

/// The gas price popover's content: the incentive controls while sponsored, then the gas editor
/// of the `kind` form of `key`.
fn self_broadcast_gas_popover(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    incentive: Option<(
        ui::private_action::self_broadcast::IncentiveChoice,
        Option<u8>,
        Option<&'static str>,
    )>,
    custom_input: Entity<InputState>,
    generating: bool,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyElement + 'static {
    use ui::private_action::self_broadcast as shared;
    let target = Eip1559GasFeeTarget::Private { key, kind };
    move |_window, cx| {
        let wallet = root.read(cx);
        let gas_fee = match kind {
            DeliveryFormKind::Send => wallet
                .send_forms
                .get(&key)
                .map(|form| &form.self_broadcast_gas_fee),
            DeliveryFormKind::Unshield => wallet
                .unshield_forms
                .get(&key)
                .map(|form| &form.self_broadcast_gas_fee),
        };
        // Not in `input_enter_scope`: Enter in the popover must not submit the form.
        div()
            .flex()
            .flex_col()
            .gap_3()
            .children(incentive.map(|(choice, _, error)| {
                shared::incentive_controls(
                    choice,
                    private_action_input(&custom_input)
                        .disabled(generating)
                        .w_40(),
                    error.map(str::to_owned),
                    generating,
                    self_broadcast_settings_handler(root.clone(), key, kind, custom_input.clone()),
                )
            }))
            .children(gas_fee.map(|gas_fee| {
                render_eip1559_gas_fee_editor(root.clone(), &target, gas_fee, generating)
            }))
            .into_any_element()
    }
}

pub(in crate::root) fn render_sponsored_funding_estimate(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    kind: DeliveryFormKind,
    display: Option<&SponsoredFundingEstimateDisplay>,
    header: impl IntoElement,
    message: Option<(String, ui::private_action::self_broadcast::MessageTone)>,
    breakdown_open: bool,
) -> gpui::Div {
    ui::private_action::self_broadcast::estimated_fees(
        delivery_element_id(key, kind, "funding-estimate"),
        display,
        header,
        message,
        public_action_protocol_fee_label(RAILGUN_PROTOCOL_FEE_BPS),
        breakdown_open,
        move |open, _window, cx| {
            root.update(cx, |root, cx| {
                root.set_sponsored_funding_breakdown_open(kind, key, open, cx);
            });
        },
    )
}

pub(in crate::root) fn self_broadcast_gas_payer_select_trigger_row(
    label: &str,
    address: &Address,
) -> gpui::Div {
    ui::private_action::self_broadcast::signer_trigger_row(label.to_owned(), short_address(address))
}

impl WalletRoot {
    // Query the live cache together. A transaction can invalidate a row before the next
    // desktop snapshot, and a failed first read leaves no row at all.
    fn gas_payer_balance(&self, chain_id: u64, id: &str) -> (String, Option<&'static str>, bool) {
        let state = self
            .current_public_balance_scope(chain_id)
            .map_or_default(|scope| self.public_balance_cache.account_refresh(&scope, id));
        let row = state
            .row
            .as_ref()
            .filter(|row| row.account.status == PublicAccountStatus::Active);
        let native = row.and_then(|row| {
            row.balances.iter().find(|entry| {
                entry.asset.id == PublicAssetId::Native && entry.amount.amount().is_some()
            })
        });
        let (balance, action) = if let Some(native) = native {
            let amount = format!(
                "{} {}",
                public_balance_amount_label(&native.amount, native.asset.decimals),
                native_token_display_label(chain_id)
            );
            if state.failed {
                (
                    format!("{amount} · stale\nRefresh failed"),
                    Some("Retry balance"),
                )
            } else if row.is_some_and(|row| row.observed_at.is_none()) {
                (format!("{amount} · stale"), Some("Retry balance"))
            } else {
                (amount, None)
            }
        } else if state.failed {
            ("Refresh failed".to_owned(), Some("Retry balance"))
        } else if row.is_some() {
            ("Unavailable".to_owned(), Some("Retry balance"))
        } else {
            ("Not fetched".to_owned(), Some("Fetch balance"))
        };
        (balance, action, state.refreshing)
    }
}

pub(in crate::root) fn self_broadcast_gas_payer_select_menu_row(
    item: &SelfBroadcastGasPayerSelectItem,
    cx: &App,
) -> gpui::Div {
    let Some(root) = item.root.upgrade() else {
        return div();
    };
    let (balance, action, fetching) = root
        .read(cx)
        .gas_payer_balance(item.chain_id, &item.public_account_uuid);
    let fetch = action
        .or_else(|| fetching.then_some("Refreshing balance"))
        .map(|label| self_broadcast_gas_payer_fetch_button(item, label, fetching));
    ui::private_action::self_broadcast::signer_menu_row_with_action(
        item.label.to_string(),
        short_address(&item.address),
        balance,
        fetch,
    )
}

/// Fetches one picker candidate's balances without selecting it or closing the picker.
fn self_broadcast_gas_payer_fetch_button(
    item: &SelfBroadcastGasPayerSelectItem,
    label: &'static str,
    fetching: bool,
) -> gpui::AnyElement {
    let root = item.root.clone();
    let chain_id = item.chain_id;
    let public_account_uuid = item.public_account_uuid.clone();
    let id = format!("gas-payer-fetch-{public_account_uuid}");
    // Not disabled while fetching: a disabled button takes focus on mouse down, which closes
    // the menu. A loading button already ignores clicks.
    app_button_base(SharedString::from(id.clone()))
        .ghost()
        .xsmall()
        .compact()
        .icon(Icon::empty().path(ui::icons::refresh_ccw_icon_path()))
        .accessibility_label(label)
        .tooltip(label)
        .tab_stop(false)
        .loading(fetching)
        .debug_selector(move || id)
        .on_click(move |_, window, cx| {
            // The list row confirms on click.
            cx.stop_propagation();
            let window = window.window_handle();
            let _ = root.update(cx, |root, cx| {
                root.schedule_account_public_balance_refresh(
                    chain_id,
                    [public_account_uuid.as_ref()],
                    Some(window),
                    cx,
                );
            });
        })
        .into_any_element()
}

pub(in crate::root) fn render_unshield_output_toggle(
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    chain_id: u64,
    unwrap: bool,
    generating: bool,
) -> gpui::Div {
    let Some((native_label, wrapped_label)) = native_wrapped_output_labels(chain_id) else {
        return div();
    };
    ui::private_action::unshield_output_toggle(
        unshield_element_id(key, "output-toggle"),
        native_label,
        wrapped_label,
        unwrap,
        generating,
        move |unwrap, window, cx| {
            root.update(cx, |root, cx| {
                root.request_unshield_unwrap(key, unwrap, window, cx);
            });
        },
    )
}

#[cfg(test)]
mod gas_payer_layout_tests;
