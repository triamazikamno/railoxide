//! Run each case in a fresh test process for cold registry and peak RSS measurements.
//! GPUI redraws include layout and paint, but no GPU submission.

use std::time::Instant;

use alloy::primitives::address;
use gpui_kit::test::TestWindowExt as _;

use super::*;
use crate::root::private_swap::WalletConnectFixture as Fixture;

const KEY: &str = "review:7";

fn draw(cx: &mut gpui::VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn measure(
    cx: &mut gpui::TestAppContext,
    fixture: Fixture,
    described: bool,
    prepare: impl FnOnce(&mut Value),
) {
    with_request_window(cx, |root, cx, _| {
        let account = root.update_in(cx, |root, _, _| root.public_accounts[1].clone());
        let weth = address!("c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2");
        let mut params = ui_fixture::fixture_params(fixture, account.address, weth);
        prepare(&mut params[1]["message"]);
        let bytes = serde_json::to_vec(&params).unwrap().len();

        let start = Instant::now();
        let mut request = ui_fixture::request_from_params(&account, fixture, &params).unwrap();
        request.key = KEY.into();
        let admission = start.elapsed();
        let start = Instant::now();
        root.update_in(cx, |root, window, cx| {
            root.walletconnect
                .pending_requests
                .insert(KEY.into(), request);
            root.open_walletconnect_request_dialog(KEY.into(), window, cx);
        });
        draw(cx);
        let review = start.elapsed();
        cx.update(|window, _| {
            assert_eq!(window.try_find("community-disclaimer").is_some(), described);
        });

        let mut frames = [Duration::ZERO; 11];
        for frame in &mut frames {
            let start = Instant::now();
            draw(cx);
            *frame = start.elapsed();
        }
        frames.sort_unstable();
        let start = Instant::now();
        root.update_in(cx, |root, window, cx| {
            root.approve_walletconnect_request(KEY, window, cx);
        });
        draw(cx);
        let authorization = start.elapsed();
        println!(
            "{bytes} bytes, admission {admission:?}, first review {review:?}, cached median {:?}, cached max {:?}, authorization {authorization:?}",
            frames[5], frames[10],
        );
        assert!(
            cx.debug_bounds("wallet-spend-auth-lifetime-select")
                .is_some()
        );
        cx.update(|window, _| {
            if described {
                window
                    .within("authorization-community")
                    .find("community-disclaimer");
            } else {
                assert!(window.try_find("community-disclaimer").is_none());
            }
        });
        root.update_in(cx, WalletRoot::clear_walletconnect_request_dialog_state);
    });
}

fn repeat_allowance(message: &mut Value, count: usize) {
    // Use the short amount so the 512-field case fits inside the independent text budget.
    let entry = message["details"][1].take();
    message["details"] = Value::Array(vec![entry; count]);
}

macro_rules! measurement {
    ($name:ident, $fixture:ident, $described:literal, $prepare:expr) => {
        #[gpui::test]
        #[ignore = "manual timing on an idle host"]
        fn $name(cx: &mut gpui::TestAppContext) {
            measure(cx, Fixture::$fixture, $described, $prepare);
        }
    };
}

measurement!(cow, Cow, true, |_| {});
measurement!(batch, ListedBatch, true, |_| {});
measurement!(fields, ListedBatch, true, |message| repeat_allowance(
    message, 255
));
measurement!(fallback, ListedBatch, false, |message| repeat_allowance(
    message, 256
));
measurement!(safe, ListedSafe, true, |_| {});
measurement!(bytes, ListedSafe, true, |message| {
    message["data"] = json!(alloy::hex::encode_prefixed(vec![
        0x42;
        erc7730::MAX_CALLDATA_BYTES
            - 1024
    ]));
});
measurement!(miss, Miss, false, |_| {});
