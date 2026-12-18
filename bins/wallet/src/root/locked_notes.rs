//! Locked notes: notes kept out of private spending, why, and what the user can do about each
//! lock. Stealth-account operations can be checked against the chain or released, local
//! pending-submission locks can be cleared, and chain pending spends are shown for context.
//!
//! Nothing here reads the chain on its own. "Check again" reads one operation's executor
//! account at the confirmed block, only when the user asks.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{Disableable as _, Sizable as _, button::ButtonVariants as _};
use railgun_ui::short_address;
use ui::controls::{app_button, app_muted_text, app_strong_text, app_text};
use ui::dialog::WalletDialogExt as _;
use ui::theme;
use wallet_ops::{
    ExecutorInputLock, ExecutorInputLockKind, ExecutorInputLockReason, LockedNotes,
    WalletNoteLocks, WalletSession, vault::ExecutorOperationId,
};

use super::private_swap::local_time_label;
use super::ui_helpers::now_unix;
use super::utxo::{local_pending_spent_card, local_pending_spent_summary};
use super::{
    DeliveryFormKind, DeliveryMode, PRIVATE_BROADCASTER_PROGRESS_DIALOG_WIDTH, UnshieldAssetKey,
    WalletRoot, dialog_max_height, format_check_time, format_token_amount_for_display,
    rgb_with_alpha, secondary_dialog_content_width,
};

const RELEASE_WARNING: &str = "Releasing lets the wallet spend these notes again. The signed transaction can still be submitted; whichever transaction spends these notes first succeeds and the other fails. If the old one lands, you pay its approved fee.";
const ORDER_RELEASE_WARNING: &str = "The swap order can still fill until it expires.";
/// The tooltip of a form's Review action that opens the locked notes dialog.
pub(in crate::root) const REVIEW_LOCKED_NOTES_TOOLTIP: &str =
    "Show the locked notes and what holds them";

/// What runs after the locked notes dialog closes.
type LockedNotesClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// Open the locked notes dialog above any open dialog, such as the swap form.
pub(super) fn open_locked_notes_dialog(
    root: WeakEntity<WalletRoot>,
    session: Arc<WalletSession>,
    runtime: tokio::runtime::Handle,
    on_close: Option<LockedNotesClose>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| LockedNotesView::new(root, session, runtime, cx));
    window.open_wallet_dialog(cx, move |dialog, window, _| {
        let width =
            (window.viewport_size().width * 0.92).min(PRIVATE_BROADCASTER_PROGRESS_DIALOG_WIDTH);
        let dialog = dialog
            .w(width)
            .max_h(dialog_max_height(window))
            .on_ok(crate::root::ui_helpers::confirm_focused_control)
            .title(app_strong_text("Locked notes"))
            .child(
                div()
                    .w(secondary_dialog_content_width(width))
                    .child(view.clone()),
            );
        match on_close.clone() {
            Some(on_close) => dialog.on_close(move |_, window, cx| on_close(window, cx)),
            None => dialog,
        }
    });
}

impl WalletRoot {
    /// The confirmed block of `chain_id`'s last synced head.
    pub(super) fn confirmed_block(&self, chain_id: u64) -> Option<u64> {
        let head = self.chain_states.get(&chain_id)?.sync_tip()?.head_block?;
        let depth = self.effective_chain_configs.get(chain_id)?.finality_depth;
        Some(head.saturating_sub(depth))
    }

    pub(super) fn open_locked_notes(
        &self,
        on_close: Option<LockedNotesClose>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(session) = self.selected_chain_session() else {
            return;
        };
        open_locked_notes_dialog(
            cx.entity().downgrade(),
            session,
            self.runtime.clone(),
            on_close,
            window,
            cx,
        );
    }

