mod known;

use super::{
    site_access::{
        KnownSite, RelatedSites, SiteIndicator, SiteTab, TabAction, known_sites, take_related,
    },
    *,
};
use gpui_component::{ActiveTheme as _, notification::Notification};
use serde_json::json;

pub(super) struct EnabledSites {
    state: Option<SiteState>,
    confirmation: Option<Confirmation>,
    _callback: Closure<dyn FnMut(JsValue)>,
}

struct SiteState {
    tab: Option<SiteTab>,
    private: bool,
    origins: Vec<String>,
    missing: Vec<String>,
    all: bool,
    busy: bool,
    retry: bool,
    error: String,
}

#[derive(Clone)]
enum Confirmation {
    Site { origin: String, token: String },
    All,
    Change(String),
    Forget(String),
}

fn send(command: &serde_json::Value) {
    host_command("sites", &command.to_string());
}

fn site_notice(message: &JsValue, window: &mut Window, cx: &mut App) {
    let notice = match text_field(message, "notice").as_str() {
        "busy" => Notification::warning("Site access is changing. Try again in a moment."),
        "hidden" => Notification::info(
            "Reload open tabs to hide RailOxide. Account approvals are unchanged.",
        ),
        _ => return,
    };
    window.push_notification(
        notice.id::<EnabledSites>().placement(Anchor::BottomCenter),
        cx,
    );
}

impl SiteState {
    fn from_message(message: &JsValue, unlocked: bool) -> Self {
        let tab = field(message, "tab");
        let private = tab.is_object() && flag_field(&tab, "private");
        let tab = tab.is_object().then(|| SiteTab {
            origin: text_field(&tab, "origin"),
            token: text_field(&tab, "token"),
            enabled: flag_field(&tab, "enabled"),
            loaded: flag_field(&tab, "loaded"),
            registered: flag_field(&tab, "registered"),
            accounts: if unlocked {
                text_list_field(&tab, "accounts")
            } else {
                Vec::new()
            },
        });
        Self {
            tab,
            private,
            origins: text_list_field(message, "origins"),
            missing: text_list_field(message, "missing"),
            all: flag_field(message, "all"),
            busy: flag_field(message, "busy"),
            retry: flag_field(message, "cleanup") || flag_field(message, "retry"),
            error: text_field(message, "error"),
        }
    }

