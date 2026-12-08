use super::helpers::*;
use crate::BlockedShieldRescueBlocker;
use crate::desktop::executors::Transfer;
use alloy::rpc::types::Log;
use alloy::sol_types::SolEvent as _;

const TOKEN: u8 = 0x11;
const RAILGUN: u8 = 0x22;
const RELAY_ADAPT: u8 = 0x33;
const HISTORICAL_RELAY_ADAPT: u8 = 0x34;

fn transfer_log(token: Address, from: Address, to: Address, value: u64) -> Log {
    Log {
        inner: alloy::primitives::Log {
            address: token,
            data: Transfer {
                from,
                to,
                value: U256::from(value),
            }
            .encode_log_data(),
        },
        ..Log::default()
    }
}

/// The funding account of a Shield of 5 `TOKEN` in a receipt holding `logs`. The history ends
/// with the current legacy contract, as the deployment's does.
fn funding_account(logs: &[Log], from: Address) -> Option<Address> {
    crate::shield_funding_account(
        logs,
        address(TOKEN),
        uint!(5_U256),
        address(RAILGUN),
        &[address(HISTORICAL_RELAY_ADAPT), address(RELAY_ADAPT)],
        from,
    )
}

#[test]
fn shield_funding_account_is_the_sender_for_an_own_account_shield() {
    let sender = address(0xaa);
    let logs = [transfer_log(address(TOKEN), sender, address(RAILGUN), 5)];

    assert_eq!(funding_account(&logs, sender), Some(sender));
}

#[test]
fn shield_funding_account_is_the_delegated_account_not_the_sender() {
    let solver = address(0xaa);
    let stealth = address(0xbb);
    let logs = [
        // Transfers of another token, or to another recipient, do not fund this Shield.
        transfer_log(address(0x12), solver, address(RAILGUN), 5),
        transfer_log(address(TOKEN), solver, stealth, 5),
        transfer_log(address(TOKEN), stealth, address(RAILGUN), 5),
    ];

    assert_eq!(funding_account(&logs, solver), Some(stealth));
}

#[test]
fn shield_funding_account_is_the_sender_through_a_shared_relay_adapt() {
    let sender = address(0xaa);

    for relay_adapt in [address(RELAY_ADAPT), address(HISTORICAL_RELAY_ADAPT)] {
        let logs = [transfer_log(
            address(TOKEN),
            relay_adapt,
            address(RAILGUN),
            5,
        )];

        assert_eq!(funding_account(&logs, sender), Some(sender));
    }
}

#[test]
fn shield_funding_account_is_the_sender_without_a_matching_transfer() {
    let sender = address(0xaa);
    let logs = [transfer_log(address(TOKEN), sender, address(0xcc), 5)];

    assert_eq!(funding_account(&logs, sender), Some(sender));
}

#[test]
fn shield_funding_account_separates_two_funders_by_value() {
    let sender = address(0xaa);
    let funder = address(0xbb);
    let logs = [
        transfer_log(address(TOKEN), address(0xcc), address(RAILGUN), 7),
        transfer_log(address(TOKEN), funder, address(RAILGUN), 5),
    ];

    assert_eq!(funding_account(&logs, sender), Some(funder));
}

#[test]
fn shield_funding_account_is_unresolved_for_two_funders_of_equal_value() {
    let logs = [
        transfer_log(address(TOKEN), address(0xcc), address(RAILGUN), 5),
        transfer_log(address(TOKEN), address(0xbb), address(RAILGUN), 5),
    ];

    assert_eq!(funding_account(&logs, address(0xaa)), None);
}

#[test]
fn blocked_shield_rescue_eligibility_names_a_stealth_origin_outside_public() {
    let origin = address(0xaa);
    let operation = crate::vault::ExecutorOperationId::random().expect("operation id");
    let stealth_accounts = [(origin, operation, 7)];

    let eligibility = crate::blocked_shield_rescue_eligibility_for_resolved_origin(
        origin,
        &[],
        &stealth_accounts,
    );

    assert!(!eligibility.eligible);
    assert_eq!(eligibility.origin_address, Some(origin));
    assert_eq!(
        eligibility.blocker,
        Some(BlockedShieldRescueBlocker::OriginStealth {
            operation,
            index: 7
        })
    );

    // An inactive Public account at the same address is the blocker, not the stealth record.
    let inactive = crate::blocked_shield_rescue_eligibility_for_resolved_origin(
        origin,
        &[public_account(
            "pub-1",
            origin,
            crate::vault::PublicAccountStatus::Inactive,
        )],
        &stealth_accounts,
    );

    assert!(matches!(
        inactive.blocker,
        Some(BlockedShieldRescueBlocker::OriginInactive { .. })
    ));
}

#[test]
fn blocked_shield_rescue_eligibility_accepts_a_stealth_origin_added_to_public() {
    let origin = address(0xaa);
    let operation = crate::vault::ExecutorOperationId::random().expect("operation id");

    let eligibility = crate::blocked_shield_rescue_eligibility_for_resolved_origin(
        origin,
        &[public_account(
            "pub-1",
            origin,
            crate::vault::PublicAccountStatus::Active,
        )],
        &[(origin, operation, 7)],
    );

    assert!(eligibility.eligible);
    assert_eq!(eligibility.public_account_uuid.as_deref(), Some("pub-1"));
}

