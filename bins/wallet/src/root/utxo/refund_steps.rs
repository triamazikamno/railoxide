#[allow(clippy::wildcard_imports)]
use super::*;

/// What Refund… names while a refund waits for the origin lookup.
const NEEDS_ORIGIN: &str = "Needs the origin first";
/// What Refund… names while a refund is submitted.
const SUBMITTING: &str = "This refund is being submitted";

/// One step of the refund dialog. Its mark always comes with `status`, so the step never
/// reads by color alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::root) struct BlockedShieldRefundStep {
    /// `NotStarted` waits, for an earlier step or for what `status` names. `Pending` runs.
    pub(in crate::root) mark: PublicActionStepStatus,
    pub(in crate::root) status: String,
    pub(in crate::root) hint: Option<String>,
    pub(in crate::root) action: Option<BlockedShieldRefundStepAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::root) enum BlockedShieldRefundStepAction {
    /// Check the origin's balance again, as the step's only action. `running` while a check
    /// runs. Its tooltip gives the local time the last check completed, `checked`.
    Refresh {
        running: bool,
        checked: Option<String>,
    },
    /// Open the form `label` names, which funds the origin's gas from the private balance as
    /// `funding` offers it. The step keeps an unlabeled Refresh at its edge that is `running`
    /// while a check runs and whose tooltip gives the time of the last one, `checked`.
    /// `alternative` is the other way to fund the origin, read beside the button.
    Fund {
        label: String,
        running: bool,
        funding: BlockedShieldRefundFunding,
        checked: String,
        alternative: String,
    },
    /// Leave the dialog for Public's inactive accounts.
    OpenPublic,
    /// Register the stealth origin `operation` in Public. `waits` names what it waits for,
    /// a swap or Stealth accounts, which keeps it disabled, and `running` holds while the registration runs.
    AddToPublic {
        operation: ExecutorOperationId,
        waits: Option<String>,
        running: bool,
    },
    /// The submitted refund transaction `hash`, with its copy button.
    Transaction { hash: String },
}

/// Where the refund of a blocked Shield stands, which the Refund step shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::root) enum BlockedShieldRefundProgress {
    /// No refund was submitted.
    Idle,
    /// The refund is being built and submitted. `device` holds for a hardware wallet, whose
    /// prompts need the window.
    Submitting { device: bool },
    /// The refund transaction `tx_hash` is submitted and waits for confirmation.
    Submitted { tx_hash: String },
    /// The broadcast's outcome is uncertain with this message, and the wallet still watches
    /// for the receipt.
    Uncertain(String),
    /// The refund transaction ended as the text says.
    Closed(BlockedShieldRefundClosingText),
    /// The submission failed with this message, so Refund… can run again.
    Failed(String),
}

impl BlockedShieldRefundProgress {
    /// Whether a refund is submitted or ended, which leaves the other steps as they were.
    pub(in crate::root) const fn is_submitted(&self) -> bool {
        matches!(
            self,
            Self::Submitting { .. } | Self::Submitted { .. } | Self::Uncertain(_) | Self::Closed(_)
        )
    }
}

/// A way to bring an origin the wallet has no account for into it, with the app's own command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::root) enum BlockedShieldRefundOriginOption {
    /// Stealth accounts with its Restore… dialog.
    RestoreStealth,
    /// Public's Derive from private dialog.
    Derive,
    /// Public's Import private key dialog.
    Import,
}

impl BlockedShieldRefundOriginOption {
    /// The kind of account the option fits, the situation it fits, its button and the
    /// button's debug selector.
    pub(in crate::root) const fn labels(self) -> [&'static str; 4] {
        match self {
            Self::RestoreStealth => [
                "One of your stealth accounts",
                "If you re-imported this wallet or restored it from a backup, restore its \
                 stealth accounts from the seed.",
                "Restore stealth accounts…",
                "wallet-blocked-shield-refund-restore-stealth",
            ],
            Self::Derive => [
                "A Public account of this wallet",
                "Public accounts derived before a re-import or restore must be derived again.",
                "Derive from private…",
                "wallet-blocked-shield-refund-derive",
            ],
            Self::Import => [
                "An account from another wallet",
                "Import its private key.",
                "Import private key…",
                "wallet-blocked-shield-refund-import",
            ],
        }
    }
}

