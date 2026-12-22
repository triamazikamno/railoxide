use gpui::Context;
use std::sync::Arc;
use wallet_ops::{
    PublicAccountRefresh, PublicBalanceCache, PublicBalanceRefreshTicket, PublicBalanceScope,
    PublicBalanceSnapshot,
    settings::resolve_effective_chain_rpc_route,
    vault::{PublicAccountMetadata, PublicAccountScope},
};

use crate::root::WalletRoot;

/// Only owners and accounts explicitly requested in a live, opted-in form.
pub(in crate::root) struct PayerBalance {
    scope: PublicBalanceScope,
    cache: PublicBalanceCache,
    accounts: Vec<PublicAccountMetadata>,
}

impl Drop for PayerBalance {
    fn drop(&mut self) {
        // Observers may still hold clones. Fence late reads without stopping observation.
        self.cache.clear();
    }
}

impl WalletRoot {
    fn payer_scope(&self, chain: u64, owner: &str) -> Option<PublicBalanceScope> {
        let config = self.effective_chain_configs.enabled(chain).ok()?;
        let route = resolve_effective_chain_rpc_route(chain, config).ok()?;
        self.balance_scope_for_owner(owner, route)
    }

    /// Retire accounts as soon as the last form using them closes, narrows its scope,
    /// or loses its session or network. Never activate a cache from a queued ticket.
    pub(in crate::root) fn reconcile_payer_balances(&self) {
        self.balance_reads.payers.borrow_mut().retain_mut(|entry| {
            let chain = entry.scope.chain_id();
            let Some(scope) = self.payer_scope(chain, entry.scope.wallet_uuid()) else {
                return false;
            };
            if !entry.cache.is_current_scope(&scope) {
                return false;
            }
            let count = entry.accounts.len();
            entry.accounts.retain(|account| {
                self.form_payer(chain, &account.public_account_uuid)
                    .is_some_and(|listed| listed.same_signer(account))
            });
            if entry.accounts.is_empty() {
                return false;
            }
            if entry.accounts.len() != count {
                entry.cache.retain_accounts(&entry.accounts);
            }
            self.public_transaction_tracker
                .reconcile_scope(&scope, &entry.accounts, &entry.cache);
            true
        });
    }

    /// Called only on selection, explicit refresh or submission. Validate the actual
    /// signer from the vault as well as the form before establishing a new scope.
    pub(in crate::root) fn activate_payer_balance(
        &self,
        chain: u64,
        account: &PublicAccountMetadata,
    ) -> Option<(PublicBalanceScope, PublicBalanceCache)> {
        let PublicAccountScope::PrivateWallet { wallet_uuid } = &account.scope else {
            return None;
        };
        let scope = self.payer_scope(chain, wallet_uuid)?;
        let listed = self.form_payer(chain, &account.public_account_uuid)?;
        if !account.same_signer(listed) || !self.current_additional_payer(chain, account) {
            return None;
        }
        self.reconcile_payer_balances();
        let mut balances = self.balance_reads.payers.borrow_mut();
        let entry = if let Some(index) = balances
            .iter()
            .position(|entry| entry.cache.is_current_scope(&scope))
        {
            &mut balances[index]
        } else {
            let cache = PublicBalanceCache::default();
            cache.set_scope(scope.clone());
            balances.push(PayerBalance {
                scope: scope.clone(),
                cache,
                accounts: Vec::new(),
            });
            balances.last_mut()?
        };
        if !entry
            .accounts
            .iter()
            .any(|tracked| tracked.same_signer(account))
        {
            entry.accounts.push(account.clone());
        }
        self.public_transaction_tracker
            .reconcile_scope(&scope, &entry.accounts, &entry.cache);
        Some((scope, entry.cache.clone()))
    }