    fn current_site(
        &self,
        site: KnownSite<'_>,
        shared_domain: Option<&str>,
        view: &GatewayView,
        cx: &Context<'_, GatewayView>,
    ) -> Div {
        let Some(tab) = &self.tab else {
            return note("Open a website to manage its visibility.");
        };
        let section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(note(if self.private {
                "Current site · Private window"
            } else {
                "Current site"
            }))
            .child(self.site_row(&tab.origin, site, shared_domain, view, cx));
        let token = tab.token.clone();
        let action = match tab.action(site.grant.is_some()) {
            TabAction::Enable => {
                let origin = tab.origin.clone();
                app_button("enable-site", "Make RailOxide visible").on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.enabled_sites.confirmation = Some(Confirmation::Site {
                            origin: origin.clone(),
                            token: token.clone(),
                        });
                        cx.notify();
                    },
                ))
            }
            TabAction::Reload => app_button("reload-site", "Reload tab")
                .on_click(move |_, _, _| send(&json!({"action":"reload", "token": token}))),
            TabAction::Connect if view.status == "unlocked" && view.site_tab().is_some() => {
                app_button("connect-tab", "Connect account to DApp").on_click(move |_, _, _| {
                    public_view::command(&json!({"type":"connect_tab", "token": token}))
                })
            }
            _ => return section,
        };
        section.child(action.primary().disabled(self.busy))
    }

    fn permission_status(&self) -> Div {
        let mut section = div().flex().flex_col().gap_2();
        if self.busy {
            section = section.child(shimmer_note("Updating browser access…"));
            if self.private {
                section = section.child(note("If another window is open, check it for a prompt."));
            }
        }
        if !self.error.is_empty() {
            section = section.child(note(self.error.clone()).text_color(rgb(theme::WARNING)));
        }
        if self.retry {
            section = section.child(
                app_button("retry-permissions", "Retry")
                    .outline()
                    .disabled(self.busy)
                    .on_click(|_, _, _| send(&json!({"action": "retry"}))),
            );
        } else if !self.missing.is_empty() {
            section = section
                .child(note("Your browser is blocking access to some sites."))
                .child(
                    app_button("restore-permissions", "Restore site access")
                        .outline()
                        .disabled(self.busy)
                        .on_click(|_, _, _| send(&json!({"action": "restore"}))),
                );
        }
        section
    }

    fn settings(&self, view: &GatewayView, cx: &Context<'_, GatewayView>) -> Div {
        let grants = if view.status == "unlocked" {
            view.permissions.as_slice()
        } else {
            &[]
        };
        let mut sites = known_sites(&self.origins, grants);
        let current = self
            .tab
            .as_ref()
            .and_then(|tab| sites.remove(tab.origin.as_str()))
            .unwrap_or_default();
        let related = self
            .tab
            .as_ref()
            .and_then(|tab| take_related(&tab.origin, &mut sites));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.current_site(
                current,
                related.as_ref().map(|group| group.domain.as_str()),
                view,
                cx,
            ))
            .when(
                self.busy || self.retry || !self.error.is_empty() || !self.missing.is_empty(),
                |body| body.child(self.permission_status()),
            )
            .when(
                !view.ui_error.is_empty() && view.status == "unlocked",
                |body| body.child(note(view.ui_error.clone()).text_color(rgb(theme::WARNING))),
            )
            .when_some(related, |body, group| {
                body.child(self.related_sites(group, view, cx))
            })
            .when(!sites.is_empty(), |body| {
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_4()
                        .child(app_strong_text("Known sites"))
                        .children(
                            sites
                                .into_iter()
                                .map(|(origin, site)| self.site_row(origin, site, None, view, cx)),
                        ),
                )
            })
    }

    fn confirm(
        &self,
        choice: &Confirmation,
        view: &GatewayView,
        cx: &Context<'_, GatewayView>,
    ) -> Div {
        let mut body = div().flex().flex_col().gap_3();
        let (command, label) = match choice {
            Confirmation::Site { origin, token } => {
                body = body.child(app_strong_text(origin.clone()).whitespace_normal());
                if !self
                    .tab
                    .as_ref()
                    .is_some_and(|tab| tab.matches_context(origin, token))
                {
                    return body
                        .child(note("The tab changed. Go back to review the current site."));
                }
                let keep = self.all && !self.origins.contains(origin);
                body = body.child(app_text(
                    "This site can find RailOxide and see when your wallet connects or locks. You approve account access separately. Previously shared accounts may reconnect automatically."
                ));
                if keep {
                    body = body.child(note("RailOxide will stay visible here when you turn off visibility for all sites."));
                }
                (
                    json!({"action": "enable", "token": token}),
                    if keep {
                        "Keep this site"
                    } else {
                        "Allow discovery"
                    },
                )
            }
            Confirmation::Change(id) => return view.manage_grant(id, false, cx),
            Confirmation::Forget(id) => return view.manage_grant(id, true, cx),
            Confirmation::All => {
                body = body.child(app_text(
                    "All sites and their scripts can detect RailOxide and link visits by tracking when your wallet connects or unlocks. Previously approved sites may reconnect automatically.",
                ));
                (json!({"action": "all"}), "Make visible to all sites")
            }
        };
        body.child(
            app_button("confirm-sites", label)
                .primary()
                .disabled(self.busy)
                .on_click(cx.listener(move |view, _, _, cx| {
                    send(&command);
                    view.enabled_sites.confirmation = None;
                    cx.notify();
                })),
        )
        .child(
            app_button("cancel-sites", "Cancel")
                .outline()
                .on_click(cx.listener(|view, _, window, cx| view.leave_enabled_sites(window, cx))),
        )
    }
}

