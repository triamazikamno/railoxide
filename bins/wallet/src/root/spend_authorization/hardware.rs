#[cfg(feature = "hardware")]
use std::sync::Arc;

use gpui::{
    AppContext, Context, IntoElement, ParentElement, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _,
};
#[cfg(feature = "hardware")]
use gpui::{Focusable as _, px, rgb};
use gpui_component::{
    Sizable,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
};
#[cfg(feature = "hardware")]
use ui::controls::app_masked_input;
use ui::controls::{app_muted_text, app_strong_text};
use ui::dialog::{WalletDialogExt as _, focused_action_footer};
#[cfg(feature = "hardware")]
use ui::theme;
use wallet_ops::DesktopPrivateSpendAuthorization;
#[cfg(feature = "hardware")]
use wallet_ops::hardware::HardwareDerivationDescriptor;
#[cfg(feature = "hardware")]
use wallet_ops::hardware::{
    HardwareDerivationError, HardwareDeviceKind,
    ledger::{LedgerEip1024Purpose, LedgerHardwareDerivationClient},
    synthetic_entropy_from_hardware_output,
    trezor::{TrezorHardwareDerivationClient, TrezorPinMatrixProvider},
};
#[cfg(feature = "hardware")]
use wallet_ops::vault::{
    DesktopVaultStore, DesktopViewSession, HardwareProfileSession, PublicAccountMetadata,
    VaultError,
};
#[cfg(feature = "hardware")]
use wallet_ops::{HardwareExecutorAction, HardwareExecutorAuthorizationRequest};
#[cfg(feature = "hardware")]
use zeroize::Zeroizing;

use crate::root::ui_helpers::dialog_footer;

#[cfg(feature = "hardware")]
use super::super::vault::hardware_device_label;
use super::super::{WalletRoot, dialog_max_height, secondary_dialog_content_width};
use super::intent::SpendAuthorizationIntent;
use super::summary::SpendAuthorizationSummary;
use super::summary_view::{
    SpendAuthorizationDetailsDisclosure, SpendAuthorizationPayloadDisclosure,
    render_spend_authorization_steps, render_spend_authorization_summary,
    spend_authorization_title,
};
use super::{
    SPEND_AUTHORIZATION_DETAILS_TOGGLE, SPEND_AUTHORIZATION_DIALOG_WIDTH,
    SPEND_AUTHORIZATION_ROW_GROUP_TOGGLE,
};

/// The device and network-specific actions bound to this review. A refreshed session on
/// the same profile does not change the required approvals.
#[cfg(feature = "hardware")]
#[derive(Clone, PartialEq, Eq)]
pub(super) struct HardwareSpendRequirements {
    descriptor: HardwareDerivationDescriptor,
    executor: Option<(u64, HardwareExecutorAction)>,
    destination: Option<(u64, HardwareExecutorAction)>,
}

#[cfg(feature = "hardware")]
impl HardwareSpendRequirements {
    pub(super) fn uses_trezor(&self) -> bool {
        self.descriptor.device_kind == HardwareDeviceKind::Trezor
    }

    pub(super) const fn device_label(&self) -> &'static str {
        hardware_device_label(self.descriptor.device_kind)
    }

    fn executor_requests(
        &self,
        root: &WalletRoot,
        view: &Arc<DesktopViewSession>,
    ) -> Result<Option<ExecutorRequests>, String> {
        let request = |(chain_id, action): &(u64, HardwareExecutorAction)| {
            root.executor_owner_for_public_chain(*chain_id)
                .ok_or_else(|| {
                    format!("Open the wallet on chain {chain_id} before authorizing this action.")
                })?
                .hardware_authorization_request(Arc::clone(view), action.clone())
                .map_err(|error| error.to_string())
        };
        let Some(executor) = &self.executor else {
            return Ok(None);
        };
        Ok(Some((
            request(executor)?,
            self.destination.as_ref().map(request).transpose()?,
        )))
    }
}

#[cfg(feature = "hardware")]
type ExecutorRequests = (
    HardwareExecutorAuthorizationRequest,
    Option<HardwareExecutorAuthorizationRequest>,
);

/// The passphrase input, when shown, takes the initial focus instead of the action.
fn hardware_public_action_footer(passphrase_input_shown: bool) -> DialogFooter {
    if passphrase_input_shown {
        return dialog_footer("Approve on device", true);
    }
    focused_action_footer(
        Button::new("cancel").secondary().label("Cancel"),
        Button::new("ok").primary().label("Approve on device"),
    )
}