    /// Open the locked notes dialog from the `kind` form of `key`. When it closes and the form
    /// no longer shows its locked-notes line, focus moves to the form's amount input.
    pub(in crate::root) fn open_locked_notes_from_form(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let root = cx.entity().downgrade();
        // A wallet dialog closes without an exit transition, so gpui-component restores focus
        // before it calls this, and this focus is the one that stays.
        let on_close: LockedNotesClose = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = root.update(cx, |root, cx| {
                if root.spend_form_shows_locked_notes(kind, key) {
                    return;
                }
                let amount = match kind {
                    DeliveryFormKind::Send => {
                        root.send_forms.get(&key).map(|form| &form.amount_input)
                    }
                    DeliveryFormKind::Unshield => {
                        root.unshield_forms.get(&key).map(|form| &form.amount_input)
                    }
                };
                if let Some(amount) = amount {
                    amount.read(cx).focus_handle(cx).focus(window, cx);
                }
            });
        });
        self.open_locked_notes(Some(on_close), window, cx);
    }

    /// Re-check the broadcaster and sponsorship estimates of every Send and Unshield form on
    /// `chain_id` that isn't generating, after the locks there changed, and re-select an External
    /// wallet Unshield form's notes for its privacy hints. Amounts stay as entered.
    pub(in crate::root) fn revalidate_open_spend_form_estimates(
        &mut self,
        chain_id: u64,
        cx: &mut Context<'_, Self>,
    ) {
        let forms = self
            .send_forms
            .iter()
            .map(|(key, form)| {
                (
                    DeliveryFormKind::Send,
                    *key,
                    form.generating,
                    form.delivery_mode,
                )
            })
            .chain(self.unshield_forms.iter().map(|(key, form)| {
                (
                    DeliveryFormKind::Unshield,
                    *key,
                    form.generating,
                    form.delivery_mode,
                )
            }))
            .filter(|(_, key, generating, _)| key.chain_id == chain_id && !generating)
            .collect::<Vec<_>>();
        for (kind, key, _, delivery_mode) in forms {
            if delivery_mode == DeliveryMode::PublicBroadcaster {
                self.revalidate_public_broadcaster_cost_estimate(kind, key, cx);
            }
            self.revalidate_sponsored_funding_estimate(kind, key, cx);
            // Self-broadcast forms re-select through the sponsorship refresh.
            if kind == DeliveryFormKind::Unshield && delivery_mode == DeliveryMode::ManualCalldata {
                self.refresh_unshield_self_broadcast_plan(key, cx);
            }
        }
    }

    /// The UTXOs tab's summary of notes that stealth-account operations reserve.
    pub(super) fn render_executor_lock_summary(&self, root: &Entity<Self>) -> Option<gpui::Div> {
        self.selected_chain_session()?.executor_owner()?;
        let count = self.executor_locked_note_count;
        if count == 0 {
            return None;
        }
        let noun = if count == 1 { "note" } else { "notes" };
        let root = root.clone();
        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(rgb(theme::BORDER))
                .bg(rgb(theme::SURFACE))
                .p(px(10.0))
                .child(app_muted_text(format!(
                    "{count} {noun} locked by stealth-account operations"
                )))
                .child(div().flex_1())
                .child(
                    app_button("wallet-review-locked-notes", "Review")
                        .outline()
                        .small()
                        .on_click(move |_, window, cx| {
                            root.update(cx, |root, cx| root.open_locked_notes(None, window, cx));
                        }),
                ),
        )
    }
}

/// The dialog's content. It reads the wallet session only, so it can be created while the
/// root is being updated; the root is read only while rendering or handling input.
pub(in crate::root) struct LockedNotesView {
    root: WeakEntity<WalletRoot>,
    session: Arc<WalletSession>,
    runtime: tokio::runtime::Handle,
    locks: Result<WalletNoteLocks, String>,
    checking: BTreeSet<ExecutorOperationId>,
    feedback: BTreeMap<ExecutorOperationId, Result<SystemTime, String>>,
    /// The operation whose release awaits confirmation.
    releasing: Option<ExecutorOperationId>,
    clear_confirming: bool,
    _changes: Task<()>,
}

