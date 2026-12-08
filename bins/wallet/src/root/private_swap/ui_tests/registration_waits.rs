use super::*;

use crate::root::private_swap::{SwapUseWait, registration_swap_wait};

/// What registering `operation`'s account in Public waits for, from its saved record.
fn registration_wait(
    executors: &ExecutorStore,
    operation: ExecutorOperationId,
    order_job_running: bool,
) -> Option<SwapUseWait> {
    let record = executors
        .records()
        .unwrap()
        .into_iter()
        .find(|record| record.operation() == operation)
        .unwrap();
    registration_swap_wait(&record, order_job_running)
}

/// A prepared swap use waits for its preparation to be cancelled, and a running order job
/// waits whatever the record says.
#[gpui::test]
fn registration_waits_for_a_prepared_swap_use_until_cancelled(cx: &mut TestAppContext) {
    with_approved_swap_view(cx, |_, _, executors, operation, _, _| {
        pending_setup(executors, operation);
        assert_eq!(
            registration_wait(executors, operation, false),
            Some(SwapUseWait::Preparation)
        );
        assert_eq!(
            registration_wait(executors, operation, true),
            Some(SwapUseWait::Unsettled)
        );
        executors
            .cancel_swap_use(operation, wallet_ops::vault::SwapUseId::first(operation))
            .unwrap();
        assert_eq!(registration_wait(executors, operation, false), None);
    });
}

/// An open order waits after an orderbook rejection and after a cancellation that was only
/// signed. A finalized expiry ends the wait.
#[gpui::test]
fn registration_waits_for_an_open_order_until_its_finalized_expiry(cx: &mut TestAppContext) {
    use alloy::primitives::Bytes;
    use wallet_ops::vault::{
        ExecutorPayloadContext, ExecutorPayloadPurpose, IssuedExecutorPayload, SwapObservation,
        SwapOrderObservations, SwapSubmissionStatus,
    };
    with_approved_swap_view(cx, |_, _, executors, operation, _, _| {
        let delivery = wallet_ops::vault::SwapDelivery::External {
            receiver: Address::repeat_byte(0x51),
        };
        let (uid, observed) = placed_swap(executors, operation, delivery);
        assert_eq!(
            registration_wait(executors, operation, false),
            Some(SwapUseWait::Unsettled)
        );

        executors
            .record_swap_submission(operation, uid, SwapSubmissionStatus::Rejected)
            .unwrap();
        assert_eq!(
            registration_wait(executors, operation, false),
            Some(SwapUseWait::Unsettled),
            "a rejected order can still be filled from an earlier submission"
        );

        let delegate = executors
            .records()
            .unwrap()
            .into_iter()
            .find(|record| record.operation() == operation)
            .unwrap()
            .delegate();
        executors
            .record_issued(
                operation,
                IssuedExecutorPayload::new(
                    U256::ONE,
                    delegate,
                    B256::repeat_byte(0x31),
                    ExecutorPayloadPurpose::Recovery,
                    ExecutorPayloadContext::new(
                        Bytes::from_static(b"cancel"),
                        observed,
                        Vec::new(),
                    ),
                ),
            )
            .unwrap();
        assert_eq!(
            registration_wait(executors, operation, false),
            Some(SwapUseWait::Unsettled),
            "a signed cancellation doesn't end the order until it lands"
        );

        executors
            .record_swap_observations(
                operation,
                uid,
                SwapOrderObservations {
                    expired: Some(SwapObservation {
                        block: observed.block(),
                        transaction_hash: None,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(registration_wait(executors, operation, false), None);
    });
}

/// An order whose pre-hook ran waits until its trade settles and delivers.
#[gpui::test]
fn registration_waits_for_a_started_order_until_delivered(cx: &mut TestAppContext) {
    use wallet_ops::vault::{SwapObservation, SwapOrderObservations, SwapTradeAmounts};
    with_approved_swap_view(cx, |_, _, executors, operation, _, _| {
        let delivery = wallet_ops::vault::SwapDelivery::External {
            receiver: Address::repeat_byte(0x51),
        };
        let (uid, observed) = placed_swap(executors, operation, delivery);
        let seen = SwapObservation {
            block: observed.block(),
            transaction_hash: Some(B256::repeat_byte(40)),
        };
        executors
            .record_swap_observations(
                operation,
                uid,
                SwapOrderObservations {
                    pre_hook_executed: Some(seen),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            registration_wait(executors, operation, false),
            Some(SwapUseWait::Unsettled)
        );

        executors
            .record_swap_observations(
                operation,
                uid,
                SwapOrderObservations {
                    pre_hook_executed: Some(seen),
                    traded: Some(seen),
                    delivered: Some(seen),
                    trade_amounts: Some(SwapTradeAmounts {
                        sell_amount: U256::from(100),
                        buy_amount: U256::from(99),
                        fee_amount: U256::ZERO,
                        settlement_gas_used: Some(250_000),
                        settlement_effective_gas_price: Some(2_000_000_000),
                        executed_fee: None,
                        executed_fee_token: None,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(registration_wait(executors, operation, false), None);
    });
}