#[cfg(feature = "hardware")]
pub(in crate::root) enum HardwareSpendAuthorizationError {
    Hardware(HardwareDerivationError),
    Vault(VaultError),
    Executor(String),
}

/// The authorization, a private Bridge swap's second one for its destination network from the
/// same device session, and the refreshed hardware session.
#[cfg(feature = "hardware")]
type HardwareSpendAuthorizationTaskOutput = Result<
    (
        DesktopPrivateSpendAuthorization,
        Option<DesktopPrivateSpendAuthorization>,
        HardwareProfileSession,
    ),
    HardwareSpendAuthorizationError,
>;

#[cfg(feature = "hardware")]
impl From<HardwareDerivationError> for HardwareSpendAuthorizationError {
    fn from(error: HardwareDerivationError) -> Self {
        Self::Hardware(error)
    }
}

#[cfg(feature = "hardware")]
impl From<VaultError> for HardwareSpendAuthorizationError {
    fn from(error: VaultError) -> Self {
        Self::Vault(error)
    }
}

impl WalletRoot {
    pub(in crate::root) fn open_hardware_public_action_authorization_dialog(
        intent: SpendAuthorizationIntent,
        summary: SpendAuthorizationSummary,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let root = cx.entity();
        let payload_disclosure = summary
            .payload
            .clone()
            .map(|payload| cx.new(|_cx| SpendAuthorizationPayloadDisclosure::new(payload)));
        let row_group_disclosure = summary.row_group.clone().map(|group| {
            cx.new(|_cx| {
                SpendAuthorizationDetailsDisclosure::new(
                    SPEND_AUTHORIZATION_ROW_GROUP_TOGGLE,
                    group,
                )
            })
        });
        let details_disclosure = summary.details.clone().map(|details| {
            cx.new(|_cx| {
                SpendAuthorizationDetailsDisclosure::new(
                    SPEND_AUTHORIZATION_DETAILS_TOGGLE,
                    details,
                )
            })
        });
        let attention = Self::spend_authorization_attention_lease(window, cx);
        let execution = intent.gateway_execution().cloned();
        // Network switches can remove the builder without running on_close.
        let pending = cx.new(|_| Some(intent));
        cx.observe_release_in(&pending, window, |root, pending, window, cx| {
            root.clear_trezor_app_passphrase_input(window, cx);
            if let Some(intent) = pending {
                root.cancel_spend_authorization(intent, cx);
            }
        })
        .detach();
        let id = window.open_wallet_dialog(cx, move |dialog, window, cx| {
            let dialog_width =
                (window.viewport_size().width * 0.92).min(SPEND_AUTHORIZATION_DIALOG_WIDTH);
            let content_width = secondary_dialog_content_width(dialog_width);
            let _ = &attention;
            let submit_root = root.clone();
            let pending = pending.downgrade();
            let show_trezor_app_passphrase = root
                .read(cx)
                .current_session_needs_trezor_app_passphrase();
            #[cfg(feature = "hardware")]
            let trezor_app_passphrase_input = root.read(cx).hardware_profile.trezor_app_passphrase_input.clone();
            dialog
                .w(dialog_width)
                .max_h(dialog_max_height(window))
                .title(app_strong_text("Authorize hardware public action"))
                .footer(hardware_public_action_footer(show_trezor_app_passphrase))
                .on_ok(move |_event, window, cx| {
                    let Ok(Some(intent)) = pending.update(cx, |intent, _| intent.take()) else {
                        return true;
                    };
                    submit_root.update(cx, |root, cx| {
                        if intent.gateway_execution().is_none_or(|execution| root.gateway_review_current(execution))
                            && intent.approve_gateway_review(root) {
                            root.continue_authorized_spend(
                                intent,
                                DesktopPrivateSpendAuthorization::HardwarePublic,
                                window,
                                cx,
                            );
                        } else {
                            root.cancel_spend_authorization(&intent, cx);
                        }
                    });
                    true
                })
                .child(div()
                    .w(content_width)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(spend_authorization_title(&summary.title, summary.title_network))
                    .children(summary.steps.as_ref().map(render_spend_authorization_steps))
                    .child(app_muted_text(summary.detail.to_string()).whitespace_normal())
                    .child(render_spend_authorization_summary(
                        &summary,
                        row_group_disclosure.clone().map(IntoElement::into_any_element),
                        details_disclosure.clone().map(IntoElement::into_any_element),
                        cx,
                    ))
                    .children(summary.warnings.iter().enumerate().map(|(index, warning)| {
                        Alert::warning(
                            SharedString::from(format!(
                                "wallet-hardware-public-action-warning-{index}"
                            )),
                            warning.to_string(),
                        )
                        .small()
                    }))
                    .children(payload_disclosure.clone())
                    .when(show_trezor_app_passphrase, |this| {
                        #[cfg(feature = "hardware")]
                        {
                            this.child(
                                div()
                                    .w_full()
                                    .p(px(12.0))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .bg(rgb(theme::SURFACE))
                                    .child(app_strong_text("Trezor app passphrase"))
                                    .child(
                                        app_muted_text(
                                            "If the Trezor session expired, enter the app passphrase for this public account request.",
                                        )
                                        .whitespace_normal(),
                                    )
                                    .child(app_masked_input(&trezor_app_passphrase_input, false)),
                            )
                        }
                        #[cfg(not(feature = "hardware"))]
                        {
                            this
                        }
                    })
                    .child(
                        app_muted_text("The app will verify the stored public account address against the connected device before signing.")
                            .whitespace_normal(),
                    ))
        });
        if let Some(execution) = execution {
            cx.defer_in(window, move |root, _, _| {
                root.bind_gateway_review(&execution, id);
            });
        }
        #[cfg(feature = "hardware")]
        Self::focus_trezor_app_passphrase_on_open(window, cx);
    }

