use super::*;

#[gpui::test]
fn public_balance_triggers_follow_autorefresh_and_read_only_their_accounts(
    cx: &mut TestAppContext,
) {
    let path = temp_wallet_db_root("public-refresh-triggers");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut root = None;
    let (host, cx) = cx.add_window_view(|window, cx| {
        let wallet = fixture_root(&path, &runtime, window, cx);
        root = Some(wallet.clone());
        Root::new(wallet, window, cx)
    });
    let root = root.unwrap();
    let ids = |ids: &[u8]| {
        ids.iter()
            .map(|index| format!("account-{index}"))
            .collect::<std::collections::BTreeSet<_>>()
    };
    root.update_in(cx, |root, window, cx| {
        use_public_only_test_chains(root);
        root.ui_state
            .public_refresh_excluded
            .insert("account-2".into());
        // Chain 10 holds a balance read earlier in the session.
        let scope = root.current_public_balance_scope(10).unwrap();
        let ticket = root
            .public_balance_cache
            .begin_refresh(&scope, ["account-0"])
            .unwrap();
        let read = PublicBalanceSnapshot {
            chain_id: 10,
            refreshed_at: SystemTime::now(),
            accounts: vec![observed_native_balance(&root.public_accounts[0])],
        };
        assert!(
            root.public_balance_cache
                .finish_refresh(ticket, Some(read))
                .accepted
        );

        // Automatic refresh off: showing the tab and a chain round trip read nothing,
        // and returning shows the earlier read.
        root.active_wallet_tab = WalletTab::Private;
        root.select_wallet_tab(WalletTab::Public, cx);
        assert!(root.public_refreshing_accounts().is_empty());
        root.select_chain(20, window, cx);
        assert!(root.public_refreshing_accounts().is_empty());
        assert!(root.public_balance_snapshot.is_none());
        let paid = root.public_accounts[4].clone();
        root.predict_public_payout(&[paid], &[(PublicAssetId::Native, U256::ONE)], None, cx);
        root.select_chain(10, window, cx);
        assert!(root.public_refreshing_accounts().is_empty());
        assert!(
            crate::root::public_balances::public_account_balances_for_chain(
                root.public_balance_snapshot.as_deref(),
                10,
                "account-0",
                PublicAccountStatus::Active,
            )
            .is_some()
        );
        // Hide empty keeps the accounts not yet read on this chain.
        root.ui_state.public_hide_empty_accounts = true;
        assert_eq!(root.public_list_accounts().0.len(), 14);
        root.ui_state.public_hide_empty_accounts = false;

        // Automatic refresh on: the same trigger reads only included active accounts, without
        // the one an unshield paid on this chain.
        root.ui_state.public_auto_refresh = true;
        root.select_chain(20, window, cx);
        assert_eq!(
            root.public_refreshing_accounts(),
            ids(&[0, 1, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13])
        );

        // Account events read only their account, whatever the toggle says.
        root.ui_state.public_auto_refresh = false;
        root.select_chain(10, window, cx);
        assert!(root.public_refreshing_accounts().is_empty());
        root.refresh_public_action_submitter(10, "account-1", cx);
        assert_eq!(root.public_refreshing_accounts(), ids(&[1]));
        root.public_form.selected_account_uuid = Some(Arc::from("account-3"));
        // The extension shows only its selected account as refreshing.
        let gateway = root.gateway_public_view();
        assert_eq!(gateway.selected_account.as_deref(), Some("account-3"));
        assert!(!gateway.refreshing);
        // An unshield paid that account, so only its user's Refresh reads it.
        let paid = root.public_accounts[3].clone();
        root.predict_public_payout(&[paid], &[(PublicAssetId::Native, U256::ONE)], None, cx);
        for (selected, requested, chain_id, automatic, refreshing) in [
            ("account-3", "account-3", 10, true, ids(&[1])),
            ("account-3", "account-4", 10, false, ids(&[1])),
            ("account-3", "account-3", 20, false, ids(&[1])),
            ("account-3", "account-3", 10, false, ids(&[1, 3])),
            ("account-5", "account-5", 10, true, ids(&[1, 3, 5])),
        ] {
            root.public_form.selected_account_uuid = Some(Arc::from(selected));
            root.apply_gateway_public_command(
                "peer",
                wallet_ops::gateway::GatewayPublicCommand::RefreshBalances {
                    public_account_uuid: requested.to_owned(),
                    chain_id,
                    automatic,
                },
                window,
                cx,
            );
            assert_eq!(root.public_refreshing_accounts(), refreshing);
        }
        assert!(root.gateway_public_view().refreshing);
    });

    // A refresh reads one account per ticket and applies each read as it completes. Each
    // read after the first waits a random 0.5-3 s.
    root.update(cx, |root, cx| {
        // A new wallet generation leaves the reads started above behind.
        root.active_wallet_generation += 1;
        root.publish_gateway_desktop_state();
        let scope = root.current_public_balance_scope(10).unwrap();
        // A predicted account leaves Refresh until its own refresh succeeds.
        let paid = root.public_accounts[0].clone();
        root.predict_public_payout(
            std::slice::from_ref(&paid),
            &[(PublicAssetId::Native, U256::ONE)],
            None,
            cx,
        );
        for (read, included) in [(false, false), (true, true)] {
            let ticket = root
                .public_balance_cache
                .begin_refresh(&scope, ["account-0"])
                .unwrap();
            let result = read
                .then(|| PublicBalanceSnapshot {
                    chain_id: 10,
                    refreshed_at: SystemTime::now(),
                    accounts: vec![observed_native_balance(&paid)],
                })
                .ok_or_else(|| eyre::eyre!("rpc down"));
            root.apply_public_balance_refresh_result(ticket, Ok(result), None, cx);
            assert_eq!(
                root.public_global_refresh_ids(PublicAccountStatus::Active)
                    .contains(&paid.public_account_uuid),
                included
            );
        }
        let ticket = root
            .public_balance_cache
            .begin_refresh(&scope, ["account-4", "account-5", "account-6"])
            .unwrap();
        let served = [4, 5, 6]
            .into_iter()
            .filter(|index| ticket.includes_account(&format!("account-{index}")))
            .collect::<Vec<u8>>();
        assert_eq!(served.len(), 1);
        // The read returned every requested row; only its own account's is applied.
        let read = PublicBalanceSnapshot {
            chain_id: 10,
            refreshed_at: SystemTime::now(),
            accounts: [4, 5, 6]
                .map(|index| observed_native_balance(&root.public_accounts[index]))
                .into(),
        };
        root.apply_public_balance_refresh_result(ticket, Ok(Ok(read)), None, cx);
        for index in [4, 5, 6] {
            let applied = crate::root::public_balances::public_account_balances_for_chain(
                root.public_balance_snapshot.as_deref(),
                10,
                &format!("account-{index}"),
                PublicAccountStatus::Active,
            )
            .is_some();
            assert_eq!(applied, index == served[0]);
        }
        let others = [4, 5, 6]
            .into_iter()
            .filter(|index| *index != served[0])
            .collect::<Vec<_>>();
        assert_eq!(root.public_refreshing_accounts(), ids(&others));
    });
    check_follow_up_spacing(&root, &runtime, cx);
    check_predicted_account_loses_its_waiting_read(&root, &runtime, cx);
    cx.update(|window, _| window.remove_window());
    drop(host);
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

/// Let the offline RPCs finish on paused Tokio time without advancing GPUI's
/// independent clock for the random pause between accounts.
pub(super) fn finish_offline_reads(
    runtime: &tokio::runtime::Runtime,
    cx: &gpui::VisualTestContext,
) {
    runtime.block_on(tokio::time::sleep(Duration::from_secs(60)));
    cx.run_until_parked();
}

fn check_follow_up_spacing(
    root: &Entity<WalletRoot>,
    runtime: &tokio::runtime::Runtime,
    cx: &mut gpui::VisualTestContext,
) {
    let reads = || runtime.metrics().num_alive_tasks();
    // The first result was injected. Drive the second read through the real
    // dispatcher so the third must wait for its post-read pause.
    cx.run_until_parked();
    finish_offline_reads(runtime, cx);
    assert_eq!(
        root.read_with(cx, |root, _| root.public_refreshing_accounts().len()),
        1
    );
    let started = reads();
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert_eq!(reads(), started, "the next account waits at least 0.5 s");
    cx.executor().advance_clock(Duration::from_millis(2_700));
    cx.run_until_parked();
    assert_eq!(reads(), started + 1, "then one read starts");

    // A scope change during the wait finishes the follow-up without a read.
    root.update(cx, |root, cx| {
        root.schedule_account_public_balance_refresh(20, ["account-4", "account-5"], None, cx);
    });
    cx.run_until_parked();
    assert_eq!(reads(), started + 2, "another chain reads independently");
    finish_offline_reads(runtime, cx);
    root.update(cx, |root, _| {
        root.active_wallet_generation += 1;
        root.publish_gateway_desktop_state();
    });
    let waiting = reads();
    cx.executor().advance_clock(Duration::from_millis(3_100));
    cx.run_until_parked();
    assert_eq!(reads(), waiting);
}

fn check_predicted_account_loses_its_waiting_read(
    root: &Entity<WalletRoot>,
    runtime: &tokio::runtime::Runtime,
    cx: &mut gpui::VisualTestContext,
) {
    let refreshing = |cx: &gpui::VisualTestContext| {
        root.read_with(cx, |root, _| root.public_refreshing_accounts())
    };
    let schedule = |id: &'static str, cx: &mut gpui::VisualTestContext| {
        root.update(cx, |root, cx| {
            root.schedule_account_public_balance_refresh(10, [id], None, cx);
        });
        cx.run_until_parked();
    };
    schedule("account-4", cx);
    schedule("account-5", cx);
    finish_offline_reads(runtime, cx);
    // Account 5 has the ticket and waits for the pause; account 6 is queued behind it.
    schedule("account-6", cx);
    assert_eq!(refreshing(cx).len(), 2);
    root.update(cx, |root, cx| {
        let paid = root.public_accounts[5].clone();
        root.predict_public_payout(&[paid], &[(PublicAssetId::Native, U256::ONE)], None, cx);
    });
    assert_eq!(refreshing(cx), ["account-6".to_owned()].into());
    let waiting = runtime.metrics().num_alive_tasks();
    cx.executor().advance_clock(Duration::from_millis(3_100));
    cx.run_until_parked();
    assert_eq!(runtime.metrics().num_alive_tasks(), waiting + 1);
    finish_offline_reads(runtime, cx);
    assert!(refreshing(cx).is_empty());
    // The offline reads failed, so the accounts read are the failed ones.
    assert_eq!(
        root.read_with(cx, |root, _| root.public_failed_accounts()),
        ["account-4".to_owned(), "account-6".to_owned()].into()
    );
}

