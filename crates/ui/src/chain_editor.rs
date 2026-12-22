//! Chain management presentation. Hosts own authority, validation, persistence, and networking.
use crate::controls::{
    AppNoticeTone, app_button, app_input, app_input_group, app_muted_text, app_notice,
    app_strong_text, app_text,
};
use crate::dialog::{WalletDialogExt as _, action_first_footer, confirm_footer};
use crate::endpoint_locality::{EndpointLocality, endpoint_locality};
use crate::theme::{self, APP_MONO_FONT_FAMILY, APP_TEXT_LINE_HEIGHT};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EntityId, EventEmitter,
    FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder as _, px,
    relative, rgb,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    collapsible::Collapsible,
    input::{InputGroupAddon, InputGroupAddonAlignment, InputGroupButton, InputState},
    select::{Select, SelectEvent, SelectItem, SelectState},
    tag::Tag,
};
use railgun_ui::chain_editor::{
    ChainDraft, ChainEditorCommand, ChainEditorSnapshot, ChainField, ChainSummary, NativeUsdChoice,
    NativeUsdProbe, NativeUsdState, NativeUsdStatus, RpcEndpointDraft,
};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Secondary text metrics shared by meta lines, section headers and field labels.
const META_TEXT_SIZE: Pixels = px(12.0);
const META_LINE_HEIGHT: Pixels = px(16.0);
const ROW_ICON_SIZE: Pixels = px(20.0);
const HEADER_ICON_SIZE: Pixels = px(24.0);
const CONFIRM_DIALOG_WIDTH: Pixels = px(380.0);

#[derive(Clone)]
#[non_exhaustive]
pub struct ChainEditorEvent {
    pub revision: String,
    pub command: ChainEditorCommand,
}

pub struct ChainEditor {
    snapshot: ChainEditorSnapshot,
    draft: Option<ChainDraft>,
    opened_draft: Option<ChainDraft>,
    /// The form as `edit` built it, collected the same way as a save, so Back can spot edits.
    opened_form: Option<ChainDraft>,
    /// The host stages a confirmed chain into a larger draft instead of committing it.
    staging: bool,
    pricing_select: Option<Entity<SelectState<Vec<PricingItem>>>>,
    pricing_status: BTreeMap<String, NativeUsdStatus>,
    pricing_preset: Option<Entity<InputState>>,
    /// The last Test reply and the draft source it read, so a stale result stays hidden.
    probe: Option<NativeUsdProbe>,
    probe_source: Option<String>,
    /// Set by a host that can't reach the network yet; Test stays disabled and shows it.
    probe_disabled_reason: Option<SharedString>,
    chain_id: Option<Entity<InputState>>,
    fields: BTreeMap<ChainField, FieldInput>,
    /// One URL input per RPC endpoint with its flags. The input owns the URL until collection.
    rpc_endpoints: Vec<(Entity<InputState>, RpcEndpointDraft)>,
    node_row: Option<NodeRow>,
    existing: bool,
    pending: bool,
    /// The host committed a different revision while this draft was open.
    stale: bool,
    advanced_open: bool,
    railgun_open: bool,
    error: Option<String>,
    focus: FocusHandle,
}

impl EventEmitter<ChainEditorEvent> for ChainEditor {}

/// The endpoint row that "Connect your own node" added, keyed by its input so it can move.
#[derive(Clone, Copy)]
struct NodeRow {
    input: EntityId,
    /// The user set Direct by hand, so the address no longer decides it.
    direct_set: bool,
}

/// The two collapsible groups whose open state the editor owns.
#[derive(Clone, Copy)]
enum Disclosure {
    Advanced,
    Railgun,
}

impl Disclosure {
    const fn header_id(self) -> &'static str {
        match self {
            Self::Advanced => "chain-advanced-header",
            Self::Railgun => "chain-railgun-header",
        }
    }
}

enum FieldInput {
    Single(Entity<InputState>),
    /// One input per URL. The wire value stays a newline-joined string.
    List(Vec<Entity<InputState>>),
}

