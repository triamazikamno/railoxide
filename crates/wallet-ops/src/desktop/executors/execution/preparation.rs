#[allow(clippy::wildcard_imports)]
use super::*;

impl ExecutorOwner {
    /// Prepare with the same software authorization used by the private spend.
    pub async fn prepare_authorized_operation(
        &self,
        operation: ExecutorOperationId,
        delivery: ExecutorDelivery,
        authorization: &crate::DesktopPrivateSpendAuthorization,
        assets: &[ExecutorAsset],
        purpose_summary: Option<&str>,
        client: &OperationHttpClient,
    ) -> Result<PreparedExecutorOperation> {
        self.prepare_operation(
            operation,
            delivery,
            authorization,
            assets,
            purpose_summary,
            client,
        )
        .await
    }

    /// Recheck native ownership before quoting or proving an existing preparation.
    pub fn validate_preparation(
        &self,
        prepared: &PreparedExecutorOperation,
    ) -> Result<crate::vault::ExecutorRecord> {
        self.ensure_active()?;
        if let Some(recovery) = &prepared.recovery {
            let record = self.validate_recovery(recovery)?;
            if !self.closed.same_channel(&prepared.owner)
                || prepared.generation != self.generation
                || prepared.wallet_id != self.view.wallet_id()
                || prepared.operation != record.operation()
                || prepared.context.executor != recovery.source()
                || prepared.context.chain_id != self.chain.chain_id
                || prepared.context.delegate != record.delegate()
                || recovery.execution()
                    != (ExecutorRecoveryExecution::PaidExecute {
                        nonce: prepared.context.execution_nonce,
                    })
            {
                return Err(eyre!(
                    "recovery execution preparation no longer matches its owner"
                ));
            }
            return Ok(record);
        }
        let profile = self
            .chain
            .accepted_executor_profile()
            .ok_or_else(|| eyre!("executor execution is unavailable for this configuration"))?;
        // Only `prepare_sponsored_operation` builds a sponsored preparation; its fields are private.
        let profile = prepared.delivery.admit_with(profile, true)?;
        if !self.closed.same_channel(&prepared.owner)
            || prepared.generation != self.generation
            || prepared.wallet_id != self.view.wallet_id()
            || prepared.context.chain_id != profile.chain_id()
            || prepared.context.delegate != profile.delegate()
        {
            return Err(eyre!(
                "executor preparation belongs to a different wallet session"
            ));
        }
        let record = self
            .store
            .records()?
            .into_iter()
            .find(|record| record.operation() == prepared.operation)
            .ok_or_else(|| eyre!("executor reservation is unavailable"))?;
        if record.is_retired()
            || record.address() != Some(prepared.context.executor)
            || record.delegate() != prepared.context.delegate
        {
            return Err(eyre!(
                "executor preparation no longer matches its reservation"
            ));
        }
        require_unfinished_operation(&record)?;
        Ok(record)
    }

    /// Bind paid recovery to the retained identity without allocating or exposing
    /// another account. Proof and delivery code carry this same preparation.
    pub fn prepare_broadcaster_recovery_execution(
        &self,
        recovery: std::sync::Arc<PreparedExecutorRecovery>,
    ) -> Result<PreparedExecutorOperation> {
        let record = self.validate_recovery(&recovery)?;
        let ExecutorRecoveryFunding::PublicBroadcaster { candidate, .. } = recovery.funding()
        else {
            return Err(eyre!("this recovery selected another funding route"));
        };
        let ExecutorRecoveryExecution::PaidExecute { nonce } = recovery.execution() else {
            return Err(eyre!(
                "broadcaster recovery requires the current execute wrapper"
            ));
        };
        Ok(PreparedExecutorOperation {
            operation: record.operation(),
            generation: self.generation,
            wallet_id: self.view.wallet_id().to_owned(),
            owner: self.closed.clone(),
            context: ExecutorContext {
                chain_id: self.chain.chain_id,
                executor: recovery.source(),
                delegate: record.delegate(),
                execution_nonce: nonce,
            },
            delivery: ExecutorDelivery::PublicBroadcaster(candidate.clone()),
            inspection_assets: Vec::new(),
            recovery: Some(recovery),
        })
    }

