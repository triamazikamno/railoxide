use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use super::auto_lock::AutoLockTimestamp;
use gpui::{AppContext, Context, Entity, ParentElement, SharedString, Styled, Window, div, px};
use gpui_component::{
    scroll::ScrollableElement as _,
    select::{SearchableVec, SelectItem, SelectState},
};
use ui::dialog::WalletDialogExt as _;
use wallet_ops::DesktopPrivateSpendAuthorization;
#[cfg(not(feature = "hardware"))]
use wallet_ops::vault::PublicAccountSource;
use wallet_ops::vault::{SoftwareSeedSessionBinding, WalletSoftwareContextKind};
use zeroize::Zeroizing;

use super::{WalletRoot, dialog_max_height, secondary_dialog_content_width};

mod authorization_state;
mod authorized_spend;
mod dialog;
#[cfg(all(debug_assertions, feature = "hardware"))]
pub(super) mod fixture;
mod hardware;
mod intent;
mod private_terms;
mod public_terms;
mod rejected_spend;
mod request_flow;
mod review_dialogs;
mod summary;
mod summary_view;
mod swaps;

use authorized_spend::AuthorizedSpend;
use dialog::SpendAuthorizationDialogContent;
#[cfg(feature = "hardware")]
pub(super) use hardware::{HardwareSpendAuthorizationError, hardware_synthetic_entropy};
#[cfg(test)]
pub(super) use intent::private_fee_review_change;
pub(super) use intent::{PrivateFeeReview, SpendAuthorizationIntent, automatic_private_fee_bounds};
use request_flow::{ReviewStart, ReviewTerms, VaultRole};
pub(super) use summary::{
    SpendAuthorizationCard, SpendAuthorizationHint, SpendAuthorizationLabel,
    SpendAuthorizationSteps, SpendAuthorizationSummary, SpendAuthorizationSummaryRow,
    spend_authorization_can_use_cached_password,
};
use summary_view::spend_authorization_title;
pub(super) use summary_view::{
    render_spend_authorization_steps, spend_authorization_recipient_display,
};

const SPEND_AUTHORIZATION_DIALOG_WIDTH: gpui::Pixels = px(560.0);
const SPEND_AUTHORIZATION_ROW_GROUP_TOGGLE: &str = "wallet-spend-auth-row-group-toggle";
const SPEND_AUTHORIZATION_DETAILS_TOGGLE: &str = "wallet-spend-auth-details-toggle";
/// A review dialog's title, footer, padding and gaps, with room for the network chip to wrap
/// under the title, plus a few pixels so the dialog clears the status bar.
const SPEND_AUTHORIZATION_DIALOG_CHROME_HEIGHT: gpui::Pixels = px(150.0);

fn spend_authorization_dialog_width(window: &Window) -> gpui::Pixels {
    (window.viewport_size().width * 0.92).min(SPEND_AUTHORIZATION_DIALOG_WIDTH)
}

fn spend_review_height(window: &Window) -> gpui::Pixels {
    dialog_max_height(window) - SPEND_AUTHORIZATION_DIALOG_CHROME_HEIGHT
}

// Pin the password only at the full dialog width. In narrower windows the
// lifetime row, notice and validation can wrap and crowd out the entire review.
fn compact_spend_review(window: &Window) -> bool {
    spend_authorization_dialog_width(window) < SPEND_AUTHORIZATION_DIALOG_WIDTH
        || spend_review_height(window) < px(280.)
}

/// A review dialog's content, scrolling within a height that keeps the dialog inside
/// `dialog_max_height`, clear of the status bar drawn above dialogs. The dialog itself stops
/// only at the window's edges, whatever `max_h` it is given. The scroll area spans the body, so
/// its scrollbar sits beside the content rather than over it.
fn spend_authorization_dialog_body(
    content: impl gpui::IntoElement,
    content_width: gpui::Pixels,
    window: &Window,
) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .max_h(spend_review_height(window))
        .child(
            div()
                .w_full()
                .overflow_y_scrollbar()
                .child(div().w(content_width).max_w_full().child(content)),
        )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SpendAuthorizationLifetime {
    Once,
    FiveMinutes,
    FifteenMinutes,
    UntilVaultLock,
}