impl LockedNotesView {
    fn new(
        root: WeakEntity<WalletRoot>,
        session: Arc<WalletSession>,
        runtime: tokio::runtime::Handle,
        cx: &Context<'_, Self>,
    ) -> Self {
        let mut executor_changes = session.executor_owner().map(|owner| owner.subscribe());
        let mut private_changes = session.observation_rx.clone();
        let changes = cx.spawn(async move |this, cx| {
            loop {
                let changed = match executor_changes.as_mut() {
                    Some(executor_changes) => tokio::select! {
                        changed = executor_changes.changed() => changed,
                        changed = private_changes.changed() => changed,
                    },
                    None => private_changes.changed().await,
                };
                if changed.is_err()
                    || this
                        .update(cx, |this, cx| {
                            this.refresh();
                            cx.notify();
                        })
                        .is_err()
                {
                    break;
                }
            }
        });
        let mut view = Self {
            root,
            session,
            runtime,
            locks: Ok(WalletNoteLocks::default()),
            checking: BTreeSet::new(),
            feedback: BTreeMap::new(),
            releasing: None,
            clear_confirming: false,
            _changes: changes,
        };
        view.refresh();
        view
    }

    fn refresh(&mut self) {
        self.locks = self
            .session
            .note_locks()
            .map_err(|error| format!("{error:#}"));
        if let Ok(locks) = &self.locks {
            self.feedback
                .retain(|operation, _| has_lock(locks, *operation));
            if self
                .releasing
                .is_some_and(|operation| !has_lock(locks, operation))
            {
                self.releasing = None;
            }
            if locks.local_pending().is_empty() {
                self.clear_confirming = false;
            }
        }
    }

    fn confirmed_block(&self, cx: &App) -> Option<u64> {
        self.root
            .upgrade()?
            .read(cx)
            .confirmed_block(self.session.chain_id)
    }

