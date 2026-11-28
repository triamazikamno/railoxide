use std::sync::Arc;

use alloy::primitives::B256;
use alloy::rpc::types::TransactionRequest;
use eyre::{Result, eyre};
use tokio::sync::watch;

use super::ExecutorOwner;
use crate::WalletSyncTip;
use crate::vault::{ExecutorOperationId, ExecutorPayloadState};

/// Links transport attempts to an already persisted signed execution payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutorTransactionIdentity {
    operation: ExecutorOperationId,
    payload: B256,
}

impl ExecutorTransactionIdentity {
    #[must_use]
    pub const fn operation(self) -> ExecutorOperationId {
        self.operation
    }

    #[must_use]
    pub const fn payload(self) -> B256 {
        self.payload
    }

    /// An identity of `payload` in `operation`. It exists only for the desktop's debug UI
    /// fixture and tests, which show a self-broadcast's finalization without an issued payload.
    /// No record holds it, so the owner refuses to record a submission for it. Tests reach it
    /// through `test-support`, in any profile.
    #[cfg(any(debug_assertions, feature = "test-support"))]
    #[must_use]
    pub const fn for_ui_fixture(operation: ExecutorOperationId, payload: B256) -> Self {
        Self { operation, payload }
    }
}

impl ExecutorOwner {
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub(super) fn notify_change(&self) {
        self.changes
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub(crate) fn transaction_identity(
        &self,
        transaction: &TransactionRequest,
    ) -> Result<Option<ExecutorTransactionIdentity>> {
        self.ensure_active()?;
        let Some(address) = transaction.to.as_ref().and_then(|to| to.to()) else {
            return Ok(None);
        };
        for record in self.store.records()? {
            if record.address().as_ref() != Some(address) {
                continue;
            }
            let payload = record
                .issued()
                .iter()
                .find(|payload| transaction.input.input() == Some(payload.context().calldata()))
                .ok_or_else(|| {
                    eyre!("executor transaction does not match a durable issued payload")
                })?;
            return Ok(Some(ExecutorTransactionIdentity {
                operation: record.operation(),
                payload: payload.hash(),
            }));
        }
        Ok(None)
    }

    /// The recorded state of `identity`'s payload, from that one record with no chain read or
    /// activity lock; `Pending` when the owner is closed or the record or payload is unavailable.
    #[must_use]
    pub fn payload_state(&self, identity: ExecutorTransactionIdentity) -> ExecutorPayloadState {
        self.ensure_active()
            .ok()
            .and_then(|()| self.store.record(identity.operation).ok().flatten())
            .and_then(|record| record.payload_state(identity.payload))
            .unwrap_or(ExecutorPayloadState::Pending)
    }

    /// A fresh operation with one issued payload at nonce 0, and that payload's identity. UI
    /// tests use it, since their sessions never sync.
    #[cfg(feature = "test-support")]
    pub fn issue_payload_for_tests(&self) -> Result<ExecutorTransactionIdentity> {
        use alloy::eips::BlockNumHash;
        use alloy::primitives::{Address, Bytes, U256};

        use crate::vault::{
            ExecutorNonceObservation, ExecutorPayloadContext, ExecutorPayloadPurpose,
            IssuedExecutorPayload,
        };
        let operation = ExecutorOperationId::random()?;
        let delegate = self
            .chain
            .accepted_executor_profile()
            .ok_or_else(|| eyre!("the chain has no accepted executor profile"))?
            .delegate();
        self.store.reserve(operation, delegate, None, &[])?;
        self.store
            .bind_address(operation, Address::repeat_byte(0x7e))?;
        let observed =
            ExecutorNonceObservation::new(BlockNumHash::new(1, B256::repeat_byte(1)), U256::ZERO);
        self.store.record_account_read(operation, observed)?;
        let payload = B256::repeat_byte(0x7e);
        self.store.record_issued(
            operation,
            IssuedExecutorPayload::new(
                U256::ZERO,
                delegate,
                payload,
                ExecutorPayloadPurpose::Operation,
                ExecutorPayloadContext::new(Bytes::from_static(b"issued"), observed, Vec::new()),
            ),
        )?;
        Ok(ExecutorTransactionIdentity { operation, payload })
    }

    /// Record a later read of `identity`'s account past its payload's nonce and publish the
    /// change, as a resolution does. UI tests use it, since their sessions never sync.
    #[cfg(feature = "test-support")]
    pub fn resolve_payload_for_tests(&self, identity: ExecutorTransactionIdentity) -> Result<()> {
        use alloy::eips::BlockNumHash;
        use alloy::primitives::U256;

        use crate::vault::ExecutorNonceObservation;
        self.store.record_account_read(
            identity.operation,
            ExecutorNonceObservation::new(BlockNumHash::new(2, B256::repeat_byte(2)), U256::ONE),
        )?;
        self.notify_change();
        Ok(())
    }

    pub(crate) fn record_submission(
        &self,
        identity: ExecutorTransactionIdentity,
        transaction: B256,
    ) -> Result<()> {
        self.ensure_active()?;
        let (_, changed) = self.store.record_submission_changed(
            identity.operation,
            identity.payload,
            transaction,
        )?;
        // A handoff establishes issuance; the next account read supplies its
        // conservative head bound without additional RPC.
        self.submission_blocks
            .lock()
            .map_err(|_| eyre!("executor observations are unavailable"))?
            .entry(identity.operation)
            .or_default()
            .entry(identity.payload)
            .or_insert(None);
        // A relay retry of the same hash changes nothing to observe.
        if changed {
            self.notify_change();
        }
        Ok(())
    }

    /// Observe the existing sync feed only to invalidate local preparation data.
    /// This task must never issue RPC requests for an executor account.
    pub(crate) fn start_tip_observation(self: &Arc<Self>, mut tip: watch::Receiver<WalletSyncTip>) {
        let mut join = self
            .tip_observation_join
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if join.is_some() || self.ensure_active().is_err() {
            return;
        }
        let owner = Arc::clone(self);
        *join = Some(tokio::spawn(async move {
            let mut closed = owner.closed.subscribe();
            loop {
                if owner
                    .unused
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .observe_head(tip.borrow().head_block)
                {
                    owner.notify_change();
                }
                tokio::select! {
                    biased;
                    _ = closed.wait_for(|closed| *closed) => break,
                    changed = tip.changed() => if changed.is_err() { break; },
                }
            }
        }));
    }
}
