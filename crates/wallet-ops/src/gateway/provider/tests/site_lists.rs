use super::*;
use sync_service::{PhishingHostsSnapshot, SiteListProvider};

#[test]
fn pending_connect_prompts_gain_list_names_when_lists_load_and_never_the_lists() {
    let (path, mut provider, view) = fixture();
    let peer = PeerId::from_bytes([5; 16]);
    let now = Instant::now();
    provider.update_wallet(GatewayWalletState::default(), 2);
    for (document, url) in [
        ("listed", "https://app.listed.invalid/path"),
        ("unlisted", "https://unlisted.invalid/"),
    ] {
        provider
            .register(1, peer, document.to_owned(), url)
            .unwrap();
    }
    messages(&mut provider);
    for document in ["listed", "unlisted"] {
        request(
            &mut provider,
            1,
            document,
            document,
            "eth_requestAccounts",
            now,
        );
    }
    // Stored lists load after the unlock, while both prompts are pending.
    provider.update_wallet(state(&view), 3);
    messages(&mut provider);
    let mut loaded = state(&view);
    loaded.site_lists = Some(Arc::new(crate::HeldSiteLists::new([(
        SiteListProvider {
            id: "provider-id-sentinel".to_owned(),
            name: "MetaMask".to_owned(),
        },
        PhishingHostsSnapshot {
            encoding_version: 1,
            blocked: vec![
                "listed.invalid".to_owned(),
                "blocked-entry-sentinel.invalid".to_owned(),
            ],
            allowed: vec!["allowed-entry-sentinel.invalid".to_owned()],
        },
    )])));
    provider.update_wallet(loaded, 3);

    let sent = messages(&mut provider);
    let prompts = &snapshot(&sent)["pending_connects"];
    assert_eq!(prompts[0]["url"], "https://app.listed.invalid/");
    assert_eq!(prompts[0]["phishing_lists"], json!(["MetaMask"]));
    assert_eq!(prompts[1]["url"], "https://unlisted.invalid/");
    assert!(prompts[1].get("phishing_lists").is_none());
    assert!(!serde_json::to_string(&sent).unwrap().contains("sentinel"));
    drop(provider);
    drop(view);
    std::fs::remove_dir_all(path).unwrap();
}
