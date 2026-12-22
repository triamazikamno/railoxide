use super::*;
use wallet_ops::vault::PublicAccountScope;

impl WalletRoot {
    pub(in crate::root) fn set_self_broadcast_funding_mode(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        funding: SelfBroadcastFundingMode,
        cx: &mut Context<'_, Self>,
    ) {
        match kind {
            DeliveryFormKind::Send => {
                if let Some(form) = self.send_forms.get_mut(&key)
                    && !form.generating
                {
                    form.self_broadcast_funding = funding;
                    form.error = None;
                    form.result = None;
                }
            }
            DeliveryFormKind::Unshield => {
                if let Some(form) = self.unshield_forms.get_mut(&key)
                    && !form.generating
                {
                    form.self_broadcast_funding = funding;
                    form.error = None;
                    form.result = None;
                }
                self.refresh_unshield_self_broadcast_plan(key, cx);
            }
        }
        // Sponsorship offers fewer signers; an ineligible selection stays unoffered, not swapped.
        self.sync_self_broadcast_gas_payer_selects(cx);
        self.debounce_sponsored_funding_estimate(kind, key, cx);
    }

    pub(in crate::root) fn set_sponsored_incentive(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        incentive: SponsoredIncentive,
        cx: &mut Context<'_, Self>,
    ) {
        match kind {
            DeliveryFormKind::Send => {
                if let Some(form) = self.send_forms.get_mut(&key)
                    && !form.generating
                {
                    form.sponsored_incentive = incentive;
                    form.error = None;
                    form.result = None;
                }
            }
            DeliveryFormKind::Unshield => {
                if let Some(form) = self.unshield_forms.get_mut(&key)
                    && !form.generating
                {
                    form.sponsored_incentive = incentive;
                    form.error = None;
                    form.result = None;
                }
            }
        }
        self.debounce_sponsored_funding_estimate(kind, key, cx);
    }

    pub(in crate::root) fn set_sponsored_custom_incentive_from_text(
        &mut self,
        kind: DeliveryFormKind,
        key: UnshieldAssetKey,
        value: &str,
        cx: &mut Context<'_, Self>,
    ) {
        let parsed = value
            .trim()
            .parse::<u8>()
            .ok()
            .map(SponsoredIncentive::Custom)
            .filter(|incentive| incentive.percent().is_ok());
        let error = parsed.is_none().then(|| {
            Arc::<str>::from("Custom builder incentive must be an integer from 1% through 100%.")
        });
        match kind {
            DeliveryFormKind::Send => {
                if let Some(form) = self.send_forms.get_mut(&key)
                    && !form.generating
                {
                    if let Some(incentive) = parsed {
                        form.sponsored_incentive = incentive;
                    }
                    form.error = error;
                    form.result = None;
                }
            }
            DeliveryFormKind::Unshield => {
                if let Some(form) = self.unshield_forms.get_mut(&key)
                    && !form.generating
                {
                    if let Some(incentive) = parsed {
                        form.sponsored_incentive = incentive;
                    }
                    form.error = error;
                    form.result = None;
                }
            }
        }
        self.debounce_sponsored_funding_estimate(kind, key, cx);
    }

    pub(in crate::root) fn active_self_broadcast_gas_payer_accounts(
        &self,
        chain_id: u64,
    ) -> Vec<PublicAccountMetadata> {
        let accounts = self
            .public_accounts
            .iter()
            .filter(|account| {
                account.status == PublicAccountStatus::Active
                    && account.is_available_on_chain(chain_id)
            })
            .cloned();
        // Debug UI fixture: `sponsored-signers` adds a Ledger and a stealth account.
        #[cfg(debug_assertions)]
        let accounts = accounts
            .chain(crate::root::private_swap::ui_fixture_sponsored_signer_accounts(chain_id));
        accounts.collect()
    }

    pub(in crate::root) fn new_private_action_asset_select(
        &self,
        kind: DeliveryFormKind,
        chain_id: u64,
        selected_token: Address,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> (
        Entity<SelectState<SearchableVec<PrivateActionAssetSelectItem>>>,
        Vec<PrivateActionAssetSelectItem>,
    ) {
        let assets = self.private_action_asset_options(kind, chain_id);
        let items = private_action_asset_select_items(&assets);
        let selected_index = private_action_asset_select_index(&items, selected_token);
        let state_items = items.clone();
        (
            cx.new(|cx| {
                SelectState::new(SearchableVec::new(items), selected_index, window, cx)
                    .searchable(true)
            }),
            state_items,
        )
    }

    pub(in crate::root) fn sync_self_broadcast_gas_payer_selects(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) {
        for (kind, key) in self.payer_form_keys().collect::<Vec<_>>() {
            self.sync_payer_choices(kind, key, cx);
        }
    }

    fn payer_form_keys(&self) -> impl Iterator<Item = (DeliveryFormKind, UnshieldAssetKey)> {
        self.send_forms
            .keys()
            .map(|key| (DeliveryFormKind::Send, *key))
            .chain(
                self.unshield_forms
                    .keys()
                    .map(|key| (DeliveryFormKind::Unshield, *key)),
            )
    }

    pub(in crate::root) fn gas_payer_owner_label(
        &self,
        account: &PublicAccountMetadata,
    ) -> Option<&str> {
        let PublicAccountScope::PrivateWallet { wallet_uuid } = &account.scope else {
            return Some("Global");
        };
        #[cfg(debug_assertions)]
        if let Some(label) = Self::ui_fixture_payer_label(wallet_uuid) {
            return Some(label);
        }
        self.wallet_metadata
            .iter()
            .find(|wallet| wallet.wallet_uuid == *wallet_uuid)
            .map(|wallet| wallet.label.as_str())
    }

    pub(super) fn additional_payers(&self) -> Vec<PublicAccountMetadata> {
        #[cfg(debug_assertions)]
        if let Some(accounts) = Self::ui_fixture_additional_payers() {
            return accounts;
        }
        self.vault_store
            .as_ref()
            .zip(self.view_session.as_ref())
            .and_then(|(store, view)| store.additional_self_broadcast_accounts(view).ok())
            .unwrap_or_default()
    }

    pub(in crate::root) fn revalidate_sponsored_estimates_for_public_balance_change(
        &mut self,
        previous: Option<&PublicBalanceSnapshot>,
        current: &PublicBalanceSnapshot,
        cx: &mut Context<'_, Self>,
    ) {
        let changed = self
            .payer_form_keys()
            .filter(|(kind, key)| {
                key.chain_id == current.chain_id
                    && self.payer_form(*kind, *key).is_some_and(|form| {
                        form.sponsored_signer().is_some_and(|id| {
                            sponsored_signer_balance_snapshot_changed(
                                previous,
                                current,
                                key.chain_id,
                                id,
                            )
                        })
                    })
            })
            .collect::<Vec<_>>();
        for (kind, key) in changed {
            self.revalidate_sponsored_funding_estimate(kind, key, cx);
        }
    }

    pub(in crate::root) fn selected_self_broadcast_gas_payer_account(
        &self,
        selected_uuid: Option<&str>,
    ) -> Option<&PublicAccountMetadata> {
        let selected_uuid = selected_uuid?;
        self.public_accounts.iter().find(|account| {
            account.status == PublicAccountStatus::Active
                && account.public_account_uuid == selected_uuid
                && account.is_available_on_chain(self.last_evm_chain)
        })
    }
}