    fn amounts_label(&self, notes: &LockedNotes, cx: &App) -> String {
        let root = self.root.upgrade();
        let registry = root
            .as_ref()
            .map(|root| &root.read(cx).effective_token_registry);
        notes
            .amounts()
            .map(|(token, amount)| {
                format_token_amount_for_display(self.session.chain_id, token, amount, registry)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Read one operation's account at the confirmed block. This is the only chain read here.
    fn check(&mut self, operation: ExecutorOperationId, cx: &mut Context<'_, Self>) {
        let Some(confirmed) = self.confirmed_block(cx) else {
            return;
        };
        let Some(http) = self.root.upgrade().map(|root| root.read(cx).http.clone()) else {
            return;
        };
        if !self.checking.insert(operation) {
            return;
        }
        self.feedback.remove(&operation);
        let session = Arc::clone(&self.session);
        // The check reads the account over a route of its own.
        let check = self.runtime.spawn(async move {
            let client = http.operation_http_client().await?;
            session
                .check_input_lock(operation, confirmed, &client)
                .await
        });
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let result = check.await;
            cx.update(|cx| Self::finish_check(&this, &root, operation, result, cx));
        })
        .detach();
        cx.notify();
    }

    /// Show a finished check in `view`, if it is still open, and resync `root` either way, so
    /// a check that finishes after the dialog closed still reaches the open forms.
    pub(in crate::root) fn finish_check(
        view: &WeakEntity<Self>,
        root: &WeakEntity<WalletRoot>,
        operation: ExecutorOperationId,
        result: Result<eyre::Result<Option<ExecutorInputLock>>, tokio::task::JoinError>,
        cx: &mut App,
    ) {
        let _ = view.update(cx, |this, cx| {
            this.checking.remove(&operation);
            this.refresh();
            if this
                .locks
                .as_ref()
                .is_ok_and(|locks| has_lock(locks, operation))
            {
                let feedback = match result {
                    Ok(Ok(_)) => Ok(SystemTime::now()),
                    Ok(Err(error)) => Err(format!("{error:#}")),
                    Err(_) => Err("The check stopped unexpectedly.".into()),
                };
                this.feedback.insert(operation, feedback);
            }
            cx.notify();
        });
        Self::sync_root(root, cx);
    }

    /// Refresh the root's locked-note summary after a check or release changed locks.
    fn sync_root(root: &WeakEntity<WalletRoot>, cx: &mut App) {
        let _ = root.update(cx, |root, cx| {
            root.sync_utxo_table(cx);
            cx.notify();
        });
    }

    fn release(&mut self, operation: ExecutorOperationId, cx: &mut Context<'_, Self>) {
        self.releasing = None;
        let result = match self.session.executor_owner() {
            Some(owner) => owner
                .release_input_lock(operation)
                .map_err(|error| format!("{error:#}")),
            None => Err("Stealth accounts are unavailable for this wallet session.".into()),
        };
        match result {
            Ok(()) => {
                self.feedback.remove(&operation);
            }
            Err(error) => {
                self.feedback.insert(operation, Err(error));
            }
        }
        self.refresh();
        cx.notify();
        Self::sync_root(&self.root, cx);
    }

    fn clear_local_pending(&mut self, cx: &mut Context<'_, Self>) {
        self.clear_confirming = false;
        let session = Arc::clone(&self.session);
        let clear = self
            .runtime
            .spawn(async move { session.clear_local_pending_spent().await });
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            if clear.await.unwrap_or(false) {
                let _ = root.update(cx, |root, cx| {
                    root.sync_utxo_table(cx);
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, cx| {
                this.refresh();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn operation_feedback(&self, operation: ExecutorOperationId) -> Option<gpui::Div> {
        self.feedback.get(&operation).map(|result| match result {
            Ok(at) => app_muted_text(format!("Checked at {}", format_check_time(*at)))
                .debug_selector(|| "locked-notes-checked".into()),
            Err(error) => app_text(error.clone())
                .debug_selector(|| "locked-notes-error".into())
                .text_color(rgb(theme::DANGER))
                .whitespace_normal(),
        })
    }

    fn render_executor_lock(&self, lock: &ExecutorInputLock, cx: &Context<'_, Self>) -> gpui::Div {
        let operation = lock.operation();
        let id = operation.opaque_id();
        let checking = self.checking.contains(&operation);
        let confirming = self.releasing == Some(operation);
        // The check reads the account's own state, so it needs its address.
        let can_check = lock.address().is_some() && self.confirmed_block(cx).is_some();
        let account = lock.address().map_or_else(
            || "address not derived".to_owned(),
            |address| short_address(&address),
        );
        let order_open = matches!(lock.reason(), ExecutorInputLockReason::OrderOpen { .. });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(if confirming {
                theme::DANGER
            } else {
                theme::BORDER
            }))
            .bg(if confirming {
                rgb_with_alpha(theme::DANGER, 0.08)
            } else {
                rgb(theme::SURFACE)
            })
            .p(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                app_strong_text(self.amounts_label(lock.notes(), cx))
                                    .whitespace_normal(),
                            )
                            .child(app_muted_text(format!(
                                "{} · {account}",
                                kind_label(lock.kind())
                            )))
                            .child(app_muted_text(reason_label(lock.reason())).whitespace_normal()),
                    )
                    .when(!confirming, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .flex()
                                .gap_2()
                                .child(
                                    app_button(
                                        SharedString::from(format!("locked-notes-check-{id}")),
                                        "Check again",
                                    )
                                    .outline()
                                    .small()
                                    .loading(checking)
                                    .disabled(checking || !can_check)
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.check(operation, cx);
                                        },
                                    )),
                                )
                                .child(
                                    app_button(
                                        SharedString::from(format!("locked-notes-release-{id}")),
                                        "Release…",
                                    )
                                    .debug_selector(|| "locked-notes-release".into())
                                    .outline()
                                    .small()
                                    .danger()
                                    .disabled(checking)
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.releasing = Some(operation);
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                    }),
            )
            .children(self.operation_feedback(operation))
            .when(confirming, |card| {
                card.child(
                    app_text(RELEASE_WARNING)
                        .text_color(rgb(theme::DANGER))
                        .whitespace_normal(),
                )
                .when(order_open, |card| {
                    card.child(
                        app_text(ORDER_RELEASE_WARNING)
                            .text_color(rgb(theme::DANGER))
                            .whitespace_normal(),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(ui::dialog::focus_on_appear(
                            "locked-notes-cancel-release-focus",
                            app_button(
                                SharedString::from(format!("locked-notes-cancel-release-{id}")),
                                "Cancel",
                            )
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.releasing = None;
                                cx.notify();
                            })),
                        ))
                        .child(
                            app_button(
                                SharedString::from(format!("locked-notes-confirm-release-{id}")),
                                "Release",
                            )
                            .debug_selector(|| "locked-notes-confirm-release".into())
                            .small()
                            .danger()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.release(operation, cx);
                                },
                            )),
                        ),
                )
            })
    }

    fn render_local_pending(&self, notes: &LockedNotes, cx: &Context<'_, Self>) -> gpui::Div {
        let begin = cx.entity();
        let cancel = begin.clone();
        let confirm = begin.clone();
        local_pending_spent_card(
            "locked-notes",
            format!(
                "{} · {}",
                local_pending_spent_summary(notes.count()),
                self.amounts_label(notes, cx)
            ),
            self.clear_confirming,
            move |_, cx| {
                begin.update(cx, |this, cx| {
                    this.clear_confirming = true;
                    cx.notify();
                });
            },
            move |_, cx| {
                cancel.update(cx, |this, cx| {
                    this.clear_confirming = false;
                    cx.notify();
                });
            },
            move |_, cx| {
                confirm.update(cx, Self::clear_local_pending);
            },
        )
    }

    fn render_chain_pending(&self, notes: &LockedNotes, cx: &App) -> gpui::Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE))
            .p(px(10.0))
            .child(app_strong_text(self.amounts_label(notes, cx)).whitespace_normal())
            .child(app_muted_text("A pending transaction spends these notes"))
    }
}

