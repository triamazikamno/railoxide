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
use crate::root::private_swap::{
    WalletConnectFixture as Fixture, ui_fixture_walletconnect_request,
};

sol! {
    interface FixtureErc20 {
        function approve(address spender, uint256 amount) external;
    }
    function setLimits(address adapter, uint256 assets, uint256 share);
    struct Entry { address to; uint256 value; bytes data; }
    function batchExecute(Entry[] calls);
}

const KEY: &str = "fixture:walletconnect-request";
const TRANSPORT: &str = "fixture";
/// The `walletconnect-flood` copies' session, which has no record.
const FLOOD_SESSION_UUID: &str = "00000000-0000-4000-8000-000000000000";
/// Uniswap's Permit2, the spender of the canned WETH approvals.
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
    is_fixture_key(&request.key)
}

pub(in crate::root) fn is_fixture_key(key: &str) -> bool {
    key.starts_with(KEY)
}

/// Only the review fixtures may preview spend authorization.
pub(super) fn stops_before_authorization(request: &WalletConnectRequestUi) -> bool {
    is_fixture_request(request)
        && !matches!(
            ui_fixture_walletconnect_request(),
            Some(
                Fixture::Finite
                    | Fixture::EffectivelyUnlimited
                    | Fixture::Complete
                    | Fixture::Undecoded
                    | Fixture::ListedPartial
                    | Fixture::Cow
                    | Fixture::Permit
                    | Fixture::Miss
                    | Fixture::ListedBatch
                    | Fixture::ListedSafe
            )
        )
}

