//! Ephemeral authority for a desktop-owned dapp request.
use crate::{RpcBrokerError, WalletConnectParsedRequest};
use alloy::{
    dyn_abi::{DynSolValue, TypedData},
    primitives::{Address, U256},
    sol_types::Eip712Domain,
};
use serde::Deserialize as _;
use serde_json::Value;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU8, Ordering},
};
use tokio::{sync::watch, time::Instant};

/// Most unresolved approvals a dapp transport, the browser gateway or the `WalletConnect` relay,
/// holds at once.
pub const MAX_APPROVALS: usize = 16;
/// Largest request params, as compact JSON bytes, a dapp transport holds for approval.
pub const MAX_APPROVAL_PARAMS_LEN: usize = 1024 * 1024;

/// One immutable envelope per pending desktop request. Clones used for
/// authorization and revalidation share both successful decodes and misses.
#[derive(Clone, Default)]
pub struct PendingTransactionDescription(Arc<PendingReview>);

#[derive(Default)]
struct PendingReview {
    classification: OnceLock<TypedDataClassification>,
    description: OnceLock<Option<erc7730::Description>>,
}

#[derive(Clone, Copy)]
pub enum TypedDataClassification {
    SignerPermit {
        token: Address,
        spender: Address,
        value: U256,
    },
    ForeignPermit {
        token: Address,
    },
    Other {
        verifying_contract: Option<Address>,
    },
}

impl TypedDataClassification {
    #[must_use]
    pub const fn verifying_contract(self) -> Option<Address> {
        match self {
            Self::SignerPermit { token, .. } | Self::ForeignPermit { token } => Some(token),
            Self::Other { verifying_contract } => verifying_contract,
        }
    }
}

impl PendingTransactionDescription {
    /// Queue summaries need the built-in action and contract, but neither a
    /// second copy of the message nor an ERC-7730 lookup.
    #[must_use]
    pub fn classify_typed_data(&self, value: &Value, signer: Address) -> TypedDataClassification {
        *self.0.classification.get_or_init(|| {
            if let Some(permit) = parse_token_permit(value, signer) {
                return permit;
            }
            TypedDataClassification::Other {
                verifying_contract: Eip712Domain::deserialize(&value["domain"])
                    .ok()
                    .and_then(|domain| domain.verifying_contract),
            }
        })
    }

    #[must_use]
    pub fn for_review(
        &self,
        request: &WalletConnectParsedRequest,
        chain_id: u64,
    ) -> Option<&erc7730::Description> {
        let description = &self.0.description;
        match request {
            WalletConnectParsedRequest::EthSendTransaction { transaction } => {
                description.get_or_init(|| transaction.community_description(chain_id))
            }
            WalletConnectParsedRequest::EthSignTypedData {
                account,
                typed_data,
                ..
            }
            | WalletConnectParsedRequest::EthSignTypedDataV4 {
                account,
                typed_data,
                ..
            } => {
                if !matches!(
                    self.classify_typed_data(typed_data, *account),
                    TypedDataClassification::Other { .. }
                ) {
                    return None;
                }
                description.get_or_init(|| {
                    let data = TypedData::deserialize(typed_data).ok()?;
                    erc7730::evaluate_typed(chain_id, *account, &data)?
                        .description
                        .ok()
                })
            }
            _ => return None,
        }
        .as_ref()
    }

    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn cached_for_test(&self) -> Option<&Option<erc7730::Description>> {
        self.0.description.get()
    }
}

/// The chain ID that a typed-data domain without `chainId` puts in `salt`, as Polygon's bridged
/// tokens do. An unrelated salt can fit too, so callers match the result against known chains.
#[must_use]
pub fn typed_data_salt_chain_id(value: &Value) -> Option<u64> {
    let domain = Eip712Domain::deserialize(&value["domain"]).ok()?;
    if domain.chain_id.is_some() {
        return None;
    }
    U256::from_be_bytes(domain.salt?.0).try_into().ok()
}

