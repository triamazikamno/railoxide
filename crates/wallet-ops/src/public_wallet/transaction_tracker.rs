use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alloy::eips::BlockNumHash;
use alloy::primitives::B256;
use eyre::{Result, eyre};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::{PublicBalanceCache, PublicBalanceScope};
use crate::block_observer::BlockObserver;
use crate::vault::PublicAccountMetadata;

/// Classification survives observer failure and replacement, independently of permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicTransactionLookup {
    Untracked,
    Pending,
    /// Observation is unavailable, or another attempt in this family was included.
    /// This does not prove absence and must never enable an exact-hash RPC fallback.
    Unavailable,
    /// Retained background discovery exhausted its providers. This remains latched for
    /// this chain/hash and permits exact-hash forwarding only for authorized dapp reads.
    DiscoveryExhausted,
    Included {
        block: BlockNumHash,
        transaction_index: u64,
    },
}

#[derive(Default)]
struct Registry {
    hashes: HashMap<(u64, B256), PublicTransactionLookup>,
    families: Vec<Family>,
}

struct Family {
    payer: TrackedBalance,
    // A second record for the same on-chain balance never owns the payer's hashes.
    spender_balance: Option<Box<TrackedBalance>>,
    hashes: Vec<B256>,
    inclusion: Option<BlockNumHash>,
}

#[derive(Clone)]
struct TrackedBalance {
    scope: PublicBalanceScope,
    account: PublicAccountMetadata,
    cache: PublicBalanceCache,
    cache_scope_identity: Option<Arc<()>>,
}

/// Root-owned local classification. Stores only ownership and small block locations.
#[derive(Clone)]
pub struct PublicTransactionTracker {
    registry: Arc<Mutex<Registry>>,
    changes: watch::Sender<()>,
    jobs: Arc<Mutex<ObserverJobs>>,
}

#[derive(Default)]
struct ObserverJobs {
    closed: bool,
    tasks: JoinSet<()>,
}

impl Default for PublicTransactionTracker {
    fn default() -> Self {
        Self {
            registry: Arc::default(),
            changes: watch::channel(()).0,
            jobs: Arc::default(),
        }
    }
}

/// Captured submission ownership. Each observer creates a separate replacement family.
#[derive(Clone)]
pub struct PublicTransactionTrackingContext {
    tracker: PublicTransactionTracker,
    spender_balance: Option<Box<TrackedBalance>>,
    scope: PublicBalanceScope,
    account: PublicAccountMetadata,
    cache: PublicBalanceCache,
}

impl PublicTransactionTracker {
    /// Whether an unresolved submitted transaction still needs this chain's observation route.
    ///
    /// # Panics
    /// Panics if the transaction registry mutex is poisoned.
    #[must_use]
    pub fn has_pending_observation(&self, chain_id: u64) -> bool {
        self.registry
            .lock()
            .expect("public transaction registry poisoned")
            .hashes
            .iter()
            .any(|((chain, _), state)| {
                *chain == chain_id
                    && matches!(
                        state,
                        PublicTransactionLookup::Pending | PublicTransactionLookup::Unavailable
                    )
            })
    }

    fn retain_observer(&self, mut observer: BlockObserver, runtime: &Handle) -> Result<()> {
        let mut jobs = self.jobs.lock().expect("public transaction jobs poisoned");
        if jobs.closed {
            drop(jobs);
            return Err(eyre!("public transaction observation is closed"));
        }
        if !observer.needs_observation() {
            drop(jobs);
            return Ok(());
        }
        while jobs.tasks.try_join_next().is_some() {}
        jobs.tasks.spawn_on(
            async move {
                loop {
                    match observer.poll().await {
                        Ok(observation) if observation.receipt.is_some() => break,
                        Ok(_) => tokio::time::sleep(Duration::from_secs(3)).await,
                        Err(_) => {
                            observer.discovery_exhausted();
                            break;
                        }
                    }
                }
            },
            runtime,
        );
        Ok(())
    }