impl Render for LockedNotesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let locks = match &self.locks {
            Ok(locks) => locks,
            Err(error) => {
                return div().w_full().child(
                    app_text(error.clone())
                        .text_color(rgb(theme::DANGER))
                        .whitespace_normal(),
                );
            }
        };
        let empty = locks.executor().is_empty()
            && locks.local_pending().is_empty()
            && locks.chain_pending().is_empty();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .when(empty, |content| {
                content.child(app_muted_text("No locked notes."))
            })
            .children(
                locks
                    .executor()
                    .iter()
                    .map(|lock| self.render_executor_lock(lock, cx)),
            )
            .when(!locks.local_pending().is_empty(), |content| {
                content.child(self.render_local_pending(locks.local_pending(), cx))
            })
            .when(!locks.chain_pending().is_empty(), |content| {
                content.child(self.render_chain_pending(locks.chain_pending(), cx))
            })
    }
}

fn has_lock(locks: &WalletNoteLocks, operation: ExecutorOperationId) -> bool {
    locks
        .executor()
        .iter()
        .any(|lock| lock.operation() == operation)
}

const fn kind_label(kind: ExecutorInputLockKind) -> &'static str {
    match kind {
        ExecutorInputLockKind::SwapSetup => "Swap setup",
        ExecutorInputLockKind::SwapOrder => "Swap order",
        ExecutorInputLockKind::Recovery => "Recovery",
        ExecutorInputLockKind::Operation => "Stealth-account operation",
    }
}

fn reason_label(reason: ExecutorInputLockReason) -> String {
    match reason {
        ExecutorInputLockReason::NeedsChainCheck => {
            "Needs a chain check since the wallet restarted".into()
        }
        ExecutorInputLockReason::SignedNotConfirmed => {
            "A signed transaction can still execute".into()
        }
        ExecutorInputLockReason::OrderOpen { valid_to } => {
            let valid_to = u64::from(valid_to);
            if valid_to > now_unix() {
                format!("Order open until {}", local_time_label(valid_to))
            } else {
                format!(
                    "Order expired at {}, waiting for the chain to confirm it",
                    local_time_label(valid_to)
                )
            }
        }
        ExecutorInputLockReason::ResolvedAwaitingSync => {
            "Nonce used, waiting for private sync".into()
        }
    }
}