/// Reads an EIP-2612 or DAI-style permit from the values Alloy signs, so JSON the signer ignores
/// cannot hide it.
fn parse_token_permit(value: &Value, selected_account: Address) -> Option<TypedDataClassification> {
    if value["primaryType"] != "Permit" {
        return None;
    }
    let typed_data = TypedData::deserialize(value).ok()?;
    let encode_type = typed_data.encode_type().ok()?;
    let token = typed_data.domain.verifying_contract?;
    let message = typed_data.coerce().ok()?;
    let (_, _, fields) = message.as_custom_struct()?;
    let (owner, spender, value) = match (encode_type.as_str(), fields) {
        (
            "Permit(address owner,address spender,uint256 value,uint256 nonce,uint256 deadline)",
            [
                DynSolValue::Address(owner),
                DynSolValue::Address(spender),
                DynSolValue::Uint(value, 256),
                ..,
            ],
        ) => (*owner, *spender, *value),
        // DAI sets the allowance to `uint(-1)` when `allowed` is true and to zero otherwise.
        (
            "Permit(address holder,address spender,uint256 nonce,uint256 expiry,bool allowed)",
            [
                DynSolValue::Address(holder),
                DynSolValue::Address(spender),
                _,
                _,
                DynSolValue::Bool(allowed),
            ],
        ) => (
            *holder,
            *spender,
            if *allowed { U256::MAX } else { U256::ZERO },
        ),
        _ => return None,
    };
    Some(if owner == selected_account {
        TypedDataClassification::SignerPermit {
            token,
            spender,
            value,
        }
    } else {
        TypedDataClassification::ForeignPermit { token }
    })
}

#[derive(Clone)]
pub struct DappRequestControl(Arc<Control>);
struct Control {
    deadline: Instant,
    check: Box<dyn Fn() -> Result<(), RpcBrokerError> + Send + Sync>,
    invalidation: watch::Sender<Option<RpcBrokerError>>,
    state: AtomicU8,
}
impl DappRequestControl {
    pub fn new(
        deadline: Instant,
        check: impl Fn() -> Result<(), RpcBrokerError> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Control {
            deadline,
            check: Box::new(check),
            invalidation: watch::channel(None).0,
            state: AtomicU8::new(0),
        }))
    }
    pub fn ensure_current(&self) -> Result<(), RpcBrokerError> {
        if let Some(error) = self.0.invalidation.borrow().clone() {
            return Err(error);
        }
        if self.0.state.load(Ordering::Acquire) & 2 != 0 {
            return Err(RpcBrokerError::Timeout);
        }
        (self.0.check)()?;
        if Instant::now() >= self.0.deadline {
            return Err(RpcBrokerError::Timeout);
        }
        Ok(())
    }
    pub fn invalidate(&self, error: &RpcBrokerError) {
        self.0.state.fetch_or(2, Ordering::AcqRel);
        self.0.invalidation.send_if_modified(|current| {
            if current.is_some() {
                false
            } else {
                *current = Some(error.clone());
                true
            }
        });
    }
    pub fn before_broadcast(&self) -> Result<(), RpcBrokerError> {
        self.ensure_current()?;
        self.0
            .state
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                self.0
                    .invalidation
                    .borrow()
                    .clone()
                    .unwrap_or(RpcBrokerError::Timeout)
            })?;
        Ok(())
    }
    #[must_use]
    pub fn handed_off(&self) -> bool {
        self.0.state.load(Ordering::Acquire) & 1 != 0
    }
    pub async fn cancelled(&self) {
        let mut invalidation = self.0.invalidation.subscribe();
        loop {
            if self.ensure_current().is_err() {
                return;
            }
            tokio::select! {
                () = tokio::time::sleep_until(self.0.deadline) => return,
                result = invalidation.changed() => if result.is_err() { return; },
            }
        }
    }
}
impl std::fmt::Debug for DappRequestControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DappRequestControl { .. }")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidation_between_authority_check_and_handoff_prevents_commit() {
        let entered = Arc::new(std::sync::Barrier::new(2));
        let released = Arc::new(std::sync::Barrier::new(2));
        let control =
            DappRequestControl::new(Instant::now() + std::time::Duration::from_secs(30), {
                let entered = entered.clone();
                let released = released.clone();
                move || {
                    entered.wait();
                    released.wait();
                    Ok(())
                }
            });
        let handoff = std::thread::spawn({
            let control = control.clone();
            move || control.before_broadcast()
        });
        entered.wait();
        control.invalidate(&RpcBrokerError::OriginRejected);
        released.wait();
        assert_eq!(handoff.join().unwrap(), Err(RpcBrokerError::OriginRejected));
        assert!(!control.handed_off());

        let committed =
            DappRequestControl::new(Instant::now() + std::time::Duration::from_secs(30), || {
                Ok(())
            });
        committed.before_broadcast().unwrap();
        committed.invalidate(&RpcBrokerError::Shutdown);
        assert!(committed.handed_off());
        assert_eq!(committed.before_broadcast(), Err(RpcBrokerError::Shutdown));
    }
}
