use super::*;

/// The reviewed Public record and the spending session that may use it.
pub(crate) struct SelfBroadcastPayer<'a> {
    pub(crate) vault_store: &'a vault::DesktopVaultStore,
    pub(crate) view_session: &'a Arc<vault::DesktopViewSession>,
    pub(crate) account: &'a vault::PublicAccountMetadata,
    pub(crate) chain_id: u64,
}

impl<'a> SelfBroadcastPayer<'a> {
    pub(crate) fn for_action(
        vault_store: &'a vault::DesktopVaultStore,
        view_session: &'a Arc<vault::DesktopViewSession>,
        account: &'a vault::PublicAccountMetadata,
        chain_id: u64,
        gateway_origin: Option<&str>,
    ) -> Result<Self> {
        if gateway_origin.is_some() && !account.is_scoped_to_wallet(view_session.wallet_id()) {
            return Err(eyre!("The selected payer is unavailable to this draft."));
        }
        let payer = Self {
            vault_store,
            view_session,
            account,
            chain_id,
        };
        payer.validate()?;
        Ok(payer)
    }

    /// The spender owns the one private entry, even when another wallet pays gas.
    pub(in crate::desktop) fn private_activity(
        &self,
        kind: vault::ActivityKind,
        token: Address,
        amount: U256,
        counterparty: vault::ActivityCounterparty,
        inputs: &[Utxo],
        swap_step: bool,
    ) -> ActivitySubmission {
        ActivitySubmission::private(
            self.vault_store,
            self.view_session,
            PrivateActivity {
                chain_id: self.chain_id,
                kind,
                token,
                amount,
                counterparty,
                fee: None,
                gas_payer: Some(self.account.address),
                inputs: activity_inputs(inputs),
            },
            swap_step,
        )
    }

    fn validate(&self) -> Result<()> {
        self.vault_store.validate_self_broadcast_payer(
            self.view_session,
            self.account,
            self.chain_id,
        )?;
        Ok(())
    }

    pub(crate) async fn admit(
        self,
        vault_password: Option<&str>,
        protected_seed_session: Option<&vault::ProtectedSoftwareSeedSession>,
        spend_authorization: Option<&DesktopPrivateSpendAuthorization>,
        trezor_pin_matrix_provider: Option<HardwareTrezorPinMatrixProvider>,
        executor_owner: Option<&Arc<ExecutorOwner>>,
        client: &OperationHttpClient,
    ) -> Result<SelfBroadcastSigner<'a>> {
        let inner = if let Some(
            authorization @ DesktopPrivateSpendAuthorization::HardwareExecutor(hardware),
        ) = spend_authorization
        {
            let stealth = hardware.is_gas_payment_for(&self.account.public_account_uuid);
            Box::pin(self.admit_hardware_executor(authorization, stealth, executor_owner, client))
                .await?
        } else {
            let payer_view = self.vault_store.self_broadcast_payer_view(
                self.view_session,
                self.account,
                self.chain_id,
            )?;
            let seed = protected_seed_session.filter(|_| {
                self.account
                    .is_scoped_to_wallet(self.view_session.wallet_id())
            });
            admitted_public_signer(
                self.vault_store,
                &payer_view,
                vault_password,
                &self.account.public_account_uuid,
                seed,
                None,
                trezor_pin_matrix_provider,
                executor_owner,
                self.chain_id,
                client,
            )
            .await?
        };
        if inner.address() != self.account.address {
            return Err(eyre!(
                "selected public account signer address does not match account metadata"
            ));
        }
        Ok(SelfBroadcastSigner { inner, payer: self })
    }

    async fn admit_hardware_executor(
        &self,
        authorization: &DesktopPrivateSpendAuthorization,
        stealth: bool,
        executor_owner: Option<&Arc<ExecutorOwner>>,
        client: &OperationHttpClient,
    ) -> Result<VaultedPublicSigner> {
        if !stealth {
            return crate::public_wallet::admitted_gas_payer_signer(
                self.vault_store,
                self.view_session,
                authorization,
                self.account,
                executor_owner,
                self.chain_id,
                client,
            )
            .await;
        }
        self.validate()?;
        let owner = executor_owner
            .ok_or_else(|| eyre!("Open the owning wallet and chain before signing"))?;
        let (signer, guard) = owner
            .admit_authorized_gas_signer(self.view_session, self.account, authorization, client)
            .await?;
        Ok(VaultedPublicSigner::Executor(signer, guard))
    }
}

/// A retry or speed-up may arrive well after admission, when the account or
/// its owner is no longer active. Recheck the approved record on every attempt.
pub(crate) struct SelfBroadcastSigner<'a> {
    pub(super) inner: VaultedPublicSigner,
    payer: SelfBroadcastPayer<'a>,
}

impl SelfBroadcastSigner<'_> {
    pub(crate) async fn sign_transaction_request(
        &self,
        transaction: TransactionRequest,
        label: &str,
    ) -> Result<Vec<u8>> {
        self.payer.validate()?;
        self.inner
            .sign_transaction_request(transaction, label)
            .await
    }
}
