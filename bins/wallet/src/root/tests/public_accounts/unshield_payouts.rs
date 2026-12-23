use super::*;
use crate::root::private_action::{SubmittedUnshield, UnshieldResult};
use crate::root::tests::sponsored_self_broadcast::sponsored_result;
use crate::root::tests::{
    test_broadcaster_estimate, test_broadcaster_submission, test_self_broadcast_result,
};
use wallet_ops::{SelfBroadcastTxOutcome, SponsoredSelfBroadcastSessionOutcome};

const ETHER: u128 = 1_000_000_000_000_000_000;

fn native_balance(root: &WalletRoot, id: &str) -> Option<U256> {
    let snapshot = root.public_balance_snapshot.as_ref()?;
    let row = snapshot
        .accounts
        .iter()
        .find(|row| row.account.public_account_uuid == id)?;
    assert!(row.predicted, "{id}");
    row.balances
        .iter()
        .find(|entry| entry.asset.id == PublicAssetId::Native)?
        .amount
        .amount()
}

#[gpui::test]
fn successful_unshields_predict_their_public_accounts_without_reading_them(
    cx: &mut TestAppContext,
) {
    let path = temp_wallet_db_root("unshield-payout-prediction");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    root.update(cx, |root, cx| {
        use_public_only_test_chains(root);
        // An inactive account shares the recipient's address with an active one.
        let recipient = root.public_accounts[0].address;
        root.public_accounts[14].address = recipient;
        let scope = root.current_public_balance_scope(10).unwrap();
        let ticket = root
            .public_balance_cache
            .begin_refresh(&scope, ["account-0"])
            .unwrap();
        let mut row = observed_native_balance(&root.public_accounts[0]);
        row.observed_block = Some(9);
        let read = PublicBalanceSnapshot {
            chain_id: 10,
            refreshed_at: SystemTime::now(),
            accounts: vec![row],
        };
        root.apply_public_balance_refresh_result(ticket, Ok(Ok(read)), None, cx);
        // Fetch balances in the Inactive section waits behind another account's read.
        let other = root
            .public_balance_cache
            .begin_refresh(&scope, ["account-5"])
            .unwrap();
        root.schedule_global_public_balance_refresh(PublicAccountStatus::Inactive, cx);

        let submitted = |unwrap, native_top_up, gas_payer| SubmittedUnshield {
            chain_id: 10,
            token: Address::repeat_byte(0x55),
            amount: U256::from(2 * ETHER),
            fee_mode: FeeHandlingMode::DeductFromAmount,
            unwrap,
            native_top_up,
            recipient,
            gas_payer,
        };
        let top_up = DesktopNativeTopUpPlan {
            recipient,
            wrapped_native_token: Address::repeat_byte(0x66),
            native_amount: U256::from(5 * ETHER),
            wrapped_native_amount: U256::from(6 * ETHER),
        };
        let mut estimate = test_broadcaster_estimate(Address::repeat_byte(0x55));
        estimate.recipient_amount = U256::from(3 * ETHER);
        let broadcaster = |result| {
            UnshieldResult::PublicBroadcaster(Box::new(test_broadcaster_submission(
                &estimate, result,
            )))
        };
        let self_broadcast =
            |status| UnshieldResult::SelfBroadcast(Box::new(test_self_broadcast_result(status)));
        let SelfBroadcastTxOutcome::Receipt(receipt) = test_self_broadcast_result(true).tx else {
            panic!("the result carries a receipt");
        };
        let sponsored = UnshieldResult::Sponsored(Box::new(sponsored_result(
            SponsoredSelfBroadcastSessionOutcome::CanonicalReceipt(receipt),
        )));

        for failed in [
            broadcaster(PublicBroadcasterResultKind::TimedOut),
            self_broadcast(false),
        ] {
            assert_eq!(submitted(true, None, None).payout(&failed), None);
        }

        let mut paid = U256::ZERO;
        for (submitted, result, native) in [
            (
                submitted(true, None, None),
                broadcaster(PublicBroadcasterResultKind::Submitted {
                    tx_hash: alloy::primitives::TxHash::ZERO,
                }),
                U256::from(3 * ETHER),
            ),
            // The entered 2 ETH less the 0.25% protocol fee.
            (
                submitted(true, None, Some(Address::repeat_byte(0x22))),
                self_broadcast(true),
                U256::from(2 * ETHER - ETHER / 200),
            ),
            // The token has no balance entry on this chain, so only the top-up shows.
            (
                submitted(false, Some(top_up), Some(Address::repeat_byte(0x22))),
                sponsored,
                U256::from(5 * ETHER),
            ),
        ] {
            let payout = submitted.payout(&result).unwrap();
            root.apply_unshield_payout(&submitted, &payout, cx);
            paid += native;
            let held = U256::from(ETHER) + paid;
            assert_eq!(native_balance(root, "account-0"), Some(held));
            assert_eq!(native_balance(root, "account-14"), Some(paid));
            assert_eq!(
                root.public_refreshing_accounts(),
                ["account-5".to_owned()].into()
            );
            let view = root.gateway_public_view();
            let row = view
                .balances
                .iter()
                .find(|row| row.account_uuid == "account-0")
                .unwrap();
            assert!(row.predicted);
            assert_eq!(
                row.assets[0].amount,
                public_balance_amount_label(&PublicBalanceAmount::Available(held), 18)
            );
        }
        let done = root.public_balance_cache.finish_refresh(other, None);
        assert!(done.accepted && done.follow_up.is_none());
        root.schedule_global_public_balance_refresh(PublicAccountStatus::Inactive, cx);
        assert!(root.public_refreshing_accounts().is_empty());

        // The recipient sent the transaction itself, so it is read instead.
        let held = native_balance(root, "account-0");
        let submitted = submitted(true, None, Some(recipient));
        let payout = submitted.payout(&self_broadcast(true)).unwrap();
        root.apply_unshield_payout(&submitted, &payout, cx);
        assert_eq!(native_balance(root, "account-0"), held);
        assert_eq!(
            root.public_refreshing_accounts(),
            ["account-0".to_owned()].into()
        );
    });
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}
