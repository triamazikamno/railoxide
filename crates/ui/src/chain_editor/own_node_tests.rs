use super::*;
use gpui::{Focusable as _, TestAppContext, VisualTestContext};
use gpui_kit::test::TestWindowExt as _;
use std::cell::RefCell;

const PUBLIC: &str = "https://rpc.example.org";
const REMOTE_NODE: &str = "https://node.example.org";
const LAN_NODE: &str = "http://192.168.1.20:8545";
const LOCAL_NODE: &str = "http://127.0.0.1:8545";

/// An open editor and the commands it sent since its current draft was opened.
struct Host {
    editor: Entity<ChainEditor>,
    commands: Rc<RefCell<Vec<ChainEditorCommand>>>,
    cx: &'static mut VisualTestContext,
}

impl Host {
    fn new(cx: &mut TestAppContext) -> Self {
        cx.update(gpui_component::init);
        let mut snapshot = ChainEditorSnapshot::default();
        snapshot.revision = "saved".into();
        let editor = cx.new(|cx| ChainEditor::new(snapshot, cx));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let log = commands.clone();
        cx.update(|cx| {
            cx.subscribe(&editor, move |_, event: &ChainEditorEvent, _| {
                log.borrow_mut().push(event.command.clone());
            })
            .detach();
        });
        let view = editor.clone();
        let handle = cx.add_window(|window, cx| gpui_component::Root::new(view, window, cx));
        let cx = VisualTestContext::from_window(*handle, cx).into_mut();
        cx.simulate_resize(gpui::size(px(600.0), px(2000.0)));
        Self {
            editor,
            commands,
            cx,
        }
    }

    fn open(&mut self, endpoints: Vec<RpcEndpointDraft>) {
        let mut draft = ChainDraft::new();
        draft.chain_id = "137".into();
        draft.built_in = true;
        draft.railgun = true;
        draft.defaults.insert(
            ChainField::NativeUsdOracle,
            "0x0000000000000000000000000000000000000001".into(),
        );
        draft.rpc_endpoints = endpoints;
        self.commands.borrow_mut().clear();
        self.cx.update(|window, cx| {
            self.editor.update(cx, |editor, cx| {
                editor.pending = false;
                editor.edit(draft, true, window, cx);
            });
        });
        self.cx.run_until_parked();
    }

