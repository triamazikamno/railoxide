#[allow(clippy::wildcard_imports)]
use super::*;

/// The stealth accounts an `accounts`, `setup:replaced` or stealth-origin `refund:` mode shows
/// in place of the wallet's own, synthesized once. `None` in every other mode.
pub(in crate::root) fn stealth_accounts() -> Option<Vec<ExecutorRecord>> {
    static ACCOUNTS: OnceLock<Vec<ExecutorRecord>> = OnceLock::new();
    if matches!(mode(), Some(Mode::Setup(Setup::Replaced))) {
        return replaced_accounts().map(|(swap, retired)| vec![swap.clone(), retired.clone()]);
    }
    let shows = match mode() {
        Some(Mode::Accounts) => true,
        Some(Mode::Refund(refund)) => refund.stealth_origin(),
        _ => false,
    };
    shows.then(|| {
        ACCOUNTS
            .get_or_init(|| {
                let accounts = staged_accounts();
                if accounts.len() != 3 {
                    tracing::warn!(target: LOG_TARGET,"the debug UI fixture couldn't synthesize its stealth accounts");
                }
                accounts
            })
            .clone()
    })
}

/// The payload `hash` signed at `nonce`, handed off in `transaction` when it has one. Its
/// calldata does not decode, so each payload is an action of its own.
pub(super) fn staged_payload(
    nonce: u64,
    hash: u8,
    purpose: ExecutorPayloadPurpose,
    transaction: Option<u8>,
) -> Option<serde_json::Value> {
    let signed = BlockNumHash::new(402_118_900, B256::repeat_byte(0xb4));
    let mut payload = serde_json::to_value(IssuedExecutorPayload::new(
        U256::from(nonce),
        Address::repeat_byte(0x5d),
        B256::repeat_byte(hash),
        purpose,
        ExecutorPayloadContext::new(
            Bytes::new(),
            ExecutorNonceObservation::new(signed, U256::from(nonce)),
            Vec::new(),
        ),
    ))
    .ok()?;
    payload["transaction_hashes"] = serde_json::json!(
        transaction
            .map(B256::repeat_byte)
            .into_iter()
            .collect::<Vec<_>>()
    );
    Some(payload)
}