#[gpui::test]
fn failed_account_refresh_stays_stale_after_another_account_succeeds(cx: &mut TestAppContext) {
    use crate::root::public_balances::{
        public_account_row_for_chain, public_row_stale, public_section_freshness,
    };
    let path = temp_wallet_db_root("public-refresh-stale");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    root.update(cx, |root, cx| {
        use_public_only_test_chains(root);
        let scope = root.current_public_balance_scope(10).unwrap();
        let mut refresh = |root: &mut WalletRoot, index: usize, age: Option<Duration>| {
            let account = &root.public_accounts[index];
            let ticket = root
                .public_balance_cache
                .begin_refresh(&scope, [&account.public_account_uuid])
                .unwrap();
            if account.status == PublicAccountStatus::Active {
                assert_eq!(
                    root.public_summary_status(),
                    ("Refreshing…".to_owned(), false)
                );
            }
            let result = age
                .map(|age| PublicBalanceSnapshot {
                    chain_id: 10,
                    refreshed_at: SystemTime::now() - age,
                    accounts: vec![observed_native_balance(account)],
                })
                .ok_or_else(|| eyre::eyre!("rpc down"));
            root.apply_public_balance_refresh_result(ticket, Ok(result), None, cx);
        };
        // An Inactive-only read leaves every Active account unread.
        refresh(root, 14, Some(Duration::ZERO));
        assert_eq!(
            root.public_summary_status(),
            ("Not fetched".to_owned(), false)
        );
        // A failed first read keeps its warning until that account itself is read.
        refresh(root, 0, None);
        let (status, marked) = root.public_summary_status();
        assert!(marked && status.contains("rpc down"), "{status}");
        refresh(root, 1, Some(Duration::from_mins(9)));
        assert!(root.public_summary_status().1);
        refresh(root, 0, Some(Duration::from_mins(3)));
        refresh(root, 14, Some(Duration::ZERO));
        assert_eq!(
            root.public_summary_status(),
            ("3 min ago".to_owned(), false)
        );
        refresh(root, 0, None);
        refresh(root, 1, Some(Duration::ZERO));
        refresh(root, 14, Some(Duration::ZERO));

        let snapshot = root.public_balance_snapshot.as_deref();
        let stale = |id| {
            public_account_row_for_chain(snapshot, 10, id, PublicAccountStatus::Active)
                .is_some_and(public_row_stale)
        };
        assert!(stale("account-0"));
        assert!(!stale("account-1"));
        let (status, marked) = root.public_summary_status();
        assert!(marked);
        assert_eq!(status, "Stale · some balances could not be read");
        // The total counts both read accounts and says it leaves out the other twelve.
        let freshness = public_section_freshness(
            snapshot,
            &root.public_accounts,
            10,
            PublicAccountStatus::Active,
            &root.public_failed_accounts(),
        );
        assert_eq!((freshness.counted, freshness.not_refreshed), (2, 12));
        // The extension reports only its selected account's failure, while the desktop
        // strip keeps the aggregate warning.
        root.public_form.selected_account_uuid = Some(Arc::from("account-1"));
        let gateway = root.gateway_public_view();
        assert_eq!(gateway.selected_account.as_deref(), Some("account-1"));
        assert!(!gateway.balance_error);
        assert!(root.public_summary_status().1);
        root.public_form.selected_account_uuid = Some(Arc::from("account-0"));
        let gateway = root.gateway_public_view();
        assert_eq!(gateway.selected_account.as_deref(), Some("account-0"));
        assert!(gateway.balance_error);
    });
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn predicted_accounts_stay_listed_and_warn_only_after_a_failed_read(cx: &mut TestAppContext) {
    use crate::root::public_balances::public_section_freshness;
    let path = temp_wallet_db_root("public-predicted-display");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    cx.simulate_resize(gpui::size(gpui::px(1224.), gpui::px(900.)));
    root.update(cx, |root, cx| {
        use_public_only_test_chains(root);
        root.active_wallet_tab = WalletTab::Public;
        root.ui_state.public_hide_empty_accounts = true;
        let scope = root.current_public_balance_scope(10).unwrap();
        let refresh = |root: &mut WalletRoot,
                       index: usize,
                       result: eyre::Result<U256>,
                       cx: &mut Context<'_, WalletRoot>| {
            let account = &root.public_accounts[index];
            let ticket = root
                .public_balance_cache
                .begin_refresh(&scope, [&account.public_account_uuid])
                .unwrap();
            let result = result.map(|amount| {
                let mut row = observed_native_balance(account);
                row.balances[0].amount = PublicBalanceAmount::Available(amount);
                PublicBalanceSnapshot {
                    chain_id: 10,
                    refreshed_at: SystemTime::now(),
                    accounts: vec![row],
                }
            });
            root.apply_public_balance_refresh_result(ticket, Ok(result), None, cx);
        };
        // Accounts 1 and 3 were read as empty, and account 2 was never read. The token has
        // no balance entry on this chain.
        refresh(root, 1, Ok(U256::ZERO), cx);
        refresh(root, 3, Ok(U256::ZERO), cx);
        let paid = root.public_accounts[1..=2].to_vec();
        let token = PublicAssetId::Erc20(Address::repeat_byte(0x55));
        root.predict_public_payout(&paid, &[(token, U256::from(1))], None, cx);

        let listed = root.public_list_accounts().0;
        let is_listed = |id: &str| listed.iter().any(|row| row.public_account_uuid == id);
        assert!(is_listed("account-1") && is_listed("account-2"));
        assert!(!is_listed("account-3"), "Hide empty is on");
        let freshness = public_section_freshness(
            root.public_balance_snapshot.as_deref(),
            &root.public_accounts,
            10,
            PublicAccountStatus::Active,
            &root.public_failed_accounts(),
        );
        // Account 2's row holds no balance, so it counts as unread.
        assert_eq!((freshness.counted, freshness.not_refreshed), (2, 12));
        assert!(!root.public_summary_status().1);

        refresh(root, 1, Err(eyre::eyre!("rpc down")), cx);
        let (status, marked) = root.public_summary_status();
        assert!(marked && status.contains("rpc down"), "{status}");
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("public-predicted-account-1").is_some());
    assert!(cx.debug_bounds("public-predicted-account-2").is_some());
    assert!(cx.debug_bounds("public-predicted-account-0").is_none());
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn a_partial_refresh_clears_the_unreadable_block_reason(cx: &mut TestAppContext) {
    const UNREADABLE: &str = "Can't read Optimism's latest block.";
    let path = temp_wallet_db_root("public-refresh-partial");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    cx.simulate_resize(gpui::size(gpui::px(1224.), gpui::px(900.)));
    root.update(cx, |root, cx| {
        use_public_only_test_chains(root);
        root.active_wallet_tab = WalletTab::Public;
        root.public_form.open_section = PublicAccountStatus::Inactive;
        let scope = root.current_public_balance_scope(10).unwrap();
        // One Active and one Inactive account.
        for index in [0, 14] {
            let account = root.public_accounts[index].clone();
            let mut refresh = |root: &mut WalletRoot, result: eyre::Result<_>| {
                let ticket = root
                    .public_balance_cache
                    .begin_refresh(&scope, [&account.public_account_uuid])
                    .unwrap();
                root.apply_public_balance_refresh_result(ticket, Ok(result), None, cx);
            };
            refresh(root, Err(eyre::eyre!(UNREADABLE)));
            assert_eq!(root.listed_balance_error(account.status), Some(UNREADABLE));
            let mut partial = observed_native_balance(&account);
            partial.observed_at = None;
            partial.observed_block = None;
            partial.balances[0].amount = PublicBalanceAmount::Unavailable;
            refresh(
                root,
                Ok(PublicBalanceSnapshot {
                    chain_id: 10,
                    refreshed_at: SystemTime::now(),
                    accounts: vec![partial],
                }),
            );
            assert_eq!(root.listed_balance_error(account.status), None);
        }
        assert_eq!(
            root.public_summary_status(),
            ("Stale · some balances could not be read".to_owned(), true)
        );
    });
    // Both sections still report stale balances, so both link to the chain's settings.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("public-chain-settings").is_some());
    assert!(cx.debug_bounds("public-inactive-chain-settings").is_some());
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn wallet_view_shortcuts_switch_tabs_and_open_selectors_outside_dialogs(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("wallet-tabs");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    cx.update(|window, cx| {
        root.read(cx).wallet_focus.clone().focus(window, cx);
        window.draw(cx).clear(cx);
    });
    let active_tab =
        |cx: &gpui::VisualTestContext| root.read_with(cx, |root, _| root.active_wallet_tab);
    assert_eq!(active_tab(cx), WalletTab::Private);
    for (keys, expected) in [
        ("ctrl-tab", WalletTab::Public),
        ("ctrl-tab", WalletTab::Activity),
        ("ctrl-tab", WalletTab::UTXOs),
        ("ctrl-tab", WalletTab::Pool),
        ("ctrl-tab", WalletTab::Private),
        ("ctrl-shift-tab", WalletTab::Pool),
        ("ctrl-shift-tab", WalletTab::UTXOs),
        ("ctrl-shift-tab", WalletTab::Activity),
        ("ctrl-shift-tab", WalletTab::Public),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(active_tab(cx), expected, "after {keys}");
        // Only the UTXOs tab shows the UTXO table and its controls.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            cx.debug_bounds("wallet-utxos-body").is_some(),
            expected == WalletTab::UTXOs,
            "UTXO table after {keys}"
        );
    }

    // Header selector shortcuts open the popup with keyboard focus in it.
    cx.update(|window, cx| root.update(cx, |root, cx| root.sync_wallet_select(window, cx)));
    let (wallet_trigger, chain_trigger) = root.read_with(cx, |root, cx| {
        (
            root.wallet_select.read(cx).focus_handle(cx),
            root.chain_select.read(cx).focus_handle(cx),
        )
    });
    let open_selectors = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            let root = root.read(cx);
            let wallet = root.wallet_select.read(cx).focus_handle(cx);
            let chain = root.chain_select.read(cx).focus_handle(cx);
            (
                wallet != wallet_trigger && wallet.is_focused(window),
                chain != chain_trigger && chain.is_focused(window),
            )
        })
    };
    for (keys, expected) in [
        ("ctrl-shift-w", (true, false)),
        ("escape", (false, false)),
        ("ctrl-shift-c", (false, true)),
        ("escape", (false, false)),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(open_selectors(cx), expected, "after {keys}");
    }

    // A modal dialog owns focus, so the wallet view shortcuts must not act behind it.
    cx.update(|window, cx| {
        ui::dialog::WalletDialogExt::open_wallet_dialog(window, cx, |dialog, _, _| dialog);
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(active_tab(cx), WalletTab::Public);
    cx.simulate_keystrokes("ctrl-shift-w ctrl-shift-c");
    assert_eq!(open_selectors(cx), (false, false));
    cx.update(|window, cx| {
        gpui_component::WindowExt::close_dialog(window, cx);
        window.draw(cx).clear(cx);
    });

    // Private and UTXOs are unavailable without a Railgun deployment; Activity isn't.
    cx.update(|_, cx| {
        root.update(cx, |root, cx| {
            root.effective_chain_configs = root
                .effective_chain_configs
                .values()
                .cloned()
                .map(|mut chain| {
                    chain.railgun = None;
                    chain
                })
                .collect();
            cx.notify();
        });
    });
    for (keys, expected) in [
        ("ctrl-tab", WalletTab::Activity),
        ("ctrl-tab", WalletTab::Public),
        ("ctrl-shift-tab", WalletTab::Activity),
        ("ctrl-shift-tab", WalletTab::Public),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(active_tab(cx), expected, "after {keys}");
    }

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn a_wallet_change_keeps_the_open_wallet_tab(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("wallet-change-tab");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    root.update(cx, |root, cx| {
        root.select_wallet_tab(WalletTab::Activity, cx);
        root.reset_wallet_scoped_state(cx);
    });
    assert_eq!(
        root.read_with(cx, |root, _| root.active_wallet_tab),
        WalletTab::Activity
    );

    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn inactive_refresh_controls_target_only_their_rows(cx: &mut TestAppContext) {
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    let path = temp_wallet_db_root("inactive-refresh");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    cx.simulate_resize(gpui::size(gpui::px(1224.), gpui::px(900.)));
    root.update(cx, prepare_inactive_refresh_rows);
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("public-fetch-inactive", cx);
    });
    // The undriven runtime keeps the reads pending. Skipped rows retain their times.
    assert!(cx.debug_bounds("public-refreshed-account-12").is_none());
    assert!(cx.debug_bounds("public-refreshed-account-13").is_some());
    assert!(cx.debug_bounds("public-refreshed-account-14").is_some());
    cx.update(|window, cx| window.click("public-shortcut-Refresh balances-account-13", cx));
    assert!(cx.debug_bounds("public-refreshed-account-13").is_none());
    assert!(cx.debug_bounds("public-refreshed-account-14").is_some());

    let position = cx.debug_bounds("public-row-account-14").unwrap().center();
    cx.simulate_mouse_down(position, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(position, gpui::MouseButton::Right, gpui::Modifiers::none());
    let refresh = cx.update(|window, cx| {
        window.render_frame(cx);
        window
            .find_all_by_label("Refresh balances")
            .into_iter()
            .find(|item| item.role() == Some(gpui::Role::MenuItem))
            .unwrap()
            .bounds()
            .center()
    });
    cx.simulate_click(refresh, gpui::Modifiers::none());
    cx.update(gpui_kit::test::TestWindowExt::render_frame);
    assert!(cx.debug_bounds("public-refreshed-account-14").is_none());
    root.read_with(cx, |root, _| {
        assert_eq!(
            root.listed_refreshing_accounts(),
            [12, 13, 14].map(|i| format!("account-{i}")).into()
        );
        assert_eq!(
            root.public_summary_status(),
            ("Not fetched".to_owned(), false)
        );
    });
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

fn prepare_inactive_refresh_rows(root: &mut WalletRoot, cx: &mut Context<'_, WalletRoot>) {
    use_public_only_test_chains(root);
    root.active_wallet_tab = WalletTab::Public;
    root.public_form.open_section = PublicAccountStatus::Inactive;
    root.public_form.selected_account_uuid = Some(Arc::from("account-13"));
    root.ui_state
        .public_refresh_excluded
        .extend(["account-13".into(), "account-14".into()]);
    let scope = root.current_public_balance_scope(10).unwrap();
    for index in 12..=14 {
        let account = &mut root.public_accounts[index];
        account.status = PublicAccountStatus::Inactive;
        let ticket = root
            .public_balance_cache
            .begin_refresh(&scope, [account.public_account_uuid.clone()])
            .unwrap();
        let read = PublicBalanceSnapshot {
            chain_id: 10,
            refreshed_at: SystemTime::now(),
            accounts: vec![observed_native_balance(account)],
        };
        root.apply_public_balance_refresh_result(ticket, Ok(Ok(read)), None, cx);
    }
}

#[gpui::test]
fn replacement_balance_scope_does_not_wait_for_retired_reads(cx: &mut TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(path.path(), &runtime, cx);
    root.update(cx, |root, _| use_public_only_test_chains(root));
    // Keep every previous RPC in flight by leaving Tokio parked.
    let expect_new_read = |cx: &mut gpui::VisualTestContext| {
        let before = runtime.metrics().num_alive_tasks();
        root.update(cx, |root, cx| {
            root.schedule_account_public_balance_refresh(10, ["account-0"], None, cx);
        });
        cx.run_until_parked();
        assert_eq!(runtime.metrics().num_alive_tasks(), before + 1);
    };
    expect_new_read(cx);
    root.update(cx, |root, _| root.active_wallet_generation += 1);
    expect_new_read(cx);
    root.update(cx, |root, _| {
        let mut chain = root.effective_chain_configs.get(10).unwrap().clone();
        chain.rpc_route = wallet_ops::RpcChainRoute::new(
            10,
            vec![reqwest::Url::parse("http://127.0.0.1:2").unwrap()],
        );
        root.effective_chain_configs = std::iter::once(chain).collect();
    });
    expect_new_read(cx);
}