impl FieldInput {
    fn value(&self, cx: &App) -> String {
        match self {
            Self::Single(input) => input.read(cx).value().to_string(),
            Self::List(rows) => rows
                .iter()
                .map(|row| row.read(cx).value().trim().to_owned())
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

impl ChainEditor {
    /// Creates a list. Draft inputs are allocated only when a user opens or adds a chain.
    pub fn new(snapshot: ChainEditorSnapshot, cx: &mut Context<'_, Self>) -> Self {
        Self {
            snapshot,
            draft: None,
            opened_draft: None,
            opened_form: None,
            staging: false,
            pricing_select: None,
            pricing_status: BTreeMap::new(),
            pricing_preset: None,
            probe: None,
            probe_source: None,
            probe_disabled_reason: None,
            chain_id: None,
            fields: BTreeMap::new(),
            rpc_endpoints: Vec::new(),
            node_row: None,
            existing: false,
            pending: false,
            stale: false,
            advanced_open: false,
            railgun_open: false,
            error: None,
            focus: cx.focus_handle(),
        }
    }

    /// True while a draft is open, so a host can route back navigation to the editor.
    #[must_use]
    pub const fn is_editing(&self) -> bool {
        self.draft.is_some()
    }

    /// Set by a host that stages confirmed chains and commits them with its own Save.
    pub fn set_staging(&mut self, staging: bool, cx: &mut Context<'_, Self>) {
        self.staging = staging;
        cx.notify();
    }

    /// Disables the native USD Test and shows `reason` beside it while set.
    pub fn set_probe_disabled_reason(
        &mut self,
        reason: Option<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        self.probe_disabled_reason = reason;
        cx.notify();
    }

    /// Applies only a reply admitted by the host's current view/request authority.
    pub fn receive(
        &mut self,
        result: Result<ChainEditorSnapshot, String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.pending = false;
        self.clear_probe();
        match result {
            Ok(mut snapshot) => {
                self.error = None;
                self.stale = false;
                let draft = snapshot.draft.take();
                self.snapshot = snapshot;
                if let Some(draft) = draft {
                    self.edit(draft, true, window, cx);
                } else {
                    self.clear_draft();
                    self.focus.focus(window, cx);
                }
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    /// Adopts a host-side commit. An open draft keeps its edits and is marked stale instead.
    pub fn refresh(&mut self, snapshot: ChainEditorSnapshot, cx: &mut Context<'_, Self>) {
        if self.draft.is_some() && self.snapshot.revision != snapshot.revision {
            self.stale = true;
        }
        self.snapshot.revision = snapshot.revision;
        self.snapshot.chains = snapshot.chains;
        self.snapshot.direct_network = snapshot.direct_network;
        cx.notify();
    }

    /// Applies one unsaved Test reply. It never touches the draft, snapshot or saved status.
    pub fn receive_probe(&mut self, probe: NativeUsdProbe, cx: &mut Context<'_, Self>) {
        self.pending = false;
        self.probe = Some(probe);
        cx.notify();
    }

    /// Updates saved-source feedback without touching draft inputs or settings revision.
    pub fn set_pricing_status(
        &mut self,
        status: BTreeMap<String, NativeUsdStatus>,
        cx: &mut Context<'_, Self>,
    ) {
        self.pricing_status = status;
        cx.notify();
    }

    /// Retires credential-bearing data on lock, disconnect, revocation, or view closure.
    pub fn retire(&mut self, cx: &mut Context<'_, Self>) {
        self.clear_draft();
        self.snapshot = ChainEditorSnapshot::default();
        self.pricing_status.clear();
        self.pending = false;
        self.stale = false;
        self.error = None;
        cx.notify();
    }

    /// Inspect an existing chain through the same host path as the editor's chain list.
    pub fn inspect_chain(&mut self, chain_id: u64, cx: &mut Context<'_, Self>) {
        self.send(
            ChainEditorCommand::Inspect {
                chain_id: chain_id.to_string(),
            },
            cx,
        );
    }

    fn clear_probe(&mut self) {
        self.probe = None;
        self.probe_source = None;
    }

    fn clear_draft(&mut self) {
        self.clear_probe();
        self.draft = None;
        self.opened_draft = None;
        self.opened_form = None;
        self.pricing_select = None;
        self.pricing_preset = None;
        self.chain_id = None;
        self.fields.clear();
        self.rpc_endpoints.clear();
        self.node_row = None;
        self.existing = false;
    }

    fn edit(
        &mut self,
        draft: ChainDraft,
        existing: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.opened_draft = Some(draft.clone());
        self.pricing_preset = draft
            .defaults
            .get(&ChainField::NativeUsdOracle)
            .map(|value| new_input(value, window, cx));
        let has_preset = draft.defaults.contains_key(&ChainField::NativeUsdOracle);
        let items = pricing_items(has_preset, draft.value(ChainField::NativeSymbol));
        let selected = if !has_preset && draft.native_usd_pricing == NativeUsdChoice::Disabled {
            NativeUsdChoice::Default
        } else {
            draft.native_usd_pricing
        };
        let index = items
            .iter()
            .position(|item| item.choice == selected)
            .map(gpui_component::IndexPath::new);
        let select = cx.new(|cx| SelectState::new(items, index, window, cx));
        cx.subscribe(&select, |this, _, event, cx| {
            if let SelectEvent::Confirm(Some(choice)) = event {
                if let Some(draft) = this.draft.as_mut() {
                    draft.native_usd_pricing = *choice;
                }
                this.clear_probe();
                cx.notify();
            }
        })
        .detach();
        self.pricing_select = Some(select);
        self.fields = ChainField::ALL
            .iter()
            .copied()
            .filter(|field| draft.railgun || !field.is_railgun())
            .map(|field| {
                let value = draft.value(field);
                let input = if field.is_url_list() {
                    FieldInput::List(
                        value
                            .lines()
                            .map(str::trim)
                            .filter(|line| !line.is_empty())
                            .map(|line| new_input(line, window, cx))
                            .collect(),
                    )
                } else {
                    FieldInput::Single(new_input(value, window, cx))
                };
                (field, input)
            })
            .collect();
        self.rpc_endpoints = draft
            .rpc_endpoints
            .iter()
            .map(|endpoint| (new_input(&endpoint.url, window, cx), endpoint.clone()))
            .collect();
        self.node_row = None;
        let chain_id = new_input(&draft.chain_id, window, cx);
        if existing {
            // The row that opened this editor is gone, so keep focus on the editor root.
            self.focus.focus(window, cx);
        } else {
            chain_id.update(cx, |input, cx| input.focus(window, cx));
        }
        self.chain_id = Some(chain_id);
        let has_railgun = draft.railgun;
        self.draft = Some(draft);
        self.existing = existing;
        self.error = None;
        let advanced_open = self.override_count(ChainField::is_advanced_evm, cx) > 0;
        let railgun_open = has_railgun && self.railgun_override_count(cx) > 0;
        self.advanced_open = advanced_open;
        self.railgun_open = railgun_open;
        self.opened_form = self.collected_draft(cx);
        cx.notify();
    }

    fn send(&mut self, command: ChainEditorCommand, cx: &mut Context<'_, Self>) {
        if self.pending || self.snapshot.revision.is_empty() {
            return;
        }
        self.pending = true;
        self.error = None;
        self.clear_probe();
        cx.emit(ChainEditorEvent {
            revision: self.snapshot.revision.clone(),
            command,
        });
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(draft) = self.collected_draft(cx) else {
            return;
        };
        let command = ChainEditorCommand::Save {
            draft: draft.clone(),
            existing: self.existing,
        };
        let count = self.newly_direct(&draft);
        let submitting = self.newly_submit_direct(&draft);
        if count == 0 && submitting == 0 {
            self.send(command, cx);
            return;
        }
        let ok_text = self.save_label(&draft, cx);
        self.confirm_direct(
            count,
            submitting > 0,
            ok_text,
            window,
            cx,
            move |this, cx| {
                this.send(command.clone(), cx);
            },
        );
    }

    /// Runs `on_ok` once the user accepts, unless the host committed another revision meanwhile.
    fn confirm_direct(
        &self,
        direct: usize,
        submitting: bool,
        ok_text: &'static str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        on_ok: impl Fn(&mut Self, &mut Context<'_, Self>) + 'static,
    ) {
        let editor = cx.entity();
        // A host commit while the dialog is open makes this draft stale; don't stamp it.
        let revision = self.snapshot.revision.clone();
        confirm_direct_endpoints(window, cx, direct, submitting, ok_text, move |cx| {
            editor.update(cx, |this, cx| {
                if this.snapshot.revision == revision {
                    on_ok(this, cx);
                }
            });
        });
    }

    /// Endpoints on other computers that the draft reaches directly and the opened draft did
    /// not, archive included.
    fn newly_direct(&self, draft: &ChainDraft) -> usize {
        let Some(opened) = &self.opened_draft else {
            return 0;
        };
        let added = newly_flagged(draft, opened, direct_to_another_computer);
        let archive = draft.value(ChainField::ArchiveRpcUrl).trim();
        let archive_was_direct =
            opened.archive_rpc_direct && opened.value(ChainField::ArchiveRpcUrl).trim() == archive;
        let archive_added = draft.archive_rpc_direct
            && !archive.is_empty()
            && !archive_was_direct
            && !on_same_computer(archive);
        added + usize::from(archive_added)
    }

    /// The part of `newly_direct` that Test contacts, which is only General endpoints.
    fn newly_direct_for_test(&self, draft: &ChainDraft) -> usize {
        self.opened_draft.as_ref().map_or(0, |opened| {
            let mut tested = draft.clone();
            tested.rpc_endpoints.retain(|endpoint| endpoint.general);
            newly_flagged(&tested, opened, direct_to_another_computer)
        })
    }

    /// Direct endpoints with Submit on that the opened draft did not submit to directly.
    fn newly_submit_direct(&self, draft: &ChainDraft) -> usize {
        self.opened_draft.as_ref().map_or(0, |opened| {
            newly_flagged(draft, opened, |endpoint| endpoint.direct && endpoint.submit)
        })
    }

    /// The open draft with every input's current value, as the host receives it.
    fn collected_draft(&self, cx: &App) -> Option<ChainDraft> {
        let mut draft = self.draft.clone()?;
        if let Some(input) = self.chain_id.as_ref() {
            draft.chain_id = input.read(cx).value().to_string();
        }
        for (&field, input) in &self.fields {
            draft.fields.insert(field, input.value(cx));
        }
        draft.rpc_endpoints = self.collected_endpoints(cx);
        Some(draft)
    }

    /// Endpoint rows that have a URL, as the host receives them.
    fn collected_endpoints(&self, cx: &App) -> Vec<RpcEndpointDraft> {
        self.rpc_endpoints
            .iter()
            .map(|(input, endpoint)| self.row_endpoint(input, endpoint, cx))
            .filter(|endpoint| !endpoint.url.is_empty())
            .collect()
    }

    fn is_node_row(&self, input: &Entity<InputState>) -> bool {
        self.node_row
            .is_some_and(|row| row.input == input.entity_id())
    }

    /// A row's endpoint with its typed URL. Until the user sets Direct on the node row, its
    /// address decides that flag.
    fn row_endpoint(
        &self,
        input: &Entity<InputState>,
        endpoint: &RpcEndpointDraft,
        cx: &App,
    ) -> RpcEndpointDraft {
        let mut endpoint = endpoint.clone();
        input.read(cx).value().trim().clone_into(&mut endpoint.url);
        if self
            .node_row
            .is_some_and(|row| row.input == input.entity_id() && !row.direct_set)
        {
            endpoint.direct = endpoint_locality(&endpoint.url) != Some(EndpointLocality::Remote);
        }
        endpoint
    }

    fn node_endpoint(&self, cx: &App) -> Option<RpcEndpointDraft> {
        self.rpc_endpoints
            .iter()
            .find(|(input, _)| self.is_node_row(input))
            .map(|(input, endpoint)| self.row_endpoint(input, endpoint, cx))
    }

    /// The node row while it has no URL. Collecting would drop it, so it blocks Save.
    fn blank_node_endpoint(&self, cx: &App) -> Option<RpcEndpointDraft> {
        self.node_endpoint(cx)
            .filter(|endpoint| endpoint.url.is_empty())
    }

    /// Whether a filled endpoint row has `flag` on, or none when no row has a URL yet.
    fn endpoint_coverage(&self, flag: EndpointFlag, cx: &App) -> Option<bool> {
        let endpoints = self.collected_endpoints(cx);
        (!endpoints.is_empty()).then(|| endpoints.iter().any(|endpoint| flag.get(endpoint)))
    }

    /// Whether to report that no endpoint has `flag` on. Typing the node row's URL may fix it.
    fn shows_missing(&self, flag: EndpointFlag, cx: &App) -> bool {
        let coverage = self.endpoint_coverage(flag, cx);
        match self.blank_node_endpoint(cx) {
            Some(node) => coverage != Some(true) && !flag.get(&node),
            None => coverage == Some(false),
        }
    }

    /// Reads the draft's own source once. Save stays available whatever the result is.
    fn start_probe(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(source) = self.draft_pricing_source(cx) else {
            return;
        };
        let Some(draft) = self.collected_draft(cx) else {
            return;
        };
        let count = self.newly_direct_for_test(&draft);
        if count == 0 {
            self.send_probe(draft, source, cx);
            return;
        }
        self.confirm_direct(count, false, "Test", window, cx, move |this, cx| {
            this.send_probe(draft.clone(), source.clone(), cx);
        });
    }

    fn send_probe(&mut self, draft: ChainDraft, source: String, cx: &mut Context<'_, Self>) {
        self.send(ChainEditorCommand::Probe { draft }, cx);
        self.probe_source = Some(source);
    }

    /// The address the draft currently resolves to, or none when it has no source.
    fn draft_pricing_source(&self, cx: &App) -> Option<String> {
        let source = match self.draft.as_ref()?.native_usd_pricing {
            NativeUsdChoice::Oracle => self.fields.get(&ChainField::NativeUsdOracle)?.value(cx),
            NativeUsdChoice::Default => self.field_default(ChainField::NativeUsdOracle)?.to_owned(),
            NativeUsdChoice::Disabled => return None,
        };
        let source = source.trim().to_owned();
        (!source.is_empty()).then_some(source)
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.clear_draft();
        self.focus.focus(window, cx);
        self.send(ChainEditorCommand::List, cx);
    }

    /// Back navigation. Unlike the Discard button, it asks before dropping edits.
    fn back(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(draft) = self.collected_draft(cx) else {
            return;
        };
        if self.opened_form.as_ref() == Some(&draft) {
            self.discard(window, cx);
            return;
        }
        let editor = cx.entity();
        let name = display_name(&draft);
        window.open_wallet_alert_dialog(cx, move |dialog, _, _| {
            let editor = editor.clone();
            dialog
                .width(CONFIRM_DIALOG_WIDTH)
                .title(app_strong_text(format!("Discard changes to \"{name}\"?")))
                .child(
                    app_muted_text("Changes on this page will be lost.")
                        .debug_selector(|| "chain-back-confirm".into())
                        .whitespace_normal(),
                )
                .footer(confirm_footer(
                    Button::new("cancel").label("Keep editing").secondary(),
                    Button::new("ok").label("Discard").danger(),
                ))
                .on_ok(move |_, window, cx| {
                    editor.update(cx, |this, cx| this.discard(window, cx));
                    true
                })
        });
    }

    fn apply_default(
        &self,
        field: ChainField,
        value: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(FieldInput::Single(input)) = self.fields.get(&field) else {
            return;
        };
        let input = input.clone();
        input.update(cx, |input, cx| input.set_value(value, window, cx));
        cx.notify();
    }

    fn move_url(&mut self, field: ChainField, index: usize, up: bool, cx: &mut Context<'_, Self>) {
        if let Some(FieldInput::List(rows)) = self.fields.get_mut(&field) {
            move_row(rows, index, up);
        }
        cx.notify();
    }

    fn move_endpoint(&mut self, index: usize, up: bool, cx: &mut Context<'_, Self>) {
        move_row(&mut self.rpc_endpoints, index, up);
        cx.notify();
    }

    fn remove_endpoint(&mut self, index: usize, cx: &mut Context<'_, Self>) {
        if index < self.rpc_endpoints.len() {
            let (input, _) = self.rpc_endpoints.remove(index);
            if self.is_node_row(&input) {
                self.node_row = None;
            }
        }
        cx.notify();
    }

    /// Adds a row for the user's own node and leaves the public endpoints only their Submit flag.
    /// Does nothing without an open saved chain, or while the row it added is still there.
    pub fn connect_own_node(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.existing || self.node_row.is_some() {
            return;
        }
        for (_, endpoint) in &mut self.rpc_endpoints {
            if !endpoint.direct {
                endpoint.general = false;
                endpoint.sensitive = false;
            }
        }
        let input = new_input("", window, cx);
        input.update(cx, |input, cx| {
            input.set_placeholder("http://127.0.0.1:8545", window, cx);
            input.focus(window, cx);
        });
        self.node_row = Some(NodeRow {
            input: input.entity_id(),
            direct_set: false,
        });
        let mut endpoint = RpcEndpointDraft::new(String::new());
        endpoint.direct = true;
        endpoint.submit = false;
        self.rpc_endpoints.insert(0, (input, endpoint));
        cx.notify();
    }

    fn add_endpoint(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let input = new_input("", window, cx);
        self.rpc_endpoints
            .push((input.clone(), RpcEndpointDraft::new(String::new())));
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn toggle_endpoint_flag(
        &mut self,
        index: usize,
        flag: EndpointFlag,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some((input, endpoint)) = self.rpc_endpoints.get(index) {
            let mut endpoint = self.row_endpoint(input, endpoint, cx);
            let on = match flag {
                EndpointFlag::Direct => &mut endpoint.direct,
                EndpointFlag::General => &mut endpoint.general,
                EndpointFlag::Sensitive => &mut endpoint.sensitive,
                EndpointFlag::Submit => &mut endpoint.submit,
            };
            *on = !*on;
            // A node announces transactions from its own address, so Direct starts without Submit.
            if flag == EndpointFlag::Direct && endpoint.direct {
                endpoint.submit = false;
            }
            let node_row = self
                .node_row
                .as_mut()
                .filter(|row| row.input == input.entity_id());
            if flag == EndpointFlag::Direct
                && let Some(row) = node_row
            {
                row.direct_set = true;
            }
            self.rpc_endpoints[index].1 = endpoint;
        }
        cx.notify();
    }

    fn remove_url(&mut self, field: ChainField, index: usize, cx: &mut Context<'_, Self>) {
        if let Some(FieldInput::List(rows)) = self.fields.get_mut(&field)
            && index < rows.len()
        {
            rows.remove(index);
        }
        cx.notify();
    }

    fn add_url(&mut self, field: ChainField, window: &mut Window, cx: &mut Context<'_, Self>) {
        let input = new_input("", window, cx);
        if let Some(FieldInput::List(rows)) = self.fields.get_mut(&field) {
            rows.push(input.clone());
        }
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn field_default(&self, field: ChainField) -> Option<&str> {
        self.draft
            .as_ref()?
            .defaults
            .get(&field)
            .map(String::as_str)
    }

    /// The inherited value, when the current input no longer matches it.
    fn changed_default(&self, field: ChainField, cx: &App) -> Option<SharedString> {
        let default = self.field_default(field)?;
        let current = self.fields.get(&field)?.value(cx);
        (current.trim() != default.trim()).then(|| SharedString::from(default.to_owned()))
    }

    fn override_count(&self, group: fn(ChainField) -> bool, cx: &App) -> usize {
        ChainField::ALL
            .iter()
            .copied()
            .filter(|&field| group(field) && self.changed_default(field, cx).is_some())
            .count()
    }

    /// Railgun counts the two preset toggles instead of the relay list they control.
    fn railgun_override_count(&self, cx: &App) -> usize {
        let Some(draft) = self.draft.as_ref() else {
            return 0;
        };
        let fields = ChainField::ALL
            .iter()
            .copied()
            .filter(|&field| {
                field.is_railgun()
                    && field != ChainField::SponsoredBundleRelays
                    && self.changed_default(field, cx).is_some()
            })
            .count();
        fields
            + usize::from(!draft.quick_sync_enabled)
            + usize::from(!draft.use_default_relays)
            + usize::from(draft.archive_rpc_direct)
    }

    fn render_list(&self, root: gpui::Div, cx: &Context<'_, Self>) -> gpui::Div {
        let unavailable = self.pending || self.snapshot.revision.is_empty();
        let (built_in, custom): (Vec<_>, Vec<_>) = self
            .snapshot
            .chains
            .iter()
            .partition(|chain| chain.built_in);
        let (railgun, public): (Vec<_>, Vec<_>) =
            built_in.into_iter().partition(|chain| chain.railgun);
        root.gap_3()
            .p_3()
            .when(self.stale, |body| {
                body.child(
                    Alert::warning(
                        "chain-list-stale",
                        "Chain settings changed in another window.",
                    )
                    .small(),
                )
            })
            .children(
                self.error
                    .as_ref()
                    .map(|error| Alert::error("chain-list-error", error.clone()).small()),
            )
            .child(
                div().flex().justify_end().child(
                    app_button("chain-add", "Add chain")
                        .debug_selector(|| "chain-add".into())
                        .icon(IconName::Plus)
                        .disabled(unavailable)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.edit(ChainDraft::new(), false, window, cx);
                        })),
                ),
            )
            .when(!railgun.is_empty(), |body| {
                body.child(Self::render_group(
                    "Railgun",
                    "Private and public",
                    &railgun,
                    unavailable,
                    cx,
                ))
            })
            .when(!public.is_empty(), |body| {
                body.child(Self::render_group(
                    "Public only",
                    "Built-in EVM chains",
                    &public,
                    unavailable,
                    cx,
                ))
            })
            .child(Self::render_custom_group(&custom, unavailable, cx))
    }

    fn render_group(
        title: &str,
        hint: &'static str,
        chains: &[&ChainSummary],
        unavailable: bool,
        cx: &Context<'_, Self>,
    ) -> gpui::Div {
        chains.iter().fold(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .child(group_header(title, chains.len(), hint)),
            |group, &chain| group.child(Self::render_row(chain, unavailable, cx)),
        )
    }

    fn render_custom_group(
        chains: &[&ChainSummary],
        unavailable: bool,
        cx: &Context<'_, Self>,
    ) -> gpui::Div {
        if !chains.is_empty() {
            return Self::render_group("Custom", "Public only", chains, unavailable, cx);
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .child(group_header("Custom", 0, "Public only"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_dashed()
                    .border_color(cx.theme().border)
                    .child(
                        app_muted_text(
                            "No custom chains yet. Add any EVM chain by chain ID and RPC endpoint. \
                             Custom chains are public only: no private balances and no Shield.",
                        )
                        .whitespace_normal(),
                    )
                    .child(
                        app_button("chain-add-empty", "Add chain")
                            .icon(IconName::Plus)
                            .small()
                            .disabled(unavailable)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit(ChainDraft::new(), false, window, cx);
                            })),
                    ),
            )
    }

    fn render_row(chain: &ChainSummary, unavailable: bool, cx: &Context<'_, Self>) -> Button {
        let id = chain.chain_id.clone();
        let selector = format!("edit-chain-{id}");
        let icon = id
            .parse::<u64>()
            .ok()
            .and_then(railgun_ui::chain_icon_asset_path);
        let dim = !chain.enabled;
        let mut tags: Vec<AnyElement> = Vec::new();
        if !chain.built_in {
            tags.push(
                Tag::secondary()
                    .small()
                    .rounded_full()
                    .child("Public only")
                    .into_any_element(),
            );
        }
        if chain.modified {
            tags.push(
                Tag::warning()
                    .small()
                    .rounded_full()
                    .child("Modified")
                    .into_any_element(),
            );
        }
        if dim {
            tags.push(
                Tag::secondary()
                    .outline()
                    .small()
                    .rounded_full()
                    .child("Disabled")
                    .into_any_element(),
            );
        }
        let endpoints = chain.rpc_endpoints;
        let meta = div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .text_size(META_TEXT_SIZE)
            .line_height(META_LINE_HEIGHT)
            .text_color(rgb(if dim {
                theme::TEXT_SUBTLE
            } else {
                theme::TEXT_MUTED
            }))
            .child("Chain ID")
            .child(
                div()
                    .flex_none()
                    .font_family(APP_MONO_FONT_FAMILY)
                    .child(SharedString::from(id.clone())),
            )
            .child(SharedString::from(format!(
                "· {endpoints} RPC endpoint{}",
                if endpoints == 1 { "" } else { "s" }
            )));
        Button::new(SharedString::from(selector.clone()))
            .ghost()
            .w_full()
            .h_auto()
            .min_h(px(44.0))
            .px_2()
            .py(px(6.0))
            .debug_selector(move || selector)
            .accessibility_label(format!("Edit {}", chain.name))
            .disabled(unavailable)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(chain_avatar(&chain.name, icon, ROW_ICON_SIZE, dim, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        app_text(chain.name.clone())
                                            .min_w_0()
                                            .truncate()
                                            .text_color(rgb(if dim {
                                                theme::TEXT_SUBTLE
                                            } else {
                                                theme::TEXT
                                            })),
                                    )
                                    .children(tags),
                            )
                            .child(meta),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .xsmall()
                            .flex_none()
                            .text_color(rgb(theme::TEXT_SUBTLE)),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(
                    ChainEditorCommand::Inspect {
                        chain_id: id.clone(),
                    },
                    cx,
                );
            }))
    }

