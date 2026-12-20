use gpui::{Entity, TestAppContext, VisualTestContext, WeakEntity};
use wallet_ops::vault::ExecutorOperationId;
use wallet_ops::{DesktopSelfBroadcastCostEstimate, SelfBroadcastGasFeeQuote, WalletNoteLocks};

use super::*;
use crate::root::locked_notes::LockedNotesView;
use crate::root::private_action::{PublicBalanceFundingEstimate, SponsoredFundingEstimateState};

const USDC: Address = Address::repeat_byte(0x55);
const DAI: Address = Address::repeat_byte(0x66);
const WETH: Address = Address::repeat_byte(0x42);

fn test_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn asset(chain_id: u64, token: Address) -> UnshieldAsset {
    UnshieldAsset {
        chain_id,
        token,
        label: "TEST".into(),
        decimals: Some(18),
        total: U256::from(1_000),
        poi_verified_total: U256::from(1_000),
        max_batched: U256::from(1_000),
        icon_path: None,
    }
}

/// The cached lock read of `chain_id`, holding `amount` of each of `tokens`.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it is the type of the root's cached read"
)]
fn locked(chain_id: u64, tokens: &[(Address, u64)]) -> Option<(u64, BTreeMap<Address, U256>)> {
    Some((
        chain_id,
        tokens
            .iter()
            .map(|&(token, amount)| (token, U256::from(amount)))
            .collect(),
    ))
}