/// The accounts of the `accounts` mode, decoded from the JSON a stored record has. An
/// account that fails to decode is left out.
fn staged_accounts() -> Vec<ExecutorRecord> {
    use ExecutorPayloadPurpose::{Operation, Recovery, SwapPreHook};
    const READ_AT: u64 = 402_119_640;
    let now = now_unix();
    let delegate = Address::repeat_byte(0x5d);
    let account = |index: u32,
                   address: u8,
                   consumed: u64,
                   issued: Vec<Option<serde_json::Value>>|
     -> Option<serde_json::Value> {
        Some(serde_json::json!({
            "version": 1, "derivation": "Railgun7702V1", "origin": "Reserved",
            "operation": ExecutorOperationId::random().ok()?, "index": index,
            "address": Address::repeat_byte(address), "delegate": delegate, "retired": false,
            "created_at": now.saturating_sub(3_600),
            "issued": issued.into_iter().collect::<Option<Vec<_>>>()?,
            "nonce_watermark": ExecutorNonceWatermark::new(U256::from(consumed), READ_AT),
        }))
    };
    // The swap's order expired, with its pre-hook recorded as executed at nonce 1.
    let swap = || {
        let mut uid = [0_u8; 56];
        uid[52..].copy_from_slice(&u32::try_from(now.saturating_sub(600)).ok()?.to_be_bytes());
        let mut swap = account(
            7,
            0x3b,
            3,
            vec![
                staged_payload(0, 0xb0, Operation, Some(0xc0)),
                staged_payload(1, 0xb1, SwapPreHook, None),
                staged_payload(1, 0xb2, Recovery, Some(0xc2)),
                staged_payload(2, 0xb3, Recovery, Some(0xc3)),
                staged_payload(2, 0xb4, Recovery, None),
                staged_payload(3, 0xb5, Recovery, Some(0xc5)),
            ],
        )?;
        swap["swap"] = serde_json::json!({
            "terms": SwapTerms::new(
                Address::repeat_byte(0x11),
                Address::ZERO,
                SwapRecipient::new(U256::ONE, [0; 32]),
                B256::repeat_byte(0xb0),
            ),
            "proof": SwapProof::new(B256::repeat_byte(0xb6), Vec::new()),
            "orders": [{
                "attempt": 0, "uid": alloy::hex::encode_prefixed(uid),
                "delivery": SwapDelivery::External { receiver: Address::repeat_byte(0x42) },
                "bounds": {
                    "sell_amount": "0x5af3107a4000", "buy_amount": "0x5af3107a4000",
                    "private_minimum": "0x5af3107a4000", "shield_fee_bps": "0x0",
                    "slippage_bps": 50, "pre_hook_gas_limit": 0, "post_hook_gas_limit": 0,
                    "anchors": []
                },
                "pre_hook": { "nonce": U256::ONE, "payload": B256::repeat_byte(0xb1) },
                "post_hook": null, "invalidates": null,
                "observations": SwapOrderObservations {
                    pre_hook_executed: Some(SwapObservation {
                        block: BlockNumHash::new(READ_AT - 80, B256::repeat_byte(0xb7)),
                        transaction_hash: None,
                    }),
                    ..Default::default()
                },
            }],
        });
        Some(swap)
    };
    let operation = || {
        let mut operation = account(
            8,
            0x3c,
            1,
            vec![staged_payload(0, 0xa0, Operation, Some(0xc8))],
        )?;
        operation["purpose_summary"] = serde_json::json!(format!(
            "Unshield 0.001 WETH → {} (unwrap)",
            Address::repeat_byte(0x42)
        ));
        Some(operation)
    };
    // A settled native shield, hidden as one is once its Shield event is proven.
    let native_shield = || {
        let mut shield = account(
            9,
            0x3d,
            1,
            vec![staged_payload(0, 0xa1, Operation, Some(0xc9))],
        )?;
        shield["purpose_summary"] = serde_json::json!(
            "Shield 0.01 ETH → 0zk1qy4v02p5zkq0zfpaxhz79j5tslrv8c44d80d8jr2fuecrtxlp8lemrv7j6fe3z53ll0jm7u592n0hr8elesd0xzv6y9jpdvsyln80m95jcxhvnmagfqg5p6e9mp"
        );
        shield["hidden"] = serde_json::json!(true);
        Some(shield)
    };
    [swap(), operation(), native_shield()]
        .into_iter()
        .flatten()
        .filter_map(|account| serde_json::from_value(account).ok())
        .collect()
}

impl Refund {
    /// Whether the origin is the first stealth account of the `accounts` mode, whose accounts
    /// Stealth accounts then shows.
    const fn stealth_origin(self) -> bool {
        !matches!(
            self,
            Self::Checking
                | Self::Available
                | Self::Unknown
                | Self::Inactive
                | Self::Unresolved
                | Self::SwapNew
                | Self::PublicUnshield
        )
    }

    /// Whether the case shows a refund from the `ready` state as submitted.
    const fn submitted(self) -> bool {
        matches!(
            self,
            Self::Submitting | Self::Confirmed | Self::Reverted | Self::Unobserved
        )
    }

    /// The stand-in transaction hash of a submitted refund.
    pub(super) fn tx_hash(self) -> Option<String> {
        self.submitted().then(|| format!("0x{}", "7a".repeat(32)))
    }

    /// The closing outcome of a closing-state case.
    pub(super) fn closing(self) -> Option<wallet_ops::SelfBroadcastTxOutcome> {
        let tx_hash = self.tx_hash()?;
        let receipt = |status| {
            wallet_ops::SelfBroadcastTxOutcome::Receipt(wallet_ops::SelfBroadcastReceipt {
                receipt: wallet_ops::TxReceiptOutput {
                    tx_hash: tx_hash.clone(),
                    status,
                    block_number: 21_480_203,
                    gas_used: 412_000,
                    contract_address: None,
                },
                executor: None,
            })
        };
        match self {
            Self::Confirmed => Some(receipt(true)),
            Self::Reverted => Some(receipt(false)),
            Self::Unobserved => Some(wallet_ops::SelfBroadcastTxOutcome::InclusionUnobserved {
                tx_hash: tx_hash.clone(),
            }),
            _ => None,
        }
    }
}