    fn render_editor(
        &self,
        root: gpui::Div,
        draft: &ChainDraft,
        cx: &Context<'_, Self>,
    ) -> gpui::Div {
        root.size_full()
            .min_h_0()
            .child(
                div()
                    .id("chain-editor-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.render_editor_body(draft, cx)),
            )
            .child(self.render_footer(draft, cx))
    }

    fn render_editor_body(&self, draft: &ChainDraft, cx: &Context<'_, Self>) -> gpui::Div {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .min_w_0()
            .child(
                div().flex().items_center().child(
                    Button::new("chain-back")
                        .ghost()
                        .xsmall()
                        .compact()
                        .icon(IconName::ChevronLeft)
                        .label("Chains")
                        .accessibility_label("Back to chains")
                        .debug_selector(|| "chain-back".into())
                        .disabled(self.pending)
                        .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                ),
            )
            .child(self.render_editor_header(draft, cx))
            .child(if draft.built_in {
                Alert::info(
                    "chain-built-in",
                    if draft.railgun {
                        "Built-in chain. Name, currency and explorer come from the preset. \
                         Only values you change are saved."
                    } else {
                        "Built-in chain. Name, currency and explorer come from the preset. \
                         Only values you change are saved. Public only: private balances and \
                         Shield are unavailable on this chain."
                    },
                )
                .small()
            } else {
                Alert::info(
                    "chain-public-only",
                    "Public only. Private balances and Shield are unavailable on this chain.",
                )
                .small()
            });
        if self.stale {
            body = body.child(
                Alert::warning(
                    "chain-stale",
                    "This chain was changed elsewhere after you started editing. \
                     Your edits are kept; review the latest values before saving.",
                )
                .small(),
            );
        }
        if !draft.built_in {
            body = body.child(self.render_identity_section(cx));
        }
        body = body
            .child(self.render_endpoints_section(cx))
            .child(self.render_pricing_section(draft, cx))
            .child(self.render_advanced_section(cx));
        if draft.railgun {
            body = body.child(self.render_railgun_section(draft, cx));
        }
        body
    }

    fn render_editor_header(&self, draft: &ChainDraft, cx: &Context<'_, Self>) -> gpui::Div {
        let name = draft.value(ChainField::Name);
        let title = if self.existing && !name.is_empty() {
            name.to_owned()
        } else {
            "New chain".to_owned()
        };
        let capability = if draft.railgun {
            "Railgun"
        } else {
            "Public only"
        };
        let subtitle = if self.existing {
            format!("Chain ID {} · {capability}", draft.chain_id)
        } else {
            capability.to_owned()
        };
        let icon = if draft.built_in {
            draft
                .chain_id
                .parse::<u64>()
                .ok()
                .and_then(railgun_ui::chain_icon_asset_path)
        } else {
            None
        };
        let avatar = chain_avatar(
            if self.existing { title.as_str() } else { "?" },
            icon,
            HEADER_ICON_SIZE,
            false,
            cx,
        );
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .min_w_0()
            .child(avatar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(app_strong_text(title).min_w_0().truncate())
                    .child(meta_text(subtitle)),
            )
            .child(
                Checkbox::new("chain-enabled")
                    .debug_selector(|| "chain-enabled".into())
                    .label("Enabled")
                    .checked(draft.enabled)
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        if let Some(draft) = this.draft.as_mut() {
                            draft.enabled = *checked;
                        }
                        cx.notify();
                    })),
            )
    }

    /// Custom chains define their own identity. Built-in identity comes from the preset.
    fn render_identity_section(&self, cx: &Context<'_, Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .min_w_0()
            .children(self.chain_id.as_ref().map(|input| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .child(meta_text("Chain ID"))
                    .child(
                        app_input(input)
                            .aria_label("Chain ID")
                            .readonly(self.existing)
                            .disabled(self.pending),
                    )
                    .children((!self.existing).then(|| subtle_text("Cannot be changed later.")))
            }))
            .child(self.render_field(ChainField::Name, false, None, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .min_w_0()
                    .child(
                        self.render_field(ChainField::NativeName, false, None, cx)
                            .flex_1()
                            .min_w(px(120.0)),
                    )
                    .child(
                        self.render_field(ChainField::NativeSymbol, false, None, cx)
                            .min_w(px(120.0)),
                    )
                    .child(
                        self.render_field(ChainField::NativeDecimals, false, None, cx)
                            .min_w(px(120.0)),
                    ),
            )
            .child(self.render_url_list(
                ChainField::ExplorerUrls,
                false,
                Some("Optional. Used for transaction links."),
                cx,
            ))
    }

    fn render_endpoints_section(&self, cx: &Context<'_, Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(section_title("RPC ENDPOINTS"))
                    .child(subtle_text("Preference order")),
            )
            .child(self.render_endpoint_rows(cx))
            .child(
                subtle_text(if self.snapshot.direct_network {
                    "Endpoints are checked against the chain ID before use. Network mode is \
                     Direct, so all endpoints are already reached directly."
                } else {
                    "Endpoints are checked against the chain ID before use."
                })
                .whitespace_normal(),
            )
            .children(self.shows_missing(EndpointFlag::General, cx).then(|| {
                Alert::error(
                    "chain-no-general",
                    "Turn General on for at least one endpoint to save this chain.",
                )
                .small()
            }))
            .children(self.shows_missing(EndpointFlag::Sensitive, cx).then(|| {
                Alert::error(
                    "chain-no-sensitive",
                    "Turn Sensitive on for at least one endpoint to save this chain. \
                     Balance reads, transaction preparation and other account-specific reads \
                     need one.",
                )
                .small()
            }))
            .children(self.shows_missing(EndpointFlag::Submit, cx).then(|| {
                Alert::error(
                    "chain-no-submit",
                    "Turn Submit on for at least one endpoint to save this chain. \
                     Transactions need one to be sent.",
                )
                .small()
            }))
    }

    /// What reading from the own node means, while no public endpoint gets this chain's reads.
    fn own_node_explanation(&self, cx: &App) -> Option<String> {
        let reads = |endpoint: &RpcEndpointDraft| endpoint.general || endpoint.sensitive;
        self.node_endpoint(cx).filter(reads)?;
        let mut others = self
            .rpc_endpoints
            .iter()
            .filter(|(input, _)| !self.is_node_row(input))
            .map(|(input, endpoint)| self.row_endpoint(input, endpoint, cx))
            .filter(|endpoint| !endpoint.url.is_empty() && reads(endpoint))
            .peekable();
        let other_direct = if others.peek().is_some() {
            "Other endpoints marked Direct with General or Sensitive on can still get reads, and \
             they see your IP address. Those with Sensitive on can also see your public \
             addresses. "
        } else {
            ""
        };
        others.all(|endpoint| endpoint.direct).then(|| {
            format!(
                "Reads on this chain now go to your node. {other_direct}If your node is \
                 offline, balances and sends here can stop until it's back. Transactions go \
                 through the endpoints with Submit on. Leave Submit off for your node, so they \
                 aren't announced from its IP address, which can be linked to you."
            )
        })
    }

    /// Advice for the node row's address, or none when it is on this computer.
    fn node_address_advice(&self, node: &RpcEndpointDraft) -> Option<String> {
        match endpoint_locality(&node.url)? {
            EndpointLocality::SameComputer => None,
            EndpointLocality::LocalNetwork => Some(
                "Use an https address if you can. Over http, other devices on your network can \
                 read and change the traffic."
                    .to_owned(),
            ),
            EndpointLocality::Remote => {
                let route = if node.direct || self.snapshot.direct_network {
                    ""
                } else {
                    "This address isn't on your computer or home network, so the wallet reaches \
                     it through Tor or your proxy. "
                };
                Some(format!(
                    "{route}Use only a node you run. A hosted RPC would see all your public \
                     addresses on this chain. Use an https address if you can. Over http, others \
                     on the way can read and change the traffic."
                ))
            }
        }
    }

    fn render_node_address_advice(&self, node: &RpcEndpointDraft, cx: &App) -> Option<gpui::Div> {
        let text = self.node_address_advice(node)?;
        Some(
            if endpoint_locality(&node.url) == Some(EndpointLocality::Remote) {
                div()
                    .debug_selector(|| "chain-own-node-remote".into())
                    .child(Alert::warning("chain-own-node-remote", text).small())
            } else {
                node_notice("chain-own-node-local", text, cx)
            },
        )
    }

    fn render_endpoint_rows(&self, cx: &Context<'_, Self>) -> gpui::Div {
        let last = self.rpc_endpoints.len().saturating_sub(1);
        let mut list = div().flex().flex_col().gap_2().min_w_0();
        for (index, (input, endpoint)) in self.rpc_endpoints.iter().enumerate() {
            let endpoint = self.row_endpoint(input, endpoint, cx);
            let flags = EndpointFlag::ALL.iter().fold(
                div().flex().flex_none().items_center().gap_1(),
                |group, &flag| {
                    group.child(endpoint_flag_button(
                        format!("chain-endpoint-{index}-{}", flag.key()),
                        flag,
                        flag.get(&endpoint),
                        self.pending,
                        cx.listener(move |this, _, _, cx| {
                            this.toggle_endpoint_flag(index, flag, cx);
                        }),
                    ))
                },
            );
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div().flex_1().min_w_0().child(
                            app_input(input)
                                .aria_label("RPC endpoint")
                                .disabled(self.pending),
                        ),
                    )
                    .child(flags)
                    .child(row_icon_button(
                        SharedString::from(format!("chain-endpoint-{index}-up")),
                        IconName::ArrowUp,
                        "Move up".into(),
                        self.pending || index == 0,
                        cx.listener(move |this, _, _, cx| this.move_endpoint(index, true, cx)),
                    ))
                    .child(row_icon_button(
                        SharedString::from(format!("chain-endpoint-{index}-down")),
                        IconName::ArrowDown,
                        "Move down".into(),
                        self.pending || index == last,
                        cx.listener(move |this, _, _, cx| this.move_endpoint(index, false, cx)),
                    ))
                    .child(row_icon_button(
                        SharedString::from(format!("chain-endpoint-{index}-remove")),
                        IconName::Close,
                        "Remove endpoint".into(),
                        self.pending,
                        cx.listener(move |this, _, _, cx| this.remove_endpoint(index, cx)),
                    )),
            );
            if self.is_node_row(input) {
                // Here rather than below the list, where a dialog could cut it off unseen.
                list = list
                    .children(self.render_node_address_advice(&endpoint, cx))
                    .children(
                        self.own_node_explanation(cx)
                            .map(|text| node_notice("chain-own-node-info", text, cx)),
                    );
            }
        }
        list.child(self.render_endpoint_actions(cx))
    }

    fn render_endpoint_actions(&self, cx: &Context<'_, Self>) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                app_button("chain-add-endpoint", "Add endpoint")
                    .debug_selector(|| "chain-add-endpoint".into())
                    .icon(IconName::Plus)
                    .small()
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, _, window, cx| this.add_endpoint(window, cx))),
            )
            .when(self.existing && self.node_row.is_none(), |row| {
                row.child(
                    app_button("chain-connect-own-node", "Connect your own node")
                        .debug_selector(|| "chain-connect-own-node".into())
                        .small()
                        .disabled(self.pending)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.connect_own_node(window, cx);
                        })),
                )
            })
    }

    fn render_advanced_section(&self, cx: &Context<'_, Self>) -> Collapsible {
        let count = self.override_count(ChainField::is_advanced_evm, cx);
        let trailing = if count > 0 {
            override_label(count)
        } else if self.existing {
            "Defaults".to_owned()
        } else {
            "Optional".to_owned()
        };
        let content = ChainField::ALL
            .iter()
            .copied()
            .filter(|field| field.is_advanced_evm())
            .fold(section_content(), |body, field| {
                body.child(self.render_field(field, false, None, cx))
            });
        Collapsible::new()
            .w_full()
            .open(self.advanced_open)
            .child(self.section_header(Disclosure::Advanced, "Advanced EVM", trailing, cx))
            .content(content)
    }

    fn render_railgun_section(&self, draft: &ChainDraft, cx: &Context<'_, Self>) -> Collapsible {
        let count = self.railgun_override_count(cx);
        let trailing = if count > 0 {
            override_label(count)
        } else {
            "Defaults".to_owned()
        };
        let content = section_content()
            .child(
                Checkbox::new("chain-quick-sync")
                    .label("Enable quick-sync")
                    .checked(draft.quick_sync_enabled)
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        if let Some(draft) = this.draft.as_mut() {
                            draft.quick_sync_enabled = *checked;
                        }
                        cx.notify();
                    })),
            )
            .child(self.render_field(ChainField::QuickSyncEndpoint, false, None, cx))
            .child(self.render_field(
                ChainField::QuickSyncIndexedWalletBlockRange,
                false,
                None,
                cx,
            ))
            .child(self.render_field(ChainField::BlockRange, false, None, cx))
            .child(self.render_field(ChainField::PollIntervalSecs, false, None, cx))
            .child(self.render_field(ChainField::IndexedWalletBlockRange, false, None, cx))
            .child(
                Checkbox::new("chain-default-relays")
                    .label("Use preset sponsored relays")
                    .checked(draft.use_default_relays)
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        if let Some(draft) = this.draft.as_mut() {
                            draft.use_default_relays = *checked;
                        }
                        cx.notify();
                    })),
            )
            .child(self.render_url_list(
                ChainField::SponsoredBundleRelays,
                draft.use_default_relays,
                None,
                cx,
            ))
            .child(self.render_field(ChainField::ArchiveUntilBlock, false, None, cx))
            .child(self.render_field(ChainField::ArchiveRpcUrl, false, None, cx))
            .child(
                Checkbox::new("chain-archive-direct")
                    .debug_selector(|| "chain-archive-direct".into())
                    .label("Bypass Tor for the archive endpoint")
                    .checked(draft.archive_rpc_direct)
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        if let Some(draft) = this.draft.as_mut() {
                            draft.archive_rpc_direct = *checked;
                        }
                        cx.notify();
                    })),
            );
        Collapsible::new()
            .w_full()
            .open(self.railgun_open)
            .child(self.section_header(Disclosure::Railgun, "Railgun", trailing, cx))
            .content(content)
    }

    const fn disclosure_open(&self, section: Disclosure) -> bool {
        match section {
            Disclosure::Advanced => self.advanced_open,
            Disclosure::Railgun => self.railgun_open,
        }
    }

    fn section_header(
        &self,
        section: Disclosure,
        title: &str,
        trailing: String,
        cx: &Context<'_, Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let open = self.disclosure_open(section);
        div()
            .id(section.header_id())
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px(px(10.0))
            .py(px(3.0))
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(rgb(theme::SURFACE))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let open = match section {
                    Disclosure::Advanced => &mut this.advanced_open,
                    Disclosure::Railgun => &mut this.railgun_open,
                };
                *open = !*open;
                cx.notify();
            }))
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .xsmall()
                .flex_none()
                .text_color(rgb(theme::TEXT_MUTED)),
            )
            .child(section_title(title.to_ascii_uppercase()))
            .child(subtle_text(trailing))
    }

    fn render_field(
        &self,
        field: ChainField,
        readonly: bool,
        help: Option<&'static str>,
        cx: &Context<'_, Self>,
    ) -> gpui::Div {
        let Some(FieldInput::Single(input)) = self.fields.get(&field) else {
            return div();
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .child(self.render_field_label(field, cx))
            .child(
                app_input(input)
                    .aria_label(field.label())
                    .readonly(readonly)
                    .disabled(self.pending),
            )
            .children(help.map(|text| subtle_text(text).whitespace_normal()))
    }

    fn render_field_label(&self, field: ChainField, cx: &Context<'_, Self>) -> gpui::Div {
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .min_w_0()
            .child(meta_text(field.label()).flex_1().min_w_0().truncate());
        let Some(default) = self.changed_default(field, cx) else {
            return row;
        };
        row.child(
            Button::new(("chain-use-default", field as usize))
                .ghost()
                .xsmall()
                .compact()
                .label("Use default")
                .accessibility_label(format!("Use default {}", field.label()))
                .disabled(self.pending)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.apply_default(field, default.clone(), window, cx);
                })),
        )
    }

    fn render_url_list(
        &self,
        field: ChainField,
        readonly: bool,
        help: Option<&'static str>,
        cx: &Context<'_, Self>,
    ) -> gpui::Div {
        let Some(FieldInput::List(rows)) = self.fields.get(&field) else {
            return div();
        };
        let key = field as usize;
        let noun = url_noun(field);
        let last = rows.len().saturating_sub(1);
        let mut list = div().flex().flex_col().gap_2().min_w_0();
        for (index, input) in rows.iter().enumerate() {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div().flex_1().min_w_0().child(
                            app_input(input)
                                .aria_label(field.label())
                                .readonly(readonly)
                                .disabled(self.pending),
                        ),
                    )
                    .child(row_icon_button(
                        SharedString::from(format!("chain-url-{key}-{index}-up")),
                        IconName::ArrowUp,
                        "Move up".into(),
                        readonly || self.pending || index == 0,
                        cx.listener(move |this, _, _, cx| this.move_url(field, index, true, cx)),
                    ))
                    .child(row_icon_button(
                        SharedString::from(format!("chain-url-{key}-{index}-down")),
                        IconName::ArrowDown,
                        "Move down".into(),
                        readonly || self.pending || index == last,
                        cx.listener(move |this, _, _, cx| this.move_url(field, index, false, cx)),
                    ))
                    .child(row_icon_button(
                        SharedString::from(format!("chain-url-{key}-{index}-remove")),
                        IconName::Close,
                        SharedString::from(format!("Remove {noun}")),
                        readonly || self.pending,
                        cx.listener(move |this, _, _, cx| this.remove_url(field, index, cx)),
                    )),
            );
        }
        list.child(
            div().flex().child(
                app_button(("chain-add-url", key), format!("Add {noun}"))
                    .icon(IconName::Plus)
                    .small()
                    .disabled(readonly || self.pending)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_url(field, window, cx);
                    })),
            ),
        )
        .children(help.map(|text| subtle_text(text).whitespace_normal()))
    }

    fn only_pricing_differs(&self, draft: &ChainDraft, cx: &App) -> bool {
        let Some(opened) = &self.opened_draft else {
            return false;
        };
        draft.enabled == opened.enabled
            && draft.quick_sync_enabled == opened.quick_sync_enabled
            && draft.use_default_relays == opened.use_default_relays
            && draft.archive_rpc_direct == opened.archive_rpc_direct
            && self.collected_endpoints(cx) == opened.rpc_endpoints
            && self.fields.iter().all(|(&field, input)| {
                field == ChainField::NativeUsdOracle || input.value(cx) == opened.value(field)
            })
    }

    fn render_pricing_section(&self, draft: &ChainDraft, cx: &Context<'_, Self>) -> gpui::Div {
        let status = self
            .pricing_status
            .get(&draft.chain_id)
            .cloned()
            .unwrap_or_default();
        let mut section = div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(section_title("USD PRICE"));
        if let Some(select) = &self.pricing_select {
            section = section.child(
                Select::new(select)
                    .accessibility_label("Native USD source")
                    .disabled(self.pending)
                    .w_full(),
            );
        }
        let source = self.draft_pricing_source(cx);
        match draft.native_usd_pricing {
            NativeUsdChoice::Oracle => {
                if let Some(FieldInput::Single(input)) =
                    self.fields.get(&ChainField::NativeUsdOracle)
                {
                    section = section
                        .child(self.render_field_label(ChainField::NativeUsdOracle, cx))
                        .child(
                            app_input_group(
                                "chain-pricing-oracle",
                                input,
                                ChainField::NativeUsdOracle.label(),
                            )
                            .disabled(self.pending)
                            .addon(self.render_test_addon(source.is_none(), cx)),
                        )
                        .child(subtle_text("Use a Chainlink-compatible feed on this chain, quoting USD per whole native coin.").whitespace_normal())
                        .when_some(self.probe_disabled_reason.clone(), |section, reason| {
                            section.child(subtle_text(reason).whitespace_normal())
                        });
                }
            }
            NativeUsdChoice::Default => {
                if let Some(preset) = &self.pricing_preset {
                    section = section
                        .child(
                            app_input_group("chain-pricing-preset", preset, "Preset oracle")
                                .readonly(true)
                                .addon(self.render_test_addon(source.is_none(), cx)),
                        )
                        .child(
                            subtle_text("Inherits this chain's preset USD feed.")
                                .whitespace_normal(),
                        )
                        .when_some(self.probe_disabled_reason.clone(), |section, reason| {
                            section.child(subtle_text(reason).whitespace_normal())
                        });
                } else {
                    section = section.child(
                        subtle_text("No preset feed. Native amounts have no USD value.")
                            .whitespace_normal(),
                    );
                }
            }
            NativeUsdChoice::Disabled => {
                section =
                    section.child(subtle_text("Native USD pricing is off.").whitespace_normal());
            }
        }
        if let Some(probe) = self
            .probe
            .as_ref()
            .filter(|_| self.probe_source.is_some() && self.probe_source == source)
        {
            section = section.child(self.render_probe_alert(probe, cx));
        }
        let quote = status.quote.as_ref().map(|quote| {
            let price = quote
                .micro_usd
                .parse::<ruint::aliases::U256>()
                .ok()
                .map_or_else(|| "Unavailable".into(), railgun_ui::format_usd_micro_value);
            let time = i64::try_from(quote.obtained_at)
                .ok()
                .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
                .map_or_else(
                    || "Unknown time".into(),
                    |time| time.format("%Y-%m-%d %H:%M UTC").to_string(),
                );
            format!(
                "{price} per {}. Updated {time}.",
                self.opened_draft
                    .as_ref()
                    .map_or("native coin", |draft| draft.value(ChainField::NativeSymbol))
            )
        });
        let detail = [quote, status.reason]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let alert = match status.state {
            NativeUsdState::Unconfigured => {
                Alert::new("native-usd-status", "No active source").title("Saved pricing")
            }
            NativeUsdState::Pending => Alert::info(
                "native-usd-status",
                if detail.is_empty() {
                    "Waiting for the oracle".into()
                } else {
                    detail
                },
            )
            .title("Saved pricing: pending"),
            NativeUsdState::Available => {
                Alert::success("native-usd-status", detail).title("Saved pricing: available")
            }
            NativeUsdState::Failed if status.quote.is_some() => Alert::warning(
                "native-usd-status",
                format!("Previous price remains in use. {detail}"),
            )
            .title("Saved pricing: refresh failed"),
            NativeUsdState::Failed => {
                Alert::error("native-usd-status", detail).title("Saved pricing: unavailable")
            }
        };
        section.child(alert.small())
    }

    /// The trailing Test action shared by the oracle and preset rows.
    fn render_test_addon(&self, empty: bool, cx: &Context<'_, Self>) -> InputGroupAddon {
        // A save sets `pending` too, so only a started test without its reply spins.
        let testing = self.pending && self.probe_source.is_some() && self.probe.is_none();
        InputGroupAddon::new("chain-pricing-test-addon")
            .align(InputGroupAddonAlignment::InlineEnd)
            .child(
                InputGroupButton::new("chain-pricing-test")
                    .label("Test")
                    .debug_selector(|| "chain-pricing-test".into())
                    .disabled(self.pending || empty || self.probe_disabled_reason.is_some())
                    .loading(testing)
                    // The spinner takes the icon slot, so the slot has to exist while
                    // the test runs. This icon itself is never drawn.
                    .when(testing, |button| button.icon(IconName::Loader))
                    .on_click(cx.listener(|this, _, window, cx| this.start_probe(window, cx))),
            )
    }

    /// Unsaved feedback for the draft's source. It never becomes saved pricing status.
    fn render_probe_alert(&self, probe: &NativeUsdProbe, cx: &App) -> Alert {
        let alert = match (&probe.quote, &probe.message) {
            (Some(quote), _) => {
                let price = quote
                    .micro_usd
                    .parse::<ruint::aliases::U256>()
                    .ok()
                    .map_or_else(|| "Unavailable".into(), railgun_ui::format_usd_micro_value);
                let symbol = self
                    .fields
                    .get(&ChainField::NativeSymbol)
                    .map(|input| input.value(cx))
                    .filter(|symbol| !symbol.trim().is_empty())
                    .unwrap_or_else(|| "native coin".to_owned());
                Alert::success("native-usd-probe", format!("{price} per {symbol}."))
            }
            (None, Some(message)) => Alert::error("native-usd-probe", message.clone()),
            (None, None) => Alert::error("native-usd-probe", "The test did not return a price."),
        };
        alert.title("Test result").small()
    }

    fn render_footer(&self, draft: &ChainDraft, cx: &Context<'_, Self>) -> gpui::Div {
        let unavailable = self.pending || self.snapshot.revision.is_empty();
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .p_3()
            .flex_none()
            .border_t_1()
            .border_color(cx.theme().border)
            .children(self.error.as_ref().map(|error| {
                div()
                    .flex_1()
                    .min_w(px(160.0))
                    .text_size(META_TEXT_SIZE)
                    .line_height(META_LINE_HEIGHT)
                    .text_color(rgb(theme::DANGER))
                    .whitespace_normal()
                    .child(SharedString::from(error.clone()))
            }));
        if self.existing {
            footer = footer.child(if draft.built_in {
                Self::reset_button(draft, unavailable, cx)
            } else {
                Self::remove_button(draft, unavailable, cx)
            });
        }
        footer
            .child(
                app_button("chain-discard", "Discard")
                    .debug_selector(|| "chain-discard".into())
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))),
            )
            .child(
                app_button("chain-save", self.save_label(draft, cx))
                    .primary()
                    .debug_selector(|| "chain-save".into())
                    .disabled(
                        unavailable
                            || self.stale
                            || self.blank_node_endpoint(cx).is_some()
                            || [
                                EndpointFlag::General,
                                EndpointFlag::Sensitive,
                                EndpointFlag::Submit,
                            ]
                            .into_iter()
                            .any(|flag| self.endpoint_coverage(flag, cx) == Some(false)),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }

    fn save_label(&self, draft: &ChainDraft, cx: &App) -> &'static str {
        if self.staging && self.existing {
            "Done"
        } else if draft.built_in && !self.only_pricing_differs(draft, cx) {
            "Save and restart"
        } else if self.existing {
            "Save"
        } else {
            "Add chain"
        }
    }

    fn reset_button(draft: &ChainDraft, unavailable: bool, cx: &Context<'_, Self>) -> Button {
        let chain_id = draft.chain_id.clone();
        let name = display_name(draft);
        app_button("chain-reset", "Reset to preset")
            .ghost()
            .debug_selector(|| "chain-reset".into())
            .disabled(unavailable)
            .on_click(cx.listener(move |_, _, window, cx| {
                let editor = cx.entity();
                let chain_id = chain_id.clone();
                let name = name.clone();
                window.open_wallet_alert_dialog(cx, move |dialog, _, _| {
                    let editor = editor.clone();
                    let chain_id = chain_id.clone();
                    dialog
                        .width(CONFIRM_DIALOG_WIDTH)
                        .title(app_strong_text(format!("Reset \"{name}\" to preset?")))
                        .child(
                            app_muted_text(
                                "Removes this chain's overrides. Networking restarts if operational settings change.",
                            )
                            .whitespace_normal(),
                        )
                        .footer(action_first_footer(
                            Button::new("cancel").label("Cancel").secondary(),
                            Button::new("ok").label("Reset").primary(),
                        ))
                        .on_ok(move |_, _, cx| {
                            let chain_id = chain_id.clone();
                            editor.update(cx, |this, cx| {
                                this.send(ChainEditorCommand::Reset { chain_id }, cx);
                            });
                            true
                        })
                });
            }))
    }

    fn remove_button(draft: &ChainDraft, unavailable: bool, cx: &Context<'_, Self>) -> Button {
        let chain_id = draft.chain_id.clone();
        let name = display_name(draft);
        app_button("chain-remove", "Remove chain")
            .ghost()
            .text_color(cx.theme().danger)
            .debug_selector(|| "chain-remove".into())
            .disabled(unavailable)
            .on_click(cx.listener(move |_, _, window, cx| {
                let editor = cx.entity();
                let chain_id = chain_id.clone();
                let name = name.clone();
                window.open_wallet_alert_dialog(cx, move |dialog, _, _| {
                    let editor = editor.clone();
                    let chain_id = chain_id.clone();
                    let body = format!(
                        "Accounts, history and cached data on chain {chain_id} are kept and \
                         return if you add it again. Dapps connected to it lose it until you \
                         switch them."
                    );
                    dialog
                        .width(CONFIRM_DIALOG_WIDTH)
                        .title(app_strong_text(format!("Remove \"{name}\"?")))
                        .child(app_muted_text(body).whitespace_normal())
                        .footer(confirm_footer(
                            Button::new("cancel").label("Cancel").secondary(),
                            Button::new("ok").label("Remove").danger(),
                        ))
                        .on_ok(move |_, _, cx| {
                            let chain_id = chain_id.clone();
                            editor.update(cx, |this, cx| {
                                this.send(ChainEditorCommand::Remove { chain_id }, cx);
                            });
                            true
                        })
                });
            }))
    }
}