    /// Close this admission owner and prepare a fresh owner sharing known hashes and wakeups.
    /// Captured contexts remain attached to the closed owner. Before installing or using the
    /// successor, the root must stop and await old submission jobs and await this owner's
    /// `shutdown`. Ordinary wallet or cache scope changes should keep the existing owner.
    ///
    /// # Panics
    /// Panics if the observer-jobs mutex is poisoned.
    #[must_use]
    pub fn successor(&self) -> Self {
        self.close();
        Self {
            registry: Arc::clone(&self.registry),
            changes: self.changes.clone(),
            jobs: Arc::default(),
        }
    }

    /// Reject new observer admission and abort background observers.
    /// The root must also close, abort, and await its submission jobs before `shutdown`.
    /// Browser disconnect alone must not close accepted submission work.
    ///
    /// # Panics
    /// Panics if the observer-jobs mutex is poisoned.
    pub fn close(&self) {
        let mut jobs = self.jobs.lock().expect("public transaction jobs poisoned");
        jobs.closed = true;
        jobs.tasks.abort_all();
    }

    /// Await observer cleanup after the root has stopped and awaited submission jobs.
    /// Classification remains available after shutdown. This tracker cannot be reopened.
    ///
    /// # Panics
    /// Panics if the observer-jobs mutex is poisoned.
    pub async fn shutdown(&self) {
        self.close();
        let mut tasks = {
            let mut jobs = self.jobs.lock().expect("public transaction jobs poisoned");
            std::mem::take(&mut jobs.tasks)
        };
        while tasks.join_next().await.is_some() {}
    }

    /// # Panics
    /// Panics if the registry mutex is poisoned.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn lookup(&self, chain_id: u64, hash: B256) -> PublicTransactionLookup {
        self.registry
            .lock()
            .expect("public transaction registry poisoned")
            .hashes
            .get(&(chain_id, hash))
            .copied()
            .unwrap_or(PublicTransactionLookup::Untracked)
    }

    /// Another account's hashes must look untracked to a site granted only this account.
    ///
    /// # Panics
    /// Panics if the registry mutex is poisoned.
    #[must_use]
    pub fn lookup_for_account(
        &self,
        chain_id: u64,
        public_account_uuid: &str,
        hash: B256,
    ) -> PublicTransactionLookup {
        let registry = self
            .registry
            .lock()
            .expect("public transaction registry poisoned");
        let owned = registry.families.iter().any(|family| {
            family.payer.scope.chain_id() == chain_id
                && family.payer.account.public_account_uuid == public_account_uuid
                && family.hashes.contains(&hash)
        });
        if !owned {
            return PublicTransactionLookup::Untracked;
        }
        registry
            .hashes
            .get(&(chain_id, hash))
            .copied()
            .unwrap_or(PublicTransactionLookup::Untracked)
    }

    /// Coalesced wakeups; the owner reconciles current scopes before queuing refreshes.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    #[must_use]
    pub fn context(
        &self,
        scope: PublicBalanceScope,
        account: PublicAccountMetadata,
        cache: PublicBalanceCache,
    ) -> PublicTransactionTrackingContext {
        PublicTransactionTrackingContext {
            tracker: self.clone(),
            spender_balance: None,
            scope,
            account,
            cache,
        }
    }

    /// Reapply outstanding work after scope changes, before refresh or local reuse.
    /// The root supplies the current wallet's scope or a temporary desktop payer scope
    /// validated against an opted-in form and the current session. Never restore scopes
    /// from a transaction or refresh request. No notification is emitted.
    /// A changed cache namespace gets its pending state, inclusion minimum and observation
    /// fence restored without queuing a refresh. Account metadata changes alone, such as a
    /// label or status, only update the family; `retain_accounts` fences those.
    ///
    /// # Panics
    /// Panics if a registry or balance-cache mutex is poisoned.
    pub fn reconcile_scope(
        &self,
        scope: &PublicBalanceScope,
        accounts: &[PublicAccountMetadata],
        cache: &PublicBalanceCache,
    ) {
        let mut registry = self
            .registry
            .lock()
            .expect("public transaction registry poisoned");
        let Some(identity) = cache.scope_identity(scope) else {
            return;
        };
        for account in accounts {
            let mut changed = false;
            for balance in registry.families.iter_mut().flat_map(|family| {
                std::iter::once(&mut family.payer).chain(family.spender_balance.as_deref_mut())
            }) {
                if balance.matches_account(scope, account) {
                    changed |= balance.rebind(scope, account, cache, &identity);
                }
            }
            if changed {
                registry.invalidate(scope, account, cache, false);
            }
        }
    }
}