    /// Focuses a review's Trezor app passphrase input when it opens. While the input shows, the
    /// footer's action doesn't take focus.
    #[cfg(feature = "hardware")]
    pub(super) fn focus_trezor_app_passphrase_on_open(window: &Window, cx: &mut Context<'_, Self>) {
        cx.defer_in(window, |root, window, cx| {
            if root.current_session_needs_trezor_app_passphrase() {
                root.hardware_profile
                    .trezor_app_passphrase_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
        });
    }

    #[cfg(feature = "hardware")]
    pub(in crate::root) fn selected_hardware_descriptor(
        &self,
    ) -> Option<HardwareDerivationDescriptor> {
        let selected_wallet_id = self.selected_wallet_id.as_ref()?;
        self.wallet_metadata
            .iter()
            .find(|metadata| metadata.wallet_uuid == selected_wallet_id.as_ref())
            .and_then(|metadata| metadata.hardware_derivation_descriptor().cloned())
    }

    #[cfg(feature = "hardware")]
    pub(super) fn hardware_spend_requirements(
        &self,
        intent: &SpendAuthorizationIntent,
    ) -> Result<HardwareSpendRequirements, String> {
        let descriptor = self
            .selected_hardware_descriptor()
            .ok_or("Selected wallet is missing its hardware derivation descriptor")?;
        if self.vault_store.is_none() {
            return Err("Wallet vault storage is unavailable".into());
        }
        let view = self
            .view_session
            .as_ref()
            .ok_or("Unlock the wallet vault before authorizing a spend")?;
        view.hardware_profile_session()
            .ok_or("Unlock the matching hardware profile before authorizing a spend")?
            .verify_descriptor(&descriptor)
            .map_err(|error| error.to_string())?;
        let executor = self.reviewed_executor_action(intent)?;
        let destination = match intent {
            SpendAuthorizationIntent::PrivateSwap(_, command) => {
                command.hardware_destination_action()
            }
            _ => None,
        };
        let requirements = HardwareSpendRequirements {
            descriptor,
            executor,
            destination,
        };
        // Ask both owners to check the session and action before collecting any credentials.
        let _ = requirements.executor_requests(self, view)?;
        Ok(requirements)
    }

    #[cfg(feature = "hardware")]
    fn reviewed_executor_action(
        &self,
        intent: &SpendAuthorizationIntent,
    ) -> Result<Option<(u64, HardwareExecutorAction)>, String> {
        use SpendAuthorizationIntent as Intent;

        let chain_id = match intent {
            Intent::WalletConnectRequest {
                request_key,
                review_token,
                ..
            } => {
                return self
                    .walletconnect_hardware_executor_action(request_key, *review_token)
                    .map(Some)
                    .ok_or_else(|| {
                        "The request changed or its chain is unavailable. Review it again.".into()
                    });
            }
            // A setup sent again on the destination network uses that network's owner.
            Intent::PrivateSwap(_, command) => command.hardware_executor_chain(),
            Intent::PublicSwap(_, command) => command.hardware_executor_chain(),
            Intent::StealthAccounts(_, command) => command.session().chain_id,
            Intent::PublicSend(draft) => draft.chain_id,
            Intent::PublicShield(draft) => draft.chain_id,
            Intent::Governance(draft) => draft.context.chain_id,
            Intent::PrivateSend(key, ..)
            | Intent::PrivateUnshield(key, ..)
            | Intent::ExecutorUnshield(key, ..)
            | Intent::PrepareExecutorUnshield(key, ..) => key.chain_id,
            Intent::BlockedShieldRefund(_) => self.last_evm_chain,
            Intent::TronSend(_) => return Ok(None),
        };
        Ok(intent
            .hardware_executor_action(self)
            .map(|action| (chain_id, action)))
    }

    #[cfg(feature = "hardware")]
    pub(super) fn start_hardware_spend_authorization_task(
        &self,
        requirements: &HardwareSpendRequirements,
        executor_payer: Option<(&PublicAccountMetadata, &DesktopPrivateSpendAuthorization)>,
        trezor_pin_matrix_provider: Option<TrezorPinMatrixProvider>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Result<tokio::task::JoinHandle<HardwareSpendAuthorizationTaskOutput>, Arc<str>> {
        let descriptor = requirements.descriptor.clone();
        let Some(store) = self.vault_store.clone() else {
            return Err(Arc::from("Wallet vault storage is unavailable"));
        };
        let Some(view_session) = self.view_session.clone() else {
            return Err(Arc::from(
                "Unlock the wallet vault before authorizing a spend",
            ));
        };
        let Some(hardware_session) = view_session.hardware_profile_session().cloned() else {
            return Err(Arc::from(
                "Unlock the matching hardware profile before authorizing a spend",
            ));
        };
        let mut requests = requirements.executor_requests(self, &view_session)?;
        let gas_payer = if let Some((payer, credential)) = executor_payer {
            let (DesktopPrivateSpendAuthorization::VaultPassword(password)
            | DesktopPrivateSpendAuthorization::ProtectedSoftwareSeed { password, .. }) =
                credential
            else {
                return Err(
                    "Authorize the selected software gas payer with its vault password".into(),
                );
            };
            Some((
                payer.to_owned(),
                password.clone(),
                credential.protected_seed_session(),
            ))
        } else {
            None
        };
        let trezor_app_passphrase =
            self.read_trezor_app_passphrase_for_hardware_session(&hardware_session, window, cx);
        Ok(self.runtime.spawn(async move {
            if let Some((payer, password, seed_session)) = gas_payer {
                let (request, destination) = requests.ok_or_else(|| {
                    HardwareSpendAuthorizationError::Executor(
                        "Executor approval is unavailable".into(),
                    )
                })?;
                let request = tokio::task::spawn_blocking(move || {
                    request.with_gas_payer(payer, password, seed_session)
                })
                .await
                .map_err(|_| {
                    HardwareSpendAuthorizationError::Executor(
                        "Gas-payer authorization task failed. Try again.".into(),
                    )
                })?
                .map_err(|error| HardwareSpendAuthorizationError::Executor(error.to_string()))?;
                requests = Some((request, destination));
            }
            derive_hardware_spend_authorization(
                store,
                view_session,
                hardware_session,
                descriptor,
                trezor_app_passphrase,
                trezor_pin_matrix_provider,
                requests,
            )
            .await
        }))
    }

    #[cfg(feature = "hardware")]
    pub(in crate::root) fn refresh_active_hardware_profile_session(
        &mut self,
        hardware_session: HardwareProfileSession,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(view_session) = self.view_session.as_ref() else {
            return;
        };
        if view_session.hardware_profile_session().is_none() {
            return;
        }
        let refreshed =
            Arc::new(view_session.clone_with_hardware_profile_session(hardware_session));
        self.gateway.drafts.borrow_mut().refresh_hardware_session(
            view_session,
            &refreshed,
            self.active_wallet_generation,
        );
        self.public_form
            .derive_preview
            .end_hardware_preview_unless(refreshed.hardware_profile_session());
        self.view_session = Some(refreshed);
        cx.notify();
    }
}

#[cfg(feature = "hardware")]
pub(super) fn hardware_spend_authorization_error_message(
    error: &HardwareSpendAuthorizationError,
) -> String {
    match error {
        HardwareSpendAuthorizationError::Hardware(error) => {
            format!("Hardware spend authorization failed: {error}")
        }
        HardwareSpendAuthorizationError::Vault(error) => format!("Vault error: {error}"),
        HardwareSpendAuthorizationError::Executor(error) => error.clone(),
    }
}

/// Fresh device approval of the hardware-derived wallet's synthetic seed entropy. The session
/// keeps the device's refreshed Trezor session.
#[cfg(feature = "hardware")]
pub(in crate::root) async fn hardware_synthetic_entropy(
    hardware_session: &mut HardwareProfileSession,
    descriptor: &HardwareDerivationDescriptor,
    trezor_app_passphrase: Option<Zeroizing<String>>,
    trezor_pin_matrix_provider: Option<TrezorPinMatrixProvider>,
) -> Result<wallet_ops::hardware::SyntheticRailgunEntropy, HardwareSpendAuthorizationError> {
    hardware_session.verify_descriptor(descriptor)?;
    Ok(match descriptor.device_kind {
        HardwareDeviceKind::Ledger => {
            let client = LedgerHardwareDerivationClient::connect().await?;
            let active = client.active_profile_session(&descriptor.path).await?;
            active.verify_descriptor(descriptor)?;
            let (_, output) = client
                .eip1024_shared_secret(&descriptor.path, true, LedgerEip1024Purpose::AccessWallet)
                .await?;
            synthetic_entropy_from_hardware_output(descriptor, output)?
        }
        HardwareDeviceKind::Trezor => {
            let mut client = TrezorHardwareDerivationClient::connect_with_session(
                hardware_session.trezor_session_id.clone(),
            )?;
            client.set_passphrase_mode(hardware_session.trezor_passphrase_mode());
            if let Some(passphrase) = trezor_app_passphrase {
                client.set_app_passphrase_zeroizing(passphrase);
            }
            if let Some(provider) = trezor_pin_matrix_provider {
                client.set_pin_matrix_provider(provider);
            }
            let active = client.active_profile_session(&descriptor.path)?;
            active.verify_descriptor(descriptor)?;
            hardware_session
                .trezor_session_id
                .clone_from(&active.trezor_session_id);
            hardware_session.set_trezor_passphrase_mode(active.trezor_passphrase_mode());
            let output = client.cipher_key_value(descriptor)?;
            synthetic_entropy_from_hardware_output(descriptor, output)?
        }
    })
}

#[cfg(feature = "hardware")]
async fn derive_hardware_spend_authorization(
    store: Arc<DesktopVaultStore>,
    view_session: Arc<DesktopViewSession>,
    mut hardware_session: HardwareProfileSession,
    descriptor: HardwareDerivationDescriptor,
    trezor_app_passphrase: Option<Zeroizing<String>>,
    trezor_pin_matrix_provider: Option<TrezorPinMatrixProvider>,
    executor_requests: Option<ExecutorRequests>,
) -> HardwareSpendAuthorizationTaskOutput {
    if let Some((request, destination)) = &executor_requests {
        for request in std::iter::once(request).chain(destination) {
            request
                .ensure_active()
                .map_err(|error| HardwareSpendAuthorizationError::Executor(error.to_string()))?;
        }
    }
    let entropy = hardware_synthetic_entropy(
        &mut hardware_session,
        &descriptor,
        trezor_app_passphrase,
        trezor_pin_matrix_provider,
    )
    .await?;
    if let Some((request, destination)) = executor_requests {
        // A private Bridge swap's two requests are completed from this one device response.
        let (authorization, destination) = match destination {
            Some(destination) => {
                let (authorization, destination) = request
                    .complete_with_destination(destination, &descriptor, entropy.expose_secret())
                    .map_err(|error| {
                        HardwareSpendAuthorizationError::Executor(error.to_string())
                    })?;
                (
                    authorization,
                    Some(DesktopPrivateSpendAuthorization::HardwareExecutor(
                        Box::new(destination),
                    )),
                )
            }
            None => (
                request
                    .complete(&descriptor, entropy.expose_secret())
                    .map_err(|error| {
                        HardwareSpendAuthorizationError::Executor(error.to_string())
                    })?,
                None,
            ),
        };
        return Ok((
            DesktopPrivateSpendAuthorization::HardwareExecutor(Box::new(authorization)),
            destination,
            hardware_session,
        ));
    }
    let signer = store.hardware_railgun_spend_signer_from_entropy(
        view_session.as_ref(),
        &descriptor,
        entropy.expose_secret(),
    )?;
    Ok((
        DesktopPrivateSpendAuthorization::PreauthorizedSigner(signer),
        None,
        hardware_session,
    ))
}