impl Render for ChainEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let root = div()
            .flex()
            .flex_col()
            .min_w_0()
            .line_height(relative(APP_TEXT_LINE_HEIGHT))
            .track_focus(&self.focus);
        if let Some(draft) = self.draft.as_ref() {
            self.render_editor(root, draft, cx)
        } else {
            self.render_list(root, cx)
        }
    }
}

fn new_input(
    value: &str,
    window: &mut Window,
    cx: &mut Context<'_, ChainEditor>,
) -> Entity<InputState> {
    let value = value.to_owned();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
    cx.observe(&input, |_, _, cx| cx.notify()).detach();
    input
}

fn row_icon_button(
    id: SharedString,
    icon: impl Into<Icon>,
    label: SharedString,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .compact()
        .icon(icon)
        .accessibility_label(label.clone())
        .tooltip(label)
        .disabled(disabled)
        .on_click(on_click)
}

/// Swaps a row with its neighbour, and does nothing when either index is out of range.
pub fn move_row<T>(rows: &mut [T], index: usize, up: bool) {
    let target = if up {
        index.checked_sub(1)
    } else {
        index.checked_add(1)
    };
    if let Some(target) = target.filter(|target| *target < rows.len())
        && index < rows.len()
    {
        rows.swap(index, target);
    }
}