impl Registry {
    /// Transaction events `queue` the account's refresh; scope reconciliation only fences.
    fn invalidate(
        &self,
        scope: &PublicBalanceScope,
        account: &PublicAccountMetadata,
        cache: &PublicBalanceCache,
        queue: bool,
    ) {
        let mut found = false;
        let mut pending = false;
        let mut minimum: Option<u64> = None;
        for family in &self.families {
            if family.hashes.is_empty()
                || !family
                    .balances()
                    .any(|target| target.matches_account(scope, account))
            {
                continue;
            }
            found = true;
            pending |= family.inclusion.is_none();
            if let Some(block) = family.inclusion {
                minimum = minimum.max(Some(block.number));
            }
        }
        if found && queue {
            cache.invalidate_account(scope, account, pending, minimum);
        } else if found {
            cache.fence_account(scope, account, pending, minimum);
        }
    }
}

impl Family {
    fn balances(&self) -> impl Iterator<Item = &TrackedBalance> {
        std::iter::once(&self.payer).chain(self.spender_balance.as_deref())
    }
}

impl TrackedBalance {
    fn new(
        scope: PublicBalanceScope,
        account: PublicAccountMetadata,
        cache: PublicBalanceCache,
    ) -> Self {
        Self {
            cache_scope_identity: cache.scope_identity(&scope),
            scope,
            account,
            cache,
        }
    }

    fn rebind(
        &mut self,
        scope: &PublicBalanceScope,
        account: &PublicAccountMetadata,
        cache: &PublicBalanceCache,
        identity: &Arc<()>,
    ) -> bool {
        self.account.clone_from(account);
        if self
            .cache_scope_identity
            .as_ref()
            .is_some_and(|previous| Arc::ptr_eq(previous, identity))
        {
            return false;
        }
        self.scope.clone_from(scope);
        self.cache.clone_from(cache);
        self.cache_scope_identity = Some(Arc::clone(identity));
        true
    }

    fn matches_account(&self, scope: &PublicBalanceScope, account: &PublicAccountMetadata) -> bool {
        self.scope.chain_id() == scope.chain_id()
            && self.account.public_account_uuid == account.public_account_uuid
            && self.account.address == account.address
            && self.account.scope == account.scope
            && account.is_scoped_to_wallet(scope.wallet_uuid())
    }
}

impl PublicTransactionTrackingContext {
    /// An executor can use another wallet's import at the spender's hardware address.
    /// Fence the spender's own active record too, without sharing signer or hash access.
    #[must_use]
    pub fn with_spender_balance(
        mut self,
        scope: PublicBalanceScope,
        accounts: &[PublicAccountMetadata],
        cache: &PublicBalanceCache,
    ) -> Self {
        if scope.chain_id() == self.scope.chain_id()
            && let Some(local) = accounts.iter().find(|local| {
                local.address == self.account.address
                    && local.public_account_uuid != self.account.public_account_uuid
                    && local.is_active_for_wallet(scope.wallet_uuid())
                    && local.is_available_on_chain(scope.chain_id())
            })
        {
            self.spender_balance = Some(Box::new(TrackedBalance::new(
                scope,
                local.clone(),
                cache.clone(),
            )));
        }
        self
    }

    /// Check immediately before handoff in the root-owned managed submission job.
    pub(crate) fn ensure_open(&self) -> Result<()> {
        if self
            .tracker
            .jobs
            .lock()
            .expect("public transaction jobs poisoned")
            .closed
        {
            Err(eyre!("public transaction observation is closed"))
        } else {
            Ok(())
        }
    }

