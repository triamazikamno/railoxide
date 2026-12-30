#![cfg(not(target_family = "wasm"))]

#[path = "../src/browser/site_access.rs"]
mod site_access;

use site_access::{SiteIndicator, SiteTab, TabAction};

#[test]
fn existing_grants_survive_hidden_and_reloading_documents_without_implying_live_access() {
    let mut tab = SiteTab {
        origin: "https://app.example".into(),
        token: "before".into(),
        enabled: false,
        loaded: false,
        registered: false,
        accounts: Vec::new(),
    };
    let selected = Some("0xab");
    assert_eq!(
        tab.indicator(false, selected, true),
        SiteIndicator::Disabled
    );
    assert_eq!(
        tab.indicator(true, selected, true),
        SiteIndicator::MissingPermission
    );
    assert_eq!(tab.action(true), TabAction::Enable);
    assert_eq!(tab.action(false), TabAction::Enable);
    tab.enabled = true;
    assert_eq!(tab.indicator(true, selected, true), SiteIndicator::Reload);
    assert_eq!(tab.action(true), TabAction::Reload);
    assert_eq!(tab.action(false), TabAction::Reload);
    tab.token = "after".into();
    assert!(!tab.matches_context("https://app.example/", "before"));
    assert!(tab.matches_context("https://app.example/", "after"));
    tab.loaded = true;
    assert_eq!(tab.action(false), TabAction::None);
    tab.registered = true;
    assert_eq!(tab.action(false), TabAction::Connect);
    assert_eq!(tab.action(true), TabAction::None);
    assert_eq!(tab.indicator(true, selected, true), SiteIndicator::Enabled);
    tab.accounts.push("0xAb".into());
    assert_eq!(
        tab.indicator(true, selected, true),
        SiteIndicator::Connected
    );
    assert_eq!(
        tab.indicator(true, Some("0xcd"), true),
        SiteIndicator::OtherAccount
    );
    assert_eq!(tab.indicator(true, None, true), SiteIndicator::OtherAccount);
    // A lock or a tab-token mismatch must hide even a previously live account.
    assert_eq!(tab.indicator(true, selected, false), SiteIndicator::Enabled);
    tab.registered = false;
    assert_eq!(tab.indicator(true, selected, true), SiteIndicator::Enabled);
    tab.enabled = false;
    assert_eq!(tab.indicator(false, None, false), SiteIndicator::Disabled);
}

#[test]
fn known_sites_join_browser_choices_and_grants_by_exact_origin() {
    use site_access::{SitePermission, known_sites};

    let saved = vec!["https://app.example".into(), "https://other.example".into()];
    let grants =
        ["https://app.example/", "https://app.example:8443/"].map(|origin| SitePermission {
            origin: origin.into(),
            id: "grant".into(),
            account: "account".into(),
            different_wallet: false,
            chain: 1,
        });
    let sites = known_sites(&saved, &grants);
    assert_eq!(sites.len(), 3);
    let joined = sites["https://app.example"];
    assert!(joined.saved);
    assert!(joined.grant == Some(&grants[0]));
    assert!(!sites["https://app.example:8443"].saved);
    assert!(sites["https://other.example"].grant.is_none());

    // Locking hides origins known only through the wallet.
    let locked = known_sites(&saved, &[]);
    assert!(!locked.contains_key("https://app.example:8443"));
    assert!(locked["https://app.example"].grant.is_none());
}

#[test]
fn related_origins_keep_separate_permissions_and_respect_public_and_private_suffixes() {
    use site_access::{SitePermission, known_sites, take_related};

    let saved = [
        "https://example.co.uk",
        "https://otherexample.co.uk",
        "https://alice.github.io",
        "https://bob.github.io",
    ]
    .map(String::from);
    let grants = [SitePermission {
        origin: "https://auth.example.co.uk:8443/".into(),
        id: "grant".into(),
        account: "account".into(),
        different_wallet: false,
        chain: 1,
    }];
    let mut sites = known_sites(&saved, &grants);
    let related = take_related("https://www.example.co.uk", &mut sites).unwrap();
    assert_eq!(related.domain, "example.co.uk");
    let [(auth, approval), (apex, choice)] = related.entries.as_slice() else {
        panic!("expected exactly the login and apex origins");
    };
    assert_eq!(*auth, "https://auth.example.co.uk:8443");
    assert!(!approval.saved && approval.grant == Some(&grants[0]));
    assert_eq!(*apex, "https://example.co.uk");
    assert!(choice.saved && choice.grant.is_none());
    assert_eq!(sites.len(), 3);
    let related = take_related("https://www.alice.github.io", &mut sites).unwrap();
    assert_eq!(related.entries.len(), 1);
    assert!(sites.contains_key("https://bob.github.io"));
    assert!(sites.contains_key("https://otherexample.co.uk"));
}
