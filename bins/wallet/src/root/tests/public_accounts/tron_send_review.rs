use super::*;
use gpui_kit::test::TestWindowExt as _;

/// Replaces the Tron account's balances in the latest refresh with `trx_sun` and any USDT.
fn set_tron_balances(root: &mut WalletRoot, trx_sun: u64, usdt: Option<U256>) {
    use wallet_ops::{PublicBalanceAmount, PublicBalanceAsset, PublicBalanceEntry};
    let entry = |id, symbol: &str, amount| PublicBalanceEntry {
        asset: PublicBalanceAsset {
            id,
            symbol: symbol.to_owned(),
            decimals: 6,
        },
        amount: PublicBalanceAmount::Available(amount),
    };
    let mut snapshot = root.tron_public.snapshot.as_deref().unwrap().clone();
    snapshot.accounts[0].balances =
        std::iter::once(entry(PublicAssetId::Native, "TRX", U256::from(trx_sun)))
            .chain(usdt.map(|amount| entry(PublicAssetId::Erc20(TRON_USDT), "USDT", amount)))
            .collect();
    root.tron_public.snapshot = Some(Arc::new(snapshot));
}

fn replace_pending_trx_form_with_usdt(
    root: &Entity<WalletRoot>,
    cx: &mut gpui::VisualTestContext,
    runtime: &tokio::runtime::Runtime,
    chain: &TronSendChain,
    uuid: Arc<str>,
) {
    use std::sync::atomic::Ordering::SeqCst;
    // The TRX form's preparation is still reading when the user opens USDT's instead and makes
    // the same edits.
    chain.hold_next_preparation.store(true, SeqCst);
    root.update_in(cx, |root, window, cx| {
        set_tron_balances(root, 10 * TRX_SUN, Some(U256::from(5 * TRX_SUN)));
        root.tron_public
            .send
            .amount_input
            .update(cx, |input, cx| input.set_value("1", window, cx));
        set_tron_test_receiver(root, window, cx);
    });
    start_tron_send_preparation(cx);
    drive_until(cx, runtime, |_| !chain.hold_next_preparation.load(SeqCst));
    root.update_in(cx, |root, window, cx| {
        root.close_tron_send_form(window, cx);
        root.open_tron_send_dialog(uuid, PublicAssetId::Erc20(TRON_USDT), window, cx);
        root.tron_public
            .send
            .amount_input
            .update(cx, |input, cx| input.set_value("1", window, cx));
        set_tron_test_receiver(root, window, cx);
    });
    start_tron_send_preparation(cx);
}

