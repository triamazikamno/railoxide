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

pub(in crate::root) struct GasPayerState {
    pub(in crate::root) selected_uuid: Option<Arc<str>>,
    pub(in crate::root) include_other_wallets: bool,
    pub(in crate::root) choices: PayerChoices,
    pub(in crate::root) picker: Entity<PayerPicker>,
}

impl GasPayerState {
    pub(in crate::root) fn new(
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &mut Window,
        cx: &mut Context<'_, WalletRoot>,
    ) -> Self {
        let picker = cx.new(|cx| PayerPicker::new(window, cx));
        cx.subscribe_in(
            &picker,
            window,
            move |root, _, event, window, cx| match event {
                PayerEvent::Select(id) => {
                    if root.payer_form(kind, key).is_some_and(|form| {
                        !form.gateway && form.payer.choices.account(id).is_some()
                    }) {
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
        Self {
            selected_uuid: None,
            include_other_wallets: false,
            choices: PayerChoices::default(),
            picker,
        }
    }

    /// Re-entering Self-broadcast retains only a signer still offered in the picker.
    pub(in crate::root) fn select_on_open(&mut self) {
        let accounts = &self.choices.accounts;
        self.selected_uuid = normalized_self_broadcast_gas_payer_uuid(
            self.selected_uuid.as_ref(),
            accounts,
            accounts,
        );
    }

    fn signer_changed(&self, choices: &PayerChoices, selected: Option<&Arc<str>>) -> bool {
        if self.selected_uuid.as_ref() != selected {
            return true;
        }
        let Some(id) = selected else { return false };
        match (self.choices.account(id), choices.account(id)) {
            (Some(previous), Some(now)) => !previous.same_signer(now),
            (None, None) => false,
            _ => true,
        }
    }
}

pub(super) struct PayerForm<'a> {
    payer: &'a GasPayerState,
    gateway: bool,
    generating: bool,
    delivery: DeliveryMode,
    funding: SelfBroadcastFundingMode,
    executor_wallet: Option<WalletSource>,
}

impl PayerForm<'_> {
    const fn can_toggle_scope(&self) -> bool {
        !self.gateway
            && !self.generating
            && (self.payer.include_other_wallets || self.payer.choices.can_expand)
    }

    fn is_sponsored(&self, root: &WalletRoot, chain_id: u64) -> bool {
        effective_self_broadcast_funding_mode(
            root.effective_chain_configs.get(chain_id),
            self.funding,
        ) == SelfBroadcastFundingMode::PrivateSponsorship
    }

    pub(super) fn sponsored_signer(&self) -> Option<&str> {
        match (self.delivery, self.funding, self.generating) {
            (DeliveryMode::SelfBroadcast, SelfBroadcastFundingMode::PrivateSponsorship, false) => {
                self.payer.selected_uuid.as_deref()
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
        let source = self.selected_view_session()?.source();
        if !source.supports_spending() {
            return None;
        }
        match kind {
            DeliveryFormKind::Send => {
                let form = self.send_forms.get(&key)?;
                Some(PayerForm {
                    payer: &form.gas_payer,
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
                    payer: &form.gas_payer,
                    gateway: form.gateway_execution.is_some(),
                    generating: form.generating,
                    delivery: form.delivery_mode,
                    funding: form.self_broadcast_funding,
                    executor_wallet: (form.unwrap || form.native_top_up_enabled).then_some(source),
                })
            }
        }
    }

    fn gas_payer_mut(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> Option<&mut GasPayerState> {
        match kind {
            DeliveryFormKind::Send => Some(&mut self.send_forms.get_mut(&key)?.gas_payer),
            DeliveryFormKind::Unshield => Some(&mut self.unshield_forms.get_mut(&key)?.gas_payer),
        }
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
        if !form.payer.include_other_wallets || form.gateway {
            return None;
        }
        form.payer.choices.account(id)
    }

    pub(in crate::root) fn form_gas_payer_account(
        &self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
    ) -> Option<&PublicAccountMetadata> {
        let form = self.payer_form(kind, key)?;
        let id = form.payer.selected_uuid.as_deref()?;
        let spender = self.view_session.as_ref()?.wallet_id();
        let local = self
            .selected_self_broadcast_gas_payer_account(Some(id))
            .filter(|account| account.is_scoped_to_wallet(spender));
        let account = if form.gateway || !form.payer.include_other_wallets {
            local?
        } else {
            let retained = form.payer.choices.account(id)?;
            if retained.is_scoped_to_wallet(spender) {
                local.filter(|current| current.same_signer(retained))?
            } else {
                retained
            }
        };
        account
            .eligible_self_broadcast_payer(
                key.chain_id,
                form.is_sponsored(self, key.chain_id),
                form.executor_wallet,
            )
            .then_some(account)
    }

    pub(in crate::root) fn set_self_broadcast_gas_payer(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        public_account_uuid: Option<Arc<str>>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = self.payer_form(kind, key) else {
            return;
        };
        if form.generating || form.payer.selected_uuid == public_account_uuid {
            return;
        }
        let Some(payer) = self.gas_payer_mut(kind, key) else {
            return;
        };
        payer.selected_uuid = public_account_uuid;
        self.clear_payer_outcome(kind, key);
        self.update_payer_picker(kind, key, cx);
        self.payer_changed(kind, key, Some(window), cx);
    }

    pub(in crate::root) fn choose_random_self_broadcast_gas_payer(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = self.payer_form(kind, key) else {
            return;
        };
        let candidates = self
            .random_payer_candidates(
                &form.payer.choices.accounts,
                form.payer.selected_uuid.as_deref(),
                key.chain_id,
                form.is_sponsored(self, key.chain_id),
            )
            .collect::<Vec<_>>();
        let Some(account) = candidates.choose(&mut rand::rng()) else {
            return;
        };
        let account_uuid = Arc::from(account.public_account_uuid.as_str());
        self.set_self_broadcast_gas_payer(kind, key, Some(account_uuid), window, cx);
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
        if !form.can_toggle_scope() || form.payer.include_other_wallets == include {
            return;
        }
        let Some(payer) = self.gas_payer_mut(kind, key) else {
            return;
        };
        payer.include_other_wallets = include;
        if self.sync_payer_choices(kind, key, cx) {
            self.clear_payer_outcome(kind, key);
        }
        cx.notify();
    }

    fn payer_changed(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        window: Option<&Window>,
        cx: &mut Context<'_, Self>,
    ) {
        if kind == DeliveryFormKind::Unshield
            && let Some(form) = self.unshield_forms.get_mut(&key)
        {
            form.executor_review = None;
        }
        self.debounce_sponsored_funding_estimate(kind, key, cx);
        self.refresh_selected_payer(kind, key, window, cx);
    }

    /// Clear the previous outcome on a payer edit, never on a background refresh.
    fn clear_payer_outcome(&mut self, kind: DeliveryFormKind, key: UnshieldAssetKey) {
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
        let (choices, selected) = PayerChoices::build(
            &self.active_self_broadcast_gas_payer_accounts(key.chain_id),
            &self.additional_payers(),
            key.chain_id,
            form.is_sponsored(self, key.chain_id),
            form.executor_wallet,
            form.payer.include_other_wallets,
            form.payer.selected_uuid.as_ref(),
        );
        let Some(payer) = self.gas_payer_mut(kind, key) else {
            return false;
        };
        let changed = payer.signer_changed(&choices, selected.as_ref());
        payer.choices = choices;
        payer.selected_uuid = selected;
        self.reconcile_payer_balances();
        self.update_payer_picker(kind, key, cx);
        if changed {
            self.payer_changed(kind, key, None, cx);
        }
        changed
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
        let accounts = &form.payer.choices.accounts;
        let mut items =
            self_broadcast_gas_payer_select_items(accounts, key.chain_id, &cx.weak_entity());
        if form.payer.include_other_wallets {
            for (item, account) in items.iter_mut().zip(accounts) {
                item.owner = self.gas_payer_owner_label(account).map(Arc::from);
                if let PublicAccountScope::PrivateWallet { wallet_uuid } = &account.scope {
                    item.owner_id = Some(Arc::from(wallet_uuid.as_str()));
                }
            }
            items.sort_by(|a, b| (&a.owner, &a.owner_id).cmp(&(&b.owner, &b.owner_id)));
        }
        form.payer.picker.update(cx, |picker, cx| {
            picker.set_items(
                items,
                form.payer.selected_uuid.as_deref(),
                form.payer.include_other_wallets,
                form.payer.choices.can_expand,
                cx,
            );
        });
    }
}

#[cfg(test)]
mod tests;