/// A notice under the node row.
fn node_notice(selector: &'static str, text: String, cx: &App) -> gpui::Div {
    app_notice(AppNoticeTone::Info, text, cx).debug_selector(|| selector.into())
}

fn on_same_computer(url: &str) -> bool {
    endpoint_locality(url) == Some(EndpointLocality::SameComputer)
}

fn direct_to_another_computer(endpoint: &RpcEndpointDraft) -> bool {
    endpoint.direct && !on_same_computer(&endpoint.url)
}

/// Endpoints `flagged` in the draft whose URL was not `flagged` in the opened draft.
fn newly_flagged(
    draft: &ChainDraft,
    opened: &ChainDraft,
    flagged: fn(&RpcEndpointDraft) -> bool,
) -> usize {
    draft
        .rpc_endpoints
        .iter()
        .filter(|endpoint| {
            flagged(endpoint)
                && !opened
                    .rpc_endpoints
                    .iter()
                    .any(|before| flagged(before) && before.url.trim() == endpoint.url.trim())
        })
        .count()
}

/// One endpoint flag toggle, as EVM chain and Tron endpoint rows show it.
#[must_use]
pub fn endpoint_flag_button(
    id: impl Into<SharedString>,
    flag: EndpointFlag,
    on: bool,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let id = id.into();
    let selector = id.to_string();
    row_icon_button(id, flag.icon(), flag.label().into(), disabled, on_click)
        .selected(on)
        .toggled(on)
        // The ghost hover alone can't tell on from off.
        .when(!disabled, |button| {
            button
                .when(on, |button| button.bg(rgb(theme::SURFACE_HOVER)))
                .text_color(rgb(if on {
                    theme::PRIMARY
                } else {
                    theme::TEXT_SUBTLE
                }))
        })
        .tooltip(flag.tooltip())
        .debug_selector(move || selector)
}