    /// Reserve durably before deriving or querying the address. Failed and used
    /// reservations remain visible for recovery and never enter the free pool.
    pub async fn prepare_operation(
        &self,
        operation: ExecutorOperationId,
        delivery: ExecutorDelivery,
        authorization: &crate::DesktopPrivateSpendAuthorization,
        assets: &[ExecutorAsset],
        purpose_summary: Option<&str>,
        client: &OperationHttpClient,
    ) -> Result<PreparedExecutorOperation> {
        self.prepare_reserved_operation(
            operation,
            delivery,
            authorization,
            assets,
            OperationReservation::Operation {
                purpose_summary,
                swap_approval: None,
                destination_operation: None,
            },
            false,
            client,
        )
        .await
    }

    /// The only reservation entry that admits builder sponsorship: a sponsored Send or Unshield
    /// whose outer transaction `payer` signs.
    pub async fn prepare_sponsored_operation(
        &self,
        operation: ExecutorOperationId,
        action: crate::SponsoredActionKind,
        payer: &PublicAccountMetadata,
        authorization: &crate::DesktopPrivateSpendAuthorization,
        assets: &[ExecutorAsset],
        purpose_summary: Option<&str>,
        client: &OperationHttpClient,
    ) -> Result<PreparedExecutorOperation> {
        if !matches!(
            action,
            crate::SponsoredActionKind::Send | crate::SponsoredActionKind::Unshield
        ) {
            return Err(eyre!(
                "builder sponsorship is available only for private Send and Unshield"
            ));
        }
        self.prepare_reserved_operation(
            operation,
            ExecutorDelivery::SelfBroadcast {
                payer: Box::new(payer.clone()),
                sponsored: true,
            },
            authorization,
            assets,
            OperationReservation::Operation {
                purpose_summary,
                swap_approval: None,
                destination_operation: None,
            },
            true,
            client,
        )
        .await
    }

    pub(super) fn require_delivery_payer(
        &self,
        delivery: &ExecutorDelivery,
        authorization: &crate::DesktopPrivateSpendAuthorization,
    ) -> Result<()> {
        let hardware_native = match delivery {
            ExecutorDelivery::SelfBroadcast { payer, sponsored } => {
                if *sponsored && !crate::sponsored_signer_eligible(&payer.source) {
                    return Err(crate::SponsorshipError::SignerIneligible.into());
                }
                self.vault
                    .validate_self_broadcast_payer(&self.view, payer, self.chain.chain_id)?;
                if let crate::DesktopPrivateSpendAuthorization::HardwareExecutor(hardware) =
                    authorization
                    && !hardware.gas_payer_account()?.same_signer(payer)
                {
                    return Err(eyre!("reviewed gas payer changed"));
                }
                payer.source == PublicAccountSource::HardwareDerived
            }
            ExecutorDelivery::NativeShield { sender } => {
                self.native_shield_payer_is_hardware(*sender, authorization)?
            }
            ExecutorDelivery::PublicBroadcaster(_) | ExecutorDelivery::ManualExport => false,
        };
        if hardware_native {
            return Err(eyre!(
                "Hardware-native Public accounts cannot pay gas for executor actions. Select a software or imported payer, or a broadcaster."
            ));
        }
        Ok(())
    }

    /// Native Shield retains its address check within the spender's Public accounts only.
    fn native_shield_payer_is_hardware(
        &self,
        sender: Address,
        authorization: &crate::DesktopPrivateSpendAuthorization,
    ) -> Result<bool> {
        let accounts = self
            .vault
            .list_public_accounts_for_session(&self.view, true)?;
        if let crate::DesktopPrivateSpendAuthorization::HardwareExecutor(hardware) = authorization {
            let payer = hardware.gas_payer_account()?;
            if payer.address != sender || !accounts.iter().any(|account| account.same_signer(payer))
            {
                return Err(eyre!("reviewed gas payer changed"));
            }
        }
        Ok(accounts.iter().any(|account| {
            account.address == sender && account.source == PublicAccountSource::HardwareDerived
        }))
    }

    fn reserve_operation(
        &self,
        operation: ExecutorOperationId,
        delegate: Address,
        assets: &[ExecutorAsset],
        reservation: &OperationReservation<'_>,
    ) -> Result<crate::vault::ExecutorRecord> {
        let record = match reservation {
            OperationReservation::Operation {
                purpose_summary,
                swap_approval,
                destination_operation,
            } => self.store.reserve_with_swap_approval(
                operation,
                delegate,
                *purpose_summary,
                assets,
                swap_approval.cloned(),
                *destination_operation,
            )?,
            OperationReservation::SwapDestination(destination) => self
                .store
                .reserve_swap_destination(operation, delegate, *destination)?,
        };
        require_unfinished_operation(&record)?;
        if record.is_retired() {
            return Err(eyre!(
                "executor reservation is retired; select it through recovery"
            ));
        }
        Ok(record)
    }

