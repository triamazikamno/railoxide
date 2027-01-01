use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use gpui_component::input::InputState;
use gpui_kit::test::TestWindowExt;
use zeroize::Zeroizing;

use super::KeyExportSecretKind::{Mnemonic, ShareableViewingKey};
use crate::root::{WalletRoot, tests::wallet_view_root};

const PASSWORD: &str = "public list test password";

fn with_viewing_key(
    cx: &mut TestAppContext,
    test: impl FnOnce(&Entity<WalletRoot>, &mut VisualTestContext, &str),
) {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (root, cx) = wallet_view_root(directory.path(), &runtime, cx);
    let key = root.read_with(cx, |root, _| {
        root.vault_store
            .as_ref()
            .unwrap()
            .export_wallet_shareable_viewing_key_for_context(PASSWORD, "preview")
            .unwrap()
    });
    test(&root, cx, &key);
    cx.update(|window, _| window.remove_window());
}

fn preview(root: &Entity<WalletRoot>, cx: &mut VisualTestContext, key: &str) -> Entity<InputState> {
    root.update_in(cx, WalletRoot::choose_viewing_key_import);
    let input = root.read_with(cx, |root, _| {
        let form = root.vault_inputs.viewing_key_import.as_ref().unwrap();
        assert!(!form.proof_maintenance && form.address().is_none());
        form.input.clone()
    });
    input.update_in(cx, |input, window, cx| {
        assert!(input.presentation().is_masked());
        input.set_value(key, window, cx);
    });
    cx.update(TestWindowExt::render_frame);
    cx.simulate_keystrokes("enter");
    root.update(cx, |root, _| {
        let form = root.vault_inputs.viewing_key_import.as_mut().unwrap();
        assert!(form.address().is_some());
        form.proof_maintenance = true;
    });
    input
}

#[gpui::test]
fn viewing_key_preview_expires_on_edit_back_dismissal_and_lock(cx: &mut TestAppContext) {
    with_viewing_key(cx, |root, cx, key| {
        root.update_in(cx, WalletRoot::open_add_wallet_dialog);
        let input = preview(root, cx, key);
        input.update_in(cx, |input, window, cx| {
            input.replace_all("edited", window, cx);
        });
        assert!(root.read_with(cx, |root, _| {
            root.vault_inputs
                .viewing_key_import
                .as_ref()
                .unwrap()
                .address()
                .is_none()
        }));
        root.update_in(cx, WalletRoot::confirm_viewing_key_import);
        root.update_in(cx, |root, window, cx| {
            assert_eq!(root.selected_wallet_id.as_deref(), Some("preview"));
            root.back_to_wallet_setup_choice(window, cx);
            assert!(input.read(cx).value().is_empty());
        });
        let input = preview(root, cx, key);
        cx.update(gpui_component::WindowExt::close_all_dialogs);
        cx.run_until_parked();
        assert!(root.read_with(cx, |root, cx| {
            root.vault_inputs.viewing_key_import.is_none() && input.read(cx).value().is_empty()
        }));

        root.update_in(cx, WalletRoot::open_add_wallet_dialog);
        let input = preview(root, cx, key);
        root.update_in(cx, WalletRoot::lock_vault);
        assert!(root.read_with(cx, |root, cx| {
            root.vault_inputs.viewing_key_import.is_none() && input.read(cx).value().is_empty()
        }));
    });
}

#[gpui::test]
fn viewing_key_footer_tabs_to_import_before_back(cx: &mut TestAppContext) {
    with_viewing_key(cx, |root, cx, key| {
        root.update_in(cx, WalletRoot::open_add_wallet_dialog);
        preview(root, cx, key);
        cx.update(|window, cx| {
            window.render_frame(cx);
            // From the password, Tab passes the maintenance switch before the footer.
            window.press("tab", cx);
            window.press("tab", cx);
            assert_eq!(window.find("submit-viewing-key").focused(), Some(true));
            window.press("tab", cx);
            assert_eq!(window.find("back-viewing-key").focused(), Some(true));
        });
    });
}

#[gpui::test]
fn confirmed_import_saves_the_preview_choice_and_drops_the_viewing_key(cx: &mut TestAppContext) {
    with_viewing_key(cx, |root, cx, key| {
        root.update_in(cx, WalletRoot::open_add_wallet_dialog);
        let input = preview(root, cx, key);
        cx.update(TestWindowExt::render_frame);
        root.update_in(cx, |root, window, cx| {
            assert!(
                root.vault_inputs
                    .add_wallet_password_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            root.set_wallet_name_input("Monitor", window, cx);
            root.vault_inputs
                .add_wallet_password_input
                .update(cx, |input, cx| {
                    input.set_value(PASSWORD, window, cx);
                });
        });
        cx.simulate_keystrokes("enter");
        root.read_with(cx, |root, cx| {
            assert!(root.vault_inputs.viewing_key_import.is_none());
            assert!(input.read(cx).value().is_empty());
            let metadata = root
                .vault_store
                .as_ref()
                .unwrap()
                .list_wallet_metadata(PASSWORD)
                .unwrap();
            assert!(metadata.iter().any(|entry| {
                entry.label == "Monitor" && entry.source.is_view_only() && entry.proof_maintenance
            }));
        });
    });
}

#[gpui::test]
fn viewing_key_reexport_requires_current_wallet_and_fresh_password(cx: &mut TestAppContext) {
    with_viewing_key(cx, |root, cx, key| {
        root.update_in(cx, |root, window, cx| {
            let store = root.vault_store.clone().unwrap();
            store
                .import_viewing_key(PASSWORD, "copy", "Monitor", key, false)
                .unwrap();
            root.wallet_metadata = store.list_wallet_metadata(PASSWORD).unwrap();
            let original = root.view_session.take();
            root.view_session = Some(store.load_view_session(PASSWORD, "copy").unwrap().into());
            root.selected_wallet_id = Some("copy".into());
            root.open_key_export_dialog(window, cx);
            let password = Zeroizing::new(PASSWORD.to_owned());
            assert!(root.export_secret(Mnemonic, &password, window, cx).is_err());
            assert!(
                root.export_secret(
                    ShareableViewingKey,
                    &Zeroizing::new("incorrect".into()),
                    window,
                    cx
                )
                .is_err()
            );
            assert!(!root.key_export.is_revealed(ShareableViewingKey));
            // An old approval for a different UUID must fail even at the same address.
            let copy = root.view_session.take();
            root.view_session = original;
            root.selected_wallet_id = Some("preview".into());
            assert!(
                root.export_secret(ShareableViewingKey, &password, window, cx)
                    .is_err()
            );
            root.view_session = copy;
            root.selected_wallet_id = Some("copy".into());
            root.export_secret(ShareableViewingKey, &password, window, cx)
                .unwrap();
            assert!(root.key_export.is_revealed(ShareableViewingKey));
            root.lock_vault(window, cx);
            assert!(!root.key_export.is_revealed(ShareableViewingKey));
        });
    });
}
