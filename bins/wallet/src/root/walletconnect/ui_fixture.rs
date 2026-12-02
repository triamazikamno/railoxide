//! The debug UI fixture's `walletconnect-request` modes, whose contract is in the module doc of
//! `private_swap/ui_fixture.rs`. Their dapp requests live in memory, with no session, route or
//! record, and nothing approves, quotes or answers them.

use std::sync::atomic::{AtomicBool, Ordering};

use alloy::primitives::{Address, Bytes, U256, address};
use alloy::sol;
use alloy::sol_types::SolCall as _;
use railgun_ui::known_tokens_for_chain;
use serde_json::json;
use wallet_ops::vault::{
    PublicAccountMetadata, PublicAccountScope, PublicAccountSource, PublicAccountStatus,
};
use wallet_ops::{EvmFeeModel, PublicActionGasFeeQuote, parse_walletconnect_session_request};

use super::{
    DappRequestAccount, DappRequestBinding, DappSessionIdentity, WalletConnectRequestUi, WalletRoot,
};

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
            .and_then(|account| fixture_request(account, method))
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
            request.key = format!("{KEY}:{copy}");
            request.session_identity =
                DappSessionIdentity::walletconnect(FLOOD_SESSION_UUID.to_owned());
            self.walletconnect
                .pending_requests
                .insert(request.key.clone(), request);
        }
    }
}

/// For `eth_sendTransaction`, an unlimited approval of Ethereum's WETH to `PERMIT2` from
/// `account`; for `eth_signTypedData_v4`, a Permit2 `PermitSingle` of WETH to `ROUTER`.
fn fixture_request(
    account: &PublicAccountMetadata,
    method: &str,
) -> Option<WalletConnectRequestUi> {
    let weth = known_tokens_for_chain(1)
        .find(|token| token.symbol == "WETH")?
        .token;
    let params = if method == "eth_signTypedData_v4" {
        json!([account.address, permit_single(weth)])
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
            peer_url: "https://app.uniswap.org".to_owned(),
        },
        session_identity: DappSessionIdentity {
            transport: TRANSPORT,
            id: KEY.to_owned(),
        },
        parsed,
        item,
        account_source: Some(account.source),
        request_control: None,
        rpc_reads: None,
        operation: None,
    })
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