/// Asks before endpoints bypass Tor or submit from a direct node. `direct` counts endpoints
/// newly reached directly; `submitting` is whether one newly submits through a direct endpoint.
pub fn confirm_direct_endpoints(
    window: &mut Window,
    cx: &mut App,
    direct: usize,
    submitting: bool,
    ok_text: &'static str,
    on_ok: impl Fn(&mut App) + 'static,
) {
    let (title, body) = match direct {
        0 => ("Submit through a direct endpoint?".to_owned(), None),
        1 => (
            "Bypass Tor for this endpoint?".to_owned(),
            Some(
                "This endpoint will see your IP address and every request sent to it, \
                 including public balance reads that are otherwise isolated per account.",
            ),
        ),
        _ => (
            format!("Bypass Tor for {direct} endpoints?"),
            Some(
                "These endpoints will see your IP address and every request sent to them, \
                 including public balance reads that are otherwise isolated per account.",
            ),
        ),
    };
    let submit_body = submitting.then_some(
        "Transactions sent through a direct endpoint with Submit on are announced to the \
         network from that node's IP address. Submit there only if that address can't be \
         linked to you.",
    );
    let on_ok = Rc::new(on_ok);
    window.open_wallet_alert_dialog(cx, move |dialog, _, _| {
        let on_ok = on_ok.clone();
        dialog
            .width(CONFIRM_DIALOG_WIDTH)
            .title(app_strong_text(title.clone()))
            .children(body.map(|body| {
                app_muted_text(body)
                    .debug_selector(|| "chain-direct-confirm".into())
                    .whitespace_normal()
            }))
            .children(submit_body.map(|body| {
                app_muted_text(body)
                    .debug_selector(|| "chain-submit-direct-confirm".into())
                    .whitespace_normal()
            }))
            .footer(action_first_footer(
                Button::new("cancel").label("Cancel").secondary(),
                Button::new("ok").label(ok_text).primary(),
            ))
            .on_ok(move |_, _, cx| {
                on_ok(cx);
                true
            })
    });
}

