use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    Action, App, Entity, Global, KeyBinding, KeyBindingContextPredicate, WeakEntity, Window,
    WindowId,
};

use ui::logs::{
    ClearLineSelection, CopySelectedLines, ExtendSelectionDown, ExtendSelectionUp, FocusLogsSearch,
    LOGS_PANE_KEY_CONTEXT, SelectAllShownLines, SelectNextLine, SelectPreviousLine,
};

use super::TABLE_KEY_CONTEXT;
use super::startup::WalletStartupRoot;

pub(super) const PRIVATE_ACTION_FORM_KEY_CONTEXT: &str = "PrivateActionForm";

pub(super) const PUBLIC_ACCOUNT_LIST_KEY_CONTEXT: &str = "PublicAccountList";
pub(super) const PUBLIC_ACCOUNT_SEARCH_KEY_CONTEXT: &str = "PublicAccountSearch";
pub(super) const DEVICE_AUTH_BUTTON_KEY_CONTEXT: &str = "DeviceAuthButton";

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct FocusPublicAccountSearch;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct SelectPreviousAccount;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct SelectNextAccount;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct FocusPreviousAsset;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct FocusNextAsset;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct ActivateFocusedAsset;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct CopySelectedAddress;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct RenameSelectedAccount;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct RefreshBroadcasterEstimate;

pub(super) const WALLET_WORKSPACE_KEY_CONTEXT: &str = "WalletWorkspace";

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct NextWalletTab;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct PreviousWalletTab;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct OpenWalletSelector;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct OpenChainSelector;

/// The Pool tab's amounts chart, while it has focus.
pub(super) const POOL_CHART_KEY_CONTEXT: &str = "PoolChart";

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct PoolChartZoomIn;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct PoolChartZoomOut;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct PoolChartPanLeft;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct PoolChartPanRight;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct PoolChartReset;

#[cfg(feature = "hardware")]
pub(super) const TREZOR_PASSPHRASE_MODE_KEY_CONTEXT: &str = "TrezorPassphraseMode";

#[cfg(feature = "hardware")]
#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(super) struct CycleTrezorPassphraseMode;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(crate) struct UtxoPageUp;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(crate) struct UtxoPageDown;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(crate) struct UtxoHome;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(crate) struct UtxoEnd;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(crate) struct OpenSettings;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(crate) struct LockVault;

#[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
#[action(no_json)]
pub(crate) struct ToggleNetworkStatus;

#[derive(Default)]
struct WalletShortcutRegistry {
    roots_by_window: HashMap<WindowId, WeakEntity<WalletStartupRoot>>,
}

impl Global for WalletShortcutRegistry {}

#[derive(Clone, Copy)]
enum WalletShortcutAction {
    OpenSettings,
    LockVault,
    ToggleNetworkStatus,
}

pub(super) const PUBLIC_ACCOUNT_SECTION_KEY_CONTEXT: &str = "PublicAccountSection";

/// The logs panel around its title bar and [`LOGS_PANE_KEY_CONTEXT`] list.
pub(super) const LOGS_PANEL_KEY_CONTEXT: &str = "WalletLogsPanel";

/// `KeyBinding::new` no longer resolves `secondary-`; `load` maps it to the host OS modifier.
fn secondary_key_binding<A: Action>(
    keystrokes: &str,
    action: A,
    context: Option<&str>,
    app: &App,
) -> KeyBinding {
    let predicate = context.map(|context| {
        Rc::new(KeyBindingContextPredicate::parse(context).expect("valid key context"))
    });
    KeyBinding::load(keystrokes, Box::new(action), predicate, false, None, app)
        .expect("valid secondary keystroke")
}

