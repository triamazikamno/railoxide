use super::*;
use wallet_ops::vault::{PublicAccountScope, WalletSource, self_broadcast_accounts};

/// The pre-search list is also the population for defaulting and Random.
#[derive(Default)]
pub(in crate::root) struct PayerChoices {
    pub(in crate::root) accounts: Vec<PublicAccountMetadata>,
    pub(in crate::root) can_expand: bool,
    pub(in crate::root) hidden_for_sponsorship: bool,
    available: bool,
}

impl PayerChoices {
    pub(in crate::root) const fn available(&self) -> bool {
        self.available
    }

    pub(in crate::root) const fn has_eligible_payer(&self) -> bool {
        !self.accounts.is_empty() || self.can_expand
    }

    pub(in crate::root) const fn signer_note(&self) -> Option<&'static str> {
        if self.hidden_for_sponsorship {
            Some(SPONSORED_SIGNER_HIDDEN_NOTE)
        } else if self.available && !self.has_eligible_payer() {
            Some(
                "For unwrap or native top-up, choose a software or imported gas payer, or use a public broadcaster.",
            )
        } else {
            None
        }
    }

    fn account(&self, id: &str) -> Option<&PublicAccountMetadata> {
        self.accounts
            .iter()
            .find(|account| account.public_account_uuid == id)
    }

    /// Re-entering Self-broadcast retains only a signer still offered in the picker.
    pub(in crate::root) fn selection_on_open(
        &self,
        selected: Option<&Arc<str>>,
    ) -> Option<Arc<str>> {
        normalized_self_broadcast_gas_payer_uuid(selected, &self.accounts, &self.accounts)
    }

    fn build(
        local: &[PublicAccountMetadata],
        additional: &[PublicAccountMetadata],
        chain_id: u64,
        sponsored: bool,
        executor_wallet: Option<WalletSource>,
        expanded: bool,
        selected: Option<&Arc<str>>,
    ) -> (Self, Option<Arc<str>>) {
        let local_accounts =
            self_broadcast_accounts(local, &[], chain_id, sponsored, executor_wallet);
        let all_accounts =
            self_broadcast_accounts(local, additional, chain_id, sponsored, executor_wallet);
        let can_expand = all_accounts.len() > local_accounts.len();
        let accounts = if expanded {
            all_accounts
        } else {
            local_accounts
        };
        // Explain all sponsorship exclusions, even if the current route also
        // excludes the account. Only a funding-only exclusion retains selection.
        let excluded = local
            .iter()
            .filter(|a| sponsored && !wallet_ops::sponsored_signer_eligible(&a.source));
        let hidden_for_sponsorship = excluded.clone().next().is_some();
        let hidden =
            excluded.filter(|a| a.eligible_self_broadcast_payer(chain_id, false, executor_wallet));
        // An active local account opens the mode even when the route excludes it.
        let available = !local.is_empty() || can_expand;
        let selected = normalized_self_broadcast_gas_payer_uuid(
            selected,
            accounts.iter().chain(hidden),
            &accounts,
        );
        (
            Self {
                accounts,
                can_expand,
                hidden_for_sponsorship,
                available,
            },
            selected,
        )
    }
}

pub(super) struct PayerForm<'a> {
    choices: &'a PayerChoices,
    selected: Option<&'a Arc<str>>,
    picker: &'a Entity<PayerPicker>,
    expanded: bool,
    gateway: bool,
    generating: bool,
    delivery: DeliveryMode,
    funding: SelfBroadcastFundingMode,
    executor_wallet: Option<WalletSource>,
}

impl PayerForm<'_> {
    const fn can_toggle_scope(&self) -> bool {
        !self.gateway && !self.generating && (self.expanded || self.choices.can_expand)
    }

    fn signer_changed(&self, choices: &PayerChoices, selected: Option<&Arc<str>>) -> bool {
        if self.selected != selected {
            return true;
        }
        let Some(id) = selected else { return false };
        match (self.choices.account(id), choices.account(id)) {
            (Some(previous), Some(now)) => !previous.same_signer(now),
            (None, None) => false,
            _ => true,
        }
    }

    pub(super) fn sponsored_signer(&self) -> Option<&str> {
        match (self.delivery, self.funding, self.generating) {
            (DeliveryMode::SelfBroadcast, SelfBroadcastFundingMode::PrivateSponsorship, false) => {
                self.selected.map(AsRef::as_ref)
            }
            _ => None,
        }
    }
}