/// The refund dialog of one blocked Shield, as it is drawn now.
#[derive(Clone, Debug)]
pub(in crate::root) struct BlockedShieldRefundSteps {
    pub(in crate::root) summary: String,
    pub(in crate::root) origin_address: Option<String>,
    pub(in crate::root) origin: BlockedShieldRefundStep,
    /// The ways to add an origin the wallet has no account for, below the Origin step.
    pub(in crate::root) origin_options: Vec<BlockedShieldRefundOriginOption>,
    /// `None` for an origin the wallet has no account for, which can't pay gas.
    pub(in crate::root) gas: Option<BlockedShieldRefundStep>,
    pub(in crate::root) in_public: Option<BlockedShieldRefundStep>,
    /// `Err` names what Refund… still needs.
    pub(in crate::root) refund: Result<(), &'static str>,
    /// The last step: what Refund… needs, or the submission's progress and outcome.
    pub(in crate::root) refund_step: BlockedShieldRefundStep,
    /// Whether the footer offers Refund…. Not once a refund is submitted, until it fails.
    pub(in crate::root) commit: bool,
}

impl BlockedShieldRefundSteps {
    /// Whether the refund is confirmed, the only time the Refund step is done. The footer
    /// then offers Open in Public.
    pub(in crate::root) fn refunded(&self) -> bool {
        self.refund_step.mark == PublicActionStepStatus::Done
    }

    /// These steps with the Refund step of `progress`. A submitted or ended refund keeps the
    /// other steps as they are, without their actions, and offers only Close.
    pub(in crate::root) fn with_progress(mut self, progress: &BlockedShieldRefundProgress) -> Self {
        use PublicActionStepStatus::{Error, Pending};
        let refund_step = match progress {
            BlockedShieldRefundProgress::Idle => return self,
            BlockedShieldRefundProgress::Failed(message) => {
                self.refund_step = step(Error, message.clone());
                return self;
            }
            BlockedShieldRefundProgress::Submitting { device } => BlockedShieldRefundStep {
                hint: device.then(|| "Keep this window open for device prompts.".to_owned()),
                ..step(Pending, "Submitting the refund")
            },
            BlockedShieldRefundProgress::Submitted { tx_hash } => BlockedShieldRefundStep {
                action: Some(BlockedShieldRefundStepAction::Transaction {
                    hash: tx_hash.clone(),
                }),
                ..step(Pending, "Waiting for confirmation")
            },
            BlockedShieldRefundProgress::Uncertain(message) => BlockedShieldRefundStep {
                hint: Some(message.clone()),
                ..step(Pending, "Waiting for confirmation")
            },
            BlockedShieldRefundProgress::Closed(text) => BlockedShieldRefundStep {
                hint: Some(text.detail.clone()),
                action: Some(BlockedShieldRefundStepAction::Transaction {
                    hash: text.tx_hash.clone(),
                }),
                ..step(text.mark, text.headline)
            },
        };
        for other in [
            Some(&mut self.origin),
            self.gas.as_mut(),
            self.in_public.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            other.action = None;
        }
        self.origin_options.clear();
        self.refund = Err(SUBMITTING);
        self.refund_step = refund_step;
        self.commit = false;
        self
    }
}