impl WalletRoot {
    /// In a `walletconnect-request` mode, stage the canned requests the first time the
    /// unlocked wallet renders, so the request dialog opens on them.
    pub(in crate::root) fn stage_ui_fixture_walletconnect_request(&mut self) {
        static STAGED: AtomicBool = AtomicBool::new(false);
        let Some(fixture) =
            ui_fixture_walletconnect_request().filter(|_| !STAGED.swap(true, Ordering::Relaxed))
        else {
            return;
        };
        if fixture == Fixture::ListedProposal {
            self.walletconnect.pending_proposal = Some(fixture_proposal());
            return;
        }
        let Some(request) = self
            .public_accounts
            .iter()
            .find(|account| {
                account.source != PublicAccountSource::HardwareDerived
                    && account.status == PublicAccountStatus::Active
                    && account.is_available_on_chain(1)
            })
            .and_then(|account| fixture_request(account, fixture))
        else {
            tracing::warn!(
                "the debug UI fixture couldn't stage its dapp request, which needs an active \
                 software Public account on Ethereum"
            );
            return;
        };
        if fixture != Fixture::Flood {
            self.walletconnect
                .pending_requests
                .insert(KEY.to_owned(), request);
            return;
        }
        for copy in 1..=3 {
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
    ui_fixture_walletconnect_request().filter(|fixture| fixture.listed())?;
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

pub(super) fn fixture_params(fixture: Fixture, from: Address, weth: Address) -> serde_json::Value {
    let value = U256::from(10_000_000_000_000_000_u64);
    let approval = |amount| {
        Bytes::from(
            FixtureErc20::approveCall {
                spender: PERMIT2,
                amount,
            }
            .abi_encode(),
        )
    };
    let approve_weth = |amount| json!([{ "from": from, "to": weth, "data": approval(amount) }]);
    let opaque = Bytes::from_static(&[0xde, 0xad, 0xbe, 0xef, 0x12, 0x34, 0x56, 0x78]);
    match fixture {
        Fixture::TypedData => json!([from, permit_single(weth)]),
        Fixture::Cow => json!([from, cow_order()]),
        Fixture::Permit => json!([from, token_permit(from)]),
        Fixture::ListedBatch => json!([from, permit_batch(weth)]),
        Fixture::ListedSend => json!([{ "from": from, "to": RECIPIENT, "value": value }]),
        Fixture::Complete => {
            let vault = address!("073db5f29d670e66bde5c520c12d4f4faeaac39d");
            let data = Bytes::from(
                setLimitsCall {
                    adapter: RECIPIENT,
                    assets: U256::from(1_250_500_000_u64),
                    share: U256::from(125_000_000_000_000_000_u64),
                }
                .abi_encode(),
            );
            json!([{ "from": from, "to": vault, "data": data }])
        }
        Fixture::ListedPartial | Fixture::ListedSafe | Fixture::Miss => {
            let safe = address!("2cc8475177918e8C4d840150b68815A4b6f0f5f3");
            let data = Bytes::from(
                batchExecuteCall {
                    calls: vec![
                        Entry {
                            to: weth,
                            value: U256::ZERO,
                            data: approval(U256::MAX),
                        },
                        Entry {
                            to: RECIPIENT,
                            value,
                            data: opaque,
                        },
                    ],
                }
                .abi_encode(),
            );
            if fixture == Fixture::ListedPartial {
                json!([{ "from": from, "to": safe, "value": value, "data": data }])
            } else {
                json!([from, safe_transaction(fixture, safe, value, &data)])
            }
        }
        Fixture::Undecoded => json!([{ "from": from, "to": RECIPIENT, "data": opaque }]),
        Fixture::Finite => approve_weth(U256::from(1_000_000_000_000_000_000_u64)),
        Fixture::EffectivelyUnlimited => approve_weth(U256::MAX - U256::ONE),
        Fixture::Approval | Fixture::ListedApproval | Fixture::Flood => approve_weth(U256::MAX),
        Fixture::ListedProposal => unreachable!("proposals have no request"),
    }
}

pub(super) fn fixture_request(
    account: &PublicAccountMetadata,
    fixture: Fixture,
) -> Option<WalletConnectRequestUi> {
    let weth = known_tokens_for_chain(1)
        .find(|token| token.symbol == "WETH")?
        .token;
    let params = fixture_params(fixture, account.address, weth);
    request_from_params(account, fixture, &params)
}

pub(super) fn request_from_params(
    account: &PublicAccountMetadata,
    fixture: Fixture,
    params: &serde_json::Value,
) -> Option<WalletConnectRequestUi> {
    // The canned params are either [signer, typed data] or [transaction].
    let method = if params.get(1).is_some() {
        "eth_signTypedData_v4"
    } else {
        "eth_sendTransaction"
    };
    let parsed = parse_walletconnect_session_request(1, method, params).ok()?;
    let item = parsed.desktop_approval(
        1,
        TRANSPORT,
        "Uniswap",
        "eip155:1",
        Some(account.address),
        (fixture == Fixture::Cow).then(|| super::helpers::current_unix_seconds() + 300),
    );
    let owning_private_wallet_uuid = match &account.scope {
        PublicAccountScope::PrivateWallet { wallet_uuid } => Some(wallet_uuid.clone()),
        PublicAccountScope::Global => None,
    };
    Some(WalletConnectRequestUi {
        key: KEY.to_owned(),
        review_token: 1,
        admission_error: None,
        binding: DappRequestBinding {
            account: Some(DappRequestAccount {
                public_account_uuid: account.public_account_uuid.clone(),
                public_account_scope: account.scope.clone(),
                owning_private_wallet_uuid,
            }),
            peer_name: "Uniswap".to_owned(),
            peer_url: if fixture.listed() {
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

fn cow_order() -> serde_json::Value {
    let mut suite: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/erc7730/local/eip712-CoW.tests.json"
    )))
    .expect("local CoW vectors");
    suite["tests"][0]["data"].take()
}

fn permit_batch(token: Address) -> serde_json::Value {
    let mut batch = permit_single(token);
    let mut fields = batch["types"]
        .as_object_mut()
        .unwrap()
        .remove("PermitSingle")
        .unwrap();
    fields[0]["type"] = json!("PermitDetails[]");
    batch["types"]["PermitBatch"] = fields;
    batch["primaryType"] = json!("PermitBatch");
    let maximum = batch["message"]["details"].take();
    batch["message"]["details"] = json!([maximum, {
        "token": RECIPIENT,
        "amount": "1250500000",
        "expiration": "1801440000",
        "nonce": "1",
    }]);
    batch
}

fn token_permit(owner: Address) -> serde_json::Value {
    json!({
        "types": {
            "Permit": [
                {"name": "owner", "type": "address"},
                {"name": "spender", "type": "address"},
                {"name": "value", "type": "uint256"},
                {"name": "nonce", "type": "uint256"},
                {"name": "deadline", "type": "uint256"}
            ]
        },
        "primaryType": "Permit",
        "domain": {"name": "USD Coin", "version": "2", "chainId": 1,
                   "verifyingContract": "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"},
        "message": {"owner": owner, "spender": ROUTER, "value": "1250500000",
                    "deadline": "1798761600", "nonce": "0"}
    })
}

fn safe_transaction(fixture: Fixture, to: Address, value: U256, data: &Bytes) -> serde_json::Value {
    let verifier = if fixture == Fixture::Miss {
        RECIPIENT
    } else {
        address!("41675C099F32341bf84BFc5382aF534df5C7461a")
    };
    json!({
        "types": {
            "SafeTx": [
                {"name": "to", "type": "address"},
                {"name": "value", "type": "uint256"},
                {"name": "data", "type": "bytes"},
                {"name": "operation", "type": "uint8"},
                {"name": "safeTxGas", "type": "uint256"},
                {"name": "baseGas", "type": "uint256"},
                {"name": "gasPrice", "type": "uint256"},
                {"name": "gasToken", "type": "address"},
                {"name": "refundReceiver", "type": "address"},
                {"name": "nonce", "type": "uint256"}
            ]
        },
        "primaryType": "SafeTx",
        "domain": {"chainId": 1, "verifyingContract": verifier},
        "message": {"to": to, "value": value, "data": data, "operation": 0, "safeTxGas": "0",
                    "baseGas": "0", "gasPrice": "0", "gasToken": Address::ZERO,
                    "refundReceiver": Address::ZERO, "nonce": "42"}
    })
}