#[test]
fn blocked_shield_rescue_eligibility_accepts_matched_origin_account() {
    let token = address(0x11);
    let origin = address(0xaa);
    let blocked = blocked_shield_utxo(token, 5, 0, 1);
    let id = rescue_utxo_id(&blocked);
    let candidate = crate::blocked_shield_rescue_candidate_from_records(
        &[blocked],
        &WalletPendingOverlay::default(),
        &id,
    );
    let eligibility = crate::blocked_shield_rescue_eligibility_for_origin(
        Some(origin),
        &[public_account(
            "pub-1",
            origin,
            crate::vault::PublicAccountStatus::Active,
        )],
    );

    assert!(candidate.is_some());
    assert!(eligibility.eligible);
    assert_eq!(eligibility.origin_address, Some(origin));
    assert_eq!(eligibility.public_account_uuid.as_deref(), Some("pub-1"));
    assert!(eligibility.disabled_reason.is_none());
}

#[test]
fn blocked_shield_rescue_eligibility_requires_origin_account() {
    let origin = address(0xaa);
    let account = public_account("pub-1", origin, crate::vault::PublicAccountStatus::Inactive);

    let missing = crate::blocked_shield_rescue_eligibility_for_origin(Some(origin), &[]);
    let inactive = crate::blocked_shield_rescue_eligibility_for_origin(
        Some(origin),
        std::slice::from_ref(&account),
    );

    assert!(!missing.eligible);
    assert_eq!(missing.origin_address, Some(origin));
    assert_eq!(
        missing.blocker,
        Some(BlockedShieldRescueBlocker::OriginUnknown)
    );
    assert!(!inactive.eligible);
    assert_eq!(
        inactive.blocker,
        Some(BlockedShieldRescueBlocker::OriginInactive {
            public_account_uuid: account.public_account_uuid,
            label: account.label,
        })
    );
}

#[test]
fn blocked_shield_rescue_eligibility_reports_unresolved_origin() {
    let eligibility = crate::blocked_shield_rescue_eligibility_for_origin(None, &[]);

    assert!(!eligibility.eligible);
    assert_eq!(eligibility.origin_address, None);
    assert!(eligibility.blocker.is_none());
}

#[test]
fn blocked_shield_rescue_candidate_rejects_ineligible_utxos() {
    let token = address(0x11);
    let blocked = blocked_shield_utxo(token, 5, 0, 1);
    let blocked_id = rescue_utxo_id(&blocked);
    let transact = utxo(token, 5, 0, 2);
    let transact_id = rescue_utxo_id(&transact);
    let shield = utxo_with_kind(token, 5, 0, 3, UtxoCommitmentKind::Shield);
    let shield_id = rescue_utxo_id(&shield);
    let mut spent = blocked_shield_utxo(token, 5, 0, 4);
    let spent_id = rescue_utxo_id(&spent);
    spent.spent = Some(source(9));
    let pending_overlay = WalletPendingOverlay {
        pending_spent: vec![WalletPendingSpent {
            tree: blocked.utxo.tree,
            position: blocked.utxo.position,
            stable_identity: None,
            tx_hash: Some(FixedBytes::from([0x99; 32])),
            block_number: Some(20),
            block_timestamp: Some(1_700_000_020),
        }],
        ..WalletPendingOverlay::default()
    };

    assert!(
        crate::blocked_shield_rescue_candidate_from_records(
            std::slice::from_ref(&blocked),
            &WalletPendingOverlay::default(),
            &blocked_id,
        )
        .is_some()
    );
    assert!(
        crate::blocked_shield_rescue_candidate_from_records(
            &[blocked],
            &pending_overlay,
            &blocked_id,
        )
        .is_none()
    );
    assert!(
        crate::blocked_shield_rescue_candidate_from_records(
            &[transact],
            &WalletPendingOverlay::default(),
            &transact_id,
        )
        .is_none()
    );
    assert!(
        crate::blocked_shield_rescue_candidate_from_records(
            &[shield],
            &WalletPendingOverlay::default(),
            &shield_id,
        )
        .is_none()
    );
    assert!(
        crate::blocked_shield_rescue_candidate_from_records(
            &[spent],
            &WalletPendingOverlay::default(),
            &spent_id,
        )
        .is_none()
    );
}

#[test]
fn blocked_shield_rescue_plan_accepts_exact_single_utxo_unshield() {
    let token = address(0x11);
    let origin = address(0xaa);
    let blocked = blocked_shield_utxo(token, 5, 0, 1);
    let id = rescue_utxo_id(&blocked);
    let plan = rescue_plan_for_test(&blocked.utxo, token, uint!(5_U256), origin, None, None);

    crate::validate_blocked_shield_rescue_plan(&plan, &id, token, uint!(5_U256), origin)
        .expect("valid rescue plan");
}