/// The state and local data the refund dialog is drawn from.
pub(in crate::root) struct BlockedShieldRefundStepInputs<'a> {
    pub(in crate::root) dialog: &'a BlockedShieldRefundDialogState,
    pub(in crate::root) gas: Option<&'a BlockedShieldRefundGasState>,
    /// How the origin's gas can be funded from the private balance, as last computed.
    pub(in crate::root) funding: Option<&'a BlockedShieldRefundFundingState>,
    /// The Shield's amount and token, as "1,250.00 USDC", when its row is listed.
    pub(in crate::root) amount: Option<String>,
    /// The symbol of the chain's native currency.
    pub(in crate::root) native: &'a str,
    /// The stealth account index of an eligible origin's Public account, when it is one.
    pub(in crate::root) public_stealth_index: Option<u32>,
    /// Whether the Shield's row still offers a refund.
    pub(in crate::root) row_qualifies: bool,
    /// Whether the submission task runs, which keeps Refund… disabled after a failure it
    /// reported before it ended.
    pub(in crate::root) refund_in_flight: bool,
    /// Where the refund stands. Steps frozen at submission are drawn elsewhere, so this is
    /// `Idle` or `Failed` here.
    pub(in crate::root) progress: BlockedShieldRefundProgress,
    /// What Add to Public of a stealth origin waits for, decided from local data.
    pub(in crate::root) registration_wait: Option<SwapUseWait>,
    /// Whether Stealth accounts runs a job, such as Restore, which Add to Public waits for.
    pub(in crate::root) stealth_accounts_busy: bool,
    /// Add to Public of this Shield's origin, while it runs or after it failed.
    pub(in crate::root) registration: Option<&'a BlockedShieldRefundRegistration>,
    /// Whether the chain has stealth accounts, which can be restored.
    pub(in crate::root) has_stealth_accounts: bool,
}

/// The steps of the refund dialog: Origin, Gas, In Public and Refund, and whether Refund… can
/// go on.
pub(in crate::root) fn blocked_shield_refund_steps(
    inputs: &BlockedShieldRefundStepInputs<'_>,
) -> BlockedShieldRefundSteps {
    live_steps(inputs).with_progress(&inputs.progress)
}

/// The steps before a refund is submitted, from the origin lookup, the gas check and local data.
fn live_steps(inputs: &BlockedShieldRefundStepInputs<'_>) -> BlockedShieldRefundSteps {
    let amount = inputs.amount.as_deref().unwrap_or("The Shield");
    let made_it = format!(
        "{amount} goes back to the account that made the Shield. That account pays the gas."
    );
    let (info, blocker) = match inputs.dialog {
        BlockedShieldRefundDialogState::Checking => return checking_steps(made_it),
        BlockedShieldRefundDialogState::Available(info) => (info, None),
        BlockedShieldRefundDialogState::Unavailable { info, blocker } => (info, blocker.as_ref()),
    };
    let origin_address = info.origin_address.clone();
    let ((summary, origin), in_public) = match blocker {
        None if info.eligible => {
            eligible_origin(info, inputs.public_stealth_index, amount, &made_it)
        }
        Some(BlockedShieldRescueBlocker::OriginStealth { operation, index }) => (
            stealth_origin(amount, *index),
            add_to_public_step(*operation, *index, inputs),
        ),
        Some(BlockedShieldRescueBlocker::OriginInactive { label, .. }) => (
            public_origin(amount, &made_it, label.as_deref()),
            BlockedShieldRefundStep {
                hint: Some("Activate it, then press Refund again.".to_owned()),
                action: Some(BlockedShieldRefundStepAction::OpenPublic),
                ..step(PublicActionStepStatus::NotStarted, "Inactive")
            },
        ),
        Some(BlockedShieldRescueBlocker::OriginUnknown) => {
            return unknown_origin_steps(amount, origin_address, inputs.has_stealth_accounts);
        }
        None => return unavailable_steps(made_it, origin_address, info),
    };
    let (gas, gas_ready) = gas_step(inputs.gas, inputs.native, inputs.funding);
    let refund = refund_gate(
        inputs,
        gas_ready,
        in_public.mark == PublicActionStepStatus::Done,
    );
    BlockedShieldRefundSteps {
        summary,
        origin_address,
        origin: step(PublicActionStepStatus::Done, origin),
        origin_options: Vec::new(),
        gas: Some(gas),
        in_public: Some(in_public),
        refund,
        refund_step: idle_refund_step(refund),
        commit: true,
    }
}

/// The summary, Origin status and done In Public step of an origin that can refund now: the
/// Public account `info` names, or the stealth account at `public_stealth_index` in Public.
fn eligible_origin(
    info: &BlockedShieldRescueInfo,
    public_stealth_index: Option<u32>,
    amount: &str,
    made_it: &str,
) -> ((String, String), BlockedShieldRefundStep) {
    let in_public = match public_stealth_index {
        Some(index) => format!("In Public as stealth account #{index}"),
        None => "Active".to_owned(),
    };
    let who = public_stealth_index.map_or_else(
        || public_origin(amount, made_it, info.public_account_label.as_deref()),
        |index| stealth_origin(amount, index),
    );
    (who, step(PublicActionStepStatus::Done, in_public))
}