/// The amount of a `refund:` mode's blocked Shield, as its row would show it.
pub(super) const REFUND_AMOUNT: &str = "1,250.00 USDC";

/// The stealth origin of a `refund:` mode: the first account Stealth accounts shows, so the
/// dialog's actions find its row. Its operation, index and address.
pub(super) fn refund_stealth_origin() -> Option<(ExecutorOperationId, u32, Option<Address>)> {
    let account = stealth_accounts()?.into_iter().next()?;
    Some((account.operation(), account.index(), account.address()))
}

/// The record of `operation` when it is the `refund:swap` mode's stealth origin, which the
/// swap form reuses although the wallet's store doesn't hold it. `None` in every other mode.
pub(in crate::root::private_swap) fn refund_swap_record(
    operation: ExecutorOperationId,
) -> Option<&'static ExecutorRecord> {
    static ACCOUNTS: OnceLock<Option<Vec<ExecutorRecord>>> = OnceLock::new();
    if !matches!(mode(), Some(Mode::Refund(Refund::Swap))) {
        return None;
    }
    ACCOUNTS
        .get_or_init(stealth_accounts)
        .as_ref()?
        .iter()
        .find(|record| record.operation() == operation)
}

/// The case of the `refund:` mode whose blocked Shield is `utxo_id`.
pub(super) fn refund_for(utxo_id: BlockedShieldRescueUtxoId) -> Option<Refund> {
    match mode()? {
        Mode::Refund(refund) if utxo_id == REFUND_UTXO => Some(refund),
        _ => None,
    }
}

/// The gas check a `refund:` mode's dialog shows, completed at 09:58 today: 0.0006 ETH
/// needed, and a balance of 0 or 0.0001 short of it, or 0.0009 or 0.0016 ready. `None` for a
/// case whose Gas step isn't checked.
pub(super) fn refund_gas(refund: Refund) -> Option<crate::root::utxo::BlockedShieldRefundGasState> {
    const TEN_THOUSANDTH: u64 = 100_000_000_000_000;
    let balance = match refund {
        Refund::Unshield | Refund::Swap | Refund::External => 0,
        Refund::SwapNew | Refund::PublicUnshield => 1,
        Refund::AddToPublic
        | Refund::Ready
        | Refund::Submitting
        | Refund::Confirmed
        | Refund::Reverted
        | Refund::Unobserved => 9,
        Refund::SwapUnsettled => 16,
        _ => return None,
    };
    let checked_at = chrono::Local::now()
        .date_naive()
        .and_hms_opt(9, 58, 0)?
        .and_local_timezone(chrono::Local)
        .earliest()?;
    Some(crate::root::utxo::BlockedShieldRefundGasState::Checked(
        crate::root::utxo::BlockedShieldRefundGasCheck {
            readiness: wallet_ops::BlockedShieldRefundGasReadiness {
                balance: U256::from(balance * TEN_THOUSANDTH),
                estimate: U256::from(6 * TEN_THOUSANDTH),
                quote: wallet_ops::SelfBroadcastGasFeeQuote {
                    observed_fee_model: None,
                    rpc_gas_price: 1,
                    current_base_fee_per_gas: None,
                    suggested_max_fee_per_gas: 1,
                    suggested_max_priority_fee_per_gas: 1,
                },
            },
            checked_at: checked_at.into(),
        },
    ))
}

/// The funding a `refund:` mode's Gas step offers for the shortfall of `gas`. `None` for a
/// case that offers none.
pub(super) fn refund_funding(
    refund: Refund,
    gas: &crate::root::utxo::BlockedShieldRefundGasState,
) -> Option<crate::root::utxo::BlockedShieldRefundFundingState> {
    use crate::root::utxo::BlockedShieldRefundFunding;
    let target = gas.last_check()?.readiness.funding_target();
    let funding = match refund {
        Refund::Unshield | Refund::PublicUnshield => {
            BlockedShieldRefundFunding::Unshield { target }
        }
        Refund::Swap => {
            let (operation, index, _) = refund_stealth_origin()?;
            BlockedShieldRefundFunding::Swap {
                target,
                reuse: Some((operation, index)),
            }
        }
        Refund::SwapNew => BlockedShieldRefundFunding::Swap {
            target,
            reuse: None,
        },
        _ => return None,
    };
    Some(crate::root::utxo::BlockedShieldRefundFundingState {
        funding,
        failure: None,
    })
}