impl EnabledSites {
    pub(super) fn new(window: &Window, cx: &Context<'_, GatewayView>) -> Self {
        let owner = cx.entity().downgrade();
        let handle = window.window_handle();
        let mut app = cx.to_async();
        let callback = Closure::new(move |message: JsValue| {
            let _ = app.update_window(handle, |_, window, cx| {
                if text_field(&message, "type") == "site_notice" {
                    return site_notice(&message, window, cx);
                }
                let _ = owner.update(cx, |view, cx| {
                    view.enabled_sites.state = message
                        .is_object()
                        .then(|| SiteState::from_message(&message, view.status == "unlocked"));
                    cx.notify();
                });
            });
        });
        host_subscribe_sites(callback.as_ref().unchecked_ref());
        Self {
            state: None,
            confirmation: None,
            _callback: callback,
        }
    }

    pub(super) fn clear_accounts(&mut self) {
        if matches!(
            self.confirmation,
            Some(Confirmation::Change(_) | Confirmation::Forget(_))
        ) {
            self.confirmation = None;
        }
        if let Some(tab) = self.state.as_mut().and_then(|state| state.tab.as_mut()) {
            tab.accounts.clear();
        }
    }

    pub(super) fn indicator(
        &self,
        selected_address: Option<&str>,
        current: bool,
    ) -> Option<SiteIndicator> {
        let state = self.state.as_ref()?;
        let tab = state.tab.as_ref()?;
        let allowed = state.all || state.origins.contains(&tab.origin);
        Some(tab.indicator(allowed, selected_address, current))
    }

    pub(super) fn current_tab(&self, origin: &str, token: &str) -> Option<&SiteTab> {
        self.state
            .as_ref()?
            .tab
            .as_ref()
            .filter(|tab| tab.matches_context(origin, token))
    }
}

impl GatewayView {
    pub(super) fn all_sites_setting(owner: &gpui::WeakEntity<Self>, cx: &App) -> PopupMenuItem {
        let item = PopupMenuItem::new("Make RailOxide visible to all sites");
        let Some(view) = owner.upgrade() else {
            return item.disabled(true);
        };
        let view = view.read(cx);
        let Some(state) = &view.enabled_sites.state else {
            return item.disabled(true);
        };
        let all = state.all;
        let owner = owner.clone();
        item.checked(all)
            .disabled(state.busy || !view.connect_prompts.is_empty())
            .on_click(move |_, window, cx| {
                let _ = owner.update(cx, |view, cx| {
                    if all {
                        send(&json!({"action": "individual"}));
                    } else {
                        view.enabled_sites.confirmation = Some(Confirmation::All);
                    }
                    view.open_enabled_sites(window, cx);
                });
            })
    }

    pub(super) fn open_enabled_sites(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.sites_open = true;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn leave_enabled_sites(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if matches!(
            self.enabled_sites.confirmation.take(),
            None | Some(Confirmation::All)
        ) {
            self.sites_open = false;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn render_enabled_sites(&self, cx: &Context<'_, Self>) -> AnyElement {
        let choice = self.enabled_sites.confirmation.as_ref();
        let body = match (&self.enabled_sites.state, choice) {
            (Some(state), Some(choice)) => state.confirm(choice, self, cx),
            (Some(state), None) => state.settings(self, cx),
            (None, _) => shimmer_note("Loading sites…"),
        };
        div()
            .id("enabled-sites")
            .track_focus(&self.focus)
            .key_context("GatewayView")
            .on_action(cx.listener(|this, _: &public_view::Back, window, cx| {
                this.leave_enabled_sites(window, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .font_family(SANS)
            .text_size(theme::APP_TEXT_SIZE)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(Self::back_title(
                if matches!(choice, Some(Confirmation::All)) {
                    "Wallet visibility"
                } else {
                    "Sites"
                },
                cx,
            ))
            .child(
                div()
                    .id(if !self.pending_requests.is_empty() {
                        "enabled-sites-requests"
                    } else if choice.is_some() {
                        "confirm-visibility"
                    } else {
                        "site-settings"
                    })
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .children(self.render_pending_requests(cx))
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}