    /// Acquire before raw-send handoff. The caller owns and drains the submission job.
    pub(crate) fn admit_observer(
        &self,
        observer: BlockObserver,
    ) -> Result<PublicTransactionObservationGuard> {
        PublicTransactionObservationGuard::new(observer, Some(self))
    }

    pub(crate) fn start_family(&self) -> PublicTransactionFamily {
        let mut registry = self
            .tracker
            .registry
            .lock()
            .expect("public transaction registry poisoned");
        let id = registry.families.len();
        registry.families.push(Family {
            payer: TrackedBalance::new(
                self.scope.clone(),
                self.account.clone(),
                self.cache.clone(),
            ),
            spender_balance: self.spender_balance.clone(),
            hashes: Vec::new(),
            inclusion: None,
        });
        PublicTransactionFamily {
            tracker: self.tracker.clone(),
            id,
        }
    }
}

/// Keeps observation owned across an in-flight broadcast, including ambiguous errors.
pub(crate) struct PublicTransactionObservationGuard {
    owner: Option<(PublicTransactionTracker, Handle)>,
    observer: Option<BlockObserver>,
}

impl PublicTransactionObservationGuard {
    /// Wrap an established observer without starting another poller. Dropping an unresolved
    /// tracked owner transfers this same observer to the tracker unless admission is closed.
    pub(crate) fn new(
        observer: BlockObserver,
        context: Option<&PublicTransactionTrackingContext>,
    ) -> Result<Self> {
        if let Some(context) = context {
            context.ensure_open()?;
            let runtime = Handle::try_current()
                .map_err(|_| eyre!("public transaction observation requires a runtime"))?;
            Ok(Self {
                owner: Some((context.tracker.clone(), runtime)),
                observer: Some(observer.with_tracking(context)),
            })
        } else {
            Ok(Self {
                owner: None,
                observer: Some(observer),
            })
        }
    }

    /// Check immediately before the irreversible RPC, inside the root-owned submission job.
    pub(crate) fn ensure_open(&self) -> Result<()> {
        if self.owner.as_ref().is_some_and(|(tracker, _)| {
            tracker
                .jobs
                .lock()
                .expect("public transaction jobs poisoned")
                .closed
        }) {
            Err(eyre!("public transaction observation is closed"))
        } else {
            Ok(())
        }
    }

    pub(crate) const fn observer_mut(&mut self) -> &mut BlockObserver {
        self.observer
            .as_mut()
            .expect("observation guard already handed off")
    }

    /// Transfer after attempting broadcast, even when its outcome is ambiguous.
    pub(crate) fn handoff(mut self) -> Result<()> {
        self.transfer()
    }

    fn transfer(&mut self) -> Result<()> {
        let Some(observer) = self.observer.take() else {
            return Ok(());
        };
        if let Some((tracker, runtime)) = &self.owner {
            tracker.retain_observer(observer, runtime)
        } else {
            Ok(())
        }
    }
}

impl Deref for PublicTransactionObservationGuard {
    type Target = BlockObserver;

    fn deref(&self) -> &Self::Target {
        self.observer
            .as_ref()
            .expect("observation guard already handed off")
    }
}

impl DerefMut for PublicTransactionObservationGuard {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.observer_mut()
    }
}

impl Drop for PublicTransactionObservationGuard {
    fn drop(&mut self) {
        let _ = self.transfer();
    }
}

pub(crate) struct PublicTransactionFamily {
    tracker: PublicTransactionTracker,
    id: usize,
}

impl PublicTransactionFamily {
    pub(crate) fn is_included(&self) -> bool {
        self.tracker
            .registry
            .lock()
            .expect("public transaction registry poisoned")
            .families[self.id]
            .inclusion
            .is_some()
    }

    pub(crate) fn register(&self, hash: B256) {
        let mut registry = self
            .tracker
            .registry
            .lock()
            .expect("public transaction registry poisoned");
        let family = &mut registry.families[self.id];
        if family.hashes.contains(&hash) {
            return;
        }
        family.hashes.push(hash);
        family.inclusion = None;
        let chain_id = family.payer.scope.chain_id();
        registry
            .hashes
            .entry((chain_id, hash))
            .or_insert(PublicTransactionLookup::Pending);
        self.notify(&registry);
    }