type SpendAuthorizationLifetimeSelect = SelectState<SearchableVec<SpendAuthorizationLifetime>>;

impl SelectItem for SpendAuthorizationLifetime {
    type Value = Self;

    fn title(&self) -> SharedString {
        SharedString::from(self.label())
    }

    fn value(&self) -> &Self::Value {
        self
    }
}

impl SpendAuthorizationLifetime {
    const ALL: [Self; 4] = [
        Self::Once,
        Self::FiveMinutes,
        Self::FifteenMinutes,
        Self::UntilVaultLock,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Once => "Just this spend",
            Self::FiveMinutes => "5 minutes",
            Self::FifteenMinutes => "15 minutes",
            Self::UntilVaultLock => "Until vault locks/app closes",
        }
    }

    const fn duration(self) -> Option<Duration> {
        match self {
            Self::Once | Self::UntilVaultLock => None,
            Self::FiveMinutes => Some(Duration::from_mins(5)),
            Self::FifteenMinutes => Some(Duration::from_mins(15)),
        }
    }

    pub(super) const fn requires_reusable_authorization_warning(self) -> bool {
        !matches!(self, Self::Once)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SpendAuthorizationScope {
    base_profile_uuid: Arc<str>,
    wallet_uuid: Arc<str>,
    protected_seed_binding: Option<SoftwareSeedSessionBinding>,
}

impl SpendAuthorizationScope {
    fn new(
        base_profile_uuid: impl Into<Arc<str>>,
        wallet_uuid: impl Into<Arc<str>>,
        protected_seed_binding: Option<SoftwareSeedSessionBinding>,
    ) -> Self {
        Self {
            base_profile_uuid: base_profile_uuid.into(),
            wallet_uuid: wallet_uuid.into(),
            protected_seed_binding,
        }
    }
}

pub(super) struct SpendAuthorizationCache {
    password: Zeroizing<String>,
    scope: SpendAuthorizationScope,
    // Dual-clock so suspend time counts toward the lifetime.
    granted_at: AutoLockTimestamp,
    lifetime: Option<Duration>,
}

fn clear_protected_software_seed_session_state(
    protected_software_seed_session: &mut Option<
        Arc<wallet_ops::vault::ProtectedSoftwareSeedSession>,
    >,
    spend_authorization_cache: &mut Option<SpendAuthorizationCache>,
) -> bool {
    let cleared = protected_software_seed_session.take().is_some();
    spend_authorization_cache.take().is_some() || cleared
}

impl SpendAuthorizationCache {
    fn new(
        password: Zeroizing<String>,
        lifetime: SpendAuthorizationLifetime,
        scope: SpendAuthorizationScope,
        now: AutoLockTimestamp,
    ) -> Option<Self> {
        match lifetime {
            SpendAuthorizationLifetime::Once => None,
            SpendAuthorizationLifetime::UntilVaultLock
            | SpendAuthorizationLifetime::FiveMinutes
            | SpendAuthorizationLifetime::FifteenMinutes => Some(Self {
                password,
                scope,
                granted_at: now,
                lifetime: lifetime.duration(),
            }),
        }
    }

    fn is_valid_at(&self, scope: &SpendAuthorizationScope, now: AutoLockTimestamp) -> bool {
        self.scope == *scope && !self.is_expired_at(now)
    }

    fn is_expired_at(&self, now: AutoLockTimestamp) -> bool {
        self.lifetime
            .is_some_and(|lifetime| now.elapsed_since(self.granted_at) >= lifetime)
    }
}

pub(super) fn is_spend_authorization_failure_error(error: &str) -> bool {
    error.contains("authorize ") && error.ends_with("unlock failed")
}

#[cfg(test)]
pub(super) fn remembered_spend_authorization_valid_for_test(
    lifetime: SpendAuthorizationLifetime,
    elapsed: Duration,
) -> bool {
    let now = AutoLockTimestamp::now();
    let scope = SpendAuthorizationScope::new("base", "wallet", None);
    let Some(cache) = SpendAuthorizationCache::new(
        Zeroizing::new("password".to_string()),
        lifetime,
        scope.clone(),
        now,
    ) else {
        return false;
    };
    cache.is_valid_at(&scope, now + elapsed)
}

#[cfg(test)]
pub(in crate::root) mod tests;