#[gpui::test]
fn a_late_tron_send_review_never_lands_in_another_form(cx: &mut TestAppContext) {
    use std::sync::atomic::Ordering::SeqCst;
    use wallet_ops::tron::transaction::TronAsset;
    let path = temp_wallet_db_root("tron-send-late-review");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut root = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let wallet = fixture_root(&path, &runtime, window, cx);
        root = Some(wallet.clone());
        Root::new(wallet, window, cx)
    });
    let root = root.unwrap();
    let chain = Arc::new(TronSendChain::new(
        Ok(wallet_ops::tron::http_api::TronBroadcast {
            accepted: true,
            code: None,
        }),
        true,
    ));
    let mut intent = open_tron_send(&root, cx, &runtime, &chain);
    let review = |cx: &mut gpui::VisualTestContext| {
        root.read_with(cx, |root, _| {
            root.tron_public
                .send
                .form
                .as_ref()
                .and_then(|form| form.review)
        })
    };
    let reviews_usdt = |cx: &mut gpui::VisualTestContext| {
        matches!(
            review(cx).map(|review| review.transfer.asset),
            Some(TronAsset::Trc20 { contract, .. }) if contract == TRON_USDT
        )
    };

    replace_pending_trx_form_with_usdt(
        &root,
        cx,
        &runtime,
        &chain,
        Arc::clone(&intent.account_uuid),
    );
    drive_until(cx, &runtime, |cx| review(cx).is_some());
    assert!(reviews_usdt(cx));
    chain.release_preparation.store(true, SeqCst);
    runtime.block_on(tokio::time::sleep(Duration::from_millis(100)));
    cx.run_until_parked();
    assert!(reviews_usdt(cx), "the TRX form's review landed in USDT's");

    // Nor does a new review of an approved TRX send whose fees rose.
    intent.review.fees.maximum -= 1;
    approve_tron_send(&root, cx, intent);
    drive_until(cx, &runtime, |cx| {
        !root.read_with(cx, |root, _| root.public_form.sending)
    });
    assert!(
        reviews_usdt(cx),
        "the TRX send's new review landed in USDT's form"
    );
    root.read_with(cx, |root, _| {
        assert_eq!(root.tron_public.send.form.as_ref().unwrap().error, None);
    });

    // The matching form must still reopen authorization with the higher fee.
    let mut intent = open_tron_send(&root, cx, &runtime, &chain);
    let refreshed = intent.review;
    intent.review.fees.maximum -= 1;
    root.update(cx, |root, _| {
        root.tron_public.send.form.as_mut().unwrap().review = Some(intent.review);
    });
    approve_tron_send(&root, cx, intent);
    drive_until(cx, &runtime, |cx| {
        !root.read_with(cx, |root, _| root.public_form.sending)
    });
    assert_eq!(review(cx), Some(refreshed));
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.find("wallet-spend-auth-submit");
    });

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn a_tron_token_send_notes_a_receiver_that_does_not_hold_the_token(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("tron-send-receiver-note");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut root = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let wallet = fixture_root(&path, &runtime, window, cx);
        root = Some(wallet.clone());
        Root::new(wallet, window, cx)
    });
    let root = root.unwrap();
    let chain = Arc::new(TronSendChain::new(
        Ok(wallet_ops::tron::http_api::TronBroadcast {
            accepted: true,
            code: None,
        }),
        true,
    ));
    let uuid = open_tron_send(&root, cx, &runtime, &chain).account_uuid;
    root.update_in(cx, |root, window, cx| {
        set_tron_balances(root, 100 * TRX_SUN, Some(U256::from(5 * TRX_SUN)));
        root.close_tron_send_form(window, cx);
        root.open_tron_send_dialog(uuid, PublicAssetId::Erc20(TRON_USDT), window, cx);
        root.tron_public
            .send
            .amount_input
            .update(cx, |input, cx| input.set_value("1", window, cx));
    });

    // The test receiver's transfer costs what the transfer back to the sender does.
    for (receiver, noted) in [
        (alloy::primitives::Address::repeat_byte(0x22), false),
        (TRON_TOKENLESS_RECEIVER, true),
    ] {
        root.update_in(cx, |root, window, cx| {
            let receiver = wallet_ops::tron::address::encode_tron_address(receiver);
            root.set_tron_receiver(&receiver, window, cx);
        });
        start_tron_send_preparation(cx);
        drive_until(cx, &runtime, |cx| {
            root.read_with(cx, |root, _| {
                root.tron_public
                    .send
                    .form
                    .as_ref()
                    .is_some_and(|form| form.review.is_some())
            })
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            cx.debug_bounds("wallet-tron-send-receiver-note").is_some(),
            noted,
            "{receiver}"
        );
    }

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn a_tron_send_reviews_the_latest_trx_balance(cx: &mut TestAppContext) {
    use wallet_ops::tron::transaction::TronAsset;
    let path = temp_wallet_db_root("tron-send-latest-balance");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut root = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let wallet = fixture_root(&path, &runtime, window, cx);
        root = Some(wallet.clone());
        Root::new(wallet, window, cx)
    });
    let root = root.unwrap();
    let chain = Arc::new(TronSendChain::new(
        Ok(wallet_ops::tron::http_api::TronBroadcast {
            accepted: true,
            code: None,
        }),
        true,
    ));
    // The form opens with 10 TRX.
    open_tron_send(&root, cx, &runtime, &chain);
    let review = |cx: &mut gpui::VisualTestContext| {
        root.read_with(cx, |root, _| {
            root.tron_public
                .send
                .form
                .as_ref()
                .and_then(|form| form.review)
        })
    };

    // Max after a refresh lowered the balance spends the new balance. The receiver is the
    // picker's second suggestion: open it, move down, press Enter.
    root.update_in(cx, |root, window, cx| {
        use ui::recipient_picker::{RecipientPickerEvent, RecipientSuggestionDirection};
        use wallet_ops::tron::address::encode_tron_address;
        set_tron_balances(root, 4 * TRX_SUN, None);
        let tron = |byte| encode_tron_address(alloy::primitives::Address::repeat_byte(byte));
        root.non_evm_address_book = [0x33, 0x22]
            .map(|byte| wallet_ops::vault::NonEvmAddressBookEntry {
                entry_uuid: format!("entry-{byte}"),
                label: format!("Entry {byte}"),
                network: wallet_ops::bridge::NonEvmNetwork::Tron,
                address: tron(byte),
                display_order: 0,
            })
            .into();
        root.tron_receiver_picker_event(&RecipientPickerEvent::Toggle, window, cx);
        let next = RecipientPickerEvent::Move(RecipientSuggestionDirection::Next);
        root.tron_receiver_picker_event(&next, window, cx);
        root.confirm_tron_receiver_suggestion(window, cx);
        let form = root.tron_public.send.form.as_ref().unwrap();
        assert_eq!(form.receiver_value, tron(0x22));
        assert!(!form.receiver_picker.open());
        root.set_tron_send_amount_to_max(window, cx);
    });
    start_tron_send_preparation(cx);
    drive_until(cx, &runtime, |cx| review(cx).is_some());
    let max = review(cx).unwrap();
    assert_eq!(max.trx_balance, 4 * TRX_SUN);
    let TronAsset::Trx { amount_sun } = max.transfer.asset else {
        panic!("a TRX send");
    };
    assert!(amount_sun <= 4 * TRX_SUN - max.fees.maximum);

    // A review from before a refresh is prepared again instead of approved.
    root.update_in(cx, |root, window, cx| {
        set_tron_balances(root, 3 * TRX_SUN, None);
        root.submit_tron_send_from_form(window, cx);
        let form = root.tron_public.send.form.as_ref().unwrap();
        assert!(form.review.is_none() && form.preparing);
    });
    start_tron_send_preparation(cx);
    drive_until(cx, &runtime, |cx| review(cx).is_some());
    assert_eq!(review(cx).unwrap().trx_balance, 3 * TRX_SUN);

    // Enter on a suggestion only picks it, though the old receiver's review is ready. Once the
    // list is closed and the new review is ready, Enter asks to authorize that one, which moves
    // focus to its dialog.
    let enter_keeps_focus = |cx: &mut gpui::VisualTestContext| {
        let focus = root.read_with(cx, |root, cx| {
            root.tron_public.send.receiver_input.focus_handle(cx)
        });
        cx.update(|window, cx| {
            focus.focus(window, cx);
            window.press("enter", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            focus.is_focused(window)
        })
    };
    root.update_in(cx, |root, window, cx| {
        let toggle = ui::recipient_picker::RecipientPickerEvent::Toggle;
        root.tron_receiver_picker_event(&toggle, window, cx);
    });
    assert!(enter_keeps_focus(cx), "picking asks for no authorization");
    let picked = alloy::primitives::Address::repeat_byte(0x33);
    root.read_with(cx, |root, _| {
        let form = root.tron_public.send.form.as_ref().unwrap();
        assert_eq!(
            form.receiver_value,
            wallet_ops::tron::address::encode_tron_address(picked)
        );
        assert!(form.review.is_none());
    });
    start_tron_send_preparation(cx);
    drive_until(cx, &runtime, |cx| review(cx).is_some());
    // Root's Tab binding runs before the picker's key listener, so leaving the receiver by Tab
    // must close its list through the input's blur, which GPUI reports only in an active window.
    let (receiver, amount) = root.read_with(cx, |root, cx| {
        let send = &root.tron_public.send;
        (
            send.receiver_input.focus_handle(cx),
            send.amount_input.focus_handle(cx),
        )
    });
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    };
    let picker_open = |cx: &mut gpui::VisualTestContext| {
        root.read_with(cx, |root, _| {
            let form = root.tron_public.send.form.as_ref().unwrap();
            form.receiver_picker.open()
        })
    };
    cx.update(|window, cx| {
        window.activate_window();
        receiver.focus(window, cx);
    });
    settle(cx);
    root.update_in(cx, |root, window, cx| {
        let toggle = ui::recipient_picker::RecipientPickerEvent::Toggle;
        root.tron_receiver_picker_event(&toggle, window, cx);
    });
    settle(cx);
    assert!(picker_open(cx));
    for _ in 0..6 {
        if cx.update(|window, _| amount.is_focused(window)) {
            break;
        }
        cx.update(|window, cx| window.press("tab", cx));
        settle(cx);
    }
    assert!(cx.update(|window, _| amount.is_focused(window)));
    assert!(!picker_open(cx), "leaving the receiver closes its list");
    cx.update(|window, cx| window.press("enter", cx));
    settle(cx);
    assert!(
        !cx.update(|window, _| amount.is_focused(window)),
        "Enter asks to authorize the send"
    );

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}
