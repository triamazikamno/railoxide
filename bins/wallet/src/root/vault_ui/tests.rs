use super::*;
use gpui::{AppContext as _, Context, Render, TestAppContext};
use gpui_component::Root;
use gpui_kit::test::TestWindowExt;
use wallet_ops::vault::DeviceAuthStatus;

struct UnlockWindow(Entity<WalletRoot>);

impl Render for UnlockWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        div()
            .w_full()
            .p_4()
            .child(self.0.read(cx).render_unlock_vault(self.0.clone()))
    }
}

#[gpui::test]
fn unlock_device_auth_is_inside_the_password_field_and_activates_from_the_keyboard(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    cx.update(crate::root::install_wallet_action_bindings);
    let mut root = None;
    let (_host, cx) = cx.add_window_view(|window, cx| {
        let wallet = crate::root::tests::public_accounts::fixture_root(
            directory.path(),
            &runtime,
            window,
            cx,
        );
        root = Some(wallet.clone());
        let view = cx.new(|cx| {
            cx.observe(&wallet, |_, _, cx| cx.notify()).detach();
            UnlockWindow(wallet)
        });
        Root::new(view, window, cx)
    });
    let root = root.unwrap();
    cx.simulate_resize(gpui::size(px(480.), px(320.)));

    for key in ["space", "enter"] {
        cx.update(|window, cx| {
            root.update(cx, |root, cx| {
                root.lock_vault(window, cx);
                // Display the macOS action without requiring a device_auth record in the fixture.
                root.device_auth.touch_id_supported = true;
                root.device_auth.touch_id_status = DeviceAuthStatus::Enabled;
                root.vault_inputs
                    .unlock_password_input
                    .update(cx, |input, cx| {
                        input.set_value("unsubmitted password", window, cx);
                        input.focus(window, cx);
                    });
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let input_id = root.read(cx).vault_inputs.unlock_password_input.entity_id();
            let input = window.find(("input", input_id));
            assert_eq!(input.role(), Some(gpui::accesskit::Role::PasswordInput));
            assert!(
                input.value().is_none(),
                "the password must stay out of accessibility values"
            );
            let group_id = ("vault-password-device-auth", input_id);
            let group = window.find(group_id).bounds();
            let button = window.within(group_id).find("unlock-wallet-vault-touch-id");
            let bounds = button.bounds();
            assert!(
                group.left() <= bounds.left()
                    && group.top() <= bounds.top()
                    && bounds.right() <= group.right()
                    && bounds.bottom() <= group.bottom(),
                "Touch ID must render inside the password field"
            );
            assert!(
                button.label().is_some(),
                "the icon needs an accessible name"
            );
            window.press("tab", cx);
            assert_eq!(
                window.find("unlock-wallet-vault-touch-id").focused(),
                Some(true),
                "Tab from the password must reach Touch ID before password submission"
            );
        });
        cx.update(|window, cx| window.press(key, cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            // Activation rechecks enrollment. The fixture has none, so the icon disappears.
            assert!(window.try_find("unlock-wallet-vault-touch-id").is_none());
            let root = root.read(cx);
            assert_eq!(
                root.vault_inputs.unlock_password_input.read(cx).value(),
                "unsubmitted password"
            );
            assert!(matches!(root.vault_state, VaultState::UnlockVault));
            assert!(!root.unlock_in_progress);
        });
    }

    for (password_pending, device_auth_pending) in [(true, false), (false, true)] {
        cx.update(|window, cx| {
            root.update(cx, |root, cx| {
                root.device_auth.touch_id_supported = true;
                root.device_auth.touch_id_status = DeviceAuthStatus::Enabled;
                root.unlock_in_progress = password_pending;
                root.device_auth.in_progress = device_auth_pending;
                root.vault_inputs
                    .unlock_password_input
                    .update(cx, |input, cx| {
                        input.focus(window, cx);
                    });
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let input_id = root.read(cx).vault_inputs.unlock_password_input.entity_id();
            window.click(("input", input_id), cx);
            window.input("blocked", cx);
            window.press("tab", cx);
            assert_ne!(
                window.find("unlock-wallet-vault-touch-id").focused(),
                Some(true),
                "pending unlocks must keep Touch ID out of the tab order"
            );
            window.click("unlock-wallet-vault-touch-id", cx);
        });
        cx.update(|window, cx| window.press("space", cx));
        cx.update(|window, cx| window.press("enter", cx));
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("unlock-wallet-vault-touch-id").is_some());
            assert_eq!(
                root.read(cx)
                    .vault_inputs
                    .unlock_password_input
                    .read(cx)
                    .value(),
                "unsubmitted password"
            );
        });
    }
    cx.update(|window, _| window.remove_window());
}

#[gpui::test]
fn closing_add_wallet_programmatically_clears_the_import_form(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = crate::root::tests::wallet_view_root(directory.path(), &runtime, cx);
    root.update_in(cx, WalletRoot::open_add_wallet_dialog);
    root.update_in(cx, |root, window, cx| root.choose_import_wallet(window, cx));
    cx.update(TestWindowExt::render_frame);
    root.update_in(cx, |root, window, cx| {
        let inputs = &root.vault_inputs;
        inputs.import_mnemonic_input.update(cx, |input, cx| {
            input.replace_all("unfinished import", window, cx);
        });
        inputs.add_wallet_password_input.update(cx, |input, cx| {
            input.replace_all("unfinished password", window, cx);
        });
    });

    cx.update(WindowExt::close_all_dialogs);
    cx.run_until_parked();
    root.read_with(cx, |root, cx| {
        let inputs = &root.vault_inputs;
        assert!(inputs.import_mnemonic_input.read(cx).value().is_empty());
        assert!(inputs.add_wallet_password_input.read(cx).value().is_empty());
    });
    cx.update(|window, _| window.remove_window());
}

#[gpui::test]
fn add_wallet_offers_device_setup_only_with_hardware_support(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let (_host, cx) = cx.add_window_view(|window, cx| {
        let wallet = crate::root::tests::public_accounts::fixture_root(
            directory.path(),
            &runtime,
            window,
            cx,
        );
        let view = cx.new(|_| UnlockWindow(wallet.clone()));
        cx.defer_in(window, move |_, window, cx| {
            wallet.update(cx, |root, cx| root.open_add_wallet_dialog(window, cx));
        });
        Root::new(view, window, cx)
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.find("generate-vault-wallet");
        window.find("import-vault-wallet");
        for id in ["ledger-derived-vault-wallet", "trezor-derived-vault-wallet"] {
            assert_eq!(
                window.try_find(id).is_some(),
                cfg!(feature = "hardware"),
                "{id}"
            );
        }
        window.remove_window();
    });
}

#[cfg(feature = "hardware")]
#[gpui::test]
fn hardware_account_rows_open_from_the_keyboard(cx: &mut TestAppContext) {
    use crate::root::tests::wallet_management::hardware_account_picker_row;
    use ui::dialog::WalletDialogExt as _;

    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    cx.update(gpui_component::init);
    let mut root = None;
    let (_host, cx) = cx.add_window_view(|window, cx| {
        let wallet = crate::root::tests::public_accounts::fixture_root(
            directory.path(),
            &runtime,
            window,
            cx,
        );
        root = Some(wallet.clone());
        let view = cx.new(|_| UnlockWindow(wallet));
        Root::new(view, window, cx)
    });
    let root = root.unwrap();
    cx.update(|window, cx| {
        let root = root.clone();
        window.open_wallet_dialog(cx, move |dialog, _, _| {
            let rows = ["first", "second"].map(|id| hardware_account_picker_row(id, id, 0, true));
            dialog
                .on_ok(|_, _, _| false)
                .child(div().children(rows.iter().enumerate().map(|(index, row)| {
                    render_hardware_profile_account_row(&root, row, false, index == 0)
                })))
        });
    });

    // Without a device session, opening a row reports that the profile is locked.
    for keys in [&["enter"][..], &["tab", "enter"], &["shift-tab", "enter"]] {
        cx.run_until_parked();
        cx.update(|window, cx| {
            root.update(cx, |root, _| root.hardware_profile_unlock.error = None);
            window.render_frame(cx);
        });
        for key in keys {
            cx.update(|window, cx| window.press(key, cx));
        }
        assert_eq!(
            root.read_with(cx, |root, _| root.hardware_profile_unlock.error.clone())
                .as_deref(),
            Some("Unlock the hardware profile first"),
            "{keys:?}"
        );
    }

    // In the unlock dialog, Enter acts on the default choice, except when the device doesn't hold
    // the wallet the unlock is for.
    for (target, listed) in [
        (None, true),
        (None, false),
        (Some("missing"), true),
        (Some("missing"), false),
    ] {
        cx.update(|window, cx| {
            root.update(cx, |root, cx| {
                root.choose_hardware_wallet(HardwareDeviceKind::Trezor, window, cx);
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            root.update(cx, |root, cx| {
                let unlock = &mut root.hardware_profile_unlock;
                unlock.target_wallet_id = target.map(Arc::from);
                unlock.session = Some(wallet_ops::vault::HardwareProfileSession::unmatched(
                    HardwareDeviceKind::Trezor,
                    wallet_ops::vault::HardwareProfileBinding::evm_address_fingerprint("test"),
                    None,
                ));
                if listed {
                    unlock.accounts = vec![hardware_account_picker_row("first", "first", 0, true)];
                }
                unlock.error = Some(Arc::from("mismatch"));
                cx.notify();
            });
            window.render_frame(cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.press("enter", cx));
        cx.run_until_parked();
        // Opening the row replaces the error, and Continue clears it.
        let acted = root.read_with(cx, |root, _| {
            root.hardware_profile_unlock.error.as_deref() != Some("mismatch")
        });
        assert_eq!(
            acted,
            target.is_none(),
            "{target:?}, account listed: {listed}"
        );
    }
    cx.update(|window, _| window.remove_window());
}
