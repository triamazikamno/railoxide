use super::*;
use ui::private_action::self_broadcast::{
    self as shared, DeliveryChoice, FundingChoice, IncentiveChoice, SettingsEvent,
};

#[derive(Clone, PartialEq, Eq)]
struct SignerChoice {
    id: String,
    label: String,
    address: String,
    balance: String,
    random_candidate: bool,
    unavailable: Option<String>,
}
impl SelectItem for SignerChoice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.label.clone().into()
    }
    fn value(&self) -> &String {
        &self.id
    }
    fn display_title(&self) -> Option<AnyElement> {
        Some(
            shared::signer_trigger_row(self.label.clone(), self.address.clone()).into_any_element(),
        )
    }
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        shared::signer_menu_row(
            self.label.clone(),
            self.address.clone(),
            self.balance.clone(),
        )
    }
}

pub(super) struct SelfBroadcastForm {
    signer: Entity<SelectState<FullWidthSelectItems<SignerChoice>>>,
    choices: Vec<SignerChoice>,
    /// The funding `choices` were offered for; sponsorship offers fewer signers.
    choices_sponsored: bool,
    _signer_subscription: Subscription,
    incentive: Entity<InputState>,
    _incentive_subscription: Subscription,
    saved_delivery: Value,
    saved_broadcaster: Value,
    saved_incentive: Value,
}

const BROADCASTER_FIELDS: [&str; 4] = [
    "fee_token",
    "broadcaster",
    "allow_out_of_range",
    "favorites_only",
];

fn sponsored(input: &Value) -> bool {
    input["delivery"]["funding"]["mode"] == "sponsorship"
}

fn broadcaster_fields(input: &Value) -> Value {
    BROADCASTER_FIELDS
        .into_iter()
        .map(|key| (key.to_owned(), input[key].clone()))
        .collect()
}

impl SelfBroadcastForm {
    pub(super) fn new(
        input: &Value,
        window: &mut Window,
        cx: &mut Context<'_, GatewayView>,
    ) -> Self {
        let signer = cx.new(|cx| {
            SelectState::new(
                FullWidthSelectItems::new(Vec::<SignerChoice>::new()),
                None,
                window,
                cx,
            )
            .searchable(true)
        });
        let signer_subscription = cx.subscribe(
            &signer,
            |this, _, event: &SelectEvent<FullWidthSelectItems<SignerChoice>>, cx| {
                // Until the desktop answers a funding change, the choices are the old funding's.
                if let SelectEvent::Confirm(Some(id)) = event
                    && let Some(form) = &mut this.draft_form
                    && form.input["delivery"]["mode"] == "self_broadcast"
                    && form.input["delivery"]["signer"] != *id
                    && form.private.as_ref().is_some_and(|private| {
                        private.self_broadcast.choices_sponsored == sponsored(&form.input)
                    })
                {
                    form.input["delivery"]["signer"] = id.clone().into();
                    this.draft_changed(cx);
                }
            },
        );
        let incentive = window.with_text_style(
            Some(gpui::TextStyleRefinement {
                font_family: Some(cx.theme().font_family.clone()),
                ..Default::default()
            }),
            |window| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("1-100")
                        .default_value(
                            input["delivery"]["funding"]["incentive"]["percent"]
                                .as_str()
                                .unwrap_or("5"),
                        )
                })
            },
        );
        let incentive_subscription =
            cx.subscribe(&incentive, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(form) = &mut this.draft_form
                    && form.input["delivery"]["funding"]["incentive"]["mode"] == "custom"
                {
                    let value = input.read(cx).value().to_string();
                    if form.input["delivery"]["funding"]["incentive"]["percent"] == value {
                        return;
                    }
                    form.input["delivery"]["funding"]["incentive"]["percent"] = value.into();
                    this.draft_changed(cx);
                }
            });
        Self {
            signer,
            choices: Vec::new(),
            choices_sponsored: false,
            _signer_subscription: signer_subscription,
            incentive,
            _incentive_subscription: incentive_subscription,
            saved_delivery: input["delivery"].clone(),
            saved_broadcaster: broadcaster_fields(input),
            saved_incentive: input["delivery"]["funding"]["incentive"].clone(),
        }
    }

    pub(super) fn sync(
        &mut self,
        input: &Value,
        options: &Value,
        window: &mut Window,
        cx: &mut Context<'_, GatewayView>,
    ) {
        let choices: Vec<_> = options["signers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|choice| SignerChoice {
                id: text(choice, "id"),
                label: text(choice, "label"),
                address: text(choice, "address_label"),
                balance: text(choice, "balance_label"),
                random_candidate: choice["random_candidate"] == true,
                unavailable: choice["unavailable"].as_str().map(str::to_owned),
            })
            .collect();
        self.choices_sponsored = sponsored(input);
        if self.choices != choices {
            self.choices.clone_from(&choices);
            self.signer.update(cx, |state, cx| {
                state.set_items(FullWidthSelectItems::new(choices), window, cx);
            });
        }
        let selected = text(&input["delivery"], "signer");
        if self.signer.read(cx).selected_value() != Some(&selected) {
            self.signer.update(cx, |state, cx| {
                state.set_selected_value(&selected, window, cx);
            });
        }
    }
}

