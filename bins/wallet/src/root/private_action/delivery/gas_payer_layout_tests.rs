use super::*;
use crate::root::tests::public_accounts::fixture_root;
use gpui::{Render, VisualTestContext};
use wallet_ops::PublicAccountBalance;

fn picker_root(
    path: &std::path::Path,
    runtime: &tokio::runtime::Runtime,
    window: &mut Window,
    cx: &mut App,
) -> Entity<WalletRoot> {
    let root = fixture_root(path, runtime, window, cx);
    root.update(cx, |root, _| {
        let mut chain = root.effective_chain_configs.get(1).unwrap().clone();
        chain.rpc_route = wallet_ops::RpcChainRoute::new(
            1,
            vec![reqwest::Url::parse("http://127.0.0.1:1").unwrap()],
        );
        root.effective_chain_configs = std::iter::once(chain).collect();
        root.public_accounts.truncate(3);
        root.public_accounts[0].label = Some("Main".into());
        root.public_accounts[1].label = Some("Savings".into());
        root.public_accounts[2].label = Some("Savings backup".into());
        root.publish_gateway_desktop_state();
    });
    root
}

fn refresh(
    root: &Entity<WalletRoot>,
    id: &str,
    row: Option<PublicAccountBalance>,
    cx: &mut VisualTestContext,
) {
    root.update(cx, |root, cx| {
        let scope = root.current_public_balance_scope(1).unwrap();
        let ticket = root
            .public_balance_cache
            .begin_refresh(&scope, [id])
            .unwrap();
        let result = row
            .map(|row| PublicBalanceSnapshot {
                chain_id: 1,
                refreshed_at: std::time::SystemTime::now(),
                accounts: vec![row],
            })
            .ok_or_else(|| eyre::eyre!("rpc down"));
        root.apply_public_balance_refresh_result(ticket, Ok(result), None, cx);
    });
}

fn observed(
    root: &Entity<WalletRoot>,
    cx: &VisualTestContext,
    index: usize,
) -> PublicAccountBalance {
    let mut row = root.read_with(cx, |root, _| {
        root.public_balance_snapshot.as_ref().unwrap().accounts[index].clone()
    });
    row.observed_at = Some(std::time::Instant::now());
    row.observed_block = Some(10);
    row
}

#[gpui::test]
fn gas_payer_balances_align_at_menu_edge_and_rows_remain_selectable(cx: &mut gpui::TestAppContext) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut wallet = None;
    let (_host, visual) = cx.add_window_view(|window, cx| {
        let root = picker_root(path.path(), &runtime, window, cx);
        wallet = Some(root.clone());
        gpui_component::Root::new(root, window, cx)
    });
    let root = wallet.unwrap();
    let first = observed(&root, visual, 0);
    let mut second = observed(&root, visual, 1);
    second.balances[0].amount =
        PublicBalanceAmount::Available(U256::from(123_456_000_000_000_000_000_u128));
    refresh(&root, "account-0", Some(first), visual);
    refresh(&root, "account-1", Some(second), visual);
    let items = root.read_with(visual, |wallet, _| {
        self_broadcast_gas_payer_select_items(&wallet.public_accounts, 1, &root.downgrade())
    });
    crate::root::ui_helpers::select_layout_test::assert_balances_align_and_rows_select(
        cx,
        items,
        [380.0, 320.0],
        false,
        ["gas-payer-balance-Main", "gas-payer-balance-Savings"],
        "account-1",
        Some("gas-payer-fetch-account-2"),
    );
}

#[derive(Clone)]
struct Picker {
    root: Entity<WalletRoot>,
    key: UnshieldAssetKey,
    select: Entity<SelectState<FullWidthSelectItems<SelfBroadcastGasPayerSelectItem>>>,
}

impl Picker {
    fn new(root: Entity<WalletRoot>, window: &mut Window, cx: &mut App) -> Self {
        let asset = UnshieldAsset {
            chain_id: 1,
            token: Address::repeat_byte(0x55),
            label: "TEST".into(),
            decimals: Some(18),
            total: U256::from(1_000),
            poi_verified_total: U256::from(1_000),
            max_batched: U256::from(1_000),
            icon_path: None,
        };
        let key = UnshieldAssetKey::from_asset(&asset);
        let select = root.update(cx, |root, cx| {
            root.initialize_send_form(asset, window, cx);
            let form = root.send_forms.get_mut(&key).unwrap();
            form.delivery_mode = DeliveryMode::SelfBroadcast;
            form.self_broadcast_gas_payer_uuid = Some(Arc::from("account-0"));
            root.sync_self_broadcast_gas_payer_selects(window, cx);
            root.send_forms[&key]
                .self_broadcast_gas_payer_select
                .clone()
        });
        Self { root, key, select }
    }