fn close(root: Entity<WalletRoot>, cx: &mut VisualTestContext, path: &std::path::Path) {
    cx.update(|window, _| window.remove_window());
    drop(root);
    cx.run_until_parked();
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn each_kind_of_lock_records_its_token(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("locked-note-reads");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let amount = U256::from(7);
    root.update(cx, |root, cx| {
        for (locks, token) in [
            (
                WalletNoteLocks::for_tests(&[(USDC, amount)], &[], &[]),
                USDC,
            ),
            (WalletNoteLocks::for_tests(&[], &[(DAI, amount)], &[]), DAI),
            (
                WalletNoteLocks::for_tests(&[], &[], &[(WETH, amount)]),
                WETH,
            ),
        ] {
            root.record_note_locks(Some((1, Ok(locks))), cx);
            assert_eq!(root.locked_note_amounts, locked(1, &[(token, 7)]));
        }
        root.record_note_locks(Some((1, Err(eyre::eyre!("unreadable")))), cx);
        assert_eq!(
            root.locked_note_amounts, None,
            "a failed read shows no line"
        );
    });
    close(root, cx, &path);
}

/// A form's state for one locked-notes line case.
struct LineCase {
    name: &'static str,
    locks: Option<(u64, BTreeMap<Address, U256>)>,
    delivery: DeliveryMode,
    fee_token: Address,
    sponsorship: Option<SponsoredFundingEstimateState>,
    top_up: bool,
    shown: bool,
}

/// The cases of a USDC form on chain 1, with Unshield's gas top-up case for `kind` Unshield.
fn line_cases(kind: DeliveryFormKind) -> Vec<LineCase> {
    let quote = SelfBroadcastGasFeeQuote::from_rpc_gas_price(100);
    let public_balance_ready =
        SponsoredFundingEstimateState::PublicBalanceReady(Box::new(PublicBalanceFundingEstimate {
            chain_id: 1,
            cost: DesktopSelfBroadcastCostEstimate {
                gas_limit: 500_000,
                gas_cost: wallet_ops::eip1559_gas_cost_projection(500_000, quote, 120, 2),
                protocol_fees: Vec::new(),
            },
        }));
    let case = |name, locks, delivery, fee_token, sponsorship, shown| LineCase {
        name,
        locks,
        delivery,
        fee_token,
        sponsorship,
        top_up: false,
        shown,
    };
    let broadcaster = DeliveryMode::PublicBroadcaster;
    let self_broadcast = DeliveryMode::SelfBroadcast;
    let weth = || locked(1, &[(WETH, 1)]);
    let mut cases = vec![
        case("no locks", None, broadcaster, USDC, None, false),
        case(
            "a token the form doesn't spend",
            weth(),
            broadcaster,
            USDC,
            None,
            false,
        ),
        case(
            "the action token",
            locked(1, &[(USDC, 1)]),
            broadcaster,
            USDC,
            None,
            true,
        ),
        case(
            "the fee token",
            locked(1, &[(DAI, 1)]),
            broadcaster,
            DAI,
            None,
            true,
        ),
        case(
            "a self-broadcast's fee token",
            locked(1, &[(DAI, 1)]),
            self_broadcast,
            DAI,
            None,
            false,
        ),
        case(
            "a wrapped-native shortage",
            weth(),
            self_broadcast,
            USDC,
            Some(SponsoredFundingEstimateState::InsufficientWrappedNative {
                chain_id: 1,
                token: Some(WETH),
                available: U256::ZERO,
                required: U256::ONE,
            }),
            true,
        ),
        case(
            "a wrapped-native shortage for a quote",
            weth(),
            self_broadcast,
            USDC,
            Some(
                SponsoredFundingEstimateState::InsufficientWrappedNativeForQuote {
                    chain_id: 1,
                    token: Some(WETH),
                    available: U256::ZERO,
                },
            ),
            true,
        ),
        case(
            "a public balance paying gas",
            weth(),
            self_broadcast,
            USDC,
            Some(public_balance_ready),
            false,
        ),
        case(
            "another chain",
            locked(137, &[(USDC, 1)]),
            broadcaster,
            USDC,
            None,
            false,
        ),
    ];
    if kind == DeliveryFormKind::Unshield {
        cases.push(LineCase {
            top_up: true,
            ..case("gas top-up", weth(), broadcaster, USDC, None, true)
        });
    }
    cases
}

fn set_line_case(
    root: &mut WalletRoot,
    kind: DeliveryFormKind,
    key: UnshieldAssetKey,
    case: &LineCase,
) {
    root.locked_note_amounts = case.locks.clone();
    match kind {
        DeliveryFormKind::Send => {
            let form = root.send_forms.get_mut(&key).unwrap();
            form.delivery_mode = case.delivery;
            form.selected_fee_token = case.fee_token;
            form.sponsored_funding_estimate = case.sponsorship.clone();
        }
        DeliveryFormKind::Unshield => {
            let form = root.unshield_forms.get_mut(&key).unwrap();
            form.delivery_mode = case.delivery;
            form.selected_fee_token = case.fee_token;
            form.sponsored_funding_estimate = case.sponsorship.clone();
            form.native_top_up_enabled = case.top_up;
            form.native_top_up = case.top_up.then_some(DesktopNativeTopUpPlan {
                recipient: Address::repeat_byte(9),
                wrapped_native_token: WETH,
                native_amount: U256::ONE,
                wrapped_native_amount: U256::ONE,
            });
        }
    }
}

/// The line shows exactly when a lock on the form's chain holds a token the form spends, and
/// the drawn form and the dialog's close agree on it.
#[gpui::test]
fn the_locked_notes_line_follows_the_tokens_a_form_spends(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("locked-notes-line");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let key = UnshieldAssetKey::new(1, USDC);
    for (kind, selector) in [
        (DeliveryFormKind::Send, "send-review-locked-notes"),
        (DeliveryFormKind::Unshield, "unshield-review-locked-notes"),
    ] {
        root.update_in(cx, |root, window, cx| match kind {
            DeliveryFormKind::Send => root.open_send_form(asset(1, USDC), window, cx),
            DeliveryFormKind::Unshield => root.open_unshield_form(asset(1, USDC), window, cx),
        });
        cx.run_until_parked();
        for case in line_cases(kind) {
            root.update(cx, |root, cx| {
                set_line_case(root, kind, key, &case);
                cx.notify();
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let drawn = cx.debug_bounds(selector).is_some();
            let shown = root.read_with(cx, |root, _| root.spend_form_shows_locked_notes(kind, key));
            assert_eq!(
                (drawn, shown),
                (case.shown, case.shown),
                "{kind:?}: {}",
                case.name
            );
        }
    }
    close(root, cx, &path);
}

/// A check that clears the last lock while Review holds keyboard focus moves focus to the
/// form, so Escape still reaches the Send dialog.
#[gpui::test]
fn review_focus_moves_to_the_form_when_the_line_hides(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("locked-notes-review-focus");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let key = UnshieldAssetKey::new(1, USDC);
    root.update_in(cx, |root, window, cx| {
        root.open_send_form(asset(1, USDC), window, cx);
    });
    cx.run_until_parked();
    root.update(cx, |root, cx| {
        root.locked_note_amounts = locked(1, &[(USDC, 1)]);
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("send-review-locked-notes").is_some());

    let (amount, review, form) = root.read_with(cx, |root, cx| {
        let form = root.private_action_form.as_ref().unwrap();
        (
            root.send_forms[&key].amount_input.read(cx).focus_handle(cx),
            form.review_locked_notes_focus.clone(),
            form.focus.clone(),
        )
    });
    cx.update(|window, cx| {
        amount.focus(window, cx);
        // The Submit row's fee mode toggle comes before Review.
        for _ in 0..4 {
            if review.is_focused(window) {
                break;
            }
            window.focus_next(cx);
        }
        window.draw(cx).clear(cx);
    });
    assert!(
        cx.update(|window, _| review.is_focused(window)),
        "Tab reaches Review from the amount"
    );

    cx.update(|_, cx| {
        LockedNotesView::finish_check(
            &WeakEntity::new_invalid(),
            &root.downgrade(),
            ExecutorOperationId::random().unwrap(),
            Ok(Ok(None)),
            cx,
        );
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("send-review-locked-notes").is_none());
    assert!(cx.update(|window, cx| form.contains_focused(window, cx)));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        root.read_with(cx, |root, _| !root.send_forms.contains_key(&key)),
        "Escape closes the Send form"
    );
    close(root, cx, &path);
}

/// A lock change on a chain re-checks the estimates of its open Send and Unshield forms that
/// aren't generating, also when their assets didn't change. An unchanged read re-checks none,
/// and a check that finishes after its dialog closed still reads the locks again.
#[gpui::test]
fn lock_changes_recheck_the_open_spend_forms_on_their_chain(cx: &mut TestAppContext) {
    let path = temp_wallet_db_root("locked-notes-recheck");
    let runtime = test_runtime();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(&path, &runtime, cx);
    let key = UnshieldAssetKey::new;
    // Each form opens alone, so the others are set aside while the next one opens.
    root.update_in(cx, |root, window, cx| {
        root.initialize_send_form(asset(137, USDC), window, cx);
        let other_chain = root.send_forms.remove(&key(137, USDC)).unwrap();
        root.initialize_unshield_form(asset(1, DAI), window, cx);
        let mut generating = root.unshield_forms.remove(&key(1, DAI)).unwrap();
        generating.generating = true;
        generating.delivery_mode = DeliveryMode::ManualCalldata;
        root.initialize_send_form(asset(1, USDC), window, cx);
        let send = root.send_forms.remove(&key(1, USDC)).unwrap();
        root.initialize_unshield_form(asset(1, WETH), window, cx);
        root.unshield_forms
            .get_mut(&key(1, WETH))
            .unwrap()
            .delivery_mode = DeliveryMode::ManualCalldata;
        root.send_forms.insert(key(1, USDC), send);
        root.send_forms.insert(key(137, USDC), other_chain);
        root.unshield_forms.insert(key(1, DAI), generating);
        root.locked_note_amounts = locked(1, &[(USDC, 10)]);
    });
    let ids = |root: &WalletRoot| {
        [
            root.send_forms[&key(1, USDC)].sponsored_estimate_id,
            root.unshield_forms[&key(1, WETH)].sponsored_estimate_id,
            root.unshield_forms[&key(1, DAI)].sponsored_estimate_id,
            root.send_forms[&key(137, USDC)].sponsored_estimate_id,
            root.unshield_forms[&key(1, WETH)].self_broadcast_plan_id,
        ]
    };
    for (name, locks, rechecked) in [
        (
            "unchanged",
            WalletNoteLocks::for_tests(&[(USDC, U256::from(10))], &[], &[]),
            false,
        ),
        (
            "partly released",
            WalletNoteLocks::for_tests(&[(USDC, U256::from(4))], &[], &[]),
            true,
        ),
        ("released", WalletNoteLocks::default(), true),
    ] {
        root.update(cx, |root, cx| {
            let before = ids(root);
            root.record_note_locks(Some((1, Ok(locks))), cx);
            let moved = before
                .into_iter()
                .zip(ids(root))
                .map(|(before, after)| before != after)
                .collect::<Vec<_>>();
            assert_eq!(
                moved,
                [rechecked, rechecked, false, false, rechecked],
                "{name}"
            );
        });
    }

    root.update(cx, |root, _| {
        root.locked_note_amounts = locked(1, &[(USDC, 4)]);
    });
    cx.update(|_, cx| {
        LockedNotesView::finish_check(
            &WeakEntity::new_invalid(),
            &root.downgrade(),
            ExecutorOperationId::random().unwrap(),
            Ok(Ok(None)),
            cx,
        );
    });
    assert_eq!(
        root.read_with(cx, |root, _| root.locked_note_amounts.clone()),
        None,
        "the root read the locks again, and chain 1 has no session here"
    );
    close(root, cx, &path);
}