impl GatewayView {
    pub(super) fn switch_private_delivery(
        &mut self,
        choice: DeliveryChoice,
        cx: &mut Context<'_, Self>,
    ) {
        if choice == DeliveryChoice::ExternalWallet {
            return;
        }
        let wants_self = choice == DeliveryChoice::SelfBroadcast;
        if wants_self && !self.private_view.self_broadcast_supported {
            return;
        }
        let Some(form) = &mut self.draft_form else {
            return;
        };
        if wants_self == (form.input["delivery"]["mode"] == "self_broadcast") {
            return;
        }
        let Some(private) = &mut form.private else {
            return;
        };
        private.picker = None;
        let controls = &mut private.self_broadcast;
        if wants_self {
            controls.saved_broadcaster = broadcaster_fields(&form.input);
            for key in BROADCASTER_FIELDS {
                form.input
                    .as_object_mut()
                    .expect("private draft")
                    .remove(key);
            }
            if !controls.saved_delivery.is_object() {
                let signer = private.display.as_ref().map_or(Value::Null, |display| {
                    display.options["self_broadcast"]["default_signer"].clone()
                });
                controls.saved_delivery = json!({"mode":"self_broadcast", "signer":signer,
                    "funding":{"mode":"public_balance"}, "fee":{"mode":"auto"}});
            }
            form.input["delivery"] = controls.saved_delivery.clone();
        } else {
            controls.saved_delivery = form
                .input
                .as_object_mut()
                .expect("private draft")
                .remove("delivery")
                .unwrap_or(Value::Null);
            let fallback = json!({"fee_token":form.input["asset"],"broadcaster":{"mode":"random"},"allow_out_of_range":false,"favorites_only":false});
            let restored = if controls.saved_broadcaster["broadcaster"].is_object() {
                &controls.saved_broadcaster
            } else {
                &fallback
            };
            for key in BROADCASTER_FIELDS {
                form.input[key] = restored[key].clone();
            }
        }
        self.draft_changed(cx);
    }

    fn private_self_broadcast_settings(
        &mut self,
        event: SettingsEvent,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = &mut self.draft_form else {
            return;
        };
        if form.input["delivery"]["mode"] != "self_broadcast" {
            return;
        }
        let Some(private) = &mut form.private else {
            return;
        };
        match event {
            SettingsEvent::Funding(funding) => {
                if form.input["delivery"]["funding"]["mode"] == "sponsorship" {
                    private.self_broadcast.saved_incentive =
                        form.input["delivery"]["funding"]["incentive"].clone();
                }
                form.input["delivery"]["funding"] = if funding == FundingChoice::Sponsorship {
                    let incentive = if private.self_broadcast.saved_incentive.is_object() {
                        private.self_broadcast.saved_incentive.clone()
                    } else {
                        json!({"mode":"standard"})
                    };
                    json!({"mode":"sponsorship","incentive":incentive})
                } else {
                    json!({"mode":"public_balance"})
                };
            }
            SettingsEvent::Incentive(incentive) => {
                form.input["delivery"]["funding"]["incentive"] = match incentive {
                    IncentiveChoice::Economy => json!({"mode":"economy"}),
                    IncentiveChoice::Standard => json!({"mode":"standard"}),
                    IncentiveChoice::Priority => json!({"mode":"priority"}),
                    IncentiveChoice::Custom => {
                        json!({"mode":"custom", "percent":private.self_broadcast.incentive.read(cx).value().to_string()})
                    }
                };
            }
            SettingsEvent::RandomSigner => {
                if !self.draft.as_ref().is_some_and(|draft| {
                    form.id.as_ref() == Some(&draft.id)
                        && form.revision == draft.revision
                        && form.input == draft.input
                }) {
                    return;
                }
                let choices: Vec<_> = private
                    .self_broadcast
                    .choices
                    .iter()
                    .filter(|choice| choice.random_candidate)
                    .collect();
                if choices.is_empty() {
                    return;
                }
                // Math.random is in [0, 1); the bounded native account projection fits exactly
                // in f64 on this wasm32-only frontend. This is a UI choice, not key generation.
                #[allow(clippy::cast_sign_loss, clippy::cast_precision_loss)]
                let index = (js_sys::Math::random() * choices.len() as f64) as usize;
                form.input["delivery"]["signer"] = choices[index].id.clone().into();
            }
        }
        self.draft_changed(cx);
    }

