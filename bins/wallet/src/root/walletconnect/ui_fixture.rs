//! The debug UI fixture's `walletconnect-request` and `walletconnect-listed:` modes, whose
//! contract is in the module doc of `private_swap/ui_fixture.rs`. Their dapp requests and
//! proposal live in memory, with no session, pairing, route or record, and nothing approves,
//! quotes or answers them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use alloy::primitives::{Address, Bytes, U256, address};
use alloy::sol;
use alloy::sol_types::SolCall as _;
use gpui::Context;
use railgun_ui::known_tokens_for_chain;
use serde_json::json;
use wallet_ops::dapp_request::PendingTransactionDescription;
use wallet_ops::vault::{
    PublicAccountMetadata, PublicAccountScope, PublicAccountSource, PublicAccountStatus,
    WalletConnectPeerMetadata,
};
use wallet_ops::{
    EvmFeeModel, HeldSiteLists, PhishingHostsSnapshot, PublicActionGasFeeQuote, SiteListProvider,
    WalletConnectNamespaceProposal, WalletConnectPairingUri, WalletConnectSessionProposal,
    parse_walletconnect_session_request,
};

use super::{
    DappRequestAccount, DappRequestBinding, DappSessionIdentity, WalletConnectProposalUi,
    WalletConnectRequestUi, WalletRoot,
};
use crate::root::private_swap::{UiFixtureListedSite, ui_fixture_walletconnect_listed_site};

sol! {
    interface FixtureErc20 {
        function approve(address spender, uint256 amount) external;
    }
}

const KEY: &str = "fixture:walletconnect-request";
const TRANSPORT: &str = "fixture";
/// The `walletconnect-flood` copies' session, which has no record.
const FLOOD_SESSION_UUID: &str = "00000000-0000-4000-8000-000000000000";
/// Uniswap's Permit2, which the canned transaction lets spend WETH without limit.
const PERMIT2: Address = address!("0x000000000022D473030F116dDEE9F6B43aC78BA3");
/// Uniswap's Universal Router, the spender of the canned typed data.
const ROUTER: Address = address!("0x66a9893cC07D91D95644AEDD05D03f95e1dBA8Af");
/// The site a `walletconnect-listed:` mode's stand-in `MetaMask` list names.
const LISTED_HOST: &str = "uniswap-claim.example";
/// The pairing topic of the `walletconnect-listed:proposal` proposal. Relay topics are hex, so
/// no real proposal has it.
const PROPOSAL_TOPIC: &str = "fixture:walletconnect-proposal";
/// The recipient of the `walletconnect-listed:send` send.
const RECIPIENT: Address = address!("0x1111111111111111111111111111111111111111");

/// The canned request's fee: a base fee of 1 gwei and a tip of 0.1 gwei.
pub(super) const FEE_QUOTE: PublicActionGasFeeQuote = PublicActionGasFeeQuote {
    observed_fee_model: Some(EvmFeeModel::Eip1559),
    rpc_gas_price: 1_100_000_000,
    current_base_fee_per_gas: Some(1_000_000_000),
    suggested_max_fee_per_gas: 1_300_000_000,
    suggested_max_priority_fee_per_gas: 100_000_000,
};

/// Whether `request` is one of the fixture's canned ones. A relay request's key starts with its
/// hex topic and a gateway one's with `gateway:`, so none starts with `KEY`.
pub(super) fn is_fixture_request(request: &WalletConnectRequestUi) -> bool {
    request.key.starts_with(KEY)
}

