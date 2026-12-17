use std::sync::Arc;

use gpui::{App, Context, Entity, Window};
use wallet_ops::DesktopPrivateSpendAuthorization;
#[cfg(feature = "hardware")]
use wallet_ops::hardware::HardwareDeviceKind;
use wallet_ops::vault::PublicAccountSource;
#[cfg(feature = "hardware")]
use zeroize::Zeroizing;

use super::super::private_swap::{PrivateSwapsView, PublicSwapAuthorization};
use super::{SpendAuthorizationIntent, WalletRoot};

impl SpendAuthorizationIntent {
    /// The swap view owns the pending command. It is borrowed by the caller at admission,
    /// so only a live review checks it here. The deferred handoff checks it again.
    pub(super) fn swap_review_current(&self, cx: &App) -> bool {
        match self {
            Self::PrivateSwap(view, command) => view.read(cx).awaiting_authorization(command),
            Self::PublicSwap(view, command) => view.read(cx).awaiting_public_authorization(command),
            _ => true,
        }
    }
}

impl WalletRoot {
    /// A successful private derivation normally refreshed the Trezor session already.
    #[cfg(feature = "hardware")]
    pub(super) fn swap_source_prompt(&self, intent: &SpendAuthorizationIntent) -> bool {
        matches!(intent, SpendAuthorizationIntent::PublicSwap(_, command)
            if command.source().source == PublicAccountSource::HardwareDerived)
            && self.current_session_needs_trezor_app_passphrase()
    }

    #[cfg(feature = "hardware")]
    pub(super) fn capture_swap_passphrase(
        &self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Zeroizing<String>> {
        let session = self.view_session.as_ref()?.hardware_profile_session()?;
        self.read_trezor_app_passphrase_for_hardware_session(session, window, cx)
    }

    pub(super) fn continue_public_swap(
        &mut self,
        view: Entity<PrivateSwapsView>,
        command: Arc<PublicSwapAuthorization>,
        approved: super::AuthorizedSpend,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let super::AuthorizedSpend {
            authorization: private,
            software: source,
            passphrase,
            ..
        } = approved;
        let public = match command.source().source {
            PublicAccountSource::HardwareDerived => {
                Some(DesktopPrivateSpendAuthorization::HardwarePublic)
            }
            PublicAccountSource::Derived | PublicAccountSource::Imported => {
                source.or_else(|| private.for_destination().ok())
            }
            PublicAccountSource::ExecutorDerived(_) => None,
        };
        let Some(public) = public else {
            self.reject_spend(
                &SpendAuthorizationIntent::PublicSwap(view, command),
                "Authorize the Public account before preparing this swap.".into(),
                window,
                cx,
            );
            return;
        };
        #[cfg(feature = "hardware")]
        let pin = if matches!(public, DesktopPrivateSpendAuthorization::HardwarePublic)
            && self
                .view_session
                .as_ref()
                .and_then(|view| view.hardware_profile_session())
                .is_some_and(|session| session.device_kind == HardwareDeviceKind::Trezor)
        {
            Some(self.trezor_pin_matrix_provider_for_operation(window, cx))
        } else {
            None
        };
        #[cfg(not(feature = "hardware"))]
        let pin = None;
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| {
                view.continue_authorized_public_swap(
                    &command, private, public, passphrase, pin, window, cx,
                );
            });
        });
    }
}

#[cfg(all(test, feature = "hardware"))]
mod tests {
    use super::super::SpendAuthorizationLifetime;
    use super::super::tests::mixed::review::{review, with_wallet};
    use super::*;
    use gpui_component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;
    use wallet_ops::cow::CowOrderbookClient;

    fn stage_swap(
        root: &Entity<WalletRoot>,
        source: PublicAccountSource,
        cx: &mut gpui::VisualTestContext,
        runtime: &tokio::runtime::Runtime,
    ) -> (Entity<PrivateSwapsView>, Arc<PublicSwapAuthorization>) {
        let (swaps, source, chain, client) = root.update_in(cx, |root, window, cx| {
            root.ensure_private_swaps(window, cx);
            let account = &mut root.public_accounts[1];
            account.source = source;
            account.scope = wallet_ops::vault::PublicAccountScope::PrivateWallet {
                wallet_uuid: root.selected_wallet_id.as_deref().unwrap().to_owned(),
            };
            let source = account.clone();
            (
                root.private_swaps_view().unwrap(),
                source,
                root.effective_chain_configs.get(1).unwrap().clone(),
                root.http.clone(),
            )
        });
        let orderbook = CowOrderbookClient::new(
            runtime.block_on(client.operation_http_client()).unwrap(),
            "http://127.0.0.1:1".parse().unwrap(),
            1,
        )
        .unwrap();
        let command = swaps.update(cx, |swaps, _| {
            swaps.stage_recovery_for_test(source, chain, orderbook, None)
        });
        (swaps, command)
    }