    fn connect(&mut self, endpoints: Vec<RpcEndpointDraft>) {
        self.open(endpoints);
        self.click("chain-connect-own-node");
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn shows(&mut self, selector: &'static str) -> bool {
        self.draw();
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        self.draw();
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is rendered"));
        self.cx
            .simulate_click(bounds.center(), gpui::Modifiers::none());
        self.draw();
    }

    fn accept_dialog(&mut self) {
        self.cx.update(|window, cx| window.press("enter", cx));
        self.draw();
    }

    fn cancel_dialog(&mut self) {
        self.cx.simulate_keystrokes("escape");
        self.draw();
    }

    /// Sets the first row's URL, which is the node row's after `connect`.
    fn set_node_url(&mut self, url: &str) {
        self.cx.update(|window, cx| {
            let input = self.editor.read(cx).rpc_endpoints[0].0.clone();
            input.update(cx, |input, cx| input.set_value(url, window, cx));
        });
        self.draw();
    }

    fn read<R>(&mut self, read: impl FnOnce(&ChainEditor, &App) -> R) -> R {
        self.cx.update(|_, cx| read(self.editor.read(cx), cx))
    }

    /// Direct, General, Sensitive and Submit as the row shows them.
    fn flags(&mut self, index: usize) -> [bool; 4] {
        self.read(|editor, cx| {
            let (input, endpoint) = &editor.rpc_endpoints[index];
            let endpoint = editor.row_endpoint(input, endpoint, cx);
            EndpointFlag::ALL.map(|flag| flag.get(&endpoint))
        })
    }

    /// Which of the General, Sensitive and Submit errors show.
    fn missing(&mut self) -> [bool; 3] {
        self.read(|editor, cx| {
            [
                EndpointFlag::General,
                EndpointFlag::Sensitive,
                EndpointFlag::Submit,
            ]
            .map(|flag| editor.shows_missing(flag, cx))
        })
    }

    fn address_advice(&mut self) -> String {
        self.read(|editor, cx| {
            let node = editor.node_endpoint(cx).expect("node row");
            editor.node_address_advice(&node).expect("address advice")
        })
    }

    fn close(self) {
        self.cx.update(|window, _| window.remove_window());
    }
}

fn endpoint(url: &str, [direct, general, sensitive, submit]: [bool; 4]) -> RpcEndpointDraft {
    let mut endpoint = RpcEndpointDraft::new(url.to_owned());
    endpoint.direct = direct;
    endpoint.general = general;
    endpoint.sensitive = sensitive;
    endpoint.submit = submit;
    endpoint
}

fn public_endpoint() -> RpcEndpointDraft {
    RpcEndpointDraft::new(PUBLIC.to_owned())
}

#[gpui::test]
fn connecting_a_node_moves_public_reads_to_a_row_that_needs_a_url(cx: &mut TestAppContext) {
    let mut host = Host::new(cx);
    host.connect(vec![
        public_endpoint(),
        endpoint("https://no-submit.example.org", [false, true, true, false]),
        endpoint("https://direct.example.org", [true, true, true, false]),
    ]);
    let flags = [0, 1, 2, 3].map(|index| host.flags(index));
    assert_eq!(
        flags,
        [
            [true, true, true, false],
            [false, false, false, true],
            [false, false, false, false],
            [true, true, true, false],
        ]
    );
    host.cx.update(|window, cx| {
        let input = &host.editor.read(cx).rpc_endpoints[0].0;
        assert!(input.read(cx).focus_handle(cx).is_focused(window));
    });
    let explanation = host.read(|editor, cx| editor.own_node_explanation(cx).unwrap());
    assert!(explanation.contains("Other endpoints marked Direct"));

    assert!(host.shows("chain-own-node-info"));
    host.click("chain-endpoint-1-sensitive");
    assert!(!host.shows("chain-own-node-info"));
    host.click("chain-endpoint-1-sensitive");

    // The other endpoints cover every class, so only the blank row keeps Save disabled.
    host.click("chain-save");
    assert!(host.commands.borrow().is_empty());
    host.set_node_url(LOCAL_NODE);
    host.click("chain-save");
    assert_eq!(host.commands.borrow().len(), 1);
    host.close();
}

#[gpui::test]
fn blank_node_row_hides_only_errors_its_url_would_fix(cx: &mut TestAppContext) {
    let mut host = Host::new(cx);
    host.connect(vec![endpoint(PUBLIC, [false, true, true, false])]);
    assert_eq!(host.missing(), [false, false, true]);
    assert!(!host.shows("chain-connect-own-node"));
    let explanation = host.read(|editor, cx| editor.own_node_explanation(cx).unwrap());
    assert!(!explanation.contains("Other endpoints marked Direct"));

    host.set_node_url(LOCAL_NODE);
    assert!(!host.shows("chain-connect-own-node"));

    host.connect(Vec::new());
    assert_eq!(host.missing(), [false, false, true]);
    host.connect(vec![endpoint(PUBLIC, [false, true, true, false])]);
    host.cx.update(|_, cx| {
        host.editor
            .update(cx, |editor, cx| editor.remove_endpoint(0, cx));
    });
    assert_eq!(host.missing(), [true, true, true]);
    assert!(host.shows("chain-connect-own-node"));
    host.close();
}

#[gpui::test]
fn node_address_decides_direct_and_advice_until_the_user_sets_direct(cx: &mut TestAppContext) {
    let mut host = Host::new(cx);
    host.connect(vec![public_endpoint()]);
    for (url, direct, remote_advice, local_advice) in [
        (LAN_NODE, true, false, true),
        (LOCAL_NODE, true, false, false),
        (REMOTE_NODE, false, true, false),
    ] {
        host.set_node_url(url);
        assert_eq!(host.flags(0)[0], direct, "{url}");
        assert_eq!(host.shows("chain-own-node-remote"), remote_advice, "{url}");
        assert_eq!(host.shows("chain-own-node-local"), local_advice, "{url}");
    }
    assert!(host.address_advice().contains("through Tor or your proxy"));

    host.click("chain-endpoint-0-direct");
    assert!(host.flags(0)[0]);
    let advice = host.address_advice();
    assert!(!advice.contains("through Tor or your proxy"));
    assert!(advice.contains("hosted RPC") && advice.contains("https address"));
    host.set_node_url("https://other.example.org");
    assert!(host.flags(0)[0], "a Direct flag set by hand stays");
    host.close();
}

#[gpui::test]
fn saving_asks_about_direct_nodes_on_other_computers_and_direct_submission(
    cx: &mut TestAppContext,
) {
    let mut host = Host::new(cx);
    host.connect(vec![public_endpoint()]);
    host.set_node_url(LAN_NODE);
    host.click("chain-save");
    assert!(host.shows("chain-direct-confirm"));
    host.cancel_dialog();
    assert!(host.commands.borrow().is_empty());
    host.click("chain-save");
    host.accept_dialog();
    assert!(matches!(
        host.commands.borrow().as_slice(),
        [ChainEditorCommand::Save { draft, .. }]
            if draft.rpc_endpoints[0] == endpoint(LAN_NODE, [true, true, true, false])
    ));

    // Neither the node nor an archive endpoint on this computer needs a confirmation.
    host.connect(vec![public_endpoint()]);
    host.set_node_url(LOCAL_NODE);
    host.cx.update(|window, cx| {
        host.editor.update(cx, |editor, cx| {
            editor.draft.as_mut().unwrap().archive_rpc_direct = true;
            let FieldInput::Single(input) = &editor.fields[&ChainField::ArchiveRpcUrl] else {
                unreachable!()
            };
            input.update(cx, |input, cx| {
                input.set_value("http://localhost:8546", window, cx);
            });
        });
    });
    host.click("chain-save");
    assert!(matches!(
        host.commands.borrow().as_slice(),
        [ChainEditorCommand::Save { draft, .. }] if draft.archive_rpc_direct
    ));

    // The address turns Direct on without dropping the user's Submit choice.
    host.connect(vec![public_endpoint()]);
    host.set_node_url(REMOTE_NODE);
    host.click("chain-endpoint-0-submit");
    assert_eq!(host.flags(0), [false, true, true, true]);
    host.set_node_url(LOCAL_NODE);
    assert_eq!(host.flags(0), [true, true, true, true]);
    host.click("chain-save");
    assert!(host.shows("chain-submit-direct-confirm"));
    assert!(!host.shows("chain-direct-confirm"));
    assert!(host.commands.borrow().is_empty());
    host.cancel_dialog();
    host.close();
}

#[gpui::test]
fn testing_asks_before_contacting_a_newly_direct_node_on_another_computer(cx: &mut TestAppContext) {
    let mut host = Host::new(cx);
    host.connect(vec![public_endpoint()]);
    host.set_node_url(LAN_NODE);
    host.click("chain-pricing-test");
    assert!(host.shows("chain-direct-confirm"));
    host.cancel_dialog();
    assert!(host.commands.borrow().is_empty());
    let confirmed = host.read(|editor, cx| editor.collected_draft(cx).unwrap());
    host.click("chain-pricing-test");
    host.accept_dialog();
    assert!(matches!(
        host.commands.borrow().as_slice(),
        [ChainEditorCommand::Probe { draft }] if *draft == confirmed
    ));
    assert!(host.read(|editor, _| editor.probe_source.is_some()));

    host.connect(vec![public_endpoint()]);
    host.set_node_url(LOCAL_NODE);
    host.click("chain-pricing-test");
    assert_eq!(host.commands.borrow().len(), 1);

    // It was Direct when the chain was opened, so gaining General is no new exposure.
    host.open(vec![
        public_endpoint(),
        endpoint(LAN_NODE, [true, false, true, false]),
    ]);
    host.click("chain-endpoint-1-general");
    host.click("chain-pricing-test");
    assert_eq!(host.commands.borrow().len(), 1);
    host.close();
}