/// The summary and Origin status of a stealth origin at `index`.
fn stealth_origin(amount: &str, index: u32) -> (String, String) {
    (
        format!("{amount} goes back to stealth account #{index}. That account pays the gas."),
        format!("Stealth account #{index}"),
    )
}

/// The summary and Origin status of a Public origin, named by its `label` when it has one.
fn public_origin(amount: &str, made_it: &str, label: Option<&str>) -> (String, String) {
    match label {
        Some(label) => (
            format!("{amount} goes back to \"{label}\", which pays the gas."),
            format!("Public account \"{label}\""),
        ),
        None => (made_it.to_owned(), "Public account".to_owned()),
    }
}

/// The steps while the origin lookup runs.
fn checking_steps(summary: String) -> BlockedShieldRefundSteps {
    let after_origin = || {
        step(
            PublicActionStepStatus::NotStarted,
            "After the origin is found",
        )
    };
    BlockedShieldRefundSteps {
        summary,
        origin_address: None,
        origin: step(
            PublicActionStepStatus::Pending,
            "Reading the Shield transaction",
        ),
        origin_options: Vec::new(),
        gas: Some(after_origin()),
        in_public: Some(after_origin()),
        refund: Err(NEEDS_ORIGIN),
        refund_step: idle_refund_step(Err(NEEDS_ORIGIN)),
        commit: true,
    }
}

/// The steps of an origin the wallet has no account for, with the ways to add it.
fn unknown_origin_steps(
    amount: &str,
    origin_address: Option<String>,
    has_stealth_accounts: bool,
) -> BlockedShieldRefundSteps {
    let options = [
        BlockedShieldRefundOriginOption::RestoreStealth,
        BlockedShieldRefundOriginOption::Derive,
        BlockedShieldRefundOriginOption::Import,
    ];
    let refund = Err("Needs the origin in this wallet first");
    BlockedShieldRefundSteps {
        summary: format!(
            "{amount} goes back to the account that made the Shield, and that account \
             pays the gas. This wallet doesn't have that account yet."
        ),
        origin_address,
        origin: step(PublicActionStepStatus::Error, "Not in this wallet"),
        origin_options: options
            .into_iter()
            .filter(|option| {
                *option != BlockedShieldRefundOriginOption::RestoreStealth || has_stealth_accounts
            })
            .collect(),
        gas: None,
        in_public: None,
        refund,
        refund_step: idle_refund_step(refund),
        commit: true,
    }
}

/// The steps of a Shield that can't be refunded, with the lookup's reason as the Origin status.
fn unavailable_steps(
    summary: String,
    origin_address: Option<String>,
    info: &BlockedShieldRescueInfo,
) -> BlockedShieldRefundSteps {
    let reason = info
        .disabled_reason
        .clone()
        .unwrap_or_else(|| "Blocked Shield refund is unavailable.".to_owned());
    let refund = Err("This Shield can't be refunded now");
    BlockedShieldRefundSteps {
        summary,
        origin_address,
        origin: step(PublicActionStepStatus::Error, reason),
        origin_options: Vec::new(),
        gas: None,
        in_public: None,
        refund,
        refund_step: idle_refund_step(refund),
        commit: true,
    }
}

/// The Refund step before a refund is submitted: what Refund… still needs, or ready.
fn idle_refund_step(refund: Result<(), &'static str>) -> BlockedShieldRefundStep {
    step(
        PublicActionStepStatus::NotStarted,
        refund.err().unwrap_or("Ready"),
    )
}

/// Whether Refund… can go on, or what it still needs.
const fn refund_gate(
    inputs: &BlockedShieldRefundStepInputs<'_>,
    gas_ready: bool,
    in_public_done: bool,
) -> Result<(), &'static str> {
    if inputs.refund_in_flight {
        return Err(SUBMITTING);
    }
    if !inputs.row_qualifies {
        return Err("This Shield can't be refunded now");
    }
    match (gas_ready, in_public_done) {
        (true, true) => Ok(()),
        (false, true) => Err("Needs gas first"),
        (true, false) => Err("Needs Public first"),
        (false, false) => Err("Needs gas and Public first"),
    }
}

