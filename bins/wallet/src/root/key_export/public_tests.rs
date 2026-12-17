use gpui::{ClipboardItem, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, px};
use gpui_component::WindowExt as _;
use gpui_kit::{
    base::test_support::texts,
    test::{TestQueryExt as _, TestWindowExt},
};
use wallet_ops::vault::{parse_public_evm_private_key, public_evm_address_from_private_key};
use zeroize::Zeroizing;

use super::{
    DeviceAuthMethod, DeviceAuthPassword, ImportedKeyAction, KeyExportSecretKind::Imported,
};
use crate::root::{
    SelectedNetwork, WalletRoot, WalletTab,
    spend_authorization::tests::{mixed::hardware_wallet, remember_spend},
    tests::wallet_view_root,
};

const SHOW: super::KeyExportSecretKind = Imported(ImportedKeyAction::Reveal);
const PASSWORD: &str = "public list test password";
const REVEAL: &str = "public-key-export-reveal";
const COPY: &str = "public-key-export-copy";

fn with_wallet(
    cx: &mut TestAppContext,
    test: impl FnOnce(&Entity<WalletRoot>, &mut VisualTestContext, &tokio::runtime::Runtime),
) {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
    cx.simulate_resize(gpui::size(px(1224.), px(900.)));
    test(&root, cx, &runtime);
    cx.update(|window, _| window.remove_window());
}

fn import(root: &WalletRoot, key: u8, name: &str, global: bool) -> String {
    let store = root.vault_store.as_ref().unwrap();
    let session = root.view_session.as_ref().unwrap();
    let value = Zeroizing::new(format!("{key:064x}"));
    if root.tron_selected() {
        store
            .import_tron_account(PASSWORD, session, &value, Some(name), global)
            .unwrap()
            .tron_account_uuid
    } else {
        store
            .import_public_account(PASSWORD, session, &value, Some(name), global)
            .unwrap()
            .public_account_uuid
    }
}

#[gpui::test]
fn export_is_menu_only_and_opens_masked_for_the_clicked_import(cx: &mut TestAppContext) {
    with_wallet(cx, |root, cx, _| {
        for (network, scope) in [
            (SelectedNetwork::Evm(1), "EVM · Global"),
            (SelectedNetwork::Tron, "Tron · This wallet"),
        ] {
            let (uuid, address) = root.update_in(cx, |root, window, cx| {
                root.selected_network = network;
                let selected = import(root, 1, "Selected", false);
                let uuid = import(root, 2, "Backup", !root.tron_selected());
                root.reload_public_accounts(window, cx);
                root.set_listed_selected_uuid(Some(selected.into()));
                root.select_wallet_tab(WalletTab::Public, cx);
                let account = root.listed_account_for_uuid(Some(&uuid)).unwrap();
                let address = if root.tron_selected() {
                    wallet_ops::tron::address::encode_tron_address(account.address)
                } else {
                    format!("{:#x}", account.address)
                };
                cx.notify();
                (uuid, address)
            });
            cx.update(|window, cx| {
                window.render_frame(cx);
                assert!(window.find_by_label("Delete").visible());
                assert!(window.try_find_by_label("Export private key…").is_none());
            });
            let row = cx
                .debug_bounds(format!("public-row-{uuid}").leak())
                .unwrap();
            cx.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
            cx.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::none());
            cx.update(TestWindowExt::render_frame);
            // Export immediately precedes the destructive Delete item.
            cx.simulate_keystrokes("up up enter");
            cx.update(|window, cx| {
                window.render_frame(cx);
                let content = texts(window);
                for expected in [scope, "Backup", &address] {
                    assert!(
                        content
                            .iter()
                            .any(|item| item.visible() && item.text() == expected),
                        "missing export detail {expected}"
                    );
                }
                assert!(content.iter().any(|item| {
                    item.visible()
                        && item.text().contains("Anyone with this key can spend")
                        && item.text().contains("clipboard history")
                }));
            });
            assert!(cx.debug_bounds(REVEAL).is_some());
            assert!(cx.debug_bounds(COPY).is_some());
            assert_masked(cx);
            cx.simulate_keystrokes("escape");
            cx.update(|window, cx| assert!(!window.has_active_dialog(cx)));
        }
    });
}