impl WalletRoot {
    pub(super) fn payer_form(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> Option<PayerForm<'_>> {
        match kind {
            DeliveryFormKind::Send => {
                let form = self.send_forms.get(&key)?;
                Some(PayerForm {
                    choices: &form.payer_choices,
                    selected: form.self_broadcast_gas_payer_uuid.as_ref(),
                    picker: &form.self_broadcast_gas_payer_select,
                    expanded: form.include_other_wallets,
                    gateway: form.gateway_execution.is_some(),
                    generating: form.generating,
                    delivery: form.delivery_mode,
                    funding: form.self_broadcast_funding,
                    executor_wallet: None,
                })
            }
            DeliveryFormKind::Unshield => {
                let form = self.unshield_forms.get(&key)?;
                Some(PayerForm {
                    choices: &form.payer_choices,
                    selected: form.self_broadcast_gas_payer_uuid.as_ref(),
                    picker: &form.self_broadcast_gas_payer_select,
                    expanded: form.include_other_wallets,
                    gateway: form.gateway_execution.is_some(),
                    generating: form.generating,
                    delivery: form.delivery_mode,
                    funding: form.self_broadcast_funding,
                    executor_wallet: (form.unwrap || form.native_top_up_enabled)
                        .then(|| self.selected_wallet_source()),
                })
            }
        }
    }