    fn bind_authorized_addresses(
        &self,
        authorization: &crate::DesktopPrivateSpendAuthorization,
        operation: ExecutorOperationId,
        index: u32,
        delegate: Address,
    ) -> Result<Address> {
        let spare = self
            .store
            .reserve_spare(delegate)
            .inspect_err(|_| {
                tracing::debug!(target: LOG_TARGET,
                    "executor spare allocation deferred until the next authorized action"
                );
            })
            .ok();
        let spare_index = spare
            .as_ref()
            .and_then(|spare| spare.address().is_none().then_some(spare.index()));
        let (address, spare_address) =
            self.authorized_executor_addresses(authorization, operation, index, spare_index)?;
        self.ensure_active()?;
        self.store.bind_address(operation, address)?;
        if let Some((index, address)) = spare_index.zip(spare_address) {
            self.store.bind_spare_address(index, address)?;
        }
        self.notify_change();
        Ok(address)
    }

    async fn inspect_reserved_executor(
        &self,
        record: &crate::vault::ExecutorRecord,
        address: Address,
        assets: &[ExecutorAsset],
        client: &OperationHttpClient,
    ) -> Result<std::sync::Arc<crate::desktop::executors::spare::CheckedExecutor>> {
        if record.issued().is_empty() {
            self.unused_inspection(record.index(), address, assets, client)
                .await
        } else {
            self.while_active(inspect_for_signing(
                &self.chain,
                &self.http,
                client,
                address,
                assets,
            ))
            .await
            .map(|(inspection, observed)| {
                std::sync::Arc::new(crate::desktop::executors::spare::CheckedExecutor {
                    inspection,
                    observed,
                    revision: None,
                })
            })
        }
    }

    /// [`Self::prepare_operation`] with the reservation `reservation` describes. A reservation
    /// that already exists keeps its own approval. Builder sponsorship needs `allow_sponsored`.
    pub(in crate::desktop::executors) async fn prepare_reserved_operation(
        &self,
        operation: ExecutorOperationId,
        delivery: ExecutorDelivery,
        authorization: &crate::DesktopPrivateSpendAuthorization,
        assets: &[ExecutorAsset],
        reservation: OperationReservation<'_>,
        allow_sponsored: bool,
        client: &OperationHttpClient,
    ) -> Result<PreparedExecutorOperation> {
        self.require_executor_authorization(
            authorization,
            &crate::desktop::executors::HardwareExecutorAction::Execute(operation),
        )?;
        let guard = self.lock_activity().await;
        self.ensure_active()?;
        let profile = self
            .chain
            .accepted_executor_profile()
            .ok_or_else(|| eyre!("executor execution is unavailable for this configuration"))?;
        let profile = delivery.admit_with(profile, allow_sponsored)?;
        self.require_delivery_payer(&delivery, authorization)?;
        let record = self.reserve_operation(operation, profile.delegate(), assets, &reservation)?;
        let address = self.bind_authorized_addresses(
            authorization,
            operation,
            record.index(),
            profile.delegate(),
        )?;
        drop(guard);
        let checked = self
            .inspect_reserved_executor(&record, address, assets, client)
            .await?;
        let inspection = &checked.inspection;
        let observed = checked.observed;
        let _guard = self.lock_activity().await;
        self.ensure_active()?;
        checked.ensure_valid()?;
        self.require_delivery_payer(&delivery, authorization)?;
        let record = self.reserve_operation(operation, profile.delegate(), assets, &reservation)?;
        if record.issued().is_empty()
            && (inspection.activity() != ExecutorActivity::NoObservedActivity
                || observed.nonce() != U256::ZERO)
        {
            self.store.retire(operation)?;
            return Err(ExecutorAccountUsed { operation }.into());
        }
        Ok(PreparedExecutorOperation {
            operation,
            generation: self.generation,
            wallet_id: self.view.wallet_id().to_owned(),
            owner: self.closed.clone(),
            context: ExecutorContext {
                chain_id: profile.chain_id(),
                executor: address,
                delegate: profile.delegate(),
                execution_nonce: observed.nonce(),
            },
            delivery,
            inspection_assets: assets.to_vec(),
            recovery: None,
        })
    }
}