#[test]
fn blocked_shield_rescue_plan_rejects_additional_private_inputs() {
    let token = address(0x11);
    let origin = address(0xaa);
    let blocked = blocked_shield_utxo(token, 5, 0, 1);
    let extra = blocked_shield_utxo(token, 1, 0, 2);
    let id = rescue_utxo_id(&blocked);
    let plan = rescue_plan_for_test(
        &blocked.utxo,
        token,
        uint!(5_U256),
        origin,
        Some(extra.utxo),
        None,
    );

    assert!(
        crate::validate_blocked_shield_rescue_plan(&plan, &id, token, uint!(5_U256), origin)
            .is_err()
    );
}

#[test]
fn blocked_shield_rescue_plan_rejects_partial_amount() {
    let token = address(0x11);
    let origin = address(0xaa);
    let blocked = blocked_shield_utxo(token, 5, 0, 1);
    let id = rescue_utxo_id(&blocked);
    let plan = rescue_plan_for_test(&blocked.utxo, token, uint!(4_U256), origin, None, None);

    assert!(
        crate::validate_blocked_shield_rescue_plan(&plan, &id, token, uint!(5_U256), origin)
            .is_err()
    );
}

#[test]
fn blocked_shield_rescue_plan_rejects_private_change_outputs() {
    let token = address(0x11);
    let origin = address(0xaa);
    let blocked = blocked_shield_utxo(token, 5, 0, 1);
    let id = rescue_utxo_id(&blocked);
    let plan = rescue_plan_for_test(
        &blocked.utxo,
        token,
        uint!(5_U256),
        origin,
        None,
        Some(uint!(1_U256)),
    );

    assert!(
        crate::validate_blocked_shield_rescue_plan(&plan, &id, token, uint!(5_U256), origin)
            .is_err()
    );
}

#[test]
fn blocked_shield_rescue_rejects_mismatched_gas_payer() {
    assert_eq!(
        crate::matched_blocked_shield_rescue_public_account_uuid(Some("origin"), None)
            .expect("matched account"),
        "origin"
    );
    assert_eq!(
        crate::matched_blocked_shield_rescue_public_account_uuid(Some("origin"), Some("origin"))
            .expect("matched account"),
        "origin"
    );
    assert!(
        crate::matched_blocked_shield_rescue_public_account_uuid(Some("origin"), Some("other"))
            .is_err()
    );
}

#[test]
fn refund_gas_is_an_upper_bound_without_relay_adapt_and_funding_adds_half_again() {
    use railgun_wallet::tx::{GasEstimateMode, RailgunGasModel};

    let shape = |uses_relay_adapt| ApproximateTransactionShape {
        transaction_count: 1,
        input_count: 1,
        private_output_count: 0,
        public_output_count: 1,
        max_receiver_amount: U256::ZERO,
        relay_call_count: usize::from(uses_relay_adapt),
        uses_relay_adapt,
        unwrap_count: 0,
        executor: false,
    };
    let gas = |chain_id, uses_relay_adapt| {
        approximate_public_broadcaster_gas(
            RailgunGasModel::for_chain(chain_id),
            GasEstimateMode::UpperBound,
            shape(uses_relay_adapt),
        )
    };
    let buffer = 50_000;
    assert_eq!(
        crate::blocked_shield_refund_gas_limit(1, buffer),
        gas(1, false) + buffer
    );
    assert!(gas(1, true) > gas(1, false));
    let arbitrum = gas(42_161, false);
    assert!(crate::blocked_shield_refund_gas_limit(42_161, buffer) > arbitrum + buffer);

    let readiness = |balance: u64| crate::BlockedShieldRefundGasReadiness {
        balance: U256::from(balance),
        estimate: U256::from(101),
        quote: SelfBroadcastGasFeeQuote {
            observed_fee_model: None,
            rpc_gas_price: 1,
            current_base_fee_per_gas: None,
            suggested_max_fee_per_gas: 1,
            suggested_max_priority_fee_per_gas: 1,
        },
    };
    // ⌈1.5 × 101⌉ = 152.
    assert_eq!(readiness(100).funding_target(), U256::from(52));
    assert!(!readiness(100).is_ready());
    assert_eq!(readiness(151).funding_target(), U256::ONE);
    assert!(readiness(151).is_ready());
    assert_eq!(readiness(152).funding_target(), U256::ZERO);
    assert_eq!(readiness(500).funding_target(), U256::ZERO);
}

#[test]
fn normal_spend_selection_excludes_shield_blocked_utxos() {
    let token = address(0x11);
    let blocked = blocked_shield_utxo(token, 5, 0, 1);
    let selected = crate::poi_verified_unspent_utxos_from_records(
        std::slice::from_ref(&blocked),
        &WalletPendingOverlay::default(),
    );
    let (outputs, _) = utxo_outputs_from_utxos(vec![blocked]);

    assert!(selected.is_empty());
    assert_eq!(max_send_amount_from_outputs(&outputs, token), U256::ZERO);
    assert_eq!(
        max_unshield_amount_from_outputs(&outputs, token),
        U256::ZERO
    );
}
