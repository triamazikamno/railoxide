#[allow(clippy::wildcard_imports)]
use super::*;

use crate::root::dialogs::PublicAccountDialogKind;

impl WalletRoot {
    /// Add to Public… of the refund dialog: checks again, from local data, that no swap use the
    /// registration would stop is unresolved, then requests the registration's authorization
    /// over the dialog. Stealth accounts stays closed.
    pub(super) fn add_blocked_shield_refund_origin_to_public(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let action = self
            .blocked_shield_refund_dialog_steps(utxo_id, cx)
            .in_public
            .and_then(|step| step.action);
        let Some(BlockedShieldRefundStepAction::AddToPublic {
            operation,
            waits: None,
            running: false,
        }) = action
        else {
            return;
        };
        // The debug UI fixture's synthesized origin isn't the wallet's to register.
        if crate::root::private_swap::ui_fixture_refund_dialog_state(utxo_id).is_some() {
            return;
        }
        self.request_stealth_public_registration(operation, utxo_id, window, cx);
    }

    /// Add to Public, started from the refund dialog of `utxo_id`, runs.
    pub(in crate::root) fn begin_blocked_shield_refund_registration(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        cx: &mut Context<'_, Self>,
    ) {
        self.blocked_shield_refund_registration =
            Some((utxo_id, BlockedShieldRefundRegistration::Running));
        cx.notify();
    }

    /// Add to Public, started from the refund dialog of `utxo_id`, ended. A registration
    /// reloads Public accounts and looks the origin up again, which completes the In Public
    /// step and keeps the last gas check. `Err` holds the error, `None` for a stop.
    pub(in crate::root) fn finish_blocked_shield_refund_registration(
        &mut self,
        utxo_id: BlockedShieldRescueUtxoId,
        result: Result<(), Option<String>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.blocked_shield_refund_registration = match result {
            Ok(()) => {
                self.reload_public_accounts(window, cx);
                self.resolve_blocked_shield_refund_authorization(utxo_id, cx);
                None
            }
            Err(error) => {
                error.map(|error| (utxo_id, BlockedShieldRefundRegistration::Failed(error)))
            }
        };
        cx.notify();
    }

    /// Stealth accounts stopped its work, so a running Add to Public from a refund dialog no
    /// longer finishes. A failure stays shown.
    pub(in crate::root) fn stop_blocked_shield_refund_registration(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) {
        if matches!(
            self.blocked_shield_refund_registration,
            Some((_, BlockedShieldRefundRegistration::Running))
        ) {
            self.blocked_shield_refund_registration = None;
            cx.notify();
        }
    }

    /// One of the ways to add an origin the wallet has no account for: closes the refund
    /// dialog, whose return record stays, and opens the app's own command. The dialog returns
    /// when that command's dialogs close, and looks the origin up again.
    pub(super) fn open_blocked_shield_refund_origin_option(
        &mut self,
        option: BlockedShieldRefundOriginOption,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match option {
            BlockedShieldRefundOriginOption::RestoreStealth => {
                window.close_all_dialogs(cx);
                self.open_stealth_accounts_restore(window, cx);
            }
            // The Public account dialog closes every dialog as it opens.
            BlockedShieldRefundOriginOption::Derive => {
                self.open_public_account_dialog(PublicAccountDialogKind::Derive, window, cx);
            }
            BlockedShieldRefundOriginOption::Import => {
                self.open_public_account_dialog(PublicAccountDialogKind::Import, window, cx);
            }
        }
    }

    /// Whether the origin of `utxo_id` matched no account of the wallet, its lookup failed, or
    /// its result was invalidated, as reloading Public accounts does. A returning refund
    /// dialog looks such an origin up again.
    pub(super) fn blocked_shield_refund_origin_unmatched(
        &self,
        utxo_id: BlockedShieldRescueUtxoId,
    ) -> bool {
        self.blocked_shield_rescue_rows
            .get(&utxo_id)
            .is_none_or(|state| {
                !state.is_resolving()
                    && !state.info.eligible
                    && matches!(
                        state.blocker,
                        None | Some(BlockedShieldRescueBlocker::OriginUnknown)
                    )
            })
    }
}
