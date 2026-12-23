use gpui_component::{h_flex, v_flex};

use super::*;

pub(super) fn append_walletconnect_simulation_risk(
    request_key: &str,
    fee_state: Option<&WalletConnectFeeState>,
    risks: &mut Vec<WalletConnectRisk>,
) {
    if let Some(state) = fee_state.filter(|state| state.request_key.as_ref() == request_key)
        && let Some(risk) = walletconnect_simulation_risk(&state.review)
    {
        risks.push(risk);
    }
}

pub(super) fn render_walletconnect_request_error(
    request: &WalletConnectRequestUi,
    shared_error: Option<&str>,
) -> Option<gpui::Div> {
    let error = request.admission_error.as_deref().or(shared_error)?;
    let id = "walletconnect-request-dialog-error";
    Some(
        div()
            .w_full()
            .debug_selector(|| id.to_owned())
            .child(Alert::error(id, error.to_owned()).small()),
    )
}

pub(in crate::root::walletconnect::root) fn render_walletconnect_intent_risk(
    request_key: &str,
    risk_index: usize,
    risk: &WalletConnectRisk,
) -> gpui::Div {
    let message = match risk {
        WalletConnectRisk::ListedSite { providers } => walletconnect_site_list_warning(providers),
        WalletConnectRisk::Allowance {
            spender,
            warning: AllowanceWarning::Unlimited,
        } => format!(
            "Unlimited allowance: {} can keep spending this token until the allowance is revoked.",
            spender.to_checksum(None)
        ),
        WalletConnectRisk::ForeignTransferSource { source } => format!(
            "This transferFrom call attempts to move funds from {}.",
            source.to_checksum(None)
        ),
        WalletConnectRisk::AttachedNativeValue(amount) => format!(
            "This token operation also sends {} to the contract.",
            amount.display
        ),
        WalletConnectRisk::UndecodedContractCall { selector } => format!(
            "This contract call could not be decoded{}. Inspect the raw request before approving.",
            selector.map_or_else(String::new, |selector| {
                format!(" (selector 0x{})", alloy::hex::encode(selector))
            })
        ),
        WalletConnectRisk::Allowance {
            warning: AllowanceWarning::EffectivelyUnlimited,
            ..
        }
        | WalletConnectRisk::DescribedTypedData
        | WalletConnectRisk::SignsForOtherChain { .. } => risk.authorization_label(),
        WalletConnectRisk::UnrecognizedTypedData => {
            "The wallet can't tell what signing this typed data authorizes. Typed-data signatures \
             can authorize token transfers; inspect the raw request before signing."
                .to_owned()
        }
        WalletConnectRisk::WouldRevert { reason } => format!("Would revert: {reason}"),
    };
    let id = SharedString::from(format!(
        "walletconnect-request-risk-{request_key}-{risk_index}"
    ));
    let selector = id.to_string();
    let alert = match risk {
        WalletConnectRisk::ListedSite { .. }
        | WalletConnectRisk::Allowance { .. }
        | WalletConnectRisk::WouldRevert { .. } => Alert::error(id, message).small(),
        WalletConnectRisk::ForeignTransferSource { .. }
        | WalletConnectRisk::AttachedNativeValue(..)
        | WalletConnectRisk::UndecodedContractCall { .. }
        | WalletConnectRisk::DescribedTypedData
        | WalletConnectRisk::SignsForOtherChain { .. }
        | WalletConnectRisk::UnrecognizedTypedData => Alert::warning(id, message).small(),
    };
    // Tests find a risk by its id.
    div().w_full().debug_selector(|| selector).child(alert)
}

/// The wallet's facts, then any community description as a card of its own.
pub(super) fn render_walletconnect_intent_cards(
    request_key: &str,
    intent: &WalletConnectIntentView<'_>,
    chains: &EffectiveChainRegistry,
    content_width: Pixels,
) -> gpui::Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(render_walletconnect_intent_card(
            request_key,
            intent,
            chains,
            content_width,
        ))
        .when_some(intent.hero.summary.description(), |this, description| {
            this.child(
                description.render_section(SharedString::from(format!("community-{request_key}"))),
            )
        })
}