fn device_auth_key_bindings() -> [KeyBinding; 2] {
    [
        // Let the focused icon activate natively instead of a parent dialog or form command.
        KeyBinding::new(
            "enter",
            gpui::NoAction,
            Some(DEVICE_AUTH_BUTTON_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "space",
            gpui::NoAction,
            Some(DEVICE_AUTH_BUTTON_KEY_CONTEXT),
        ),
    ]
}

fn public_account_key_bindings(app: &App) -> [KeyBinding; 12] {
    [
        KeyBinding::new(
            "enter",
            gpui_kit::base::actions::Confirm { secondary: false },
            Some(PUBLIC_ACCOUNT_SECTION_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "space",
            gpui_kit::base::actions::Confirm { secondary: false },
            Some(PUBLIC_ACCOUNT_SECTION_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "/",
            FocusPublicAccountSearch,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "up",
            SelectPreviousAccount,
            Some(PUBLIC_ACCOUNT_SEARCH_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "down",
            SelectNextAccount,
            Some(PUBLIC_ACCOUNT_SEARCH_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "up",
            SelectPreviousAccount,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "down",
            SelectNextAccount,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "left",
            FocusPreviousAsset,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "right",
            FocusNextAsset,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "enter",
            ActivateFocusedAsset,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "c",
            CopySelectedAddress,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
        ),
        secondary_key_binding(
            "secondary-e",
            RenameSelectedAccount,
            Some(PUBLIC_ACCOUNT_LIST_KEY_CONTEXT),
            app,
        ),
    ]
}

/// Global shortcuts, the broadcaster estimate refresh and workspace navigation.
fn wallet_command_key_bindings(app: &App) -> [KeyBinding; 8] {
    [
        secondary_key_binding("secondary-,", OpenSettings, None, app),
        secondary_key_binding("secondary-l", LockVault, None, app),
        secondary_key_binding("secondary-shift-t", ToggleNetworkStatus, None, app),
        KeyBinding::new(
            "ctrl-r",
            RefreshBroadcasterEstimate,
            Some(PRIVATE_ACTION_FORM_KEY_CONTEXT),
        ),
        // Literal ctrl: cmd-tab is the macOS application switcher.
        KeyBinding::new(
            "ctrl-tab",
            NextWalletTab,
            Some(WALLET_WORKSPACE_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "ctrl-shift-tab",
            PreviousWalletTab,
            Some(WALLET_WORKSPACE_KEY_CONTEXT),
        ),
        // Literal ctrl: cmd-shift-w closes the window on macOS.
        KeyBinding::new(
            "ctrl-shift-w",
            OpenWalletSelector,
            Some(WALLET_WORKSPACE_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "ctrl-shift-c",
            OpenChainSelector,
            Some(WALLET_WORKSPACE_KEY_CONTEXT),
        ),
    ]
}

/// `+` is shift-= on many layouts, so `=` zooms in too.
fn pool_chart_key_bindings() -> [KeyBinding; 6] {
    let context = Some(POOL_CHART_KEY_CONTEXT);
    [
        KeyBinding::new("+", PoolChartZoomIn, context),
        KeyBinding::new("=", PoolChartZoomIn, context),
        KeyBinding::new("-", PoolChartZoomOut, context),
        KeyBinding::new("left", PoolChartPanLeft, context),
        KeyBinding::new("right", PoolChartPanRight, context),
        KeyBinding::new("0", PoolChartReset, context),
    ]
}

fn logs_key_bindings(app: &App) -> [KeyBinding; 9] {
    [
        KeyBinding::new("up", SelectPreviousLine, Some(LOGS_PANE_KEY_CONTEXT)),
        KeyBinding::new("down", SelectNextLine, Some(LOGS_PANE_KEY_CONTEXT)),
        KeyBinding::new("shift-up", ExtendSelectionUp, Some(LOGS_PANE_KEY_CONTEXT)),
        KeyBinding::new(
            "shift-down",
            ExtendSelectionDown,
            Some(LOGS_PANE_KEY_CONTEXT),
        ),
        KeyBinding::new("escape", ClearLineSelection, Some(LOGS_PANE_KEY_CONTEXT)),
        // Escape on the panel's buttons reaches the panel's handler as from an empty selection.
        KeyBinding::new("escape", ClearLineSelection, Some(LOGS_PANEL_KEY_CONTEXT)),
        secondary_key_binding(
            "secondary-a",
            SelectAllShownLines,
            Some(LOGS_PANE_KEY_CONTEXT),
            app,
        ),
        secondary_key_binding(
            "secondary-c",
            CopySelectedLines,
            Some(LOGS_PANE_KEY_CONTEXT),
            app,
        ),
        secondary_key_binding(
            "secondary-f",
            FocusLogsSearch,
            Some(LOGS_PANE_KEY_CONTEXT),
            app,
        ),
    ]
}

pub(crate) fn install_wallet_action_bindings(app: &mut App) {
    // Keep this order: later bindings can take precedence over earlier ones.
    app.bind_keys(
        device_auth_key_bindings()
            .into_iter()
            .chain(public_account_key_bindings(app))
            .chain(wallet_command_key_bindings(app))
            .chain(pool_chart_key_bindings())
            .chain(logs_key_bindings(app)),
    );
    app.on_action(|_: &OpenSettings, cx| {
        dispatch_wallet_shortcut(WalletShortcutAction::OpenSettings, cx);
    });
    app.on_action(|_: &LockVault, cx| {
        dispatch_wallet_shortcut(WalletShortcutAction::LockVault, cx);
    });
    app.on_action(|_: &ToggleNetworkStatus, cx| {
        dispatch_wallet_shortcut(WalletShortcutAction::ToggleNetworkStatus, cx);
    });
    #[cfg(feature = "hardware")]
    app.bind_keys([KeyBinding::new(
        "tab",
        CycleTrezorPassphraseMode,
        Some(TREZOR_PASSPHRASE_MODE_KEY_CONTEXT),
    )]);
}

pub(super) fn register_wallet_shortcut_root(
    window: &Window,
    root: &Entity<WalletStartupRoot>,
    cx: &mut App,
) {
    let window_id = window.window_handle().window_id();
    cx.default_global::<WalletShortcutRegistry>()
        .roots_by_window
        .insert(window_id, root.downgrade());
}

fn dispatch_wallet_shortcut(action: WalletShortcutAction, cx: &mut App) {
    let Some(window_handle) = cx.active_window() else {
        return;
    };
    let window_id = window_handle.window_id();
    let Some(root) = cx
        .try_global::<WalletShortcutRegistry>()
        .and_then(|registry| registry.roots_by_window.get(&window_id))
        .and_then(WeakEntity::upgrade)
    else {
        return;
    };

    cx.defer(move |cx| {
        let _ = window_handle.update(cx, |_, window, cx| {
            root.update(cx, |root, cx| match action {
                WalletShortcutAction::OpenSettings => root.open_settings_from_shortcut(window, cx),
                WalletShortcutAction::LockVault => root.lock_vault_from_shortcut(window, cx),
                WalletShortcutAction::ToggleNetworkStatus => {
                    root.toggle_network_status_from_shortcut(window, cx);
                }
            });
        });
    });
}

pub(crate) fn install_utxo_navigation_bindings(app: &mut App) {
    app.bind_keys([
        KeyBinding::new("pageup", UtxoPageUp, Some(TABLE_KEY_CONTEXT)),
        KeyBinding::new("pagedown", UtxoPageDown, Some(TABLE_KEY_CONTEXT)),
        KeyBinding::new("home", UtxoHome, Some(TABLE_KEY_CONTEXT)),
        KeyBinding::new("end", UtxoEnd, Some(TABLE_KEY_CONTEXT)),
    ]);
}

#[cfg(all(test, feature = "hardware"))]
mod tests {
    use gpui::{
        AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, Keystroke,
        ParentElement as _, Render, TestAppContext, Window, WindowOptions, div,
    };

    use super::*;

    const PROBE_INPUT_CONTEXT: &str = "TrezorPassphraseInputProbe";
    const PROBE_ROOT_CONTEXT: &str = "TrezorPassphraseRootProbe";

    #[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
    #[action(no_json)]
    struct ProbeInputTab;

    #[derive(Clone, Debug, Default, Eq, PartialEq, gpui::Action)]
    #[action(no_json)]
    struct ProbeRootTab;

    struct TrezorPassphraseTabProbe {
        input_focus: FocusHandle,
        cycle_count: usize,
        root_tab_count: usize,
    }

    impl Render for TrezorPassphraseTabProbe {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
            div()
                .key_context(PROBE_ROOT_CONTEXT)
                .on_action(cx.listener(|probe, _: &ProbeRootTab, _, _| {
                    probe.root_tab_count += 1;
                }))
                .child(
                    div()
                        .key_context(TREZOR_PASSPHRASE_MODE_KEY_CONTEXT)
                        .on_action(cx.listener(|probe, _: &CycleTrezorPassphraseMode, _, _| {
                            probe.cycle_count += 1;
                        }))
                        .child(
                            div()
                                .key_context(PROBE_INPUT_CONTEXT)
                                .track_focus(&self.input_focus),
                        ),
                )
        }
    }

    #[gpui::test]
    fn trezor_passphrase_tab_action_precedes_input_and_root_tab_actions(cx: &mut TestAppContext) {
        cx.update(|app| {
            app.bind_keys([
                KeyBinding::new("tab", ProbeRootTab, Some(PROBE_ROOT_CONTEXT)),
                KeyBinding::new("tab", ProbeInputTab, Some(PROBE_INPUT_CONTEXT)),
            ]);
            install_wallet_action_bindings(app);
        });
        let window = cx.update(|app| {
            app.open_window(WindowOptions::default(), |_, cx| {
                cx.new(|cx| TrezorPassphraseTabProbe {
                    input_focus: cx.focus_handle(),
                    cycle_count: 0,
                    root_tab_count: 0,
                })
            })
        });
        let window = cx
            .foreground_executor()
            .block_test(window)
            .expect("open probe window");
        window
            .update(cx, |probe, window, cx| {
                let input_focus = probe.input_focus.clone();
                cx.defer_in(window, move |_probe, window, cx| {
                    input_focus.focus(window, cx);
                });
            })
            .expect("schedule probe input focus");
        cx.run_until_parked();
        window
            .update(cx, |probe, window, _cx| {
                assert!(probe.input_focus.is_focused(window));
            })
            .expect("verify deferred probe focus");

        cx.dispatch_keystroke(
            *window,
            Keystroke::parse("tab").expect("valid Tab keystroke"),
        );

        window
            .update(cx, |probe, _, _| {
                assert_eq!(probe.cycle_count, 1);
                assert_eq!(probe.root_tab_count, 0);
            })
            .expect("inspect probe state");
    }
}