    pub(crate) fn included(&self, hash: B256, block: BlockNumHash, transaction_index: u64) {
        self.update(
            Some((hash, block, transaction_index)),
            PublicTransactionLookup::Unavailable,
        );
    }

    pub(crate) fn pending(&self) {
        self.update(None, PublicTransactionLookup::Pending);
    }

    pub(crate) fn recovered(&self) {
        let included = self
            .tracker
            .registry
            .lock()
            .expect("public transaction registry poisoned")
            .families[self.id]
            .inclusion
            .is_some();
        if !included {
            self.pending();
        }
    }

    pub(crate) fn unavailable(&self) {
        self.update(None, PublicTransactionLookup::Unavailable);
    }

    pub(crate) fn discovery_exhausted(&self) {
        self.update(None, PublicTransactionLookup::DiscoveryExhausted);
    }

    fn update(&self, included: Option<(B256, BlockNumHash, u64)>, other: PublicTransactionLookup) {
        let mut registry = self
            .tracker
            .registry
            .lock()
            .expect("public transaction registry poisoned");
        let Registry { hashes, families } = &mut *registry;
        let family = &mut families[self.id];
        let next_inclusion = included.map(|(_, block, _)| block);
        let mut changed = family.inclusion != next_inclusion;
        family.inclusion = next_inclusion;
        for hash in &family.hashes {
            let state = match included {
                Some((winner, block, transaction_index)) if winner == *hash => {
                    PublicTransactionLookup::Included {
                        block,
                        transaction_index,
                    }
                }
                _ => other,
            };
            let key = (family.payer.scope.chain_id(), *hash);
            // Preserve explicit dapp forwarding eligibility across family updates and drops.
            if hashes.get(&key) != Some(&PublicTransactionLookup::DiscoveryExhausted) {
                changed |= hashes.insert(key, state) != Some(state);
            }
        }
        if changed {
            self.notify(&registry);
        }
    }

    fn notify(&self, registry: &Registry) {
        let family = &registry.families[self.id];
        for target in family.balances() {
            registry.invalidate(&target.scope, &target.account, &target.cache, true);
        }
        self.tracker.changes.send_replace(());
    }
}

impl Drop for PublicTransactionFamily {
    fn drop(&mut self) {
        let included = self
            .tracker
            .registry
            .lock()
            .expect("public transaction registry poisoned")
            .families[self.id]
            .inclusion
            .is_some();
        if !included {
            self.unavailable();
        }
    }
}

#[cfg(test)]
pub(crate) fn test_tracking_context() -> (PublicTransactionTracker, PublicTransactionTrackingContext)
{
    let tracker = PublicTransactionTracker::default();
    let context = test_tracking_context_for(&tracker, "account");
    (tracker, context)
}

#[cfg(test)]
pub(crate) fn test_tracking_context_for(
    tracker: &PublicTransactionTracker,
    public_account_uuid: &str,
) -> PublicTransactionTrackingContext {
    use crate::vault::{PublicAccountScope, PublicAccountSource, PublicAccountStatus};
    use alloy::primitives::Address;

    let http = crate::HttpContext::direct_for_tests();
    let scope = PublicBalanceScope::new(
        "wallet".into(),
        1,
        http.rpc_broker(),
        crate::RpcChainRoute::new(1, Vec::<url::Url>::new()),
    );
    let account = PublicAccountMetadata {
        public_account_uuid: public_account_uuid.into(),
        address: Address::ZERO,
        label: None,
        source: PublicAccountSource::Derived,
        scope: PublicAccountScope::PrivateWallet {
            wallet_uuid: "wallet".into(),
        },
        derivation_index: Some(0),
        hardware_descriptor: None,
        status: PublicAccountStatus::Active,
        display_order: 0,
    };
    let cache = PublicBalanceCache::default();
    cache.set_scope(scope.clone());
    tracker.context(scope, account, cache)
}

#[cfg(test)]
mod tests;