/// The In Public step of the stealth origin `operation` at `index`, which matches no saved
/// Public account: Add to Public, or what it waits for, its progress or its error.
fn add_to_public_step(
    operation: ExecutorOperationId,
    index: u32,
    inputs: &BlockedShieldRefundStepInputs<'_>,
) -> BlockedShieldRefundStep {
    let action = |waits: Option<String>, running| {
        Some(BlockedShieldRefundStepAction::AddToPublic {
            operation,
            waits,
            running,
        })
    };
    if inputs.registration == Some(&BlockedShieldRefundRegistration::Running) {
        return BlockedShieldRefundStep {
            action: action(None, true),
            ..step(PublicActionStepStatus::Pending, "Adding to Public")
        };
    }
    // The reason is the step's status, not only the disabled button's tooltip.
    let (waits, hint) = match inputs.registration_wait {
        Some(SwapUseWait::Unsettled) => (format!("Waits for the swap on #{index} to finish"), None),
        Some(SwapUseWait::Preparation) => (
            format!("Waits for the swap prepared on #{index}"),
            Some("Cancel preparation… in that swap to abandon it.".to_owned()),
        ),
        None if inputs.stealth_accounts_busy => {
            let waits = "Waits for Stealth accounts to finish".to_owned();
            return BlockedShieldRefundStep {
                action: action(Some(waits.clone()), false),
                ..step(PublicActionStepStatus::NotStarted, waits)
            };
        }
        None => {
            return match inputs.registration {
                Some(BlockedShieldRefundRegistration::Failed(error)) => BlockedShieldRefundStep {
                    hint: Some(error.clone()),
                    action: action(None, false),
                    ..step(PublicActionStepStatus::Error, "Couldn't add to Public")
                },
                _ => BlockedShieldRefundStep {
                    action: action(None, false),
                    ..step(PublicActionStepStatus::NotStarted, "Not in Public yet")
                },
            };
        }
    };
    BlockedShieldRefundStep {
        hint,
        action: action(Some(waits.clone()), false),
        ..step(PublicActionStepStatus::NotStarted, waits)
    }
}

/// The Gas step, and whether the last check found the origin ready while no check runs.
fn gas_step(
    gas: Option<&BlockedShieldRefundGasState>,
    native: &str,
    funding: Option<&BlockedShieldRefundFundingState>,
) -> (BlockedShieldRefundStep, bool) {
    let running = gas.is_some_and(BlockedShieldRefundGasState::is_checking);
    let Some(check) = gas.and_then(BlockedShieldRefundGasState::last_check) else {
        return (unchecked_gas_step(gas, running), false);
    };
    let readiness = check.readiness;
    let ready = readiness.is_ready();
    let checked = DateTime::<Local>::from(check.checked_at)
        .format("%H:%M")
        .to_string();
    let funding = funding.filter(|_| !ready);
    let hint = if ready {
        None
    } else {
        short_gas_hint(funding, native, readiness.funding_target())
    };
    let action = Some(gas_action(funding, native, running, checked));
    let mark = if running {
        PublicActionStepStatus::Pending
    } else if ready {
        PublicActionStepStatus::Done
    } else {
        PublicActionStepStatus::NotStarted
    };
    let checked_step = BlockedShieldRefundStep {
        hint,
        action,
        ..step(
            mark,
            format!(
                "Has {} {native}, needs about {} {native}",
                native_amount(readiness.balance),
                native_amount(readiness.estimate)
            ),
        )
    };
    (checked_step, ready && !running)
}

