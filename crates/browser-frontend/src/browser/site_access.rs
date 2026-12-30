use std::collections::BTreeMap;

#[derive(PartialEq, Eq)]
pub(super) struct SitePermission {
    pub id: String,
    pub origin: String,
    pub account: String,
    pub different_wallet: bool,
    pub chain: u64,
}

#[derive(Clone, Copy, Default)]
pub(super) struct KnownSite<'a> {
    pub saved: bool,
    pub grant: Option<&'a SitePermission>,
}

// The desktop stores one grant per peer and origin as a URL with a trailing
// slash. Browser choices use URL.origin, including any non-default port.
pub(super) fn known_sites<'a>(
    saved: &'a [String],
    grants: &'a [SitePermission],
) -> BTreeMap<&'a str, KnownSite<'a>> {
    let mut sites = BTreeMap::<&str, KnownSite<'_>>::new();
    for origin in saved {
        sites.entry(origin).or_default().saved = true;
    }
    for grant in grants {
        sites
            .entry(grant.origin.trim_end_matches('/'))
            .or_default()
            .grant = Some(grant);
    }
    sites
}

pub(super) struct RelatedSites<'a> {
    pub domain: String,
    pub entries: Vec<(&'a str, KnownSite<'a>)>,
}

fn site_domain(origin: &str) -> Option<String> {
    let url = url::Url::parse(origin).ok()?;
    psl::domain_str(url.domain()?).map(str::to_owned)
}

// Presentation only. Keep the exact origin for every permission and action.
pub(super) fn take_related<'a>(
    current: &str,
    sites: &mut BTreeMap<&'a str, KnownSite<'a>>,
) -> Option<RelatedSites<'a>> {
    let domain = site_domain(current)?;
    let entries: Vec<_> = sites
        .extract_if(.., |origin, _| {
            site_domain(origin).as_ref() == Some(&domain)
        })
        .collect();
    (!entries.is_empty()).then_some(RelatedSites { domain, entries })
}

/// The worker's current top-level document. Its token changes even on a same-origin reload.
pub(super) struct SiteTab {
    pub origin: String,
    pub token: String,
    pub enabled: bool,
    pub loaded: bool,
    pub registered: bool,
    pub accounts: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum TabAction {
    Enable,
    Reload,
    Connect,
    None,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SiteIndicator {
    Disabled,
    MissingPermission,
    Reload,
    Enabled,
    Connected,
    OtherAccount,
}

impl SiteTab {
    pub(super) fn matches_context(&self, origin: &str, token: &str) -> bool {
        self.origin == origin.trim_end_matches('/') && self.token == token
    }

    const fn has_live_account(&self) -> bool {
        self.registered && !self.accounts.is_empty()
    }

    pub(super) fn indicator(
        &self,
        enabled_by_policy: bool,
        selected_address: Option<&str>,
        current: bool,
    ) -> SiteIndicator {
        if !self.enabled {
            return if enabled_by_policy {
                SiteIndicator::MissingPermission
            } else {
                SiteIndicator::Disabled
            };
        }
        if !self.loaded {
            return SiteIndicator::Reload;
        }
        if !current || !self.has_live_account() {
            return SiteIndicator::Enabled;
        }
        if let Some(address) = selected_address
            && self
                .accounts
                .iter()
                .any(|live| live.eq_ignore_ascii_case(address))
        {
            SiteIndicator::Connected
        } else {
            SiteIndicator::OtherAccount
        }
    }

    pub(super) const fn action(&self, granted: bool) -> TabAction {
        if !self.enabled {
            TabAction::Enable
        } else if !self.loaded {
            TabAction::Reload
        } else if self.registered && !granted {
            TabAction::Connect
        } else {
            TabAction::None
        }
    }
}