    pub(in crate::root) fn self_broadcast_form_gas_payer_accounts(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> &[PublicAccountMetadata] {
        self.payer_form(kind, key)
            .map_or(&[], |form| form.choices.accounts.as_slice())
    }

    // Stored drafts can outlive the dialog that authorized their payer reads.
    fn live_payer_dialog(&self) -> Option<(DeliveryFormKind, UnshieldAssetKey)> {
        let open = self.private_action_form.as_ref()?;
        open.dialog.upgrade()?;
        Some((open.kind, open.key))
    }

    pub(in crate::root) fn form_payer(
        &self,
        chain: u64,
        id: &str,
    ) -> Option<&PublicAccountMetadata> {
        let (kind, key) = self
            .live_payer_dialog()
            .filter(|(_, key)| key.chain_id == chain)?;
        let form = self.payer_form(kind, key)?;
        if !form.expanded || form.gateway {
            return None;
        }
        form.choices.account(id)
    }

    pub(in crate::root) fn form_gas_payer_account(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> Option<&PublicAccountMetadata> {
        let form = self.payer_form(kind, key)?;
        let id = form.selected?;
        let spender = self.view_session.as_ref()?.wallet_id();
        let local = self
            .selected_self_broadcast_gas_payer_account(Some(id))
            .filter(|account| account.is_scoped_to_wallet(spender));
        let account = if form.gateway || !form.expanded {
            local?
        } else {
            let retained = form.choices.account(id)?;
            if retained.is_scoped_to_wallet(spender) {
                local.filter(|current| current.same_signer(retained))?
            } else {
                retained
            }
        };
        let sponsored = effective_self_broadcast_funding_mode(
            self.effective_chain_configs.get(key.chain_id),
            form.funding,
        ) == SelfBroadcastFundingMode::PrivateSponsorship;
        account
            .eligible_self_broadcast_payer(key.chain_id, sponsored, form.executor_wallet)
            .then_some(account)
    }

    pub(in crate::root) fn new_payer_picker(
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<PayerPicker> {
        let picker = cx.new(|cx| PayerPicker::new(window, cx));
        cx.subscribe_in(
            &picker,
            window,
            move |root, _, event, window, cx| match event {
                PayerEvent::Select(id) => {
                    if root
                        .payer_form(kind, key)
                        .is_some_and(|form| !form.gateway && form.choices.account(id).is_some())
                    {
                        root.set_self_broadcast_gas_payer(
                            kind,
                            key,
                            Some(Arc::clone(id)),
                            window,
                            cx,
                        );
                    }
                }
                PayerEvent::Expand(include) => root.set_payer_scope(kind, key, *include, cx),
            },
        )
        .detach();
        picker
    }

    pub(in crate::root) fn set_payer_scope(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        include: bool,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = self.payer_form(kind, key) else {
            return;
        };
        if !form.can_toggle_scope() || form.expanded == include {
            return;
        }
        let scope = match kind {
            DeliveryFormKind::Send => self
                .send_forms
                .get_mut(&key)
                .map(|form| &mut form.include_other_wallets),
            DeliveryFormKind::Unshield => self
                .unshield_forms
                .get_mut(&key)
                .map(|form| &mut form.include_other_wallets),
        };
        let Some(scope) = scope else { return };
        *scope = include;
        if self.sync_payer_choices(kind, key, cx) {
            self.clear_payer_outcome(kind, key);
        }
        cx.notify();
    }

    /// Clear the previous outcome on a payer edit, never on a background refresh.
    pub(in crate::root::private_action) fn clear_payer_outcome(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) {
        match kind {
            DeliveryFormKind::Send => {
                if let Some(form) = self.send_forms.get_mut(&key) {
                    form.error = None;
                    form.result = None;
                }
            }
            DeliveryFormKind::Unshield => {
                if let Some(form) = self.unshield_forms.get_mut(&key) {
                    form.error = None;
                    form.result = None;
                }
            }
        }
    }

    pub(in crate::root) fn refresh_selected_payer(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: Option<&Window>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.live_payer_dialog() != Some((kind, key)) {
            return;
        }
        let Some(form) = self.payer_form(kind, key) else {
            return;
        };
        if form.generating || form.delivery != DeliveryMode::SelfBroadcast {
            return;
        }
        if let Some(account) = self.form_gas_payer_account(kind, key) {
            self.schedule_payer_balance_refresh(
                key.chain_id,
                &account.public_account_uuid,
                window.map(Window::window_handle),
                cx,
            );
        }
    }

    /// Returns whether the signer changed, including automatic selection.
    pub(in crate::root) fn sync_payer_choices(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(form) = self.payer_form(kind, key) else {
            return false;
        };
        if form.gateway {
            return false;
        }
        let funding = effective_self_broadcast_funding_mode(
            self.effective_chain_configs.get(key.chain_id),
            form.funding,
        );
        let (choices, selected) = PayerChoices::build(
            &self.active_self_broadcast_gas_payer_accounts(key.chain_id),
            &self.additional_payers(),
            key.chain_id,
            funding == SelfBroadcastFundingMode::PrivateSponsorship,
            form.executor_wallet,
            form.expanded,
            form.selected,
        );
        let changed = form.signer_changed(&choices, selected.as_ref());
        self.apply_payer_choices(kind, key, choices, selected, changed);
        self.reconcile_payer_balances();
        self.update_payer_picker(kind, key, cx);
        if changed {
            self.debounce_sponsored_funding_estimate(kind, key, cx);
            self.refresh_selected_payer(kind, key, None, cx);
        }
        changed
    }

    fn apply_payer_choices(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        choices: PayerChoices,
        selected: Option<Arc<str>>,
        changed: bool,
    ) {
        match kind {
            DeliveryFormKind::Send => {
                let Some(form) = self.send_forms.get_mut(&key) else {
                    return;
                };
                form.payer_choices = choices;
                form.self_broadcast_gas_payer_uuid = selected;
            }
            DeliveryFormKind::Unshield => {
                let Some(form) = self.unshield_forms.get_mut(&key) else {
                    return;
                };
                form.payer_choices = choices;
                form.self_broadcast_gas_payer_uuid = selected;
                if changed {
                    form.executor_review = None;
                }
            }
        }
    }

    pub(in crate::root) fn update_payer_picker(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = self.payer_form(kind, key) else {
            return;
        };
        let accounts = &form.choices.accounts;
        let mut items =
            self_broadcast_gas_payer_select_items(accounts, key.chain_id, &cx.weak_entity());
        if form.expanded {
            for (item, account) in items.iter_mut().zip(accounts) {
                item.owner = self.gas_payer_owner_label(account).map(Arc::from);
                if let PublicAccountScope::PrivateWallet { wallet_uuid } = &account.scope {
                    item.owner_id = Some(Arc::from(wallet_uuid.as_str()));
                }
            }
            items.sort_by(|a, b| (&a.owner, &a.owner_id).cmp(&(&b.owner, &b.owner_id)));
        }
        form.picker.update(cx, |picker, cx| {
            picker.set_items(
                items,
                form.selected.map(AsRef::as_ref),
                form.expanded,
                form.choices.can_expand,
                cx,
            );
        });
    }
}

#[cfg(test)]
mod tests;