/// The Gas step before any check completed: running, failed, or not started.
fn unchecked_gas_step(
    gas: Option<&BlockedShieldRefundGasState>,
    running: bool,
) -> BlockedShieldRefundStep {
    let refresh = Some(BlockedShieldRefundStepAction::Refresh {
        running,
        checked: None,
    });
    match gas {
        Some(BlockedShieldRefundGasState::Checking { .. }) => {
            step(PublicActionStepStatus::Pending, "Checking the balance")
        }
        Some(BlockedShieldRefundGasState::Failed) => BlockedShieldRefundStep {
            hint: Some("Check the connection, then refresh.".to_owned()),
            action: refresh,
            ..step(PublicActionStepStatus::Error, "Couldn't check the balance")
        },
        _ => BlockedShieldRefundStep {
            action: refresh,
            ..step(PublicActionStepStatus::NotStarted, "Not checked yet")
        },
    }
}

/// The hint of a Gas step whose last check found the origin `target` wei short: how to send
/// it, why funding failed, or which account a funding swap uses. Unshield funding has none.
fn short_gas_hint(
    funding: Option<&BlockedShieldRefundFundingState>,
    native: &str,
    target: U256,
) -> Option<String> {
    Some(match funding {
        None => format!(
            "Send about {} {native} to the address above, then refresh.",
            native_amount(target)
        ),
        // A retry quotes the reused origin, so the step keeps naming it.
        Some(BlockedShieldRefundFundingState {
            failure: Some(reason),
            funding:
                BlockedShieldRefundFunding::Swap {
                    reuse: Some((_, index)),
                    ..
                },
        }) => format!("{reason}. The swap reuses stealth account #{index}."),
        Some(BlockedShieldRefundFundingState {
            failure: Some(reason),
            ..
        }) => format!("{reason}."),
        Some(state) => match state.funding {
            BlockedShieldRefundFunding::Unshield { .. } => return None,
            BlockedShieldRefundFunding::Swap {
                reuse: Some((_, index)),
                ..
            } => format!("The swap reuses stealth account #{index}"),
            BlockedShieldRefundFunding::Swap { reuse: None, .. } => {
                "The swap uses a new stealth account".to_owned()
            }
        },
    })
}

/// The action of a checked Gas step: Refresh, or the funding action once the step offers one.
fn gas_action(
    funding: Option<&BlockedShieldRefundFundingState>,
    native: &str,
    running: bool,
    checked: String,
) -> BlockedShieldRefundStepAction {
    let Some(funding) = funding.map(|state| state.funding) else {
        return BlockedShieldRefundStepAction::Refresh {
            running,
            checked: Some(checked),
        };
    };
    let label = match funding {
        BlockedShieldRefundFunding::Unshield { target } => {
            format!("Unshield {} {native}…", native_amount(target))
        }
        BlockedShieldRefundFunding::Swap { target, .. } => {
            format!("Swap for {} {native}…", native_amount(target))
        }
    };
    BlockedShieldRefundStepAction::Fund {
        label,
        running,
        funding,
        checked,
        alternative: format!("or send {native} to the address above"),
    }
}

fn native_amount(wei: U256) -> String {
    format_token_amount(wei, 18)
}