impl WalletRoot {
    /// In a `walletconnect-request` mode, stage the canned requests the first time the
    /// unlocked wallet renders, so the request dialog opens on them.
    pub(in crate::root) fn stage_ui_fixture_walletconnect_request(&mut self) {
        static STAGED: AtomicBool = AtomicBool::new(false);
        let listed = ui_fixture_walletconnect_listed_site();
        if listed == Some(UiFixtureListedSite::Proposal) {
            if !STAGED.swap(true, Ordering::Relaxed) {
                self.walletconnect.pending_proposal = Some(fixture_proposal());
            }
            return;
        }
        let Some((method, copies)) = crate::root::private_swap::ui_fixture_walletconnect_request()
            .filter(|_| !STAGED.swap(true, Ordering::Relaxed))
        else {
            return;
        };
        let Some(request) = self
            .public_accounts
            .iter()
            .find(|account| {
                account.source != PublicAccountSource::HardwareDerived
                    && account.status == PublicAccountStatus::Active
                    && account.is_available_on_chain(1)
            })
            .and_then(|account| fixture_request(account, method, listed))
        else {
            tracing::warn!(
                "the debug UI fixture couldn't stage its dapp request, which needs an active \
                 software Public account on Ethereum"
            );
            return;
        };
        if copies == 1 {
            self.walletconnect
                .pending_requests
                .insert(KEY.to_owned(), request);
            return;
        }
        for copy in 1..=copies {
            let mut request = request.clone();
            request.description = PendingTransactionDescription::default();
            request.key = format!("{KEY}:{copy}");
            request.session_identity =
                DappSessionIdentity::walletconnect(FLOOD_SESSION_UUID.to_owned());
            self.walletconnect
                .pending_requests
                .insert(request.key.clone(), request);
        }
    }

    /// Refuses to answer the `walletconnect-listed:proposal` proposal, which no dapp made.
    /// Whether `proposal` is that one.
    pub(super) fn refuse_ui_fixture_proposal(
        &mut self,
        proposal: &WalletConnectProposalUi,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if proposal.pairing.topic != PROPOSAL_TOPIC {
            return false;
        }
        self.walletconnect.error = Some(Arc::from(
            "The debug UI fixture's proposal can't be answered.",
        ));
        cx.notify();
        true
    }
}

/// In a `walletconnect-listed:` mode, held lists in which a stand-in `MetaMask` list names
/// `LISTED_HOST`. `None` in every other mode.
pub(in crate::root) fn site_lists() -> Option<Arc<HeldSiteLists>> {
    ui_fixture_walletconnect_listed_site()?;
    Some(Arc::new(HeldSiteLists::new([(
        SiteListProvider {
            id: "metamask-eth-phishing-detect".to_owned(),
            name: "MetaMask".to_owned(),
        },
        PhishingHostsSnapshot {
            encoding_version: 1,
            blocked: vec![LISTED_HOST.to_owned()],
            allowed: Vec::new(),
        },
    )])))
}

/// For `eth_sendTransaction`, an unlimited approval of Ethereum's WETH to `PERMIT2` from
/// `account`, or in `walletconnect-listed:send` a send of 0.01 ETH to `RECIPIENT`; for
/// `eth_signTypedData_v4`, a Permit2 `PermitSingle` of WETH to `ROUTER`. A
/// `walletconnect-listed:` request comes from `LISTED_HOST`.
fn fixture_request(
    account: &PublicAccountMetadata,
    method: &str,
    listed: Option<UiFixtureListedSite>,
) -> Option<WalletConnectRequestUi> {
    let weth = known_tokens_for_chain(1)
        .find(|token| token.symbol == "WETH")?
        .token;
    let params = if method == "eth_signTypedData_v4" {
        json!([account.address, permit_single(weth)])
    } else if listed == Some(UiFixtureListedSite::Send) {
        let value = U256::from(10_000_000_000_000_000_u64);
        json!([{ "from": account.address, "to": RECIPIENT, "value": value }])
    } else {
        let data = Bytes::from(
            FixtureErc20::approveCall {
                spender: PERMIT2,
                amount: U256::MAX,
            }
            .abi_encode(),
        );
        json!([{ "from": account.address, "to": weth, "data": data }])
    };
    let parsed = parse_walletconnect_session_request(1, method, &params).ok()?;
    let item = parsed.desktop_approval(
        1,
        TRANSPORT,
        "Uniswap",
        "eip155:1",
        Some(account.address),
        None,
    );
    let owning_private_wallet_uuid = match &account.scope {
        PublicAccountScope::PrivateWallet { wallet_uuid } => Some(wallet_uuid.clone()),
        PublicAccountScope::Global => None,
    };
    Some(WalletConnectRequestUi {
        key: KEY.to_owned(),
        review_token: 1,
        binding: DappRequestBinding {
            account: Some(DappRequestAccount {
                public_account_uuid: account.public_account_uuid.clone(),
                public_account_scope: account.scope.clone(),
                owning_private_wallet_uuid,
            }),
            peer_name: "Uniswap".to_owned(),
            peer_url: if listed.is_some() {
                format!("https://{LISTED_HOST}")
            } else {
                "https://app.uniswap.org".to_owned()
            },
        },
        session_identity: DappSessionIdentity {
            transport: TRANSPORT,
            id: KEY.to_owned(),
        },
        parsed,
        description: PendingTransactionDescription::default(),
        item,
        account_source: Some(account.source),
        request_control: None,
        rpc_reads: None,
        operation: None,
    })
}