    #[gpui::test]
    fn cancelling_private_approval_discards_the_unlocked_public_swap_source(
        cx: &mut gpui::TestAppContext,
    ) {
        with_wallet(cx, false, |root, cx, runtime| {
            let (swaps, command) = stage_swap(root, PublicAccountSource::Imported, cx, runtime);
            let dialog = review(
                root,
                cx,
                SpendAuthorizationIntent::PublicSwap(swaps.clone(), command.clone()),
            );
            dialog.update_in(cx, |dialog, window, cx| {
                dialog.accept_password(
                    Zeroizing::new("public list test password".into()),
                    SpendAuthorizationLifetime::FifteenMinutes,
                    crate::root::auto_lock::AutoLockTimestamp::now(),
                    window,
                    cx,
                );
                assert!(dialog.device_step && dialog.grant.is_some());
            });
            cx.run_until_parked();
            cx.update(|window, cx| {
                assert!(root.read(cx).spend_authorization_cache.is_none());
                assert!(swaps.read(cx).awaiting_public_authorization(&command));
                window.click("wallet-hardware-spend-auth-cancel", cx);
            });
            cx.run_until_parked();
            cx.update(|window, cx| {
                assert!(!window.has_active_dialog(cx));
                assert!(!swaps.read(cx).awaiting_public_authorization(&command));
                assert!(root.read(cx).spend_authorization_cache.is_none());
                assert!(dialog.read(cx).grant.is_none());
            });
        });
    }

    #[gpui::test]
    fn public_swap_prompts_for_only_the_remaining_trezor_input(cx: &mut gpui::TestAppContext) {
        for refreshed in [false, true] {
            with_wallet(cx, true, |root, cx, runtime| {
                let (swaps, command) =
                    stage_swap(root, PublicAccountSource::HardwareDerived, cx, runtime);
                let dialog = review(
                    root,
                    cx,
                    SpendAuthorizationIntent::PublicSwap(swaps.clone(), command.clone()),
                );
                let (approval, mut profile) = root.read_with(cx, |root, _| {
                    let view = root.view_session.as_ref().unwrap();
                    let approval = root
                        .executor_owner_for_public_chain(command.hardware_executor_chain())
                        .unwrap()
                        .hardware_authorization_request(
                            view.clone(),
                            command.hardware_executor_action(),
                        )
                        .unwrap()
                        .complete(&root.selected_hardware_descriptor().unwrap(), &[42; 32])
                        .unwrap();
                    (approval, view.hardware_profile_session().unwrap().clone())
                });
                profile.trezor_session_id = refreshed.then(|| vec![5; 32]);
                dialog.update_in(cx, |dialog, window, cx| {
                    dialog.pending = true;
                    dialog.accept_hardware(
                        DesktopPrivateSpendAuthorization::HardwareExecutor(Box::new(approval)),
                        None,
                        profile,
                        window,
                        cx,
                    );
                });
                cx.run_until_parked();
                if !refreshed {
                    cx.update(|window, cx| {
                        assert!(window.has_active_dialog(cx));
                        assert!(swaps.read(cx).awaiting_public_authorization(&command));
                    });
                    cx.simulate_input("test passphrase");
                    dialog.update_in(cx, super::super::SpendAuthorizationDialogContent::submit);
                    cx.run_until_parked();
                }
                cx.update(|window, cx| {
                    assert!(!window.has_active_dialog(cx));
                    assert!(!swaps.read(cx).awaiting_public_authorization(&command));
                    assert!(
                        root.read(cx)
                            .hardware_profile
                            .trezor_app_passphrase_input
                            .read(cx)
                            .value()
                            .is_empty()
                    );
                });
            });
        }
    }
}