fn clipboard(cx: &VisualTestContext) -> Zeroizing<String> {
    Zeroizing::new(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default(),
    )
}

fn assert_masked(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.find_by_label("Show private key").visible());
    });
}

fn click_control(cx: &mut VisualTestContext, id: &'static str) {
    cx.update(TestWindowExt::render_frame);
    let bounds = cx.debug_bounds(id).unwrap();
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn masked_copy_authenticates_without_displaying_or_retaining_the_key(cx: &mut TestAppContext) {
    with_wallet(cx, |root, cx, _| {
        let address = root.update_in(cx, |root, window, cx| {
            root.selected_network = SelectedNetwork::Tron;
            let uuid = import(root, 1, "Backup", true);
            root.reload_public_accounts(window, cx);
            let target = root.imported_account_target(&uuid).unwrap();
            let address = target.account.address;
            root.open_public_key_export_dialog(target, window, cx);
            cx.write_to_clipboard(ClipboardItem::new_string("untouched".into()));
            address
        });
        click_control(cx, COPY);
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.find("public-key-export-submit").visible());
            window.input("x", cx);
            window.press("enter", cx);
        });
        cx.run_until_parked();
        assert!(matches!(clipboard(cx).as_str(), "untouched"));
        cx.update(|window, cx| {
            window.press("backspace", cx);
            window.input(PASSWORD, cx);
            window.press("enter", cx);
        });
        cx.run_until_parked();
        assert_masked(cx);
        assert!(!root.read_with(cx, |root, _| root.key_export.is_revealed(SHOW)));
        let key = parse_public_evm_private_key(&clipboard(cx)).unwrap();
        assert_eq!(public_evm_address_from_private_key(&key).unwrap(), address);

        click_control(cx, REVEAL);
        cx.update(|window, cx| {
            window.input(PASSWORD, cx);
            window.press("enter", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.find_by_label("Hide private key").visible());
        });
        click_control(cx, REVEAL);
        assert_masked(cx);
        click_control(cx, COPY);
        cx.update(TestWindowExt::render_frame);
        assert!(
            cx.debug_bounds("wallet-key-export-password-cancel")
                .is_some()
        );
    });
}

#[gpui::test]
fn imported_key_needs_fresh_auth_and_copy_rechecks_the_live_account(cx: &mut TestAppContext) {
    with_wallet(cx, |root, cx, _| {
        let (account, unchanged) = root.update_in(cx, |root, window, cx| {
            hardware_wallet(root);
            let uuid = import(root, 1, "Backup", false);
            root.reload_public_accounts(window, cx);
            let unchanged = remember_spend(root, PASSWORD);
            let target = root.imported_account_target(&uuid).unwrap();
            let account = target.account.clone();
            root.open_public_key_export_dialog(target, window, cx);
            cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
            (account, unchanged)
        });
        retry_after_hardware_refresh(root, cx);
        assert!(root.read_with(cx, |root, _| unchanged(root)));
        assert!(matches!(clipboard(cx).as_str(), "unchanged"));
        let copy = cx.debug_bounds(COPY).unwrap();
        cx.simulate_click(copy.center(), Modifiers::none());
        let key = parse_public_evm_private_key(&clipboard(cx)).unwrap();
        assert_eq!(
            public_evm_address_from_private_key(&key).unwrap(),
            account.address
        );

        // Remove the record between press and release, before the next render can hide Copy.
        cx.update(TestWindowExt::render_frame);
        let copy = cx.debug_bounds(COPY).unwrap();
        cx.simulate_mouse_down(copy.center(), MouseButton::Left, Modifiers::none());
        cx.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("untouched".into()));
            let root = root.read(cx);
            root.vault_store
                .as_ref()
                .unwrap()
                .delete_imported_public_account(
                    root.view_session.as_ref().unwrap(),
                    &account.public_account_uuid,
                )
                .unwrap();
        });
        cx.simulate_mouse_up(copy.center(), MouseButton::Left, Modifiers::none());
        assert!(matches!(clipboard(cx).as_str(), "untouched"));
        assert_masked_error(root, cx, "no longer available");
        root.update_in(cx, WalletRoot::lock_vault);
        assert!(clipboard(cx).is_empty());
        cx.update(|window, cx| assert!(!window.has_active_dialog(cx)));
    });
}