    pub(super) fn render_private_self_broadcast(
        &self,
        options: &Value,
        current: Option<&DraftSnapshot>,
        cx: &Context<'_, Self>,
    ) -> Div {
        let Some(form) = &self.draft_form else {
            return div();
        };
        let Some(private) = &form.private else {
            return div();
        };
        let controls = &private.self_broadcast;
        let options = &options["self_broadcast"];
        let sponsored = form.input["delivery"]["funding"]["mode"] == "sponsorship";
        let missing = !controls.choices.is_empty()
            && !controls
                .choices
                .iter()
                .any(|choice| choice.id == form.input["delivery"]["signer"]);
        let disabled = !self.private_view.self_broadcast_supported;
        let selected = &form.input["delivery"]["signer"];
        shared::settings(
            "private-self-settings",
            shared::Settings {
                funding: if sponsored {
                    FundingChoice::Sponsorship
                } else {
                    FundingChoice::PublicBalance
                },
                show_sponsorship: options["show_sponsorship"] == true,
                sponsorship_unavailable: options["sponsorship_unavailable"]
                    .as_str()
                    .map(str::to_owned),
                no_signers: controls.choices.is_empty(),
                // A refused selection's error repeats the note; show it once.
                signer_note: options["signer_note"]
                    .as_str()
                    .filter(|note| options["signer_error"].as_str() != Some(*note))
                    .map(str::to_owned),
                signer_error: options["signer_error"].as_str().map(str::to_owned),
                // The desktop's label for the account; it carries no freshness marker.
                signer_balance: controls
                    .choices
                    .iter()
                    .find(|choice| choice.id == *selected)
                    .map(|choice| choice.balance.clone())
                    .filter(|balance| !balance.is_empty()),
                random_enabled: current.is_some()
                    && controls
                        .choices
                        .iter()
                        .any(|choice| choice.random_candidate),
                disabled,
                all_wallets: false,
                sponsorship_disclosure: sponsored,
            },
            shared::signer_select(
                &controls.signer,
                sponsored,
                missing,
                options["signer_error"].is_string(),
                disabled || controls.choices_sponsored != sponsored || controls.choices.is_empty(),
            ),
            settings_handler(cx.entity()),
        )
    }

    /// The fee card's gas price button, whose popover holds the incentive controls under
    /// sponsorship and the gas editor with its notes, and the card's message: the incentive's
    /// problem, otherwise the first gas note.
    pub(super) fn private_self_broadcast_gas_price(
        &self,
        options: &Value,
        current: Option<&DraftSnapshot>,
        cx: &Context<'_, Self>,
    ) -> Option<(
        gpui_component::popover::Popover,
        Option<(String, shared::MessageTone)>,
    )> {
        let form = self.draft_form.as_ref()?;
        let controls = &form.private.as_ref()?.self_broadcast;
        let options = &options["self_broadcast"];
        let disabled = !self.private_view.self_broadcast_supported;
        let fee = draft_fee(&form.input);
        let custom = fee["mode"] == "custom";
        let gas_notes = private_gas_notes(form, options, current);
        let quote = self.draft_gas_quote();
        let max_fee = private_max_fee(fee, custom, quote.as_ref(), &gas_notes);
        let (incentive, percent) = private_incentive(form, options);
        let message = incentive
            .as_ref()
            .and_then(|(_, error)| error.clone())
            .or_else(|| gas_notes.first().cloned())
            .map(|message| (message, shared::MessageTone::Danger));
        let refreshing = current.is_none_or(|draft| draft.status == "estimating");
        let gas = private_gas_editor(cx.entity(), form, custom, quote, disabled, refreshing);
        let button = shared::gas_price_button(
            "private-gas-price",
            shared::GasPrice {
                custom,
                max_fee,
                incentive: incentive.as_ref().map(|(choice, _)| (*choice, percent)),
                disabled,
            },
            private_gas_popover(
                cx.entity(),
                gas,
                controls.incentive.clone(),
                incentive,
                gas_notes,
                disabled,
            ),
        );
        Some((button, message))
    }
}