fn step(mark: PublicActionStepStatus, status: impl Into<String>) -> BlockedShieldRefundStep {
    BlockedShieldRefundStep {
        mark,
        status: status.into(),
        hint: None,
        action: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Gas step of an eligible origin whose last check found it short of gas, with
    /// `funding` as the stored funding option.
    fn short_gas_step(
        funding: Option<&BlockedShieldRefundFundingState>,
    ) -> BlockedShieldRefundStep {
        short_gas_steps(funding, BlockedShieldRefundProgress::Idle)
            .gas
            .expect("an origin in the wallet has a Gas step")
    }

    /// The steps of an eligible origin whose last check found it short of gas, with `funding`
    /// as the stored funding option and the refund at `progress`.
    fn short_gas_steps(
        funding: Option<&BlockedShieldRefundFundingState>,
        progress: BlockedShieldRefundProgress,
    ) -> BlockedShieldRefundSteps {
        let gas = BlockedShieldRefundGasState::Checked(BlockedShieldRefundGasCheck {
            readiness: BlockedShieldRefundGasReadiness {
                balance: U256::ZERO,
                estimate: U256::from(10),
                quote: wallet_ops::SelfBroadcastGasFeeQuote {
                    observed_fee_model: None,
                    rpc_gas_price: 1,
                    current_base_fee_per_gas: None,
                    suggested_max_fee_per_gas: 1,
                    suggested_max_priority_fee_per_gas: 1,
                },
            },
            checked_at: SystemTime::UNIX_EPOCH,
        });
        let dialog = BlockedShieldRefundDialogState::Available(BlockedShieldRescueInfo {
            eligible: true,
            disabled_reason: None,
            origin_address: Some(format!("0x{}", "11".repeat(20))),
            public_account_uuid: None,
            public_account_label: None,
        });
        blocked_shield_refund_steps(&BlockedShieldRefundStepInputs {
            dialog: &dialog,
            gas: Some(&gas),
            funding,
            amount: None,
            native: "ETH",
            public_stealth_index: None,
            row_qualifies: true,
            refund_in_flight: false,
            progress,
            registration_wait: None,
            stealth_accounts_busy: false,
            registration: None,
            has_stealth_accounts: false,
        })
    }

    /// A submitted, uncertain or ended refund leaves the other steps without actions and
    /// offers only Close. A failed one shows its message and lets the user refresh and try again.
    #[test]
    fn the_refund_step_follows_the_submission() {
        // Gas and In Public are shown without their actions, and the footer has no Refund….
        let frozen = |steps: &BlockedShieldRefundSteps| {
            let idle = |step: &Option<BlockedShieldRefundStep>| {
                step.as_ref().is_some_and(|step| step.action.is_none())
            };
            idle(&steps.gas) && idle(&steps.in_public) && !steps.commit
        };
        let submitted = short_gas_steps(
            None,
            BlockedShieldRefundProgress::Submitted {
                tx_hash: "0xabc".into(),
            },
        );
        assert!(frozen(&submitted));
        assert_eq!(submitted.refund_step.mark, PublicActionStepStatus::Pending);
        assert_eq!(
            submitted.refund_step.action,
            Some(BlockedShieldRefundStepAction::Transaction {
                hash: "0xabc".into()
            })
        );
        assert!(!submitted.refunded());
        assert!(submitted.refund.is_err());

        // An uncertain broadcast keeps the steps frozen while the wallet watches for it.
        let uncertain = short_gas_steps(
            None,
            BlockedShieldRefundProgress::Uncertain("The receipt didn't arrive yet".into()),
        );
        assert!(frozen(&uncertain));
        assert_eq!(uncertain.refund_step.mark, PublicActionStepStatus::Pending);
        assert_eq!(
            uncertain.refund_step.hint.as_deref(),
            Some("The receipt didn't arrive yet")
        );

        let detail = "25 USDC was refunded to #38.".to_owned();
        let closed = short_gas_steps(
            None,
            BlockedShieldRefundProgress::Closed(BlockedShieldRefundClosingText {
                mark: PublicActionStepStatus::Done,
                headline: "Confirmed",
                detail: detail.clone(),
                tx_hash: "0xabc".into(),
            }),
        );
        assert_eq!(closed.refund_step.mark, PublicActionStepStatus::Done);
        assert_eq!(closed.refund_step.hint, Some(detail));
        assert!(!closed.commit);
        assert!(closed.refunded());

        let failed = short_gas_steps(
            None,
            BlockedShieldRefundProgress::Failed("Preflight refused the refund".into()),
        );
        assert_eq!(failed.refund_step.mark, PublicActionStepStatus::Error);
        assert!(!failed.refunded());
        assert!(matches!(
            failed.gas.and_then(|gas| gas.action),
            Some(BlockedShieldRefundStepAction::Refresh { .. })
        ));
        assert!(failed.commit);
    }

    #[test]
    fn a_short_gas_step_offers_funding_beside_an_unlabeled_refresh() {
        let unshield = BlockedShieldRefundFundingState {
            funding: BlockedShieldRefundFunding::Unshield {
                target: U256::from(15),
            },
            failure: None,
        };
        assert!(matches!(
            short_gas_step(Some(&unshield)).action,
            Some(BlockedShieldRefundStepAction::Fund { running: false, .. })
        ));
        // The time of the last check rides on Refresh, whose tooltip shows it.
        assert!(matches!(
            short_gas_step(None).action,
            Some(BlockedShieldRefundStepAction::Refresh {
                running: false,
                checked: Some(_),
            })
        ));
    }
}
