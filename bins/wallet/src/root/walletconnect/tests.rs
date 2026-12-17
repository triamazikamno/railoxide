use super::{helpers::*, relay::*, render::*, requests::*, *};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use wallet_ops::WalletConnectNamespaceProposal;
use wallet_ops::hardware::{
    HardwareDerivationDescriptor, HardwareDeviceKind, HardwarePublicAccountDescriptor,
    HardwareViewAccessKey, HardwareWalletSyncIntent, parse_bip32_path,
};
use wallet_ops::vault::{
    KdfParams, PublicAccountScope, WalletConnectApprovedNamespace, WalletConnectSessionKeys,
    WalletSource,
};

mod fixtures;

mod attention;

mod relay_protocol;

mod relay_worker;

mod pairing;

mod proposal;

mod approval;

mod fee_simulation;

mod request_progress;

mod request_expiry;

mod session_lifecycle;

mod display;

mod site_warnings;

/// A pending request with a current account but no session or response route, so the
/// authorization dialog can complete without signing or publishing anything.
pub(in crate::root) fn test_spend_request(root: &mut WalletRoot) -> SpendAuthorizationIntent {
    let account = &root.public_accounts[0];
    let mut request = fixtures::test_walletconnect_request("spend-test", None);
    request.item.account = Some(account.address);
    request.account_source = Some(account.source);
    let binding = request.binding.account.as_mut().unwrap();
    binding
        .public_account_uuid
        .clone_from(&account.public_account_uuid);
    binding.public_account_scope.clone_from(&account.scope);
    binding.owning_private_wallet_uuid = root.selected_wallet_id.as_deref().map(str::to_owned);
    let intent = SpendAuthorizationIntent::WalletConnectRequest {
        request_key: request.key.clone(),
        review_token: request.review_token,
        reviewed_fee: None,
    };
    root.walletconnect
        .pending_requests
        .insert(request.key.clone(), request);
    intent
}