/// The refund dialog's inputs for the blocked Shield `utxo_id` of a `refund:` mode, with what
/// its missing row and local data would give: its amount, a row that qualifies, a stealth
/// origin in Public for `ready` and the submitted refunds, and the swap Add to Public waits for in `swap-unsettled`.
/// Other inputs pass through.
pub(in crate::root) fn refund_step_inputs(
    utxo_id: BlockedShieldRescueUtxoId,
    inputs: crate::root::utxo::BlockedShieldRefundStepInputs<'_>,
) -> crate::root::utxo::BlockedShieldRefundStepInputs<'_> {
    let Some(refund) = refund_for(utxo_id) else {
        return inputs;
    };
    crate::root::utxo::BlockedShieldRefundStepInputs {
        amount: Some(REFUND_AMOUNT.to_owned()),
        row_qualifies: true,
        public_stealth_index: refund_stealth_origin()
            .filter(|_| matches!(refund, Refund::Ready) || refund.submitted())
            .map(|(_, index, _)| index),
        registration_wait: matches!(refund, Refund::SwapUnsettled)
            .then_some(crate::root::private_swap::SwapUseWait::Unsettled),
        ..inputs
    }
}

/// What the refund dialog shows for the blocked Shield of a `refund:` mode. `None` for any
/// other Shield, in every other mode, and in a stealth-origin case without its staged
/// accounts.
pub(in crate::root) fn refund_dialog_state(
    utxo_id: BlockedShieldRescueUtxoId,
) -> Option<BlockedShieldRefundDialogState> {
    let refund = refund_for(utxo_id)?;
    let unheld = Some(Address::repeat_byte(0x4e));
    let available = |origin: Option<Address>, label: Option<&str>| {
        Some(BlockedShieldRefundDialogState::Available(
            BlockedShieldRescueInfo {
                eligible: true,
                disabled_reason: None,
                origin_address: origin.map(|origin| origin.to_checksum(None)),
                public_account_uuid: Some("ui-fixture".to_owned()),
                public_account_label: label.map(ToOwned::to_owned),
            },
        ))
    };
    // Each reason repeats the sentence wallet-ops gives that case.
    let (reason, blocker, origin) = match refund {
        Refund::Checking => return Some(BlockedShieldRefundDialogState::Checking),
        Refund::Available | Refund::SwapNew | Refund::PublicUnshield => {
            return available(unheld, Some("Savings"));
        }
        Refund::Ready
        | Refund::Submitting
        | Refund::Confirmed
        | Refund::Reverted
        | Refund::Unobserved => return available(refund_stealth_origin()?.2, None),
        Refund::Unknown => (
            "The Shield came from an account that isn't in this wallet.".to_owned(),
            Some(BlockedShieldRescueBlocker::OriginUnknown),
            unheld,
        ),
        Refund::Stealth
        | Refund::Unshield
        | Refund::Swap
        | Refund::External
        | Refund::AddToPublic
        | Refund::SwapUnsettled => {
            let (operation, index, address) = refund_stealth_origin()?;
            (
                format!("The Shield came from stealth account #{index}, which isn't in Public."),
                Some(BlockedShieldRescueBlocker::OriginStealth { operation, index }),
                address,
            )
        }
        Refund::Inactive => (
            "The Shield came from Public account \"Savings\", which is inactive.".to_owned(),
            Some(BlockedShieldRescueBlocker::OriginInactive {
                public_account_uuid: "ui-fixture".to_owned(),
                label: Some("Savings".to_owned()),
            }),
            unheld,
        ),
        Refund::Unresolved => (
            "Couldn't read the Shield transaction. Check the connection and try again.".to_owned(),
            None,
            None,
        ),
    };
    Some(BlockedShieldRefundDialogState::Unavailable {
        info: BlockedShieldRescueInfo {
            eligible: false,
            disabled_reason: Some(reason),
            origin_address: origin.map(|origin| origin.to_checksum(None)),
            public_account_uuid: None,
            public_account_label: None,
        },
        blocker,
    })
}