/// One endpoint row toggle. Direct is the transport; the others are the accepted traffic.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EndpointFlag {
    Direct,
    General,
    Sensitive,
    Submit,
}

impl EndpointFlag {
    pub const ALL: [Self; 4] = [Self::Direct, Self::General, Self::Sensitive, Self::Submit];

    const fn get(self, endpoint: &RpcEndpointDraft) -> bool {
        match self {
            Self::Direct => endpoint.direct,
            Self::General => endpoint.general,
            Self::Sensitive => endpoint.sensitive,
            Self::Submit => endpoint.submit,
        }
    }

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::General => "general",
            Self::Sensitive => "sensitive",
            Self::Submit => "submit",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Direct => "Direct",
            Self::General => "General",
            Self::Sensitive => "Sensitive",
            Self::Submit => "Submit",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Direct => IconName::Globe.into(),
            Self::General => IconName::Network.into(),
            Self::Sensitive => IconName::CircleUser.into(),
            Self::Submit => Icon::empty().path(crate::icons::send_icon_path()),
        }
    }

    const fn tooltip(self) -> &'static str {
        match self {
            Self::Direct => {
                "Direct: reach this endpoint without Tor or the proxy, so it sees your IP \
                 address."
            }
            Self::General => "General: chain sync, prices and other reads that don't identify you.",
            Self::Sensitive => {
                "Sensitive: balance reads, transaction preparation and other reads that identify your \
                 accounts."
            }
            Self::Submit => {
                "Submit: send transactions here.\nTransactions are announced to the network from \
                 this endpoint's IP address, which can be linked to you if you run it."
            }
        }
    }
}