fn render_walletconnect_intent_card(
    request_key: &str,
    intent: &WalletConnectIntentView<'_>,
    chains: &EffectiveChainRegistry,
    content_width: Pixels,
) -> gpui::Div {
    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .bg(rgb(theme::SURFACE_ELEVATED))
        .p(px(12.0))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(review::heading(intent.hero.verb))
                .when(
                    intent.action != WalletConnectIntentAction::ChainSwitch,
                    |this| {
                        this.child(walletconnect_approved_chain_chip(
                            &walletconnect_intent_chain_display(intent.chain_id, chains),
                        ))
                    },
                ),
        )
        .when_some(
            render_walletconnect_intent_hero(intent, chains),
            gpui::ParentElement::child,
        );

    if walletconnect_should_render_token_contract(intent.action)
        && let Some(token) = walletconnect_intent_token_contract(&intent.amount)
    {
        card = card.child(render_walletconnect_address_row(
            "Token contract",
            token,
            walletconnect_token_contract_recognition(&intent.amount),
            request_key,
        ));
    }

    let party_count = intent.parties.len();
    let mut party_flow = v_flex().w_full().min_w_0().gap_3().pt(px(6.0));
    for (index, party) in intent.parties.iter().enumerate() {
        party_flow = party_flow.child(render_walletconnect_party_row(
            party,
            request_key,
            content_width,
            intent.hero.summary.description().is_some(),
        ));
        if intent.action.allows_party_connector() && index + 1 < party_count {
            party_flow = party_flow.child(
                div()
                    .w_full()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(gpui_component::Icon::new(IconName::ArrowDown)),
            );
        }
    }
    card = card.when(party_count > 0, |card| card.child(party_flow));
    if let Some(attached_native) = intent.attached_native.as_ref()
        && !matches!(
            &intent.hero.summary,
            WalletConnectHeroSummary::ContractCall { .. }
        )
    {
        card = card.child(
            app_muted_text(format!(
                "Attached native value: {}",
                attached_native.display
            ))
            .whitespace_normal(),
        );
    }
    card.when_some(intent.hero.approval_effect.as_deref(), |card, effect| {
        card.child(
            Alert::new(
                SharedString::from(format!("walletconnect-approval-effect-{request_key}")),
                effect.to_owned(),
            )
            .small()
            .text_size(APP_TEXT_SIZE)
            .text_color(rgb(theme::TEXT_MUTED)),
        )
    })
    .when(intent.show_zero_native_value(), |card| {
        card.child(review::field(
            "Native value",
            review::amount(intent.native_currency.format_amount(U256::ZERO), false),
        ))
    })
}

fn walletconnect_intent_chain_display(
    chain_id: u64,
    chains: &EffectiveChainRegistry,
) -> WalletConnectApprovedChainDisplay {
    let mut display = approved_chain_display_item(&format!("eip155:{chain_id}"));
    if let Some(chain) = chains.get(chain_id) {
        display.label.clone_from(&chain.name);
    }
    display
}

fn render_walletconnect_intent_hero(
    intent: &WalletConnectIntentView<'_>,
    chains: &EffectiveChainRegistry,
) -> Option<gpui::Div> {
    let mut hero = div().w_full().min_w(px(0.0)).flex().items_center().gap_3();
    if let Some(path) = intent.icon.clone() {
        hero = hero.child(img(path).size(px(34.0)).rounded_full().flex_none());
    }
    let mut body = div().min_w(px(0.0)).flex_1().flex().flex_col().gap_1();
    if matches!(intent.hero.summary, WalletConnectHeroSummary::Amount)
        || intent.action == WalletConnectIntentAction::Approve
    {
        let (label, danger) = walletconnect_intent_amount_label(&intent.amount);
        body = body.child(review::amount(label, danger).text_size(px(22.0)));
        if let WalletConnectAmount::EffectivelyUnlimited { cap, .. } = &intent.amount {
            body = body.child(review::amount(cap.clone(), false));
        }
        if let Some(context) = intent.usd_context.as_deref() {
            body = body.child(app_muted_text(walletconnect_approximate_usd_label(context)));
        }
    }
    match &intent.hero.summary {
        WalletConnectHeroSummary::Amount => {}
        WalletConnectHeroSummary::PersonalMessage(summary) => {
            body = body.child(app_strong_text(format!("{} bytes", summary.bytes)));
            body = body.child(app_muted_text(summary.preview.as_deref().map_or_else(
                || "Binary or control-heavy message; inspect raw request".to_owned(),
                |preview| format!("Message: {preview}"),
            )));
        }
        WalletConnectHeroSummary::TypedData(summary) => {
            body = body.child(app_strong_text(
                summary
                    .domain_name
                    .as_deref()
                    .unwrap_or("No domain name supplied")
                    .to_owned(),
            ));
            body = body.child(app_muted_text(format!(
                "Primary type: {}",
                summary.primary_type
            )));
        }
        WalletConnectHeroSummary::ContractCall { .. } => {
            let attached_native = intent.attached_native.as_ref()?;
            body = body
                .child(review::amount(attached_native.display.clone(), false).text_size(px(22.0)));
            if let Some(usd) = attached_native.usd.as_deref() {
                body = body.child(app_muted_text(walletconnect_approximate_usd_label(usd)));
            }
        }
        WalletConnectHeroSummary::Policy(detail) => {
            body = body.child(app_muted_text(detail.clone()));
        }
        WalletConnectHeroSummary::ChainSwitch {
            from_chain_id,
            to_chain_id,
        } => {
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(walletconnect_approved_chain_chip(
                        &walletconnect_intent_chain_display(*from_chain_id, chains),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(app_muted_text("→"))
                            .child(walletconnect_approved_chain_chip(
                                &walletconnect_intent_chain_display(*to_chain_id, chains),
                            )),
                    ),
            );
        }
        WalletConnectHeroSummary::None => {
            body = body.child(app_strong_text("Review request details"));
        }
    }
    Some(hero.child(body))
}