fn retry_after_hardware_refresh(root: &Entity<WalletRoot>, cx: &mut VisualTestContext) {
    cx.update(TestWindowExt::render_frame);
    let reveal = cx.debug_bounds(REVEAL).unwrap();
    cx.simulate_click(reveal.center(), Modifiers::none());
    cx.update(|window, cx| {
        window.input("x", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(texts(window).iter().any(|item| {
            item.visible() && item.text().contains("Password did not unlock the vault")
        }));
    });
    assert!(
        cx.debug_bounds("wallet-key-export-password-cancel")
            .is_some()
    );
    assert!(!root.read_with(cx, |root, _| root.key_export.is_revealed(SHOW)));
    // A hardware profile refresh replaces the outer Arc without reopening the wallet.
    root.update(cx, |root, cx| {
        let view = root.view_session.as_ref().unwrap();
        let profile = view.hardware_profile_session().unwrap().clone();
        root.view_session = Some(view.clone_with_hardware_profile_session(profile).into());
        cx.notify();
    });
    cx.update(|window, cx| {
        window.press("backspace", cx);
        window.input(PASSWORD, cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    cx.update(TestWindowExt::render_frame);
}

fn assert_masked_error(root: &Entity<WalletRoot>, cx: &mut VisualTestContext, message: &str) {
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            texts(window)
                .iter()
                .any(|t| t.visible() && t.text().contains(message)),
            "missing {message}"
        );
        assert!(!root.read(cx).key_export.is_revealed(SHOW));
    });
    assert!(cx.debug_bounds(COPY).is_none());
    assert!(cx.debug_bounds(REVEAL).is_none());
    assert!(
        cx.debug_bounds("wallet-key-export-password-cancel")
            .is_none()
    );
}

#[gpui::test]
fn vault_failures_end_reveal_with_distinct_safe_messages(cx: &mut TestAppContext) {
    use wallet_ops::vault::PublicKeyExportError::{
        AddressMismatch, Unavailable, Unreadable, Vault,
    };
    with_wallet(cx, |root, cx, _| {
        let target = root.update_in(cx, |root, window, cx| {
            let uuid = import(root, 1, "Backup", false);
            root.reload_public_accounts(window, cx);
            root.imported_account_target(&uuid).unwrap()
        });
        for (error, message) in [
            (Unavailable, "no longer available"),
            (Unreadable, "could not be read"),
            (AddressMismatch, "does not match"),
            (Vault, "Couldn’t export"),
        ] {
            root.update_in(cx, |root, window, cx| {
                root.open_public_key_export_dialog(target.clone(), window, cx);
                root.key_export
                    .imported
                    .upgrade()
                    .unwrap()
                    .finish(ImportedKeyAction::Reveal, Err(error), window, cx)
                    .unwrap();
            });
            assert_masked_error(root, cx, message);
        }
    });
}

#[gpui::test]
fn global_export_ends_when_deletion_replaces_the_wallet_during_auth(cx: &mut TestAppContext) {
    with_wallet(cx, |root, cx, runtime| {
        let (uuid, prompt) = root.update_in(cx, |root, window, cx| {
            hardware_wallet(root);
            root.vault_view_unlock = Some(
                root.vault_store
                    .as_ref()
                    .unwrap()
                    .unlock_view(PASSWORD)
                    .unwrap()
                    .into(),
            );
            let uuid = import(root, 3, "Backup", true);
            root.reload_public_accounts(window, cx);
            root.open_public_key_export_dialog(
                root.imported_account_target(&uuid).unwrap(),
                window,
                cx,
            );
            cx.write_to_clipboard(ClipboardItem::new_string("untouched".into()));
            let prompt =
                root.open_key_export_password_dialog(Imported(ImportedKeyAction::Copy), window, cx);
            prompt.update(cx, |prompt, cx| {
                prompt
                    .password_input
                    .update(cx, |input, cx| input.set_value("partial", window, cx));
                prompt.device_auth_pending = true;
            });
            (uuid, prompt)
        });
        cx.update(TestWindowExt::render_frame);
        assert!(
            cx.debug_bounds("wallet-key-export-password-cancel")
                .is_some()
        );
        root.update_in(cx, |root, window, cx| {
            root.delete_wallet_from_dialog("hw".into(), true, window, cx);
        });
        crate::root::tests::public_accounts::drive_until(cx, runtime, |cx| {
            root.read_with(cx, |root, _| {
                root.selected_wallet_id.as_deref() == Some("preview")
            })
        });
        assert_masked_error(root, cx, "wallet or network family changed");
        assert!(prompt.read_with(cx, |prompt, cx| {
            prompt.password_input.read(cx).value().is_empty()
        }));
        root.update_in(cx, |root, window, cx| {
            root.open_public_key_export_dialog(
                root.imported_account_target(&uuid).unwrap(),
                window,
                cx,
            );
        });
        prompt.update_in(cx, |prompt, window, cx| {
            prompt.finish_device_auth(
                DeviceAuthMethod::TouchId,
                DeviceAuthPassword::Password(Zeroizing::new(PASSWORD.into())),
                window,
                cx,
            );
        });
        cx.update(TestWindowExt::render_frame);
        assert_masked(cx);
        assert!(matches!(clipboard(cx).as_str(), "untouched"));
    });
}

#[gpui::test]
fn revealed_key_expires_on_family_change_dismissal_and_lock(cx: &mut TestAppContext) {
    with_wallet(cx, |root, cx, _| {
        let target = root.update_in(cx, |root, window, cx| {
            let uuid = import(root, 1, "Backup", true);
            root.reload_public_accounts(window, cx);
            root.imported_account_target(&uuid).unwrap()
        });
        let reveal = |cx: &mut VisualTestContext| {
            let prompt = root.update_in(cx, |root, window, cx| {
                root.open_public_key_export_dialog(target.clone(), window, cx);
                root.open_key_export_password_dialog(SHOW, window, cx)
            });
            prompt.update_in(cx, |prompt, window, cx| {
                prompt.submit_password(&Zeroizing::new(PASSWORD.into()), window, cx);
            });
            cx.update(TestWindowExt::render_frame);
            assert!(root.read_with(cx, |root, _| root.key_export.is_revealed(SHOW)));
        };
        reveal(cx);
        root.update(cx, |root, _| {
            root.selected_network = SelectedNetwork::Evm(10);
        });
        cx.update(TestWindowExt::render_frame);
        assert!(root.read_with(cx, |root, _| root.key_export.is_revealed(SHOW)));
        for network in [SelectedNetwork::Tron, SelectedNetwork::Evm(1)] {
            root.update(cx, |root, _| root.selected_network = network);
            assert_masked_error(root, cx, "wallet or network family changed");
        }
        reveal(cx);
        cx.update(gpui_component::WindowExt::close_all_dialogs);
        assert!(!root.read_with(cx, |root, _| root.key_export.is_revealed(SHOW)));
        reveal(cx);
        root.update_in(cx, WalletRoot::lock_vault);
        assert!(!root.read_with(cx, |root, _| root.key_export.is_revealed(SHOW)));
    });
}