/// The `walletconnect-listed:proposal` proposal: Uniswap at `LISTED_HOST` asks for an Ethereum
/// session, and never expires.
fn fixture_proposal() -> WalletConnectProposalUi {
    let ethereum = WalletConnectNamespaceProposal {
        chains: vec!["eip155:1".to_owned()],
        methods: vec!["eth_sendTransaction".to_owned(), "personal_sign".to_owned()],
        events: vec!["accountsChanged".to_owned(), "chainChanged".to_owned()],
    };
    WalletConnectProposalUi {
        pairing: WalletConnectPairingUri {
            topic: PROPOSAL_TOPIC.to_owned(),
            version: 2,
            sym_key: [0; 32],
            relay_protocol: "irn".to_owned(),
            methods: BTreeSet::new(),
            expiry_timestamp: None,
        },
        proposal: WalletConnectSessionProposal {
            id: 1,
            pairing_topic: PROPOSAL_TOPIC.to_owned(),
            proposer_public_key: "00".repeat(32),
            relay_protocol: "irn".to_owned(),
            peer_metadata: WalletConnectPeerMetadata {
                name: "Uniswap".to_owned(),
                description: "Swap and claim tokens".to_owned(),
                url: format!("https://{LISTED_HOST}"),
                icons: Vec::new(),
            },
            required_namespaces: BTreeMap::from([("eip155".to_owned(), ethereum)]),
            optional_namespaces: BTreeMap::new(),
            expiry_timestamp: u64::MAX,
        },
    }
}

/// A Permit2 `PermitSingle` letting `ROUTER` spend up to the maximum `token`.
fn permit_single(token: Address) -> serde_json::Value {
    json!({
        "types": {
            "EIP712Domain": [
                { "name": "name", "type": "string" },
                { "name": "chainId", "type": "uint256" },
                { "name": "verifyingContract", "type": "address" },
            ],
            "PermitSingle": [
                { "name": "details", "type": "PermitDetails" },
                { "name": "spender", "type": "address" },
                { "name": "sigDeadline", "type": "uint256" },
            ],
            "PermitDetails": [
                { "name": "token", "type": "address" },
                { "name": "amount", "type": "uint160" },
                { "name": "expiration", "type": "uint48" },
                { "name": "nonce", "type": "uint48" },
            ],
        },
        "primaryType": "PermitSingle",
        "domain": { "name": "Permit2", "chainId": 1, "verifyingContract": PERMIT2 },
        "message": {
            "details": {
                "token": token,
                "amount": "1461501637330902918203684832716283019655932542975",
                "expiration": "1798761600",
                "nonce": "0",
            },
            "spender": ROUTER,
            "sigDeadline": "1798761600",
        },
    })
}