fn chain_avatar(
    name: &str,
    icon: Option<&'static str>,
    size: Pixels,
    dim: bool,
    cx: &App,
) -> gpui::Div {
    let letter = name
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |first| first.to_uppercase().to_string());
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(dim, |slot| slot.opacity(0.5))
        .map(|slot| {
            if let Some(path) = icon {
                slot.child(img(path).size(size))
            } else {
                slot.rounded_full()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .text_size(size * 0.5)
                    .line_height(size)
                    .text_color(cx.theme().muted_foreground)
                    .child(SharedString::from(letter))
            }
        })
}

fn section_content() -> gpui::Div {
    div().flex().flex_col().gap_3().min_w_0().pt(px(6.0))
}

fn group_header(title: &str, count: usize, hint: &'static str) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(section_title(format!(
            "{} · {count}",
            title.to_ascii_uppercase()
        )))
        .child(subtle_text(hint))
}

fn section_title(label: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(META_TEXT_SIZE)
        .line_height(META_LINE_HEIGHT)
        .font_family(APP_MONO_FONT_FAMILY)
        .text_color(rgb(theme::TEXT_MUTED))
        .child(label.into())
}

fn meta_text(label: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(META_TEXT_SIZE)
        .line_height(META_LINE_HEIGHT)
        .text_color(rgb(theme::TEXT_MUTED))
        .child(label.into())
}

fn subtle_text(label: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_none()
        .text_size(META_TEXT_SIZE)
        .line_height(META_LINE_HEIGHT)
        .text_color(rgb(theme::TEXT_SUBTLE))
        .child(label.into())
}

fn override_label(count: usize) -> String {
    format!("{count} override{}", if count == 1 { "" } else { "s" })
}

const fn url_noun(field: ChainField) -> &'static str {
    match field {
        ChainField::ExplorerUrls => "explorer",
        ChainField::SponsoredBundleRelays => "relay",
        _ => "endpoint",
    }
}

fn display_name(draft: &ChainDraft) -> String {
    let name = draft.value(ChainField::Name);
    if name.is_empty() {
        format!("Chain {}", draft.chain_id)
    } else {
        name.to_owned()
    }
}

#[derive(Clone)]
struct PricingItem {
    choice: NativeUsdChoice,
    label: SharedString,
    description: &'static str,
}

impl SelectItem for PricingItem {
    type Value = NativeUsdChoice;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &Self::Value {
        &self.choice
    }
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(app_text(self.label.clone()))
            .child(app_muted_text(self.description))
    }
}

fn pricing_items(preset: bool, symbol: &str) -> Vec<PricingItem> {
    let mut items = vec![
        PricingItem {
            choice: NativeUsdChoice::Default,
            label: if preset {
                format!("{symbol} / USD (preset)").into()
            } else {
                "None".into()
            },
            description: if preset {
                "Use this chain's preset feed"
            } else {
                "No native USD pricing"
            },
        },
        PricingItem {
            choice: NativeUsdChoice::Oracle,
            label: "Custom oracle".into(),
            description: "A USD feed on this chain",
        },
    ];
    if preset {
        items.push(PricingItem {
            choice: NativeUsdChoice::Disabled,
            label: "Off".into(),
            description: "Disable native USD pricing",
        });
    }
    items
}

#[cfg(test)]
mod own_node_tests;
#[cfg(test)]
mod pricing_tests;