    fn check(&self, cx: &mut VisualTestContext, expected: &str, fetch: bool) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let input = window.focused_input(cx).expect("search stays focused");
            assert_eq!(input.value(cx), "savings");
            assert_eq!(
                self.select.read(cx).selected_value().map(AsRef::as_ref),
                Some("account-0")
            );
            let wallet = self.root.read(cx);
            assert_eq!(
                wallet.send_forms[&self.key]
                    .self_broadcast_gas_payer_uuid
                    .as_deref(),
                Some("account-0")
            );
            assert_eq!(wallet.gas_payer_balance(1, "account-1").0, expected);
        });
        assert!(cx.debug_bounds("gas-payer-balance-Main").is_none());
        assert!(cx.debug_bounds("gas-payer-balance-Savings").is_some());
        assert!(
            cx.debug_bounds("gas-payer-balance-Savings backup")
                .is_some()
        );
        assert_eq!(
            cx.debug_bounds("gas-payer-fetch-account-1").is_some(),
            fetch
        );
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let wallet = self.root.read(cx);
        let form = &wallet.send_forms[&self.key];
        div().w(px(380.)).child(render_self_broadcast_settings(
            self.root.clone(),
            wallet,
            self.key,
            DeliveryFormKind::Send,
            &wallet.public_accounts,
            form.self_broadcast_gas_payer_uuid.as_deref(),
            &self.select,
            form.self_broadcast_funding,
            &form.sponsored_custom_incentive_input,
            true,
            None,
            None,
            false,
        ))
    }
}

#[gpui::test]
fn filtered_gas_payer_retries_follow_live_cache_without_changing_selection(
    cx: &mut gpui::TestAppContext,
) {
    let path = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut handles = None;
    let (_host, cx) = cx.add_window_view(|window, cx| {
        let root = picker_root(path.path(), &runtime, window, cx);
        let picker = Picker::new(root, window, cx);
        handles = Some(picker.clone());
        let picker = cx.new(|_| picker);
        gpui_component::Root::new(picker, window, cx)
    });
    let picker = handles.unwrap();
    let root = &picker.root;
    let mut complete = observed(root, cx, 1);
    let other = observed(root, cx, 2);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let trigger = cx.debug_bounds("self-broadcast-signer-select").unwrap();
    cx.simulate_click(trigger.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_input("savings");
    picker.check(cx, "Not fetched", true);
    refresh(root, "account-1", None, cx);
    picker.check(cx, "Refresh failed", true);
    refresh(root, "account-1", Some(complete.clone()), cx);
    picker.check(cx, "1 ETH", false);
    refresh(root, "account-1", None, cx);
    picker.check(cx, "1 ETH · stale\nRefresh failed", true);
    refresh(root, "account-2", Some(other), cx);
    picker.check(cx, "1 ETH · stale\nRefresh failed", true);
    let mut partial = complete.clone();
    partial.balances[1].amount = PublicBalanceAmount::Unavailable;
    refresh(root, "account-1", Some(partial.clone()), cx);
    picker.check(cx, "1 ETH · stale", true);
    partial.balances[0].amount = PublicBalanceAmount::Unavailable;
    refresh(root, "account-1", Some(partial), cx);
    picker.check(cx, "Unavailable", true);
    complete.balances[0].amount = PublicBalanceAmount::Available(U256::ZERO);
    refresh(root, "account-1", Some(complete), cx);
    picker.check(cx, "0 ETH", false);

    // Invalidation can precede the next snapshot. Retrying from the filtered menu
    // starts just this read and keeps the query focused while it runs.
    root.update(cx, |root, cx| {
        let scope = root.current_public_balance_scope(1).unwrap();
        root.public_balance_cache
            .fence_account(&scope, &root.public_accounts[1], false, Some(11));
        cx.notify();
    });
    picker.check(cx, "0 ETH · stale", true);
    let retry = cx.debug_bounds("gas-payer-fetch-account-1").unwrap();
    cx.simulate_click(retry.center(), gpui::Modifiers::none());
    picker.check(cx, "0 ETH · stale", true);
    root.read_with(cx, |root, _| {
        assert_eq!(
            root.public_refreshing_accounts(),
            ["account-1".to_owned()].into()
        );
    });

    // The label row shows the gas payer's balance under Public balance only.
    assert!(cx.debug_bounds("self-broadcast-signer-balance").is_some());
    root.update(cx, |root, cx| {
        root.send_forms
            .get_mut(&picker.key)
            .unwrap()
            .self_broadcast_funding = SelfBroadcastFundingMode::PrivateSponsorship;
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("self-broadcast-signer-balance").is_none());
}