/// The gas price's notes: a gas fee that is too long, then the desktop's gas errors for the input
/// and for `current`'s estimate.
fn private_gas_notes(
    form: &DraftForm,
    options: &Value,
    current: Option<&DraftSnapshot>,
) -> Vec<String> {
    [
        (form.input_error() == Some("Gas fee is too long."))
            .then(|| "Gas fee is too long.".to_owned()),
        options["gas_error"].as_str().map(str::to_owned),
        current
            .and_then(|draft| draft.estimate["gas_error"].as_str())
            .map(str::to_owned),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The max fee for the gas price button: the custom input's, otherwise the quote's, and none
/// while there are gas notes.
fn private_max_fee(
    fee: &Value,
    custom: bool,
    quote: Option<&(String, String)>,
    gas_notes: &[String],
) -> Option<String> {
    // A reported gas problem also covers a quote the draft still holds.
    if custom {
        Some(text(fee, "max_fee_gwei").trim().to_owned())
    } else {
        quote.map(|(max_fee, _)| max_fee.clone())
    }
    .filter(|max_fee| !max_fee.is_empty() && gas_notes.is_empty())
}

/// While sponsored, the selected incentive and its problem, and a valid custom percent while
/// there is no problem.
fn private_incentive(
    form: &DraftForm,
    options: &Value,
) -> (Option<(IncentiveChoice, Option<String>)>, Option<u8>) {
    let incentive_input = &form.input["delivery"]["funding"]["incentive"];
    let incentive = (form.input["delivery"]["funding"]["mode"] == "sponsorship").then(|| {
        let error = if form.input_error() == Some("Incentive is too long.") {
            Some("Incentive is too long.".to_owned())
        } else {
            options["incentive_error"].as_str().map(str::to_owned)
        };
        let choice = match incentive_input["mode"].as_str() {
            Some("economy") => IncentiveChoice::Economy,
            Some("priority") => IncentiveChoice::Priority,
            Some("custom") => IncentiveChoice::Custom,
            _ => IncentiveChoice::Standard,
        };
        (choice, error)
    });
    let percent = text(incentive_input, "percent")
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|percent| {
            (1..=100).contains(percent)
                && incentive.as_ref().is_some_and(|(_, error)| error.is_none())
        });
    (incentive, percent)
}

/// Builds the draft's gas editor for each render of the gas price popover.
fn private_gas_editor(
    root: Entity<GatewayView>,
    form: &DraftForm,
    custom: bool,
    quote: Option<(String, String)>,
    disabled: bool,
    refreshing: bool,
) -> impl Fn() -> GasFeeEditor + use<> {
    let (max_fee_input, max_tip_input) = (form.max_fee.clone(), form.priority_fee.clone());
    move || {
        let gas_root = root.clone();
        GasFeeEditor::new(
            "private-gas",
            &max_fee_input,
            &max_tip_input,
            move |event, window, cx| {
                gas_root.update(cx, |this, cx| {
                    this.handle_draft_gas_fee(*event, window, cx);
                });
            },
        )
        .mode(if custom {
            GasFeeMode::Custom
        } else {
            GasFeeMode::Auto
        })
        .quote(quote.clone())
        .disabled(disabled)
        .refreshing(refreshing)
    }
}

/// The gas price popover's content: the incentive controls while sponsored, then the gas editor
/// with its notes.
fn private_gas_popover(
    root: Entity<GatewayView>,
    gas: impl Fn() -> GasFeeEditor + 'static,
    custom_input: Entity<InputState>,
    incentive: Option<(IncentiveChoice, Option<String>)>,
    gas_notes: Vec<String>,
    disabled: bool,
) -> impl Fn(&mut Window, &mut App) -> AnyElement + 'static {
    move |_, _| {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .children(incentive.as_ref().map(|(choice, error)| {
                shared::incentive_controls(
                    *choice,
                    ui::controls::app_input(&custom_input)
                        .disabled(disabled)
                        .w_40(),
                    error.clone(),
                    disabled,
                    settings_handler(root.clone()),
                )
            }))
            .child(
                div().min_w_0().child(gas()).children(
                    gas_notes
                        .iter()
                        .map(|error| note(error.clone()).whitespace_normal()),
                ),
            )
            .into_any_element()
    }
}

fn settings_handler(
    root: Entity<GatewayView>,
) -> impl Fn(SettingsEvent, &mut Window, &mut App) + 'static {
    move |event, _, cx| {
        root.update(cx, |root, cx| {
            root.private_self_broadcast_settings(event, cx);
        });
    }
}