fn walletconnect_intent_amount_label(amount: &WalletConnectAmount) -> (String, bool) {
    match amount {
        WalletConnectAmount::EffectivelyUnlimited { .. } => {
            ("Effectively unlimited".to_owned(), true)
        }
        WalletConnectAmount::KnownToken { display, .. }
        | WalletConnectAmount::Native { display, .. }
        | WalletConnectAmount::Unlimited { display, .. }
        | WalletConnectAmount::RawToken { display, .. } => (
            display.clone(),
            matches!(amount, &WalletConnectAmount::Unlimited { .. }),
        ),
        WalletConnectAmount::None => ("No amount specified".to_owned(), false),
    }
}

const fn walletconnect_intent_token_contract(amount: &WalletConnectAmount) -> Option<Address> {
    match amount {
        WalletConnectAmount::KnownToken { token, .. }
        | WalletConnectAmount::EffectivelyUnlimited { token, .. }
        | WalletConnectAmount::Unlimited { token, .. }
        | WalletConnectAmount::RawToken { token, .. } => Some(*token),
        WalletConnectAmount::Native { .. } | WalletConnectAmount::None => None,
    }
}

fn render_walletconnect_party_row(
    party: &WalletConnectParty,
    request_key: &str,
    content_width: Pixels,
    described: bool,
) -> gpui::Div {
    let label = walletconnect_party_role_label(party.role);
    let address = if described {
        party.badge.review_address(party.address)
    } else {
        party.review_address(content_width)
    };
    address.render(
        SharedString::from(format!("walletconnect-request-{request_key}-{label}-copy")),
        label,
    )
}

pub(super) fn render_walletconnect_address_row(
    role: &'static str,
    address: Address,
    badge: &str,
    request_key: &str,
) -> gpui::Div {
    ReviewAddress::compact(address, Some(badge.to_owned())).render(
        SharedString::from(format!("walletconnect-request-{request_key}-{role}-copy")),
        role,
    )
}

pub(super) fn render_walletconnect_request_provenance(
    request: &WalletConnectRequestUi,
    intent: &WalletConnectIntentView<'_>,
    public_accounts: &[PublicAccountMetadata],
) -> gpui::Div {
    let (expiry, expiry_color) = match walletconnect_request_expiry_status(
        request.item.expiry_timestamp,
        current_unix_seconds(),
    ) {
        WalletConnectRequestExpiryStatus::Missing => {
            ("No request expiry supplied".to_owned(), theme::TEXT)
        }
        WalletConnectRequestExpiryStatus::Remaining(seconds) => (
            format!("Expires in {}", walletconnect_duration_label(seconds)),
            if seconds < 30 {
                theme::WARNING
            } else {
                theme::TEXT
            },
        ),
        WalletConnectRequestExpiryStatus::Expired => {
            ("Expired at deadline".to_owned(), theme::TEXT)
        }
    };
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap_1()
        .px(px(2.0))
        .child(walletconnect_kv_row(
            "Site",
            if request.request_control.is_some() {
                request.binding.peer_url.clone()
            } else {
                intent.provenance.site.clone()
            },
        ))
        .when(request.request_control.is_none(), |this| {
            this.when_some(intent.provenance.dapp_name.as_ref(), |this, name| {
                this.child(walletconnect_provenance_dapp_row(name))
            })
        })
        .when_some(
            request.item.account.filter(|account| {
                walletconnect_selected_account_provenance_visible(*account, &intent.parties)
            }),
            |this, account| {
                this.child(walletconnect_kv_row(
                    "Public account",
                    walletconnect_public_account_provenance_label(account, public_accounts),
                ))
            },
        )
        .child(walletconnect_kv_element_row(
            "Request expiry",
            div()
                .min_w(px(0.0))
                .text_align(gpui::TextAlign::Right)
                .text_color(rgb(expiry_color))
                .whitespace_normal()
                .child(SharedString::from(expiry)),
        ))
}

fn walletconnect_public_account_provenance_label(
    selected_account: Address,
    public_accounts: &[PublicAccountMetadata],
) -> String {
    public_accounts
        .iter()
        .find(|account| account.address == selected_account)
        .and_then(|account| {
            account
                .label
                .as_deref()
                .filter(|label| !label.trim().is_empty())
                .map(|_| public_account_walletconnect_label(account))
        })
        .unwrap_or_else(|| short_address(&selected_account))
}

fn walletconnect_provenance_dapp_row(name: &str) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .items_start()
        .justify_between()
        .gap_3()
        .text_size(APP_TEXT_SIZE)
        .child(
            div()
                .flex_none()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Dapp"),
        )
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .text_align(gpui::TextAlign::Right)
                .truncate()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(SharedString::from(name.to_owned())),
        )
}

fn walletconnect_duration_label(seconds: u64) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if minutes == 0 {
        format!("{seconds}s")
    } else {
        format!("{minutes}m {seconds:02}s")
    }
}
