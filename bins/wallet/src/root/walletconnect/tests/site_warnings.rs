use super::fixtures::*;
use super::*;
use gpui::{Render, VisualTestContext};
use wallet_ops::{HeldSiteLists, PhishingHostsSnapshot, SiteListProvider};

/// The test request's site, which `test_walletconnect_request` takes from its session.
const SITE_HOST: &str = "app.aave.com";

/// The reviews of `requests` and the session approval of `proposal`, built with `site_lists` as
/// the dialogs build them with the held lists.
struct ReviewsHost {
    root: Entity<WalletRoot>,
    requests: Vec<WalletConnectRequestUi>,
    proposal: WalletConnectProposalUi,
    site_lists: HeldSiteLists,
}

impl Render for ReviewsHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let root = self.root.clone();
        let wallet = root.read(cx);
        div()
            .w(px(600.0))
            .flex()
            .flex_col()
            .children(self.requests.iter().map(|request| {
                wallet.render_walletconnect_request_with_site_lists(
                    &root,
                    request,
                    px(560.0),
                    &self.site_lists,
                )
            }))
            .child(wallet.render_walletconnect_proposal(&root, &self.proposal, &self.site_lists))
    }
}

fn listing_site(host: &str) -> HeldSiteLists {
    HeldSiteLists::new([(
        SiteListProvider {
            id: "metamask-eth-phishing-detect".to_owned(),
            name: "MetaMask".to_owned(),
        },
        PhishingHostsSnapshot {
            encoding_version: 1,
            blocked: vec![host.to_owned()],
            allowed: Vec::new(),
        },
    )])
}

fn proposal() -> WalletConnectProposalUi {
    let session = test_walletconnect_session("session-topic");
    WalletConnectProposalUi {
        pairing: WalletConnectPairingUri {
            topic: "pairing-topic".to_owned(),
            version: 2,
            sym_key: [0; 32],
            relay_protocol: "irn".to_owned(),
            methods: BTreeSet::new(),
            expiry_timestamp: None,
        },
        proposal: WalletConnectSessionProposal {
            id: 1,
            pairing_topic: "pairing-topic".to_owned(),
            proposer_public_key: "00".repeat(32),
            relay_protocol: "irn".to_owned(),
            peer_metadata: session.peer_metadata,
            required_namespaces: BTreeMap::new(),
            optional_namespaces: BTreeMap::new(),
            expiry_timestamp: current_unix_seconds() + 300,
        },
    }
}

/// A switch-chain, add-chain, watch-asset and account request from the test site.
fn policy_requests() -> Vec<WalletConnectRequestUi> {
    [
        WalletConnectParsedRequest::WalletSwitchEthereumChain { chain_id: 1 },
        WalletConnectParsedRequest::WalletAddEthereumChain {
            chain_id: 1,
            raw: json!({}),
            definition: None,
        },
        WalletConnectParsedRequest::WalletWatchAsset {
            address: alloy::primitives::Address::from([0x22; 20]),
            chain_id: Some(1),
            raw: json!({}),
        },
        WalletConnectParsedRequest::EthRequestAccounts,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, parsed)| {
        let mut request = test_walletconnect_request(&format!("session-topic:{index}"), None);
        request.item.method = parsed.method();
        request.parsed = parsed;
        request
    })
    .collect()
}

#[gpui::test]
fn listed_sites_policy_requests_and_session_approval_show_the_warning_first(
    cx: &mut gpui::TestAppContext,
) {
    let path = temp_db_root();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui::theme::apply_zenburn_component_theme(cx);
    });
    let requests = policy_requests();
    let keys: Vec<String> = requests.iter().map(|request| request.key.clone()).collect();
    let mut host = None;
    let (_window_root, cx) = cx.add_window_view(|window, cx| {
        let root = crate::root::tests::public_accounts::fixture_root(&path, &runtime, window, cx);
        let view = cx.new(|_| ReviewsHost {
            root,
            requests,
            proposal: proposal(),
            site_lists: listing_site(SITE_HOST),
        });
        host = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    let host = host.unwrap();
    cx.simulate_resize(gpui::size(px(700.0), px(6000.0)));
    // The first risk of each review, and of the session approval.
    let selectors: Vec<&'static str> = keys
        .iter()
        .map(|key| format!("walletconnect-request-risk-{key}-0").leak() as &str)
        .chain(["walletconnect-request-risk-session-proposal-0"])
        .collect();
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        selectors
            .iter()
            .copied()
            .filter(|selector| cx.debug_bounds(selector).is_some())
            .collect::<Vec<_>>()
    };

    assert_eq!(shown(cx), selectors, "a listed site warns on every review");
    for lists in [listing_site("unlisted.example"), HeldSiteLists::default()] {
        host.update(cx, |host, cx| {
            host.site_lists = lists;
            cx.notify();
        });
        assert_eq!(
            shown(cx),
            Vec::<&str>::new(),
            "an unlisted site, or no list, shows no warning"
        );
    }

    cx.update(|window, _| window.remove_window());
    drop(host);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}