    fn current_additional_payer(&self, chain: u64, account: &PublicAccountMetadata) -> bool {
        self.vault_store
            .as_ref()
            .zip(self.view_session.as_ref())
            .is_some_and(|(store, view)| {
                !account.is_scoped_to_wallet(view.wallet_id())
                    && store
                        .validate_self_broadcast_payer(view, account, chain)
                        .is_ok()
            })
    }

    pub(in crate::root) fn schedule_payer_balance_refresh(
        &self,
        chain: u64,
        id: &str,
        window: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.public_account_for_uuid(Some(id)).is_some() {
            self.schedule_account_public_balance_refresh(chain, [id], window, cx);
            return;
        }
        self.publish_gateway_desktop_state();
        let Some((scope, cache)) = self
            .form_payer(chain, id)
            .and_then(|account| self.activate_payer_balance(chain, account))
        else {
            return;
        };
        if let Some(ticket) = cache.begin_refresh(&scope, [id]) {
            self.run_public_balance_refresh(ticket, window, cx);
        }
        cx.notify();
    }

    fn payer_cache(
        &self,
        chain: u64,
        id: &str,
    ) -> Option<(PublicBalanceScope, PublicBalanceCache)> {
        let balances = self.balance_reads.payers.borrow();
        let entry = balances.iter().find(|entry| {
            entry.scope.chain_id() == chain
                && entry.accounts.iter().any(|a| a.public_account_uuid == id)
        })?;
        let scope = self.payer_scope(chain, entry.scope.wallet_uuid())?;
        Some((scope, entry.cache.clone()))
    }

    pub(in crate::root) fn payer_balance_snapshot(
        &self,
        chain: u64,
        id: &str,
    ) -> Option<Arc<PublicBalanceSnapshot>> {
        if self.public_account_for_uuid(Some(id)).is_some() {
            return self
                .public_balance_snapshot
                .as_ref()
                .filter(|snapshot| snapshot.chain_id == chain)
                .cloned();
        }
        let (scope, cache) = self.payer_cache(chain, id)?;
        cache.snapshot(&scope).map(Arc::new)
    }

    pub(in crate::root) fn payer_balance_refresh(
        &self,
        chain: u64,
        id: &str,
    ) -> PublicAccountRefresh {
        if self.public_account_for_uuid(Some(id)).is_some() {
            return self
                .current_public_balance_scope(chain)
                .map_or_default(|scope| self.public_balance_cache.account_refresh(&scope, id));
        }
        self.payer_cache(chain, id)
            .map_or_default(|(scope, cache)| cache.account_refresh(&scope, id))
    }

    pub(super) fn refresh_cache(&self, scope: &PublicBalanceScope) -> Option<PublicBalanceCache> {
        if self.public_balance_cache.is_current_scope(scope) {
            return Some(self.public_balance_cache.clone());
        }
        self.balance_reads
            .payers
            .borrow()
            .iter()
            .find(|entry| entry.cache.is_current_scope(scope))
            .map(|entry| entry.cache.clone())
    }

    pub(super) fn refresh_account(
        &self,
        ticket: &PublicBalanceRefreshTicket,
    ) -> Option<PublicAccountMetadata> {
        let requested =
            |a: &&PublicAccountMetadata| ticket.includes_account(&a.public_account_uuid);
        if self.public_balance_cache.is_current_scope(ticket.scope()) {
            return self.public_accounts.iter().find(requested).cloned();
        }
        self.balance_reads
            .payers
            .borrow()
            .iter()
            .find(|entry| entry.cache.is_current_scope(ticket.scope()))?
            .accounts
            .iter()
            .find(requested)
            .filter(|account| self.current_additional_payer(ticket.scope().chain_id(), account))
            .cloned()
    }

    pub(in crate::root) fn queued_payer_refreshes(&self) -> Vec<PublicBalanceRefreshTicket> {
        self.balance_reads
            .payers
            .borrow()
            .iter()
            .flat_map(|entry| entry.cache.take_queued_refreshes())
            .collect()
    }
}
