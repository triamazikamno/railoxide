use super::*;
use gpui::{FontWeight, HighlightStyle, StyledText};
use gpui_component::{badge::Badge, menu::PopupMenu};
use public_view::{chain_icon, chain_name, command, identicon, name};

fn disconnect(id: &str) {
    command(&json!({"type": "revoke_permission", "permission_id": id}));
}

fn remove(origin: &str) {
    send(&json!({"action": "remove", "origin": origin}));
}

fn disconnect_and_remove_label(all: bool) -> &'static str {
    if all {
        "Disconnect and remove saved site"
    } else {
        "Disconnect and hide"
    }
}

impl SiteIndicator {
    pub(in crate::browser) fn color(&self) -> gpui::Hsla {
        match self {
            Self::Disabled => gpui_component::amber_400(),
            Self::MissingPermission | Self::Reload | Self::OtherAccount => {
                gpui_component::yellow_300()
            }
            Self::Enabled => rgb(theme::BLUE).into(),
            Self::Connected => rgb(theme::PRESENCE_ONLINE).into(),
        }
    }

    fn current_status(&self, granted: bool) -> Div {
        let label = match self {
            Self::Disabled if granted => "Hidden · Account approval saved",
            Self::Disabled => "RailOxide is hidden from this site",
            Self::MissingPermission => "Missing browser permission",
            Self::Reload => "Reload this tab to make RailOxide visible",
            Self::Enabled if granted => "Visible · Account approval saved",
            Self::Enabled => "RailOxide is visible",
            Self::Connected => "Connected to DApp",
            Self::OtherAccount => "DApp connected to another account",
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Badge::new()
                    .dot()
                    .color(self.color())
                    .child(div().size(px(6.0))),
            )
            .child(note(label))
    }
}

fn origin_label(origin: &str, shared_domain: Option<&str>) -> Div {
    let Some(domain) = shared_domain else {
        return app_strong_text(origin.to_owned());
    };
    let start = origin.find("://").map_or(0, |i| i + 3);
    let end = origin.rfind(domain).unwrap_or(start);
    let scheme = HighlightStyle {
        color: Some(rgb(theme::TEXT_MUTED).into()),
        ..Default::default()
    };
    let subdomain = HighlightStyle {
        color: Some(rgb(theme::PRIMARY).into()),
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    let highlights = std::iter::once((0..start, scheme))
        .chain((start < end).then(|| (start..end - 1, subdomain)));
    div()
        .text_size(theme::APP_TEXT_SIZE)
        .line_height(gpui::relative(theme::APP_TEXT_LINE_HEIGHT))
        .text_color(rgb(theme::TEXT))
        .child(StyledText::new(origin.to_owned()).with_highlights(highlights))
}

impl SiteState {
    pub(super) fn related_sites(
        &self,
        group: RelatedSites<'_>,
        view: &GatewayView,
        cx: &Context<'_, GatewayView>,
    ) -> Div {
        let accent = cx.theme().primary;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_r_md()
            .border_l_3()
            .border_color(accent)
            .bg(accent.opacity(0.07))
            .child(
                note(format!("Also on {}", group.domain))
                    .text_color(accent)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .children(
                group.entries.into_iter().map(|(origin, site)| {
                    self.site_row(origin, site, Some(&group.domain), view, cx)
                }),
            )
    }

    pub(super) fn site_row(
        &self,
        origin: &str,
        site: KnownSite<'_>,
        shared_domain: Option<&str>,
        view: &GatewayView,
        cx: &Context<'_, GatewayView>,
    ) -> Div {
        let tab = self.tab.as_ref().filter(|tab| tab.origin == origin);
        let keep = tab.filter(|tab| self.all && !site.saved && tab.enabled);
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(
                origin_label(origin, shared_domain)
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal(),
            )
            .when(
                site.saved || site.grant.is_some() || keep.is_some(),
                |row| row.child(self.actions(origin, site, keep, view, cx)),
            );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .when(tab.is_some(), |row| {
                row.p_2().rounded_md().bg(cx.theme().muted)
            })
            .child(header)
            .children(self.site_status(origin, site, tab, shared_domain.is_some(), view))
            .when_some(site.grant, |row, grant| {
                row.child(view.grant_details(grant))
            })
    }

    fn site_status(
        &self,
        origin: &str,
        site: KnownSite<'_>,
        tab: Option<&SiteTab>,
        related: bool,
        view: &GatewayView,
    ) -> Option<Div> {
        if tab.is_some() {
            return view
                .site_indicator()
                .map(|status| status.current_status(site.grant.is_some()));
        }
        if self.missing.iter().any(|entry| entry == origin) {
            return Some(note("Missing browser permission").text_color(rgb(theme::WARNING)));
        }
        if !self.all && !site.saved {
            return Some(note("Hidden · Account approval saved"));
        }
        match site.grant {
            None => Some(note("Visible")),
            Some(_) if related => Some(note("Account approval saved")),
            Some(_) => None,
        }
    }

    fn actions(
        &self,
        origin: &str,
        site: KnownSite<'_>,
        keep: Option<&SiteTab>,
        view: &GatewayView,
        cx: &Context<'_, GatewayView>,
    ) -> impl IntoElement + use<> {
        let owner = cx.entity().downgrade();
        let origin = origin.to_owned();
        let saved = site.saved;
        let all = self.all;
        let label = if all {
            "Remove saved site"
        } else {
            "Hide RailOxide"
        };
        let can_change = site.grant.is_some_and(|grant| {
            view.site_chain_enabled(grant.chain)
                && view
                    .site_accounts(grant.chain)
                    .any(|account| account.uuid != grant.account)
        });
        let grant = site.grant.map(|grant| grant.id.clone());
        let keep = keep.map(|tab| tab.token.clone());
        // An open dropdown keeps its original actions. Retire it when the
        // grant disappears on lock or the available site controls change.
        let key = format!(
            "site-actions-{origin}-{saved}-{all}-{grant:?}-{can_change}-{}",
            self.busy
        );
        app_button_base(SharedString::from(key))
            .ghost()
            .small()
            .flex_none()
            .icon(IconName::Ellipsis)
            .disabled(self.busy)
            .accessibility_label(format!("Manage {origin}"))
            .tooltip("Site actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = menu.min_w(px(184.0));
                if let Some(id) = &grant {
                    menu = grant_actions(menu, &owner, id, can_change);
                }
                if saved {
                    let origin = origin.clone();
                    menu = menu
                        .item(PopupMenuItem::new(label).on_click(move |_, _, _| remove(&origin)));
                    if let Some(id) = &grant {
                        menu = menu.item(PopupMenuItem::separator()).item(review_item(
                            &owner,
                            format!("{}…", disconnect_and_remove_label(all)),
                            Confirmation::Forget(id.clone()),
                        ));
                    }
                } else if let Some(token) = &keep {
                    menu = menu.item(review_item(
                        &owner,
                        "Keep this site",
                        Confirmation::Site {
                            origin: origin.clone(),
                            token: token.clone(),
                        },
                    ));
                }
                menu
            })
    }
}

fn grant_actions(
    menu: PopupMenu,
    owner: &gpui::WeakEntity<GatewayView>,
    id: &str,
    can_change: bool,
) -> PopupMenu {
    let id = id.to_owned();
    menu.when(can_change, |menu| {
        menu.item(review_item(
            owner,
            "Change account…",
            Confirmation::Change(id.clone()),
        ))
    })
    .item(PopupMenuItem::new("Disconnect from DApp").on_click(move |_, _, _| disconnect(&id)))
}

fn review_item(
    owner: &gpui::WeakEntity<GatewayView>,
    label: impl Into<SharedString>,
    choice: Confirmation,
) -> PopupMenuItem {
    let owner = owner.clone();
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        let _ = owner.update(cx, |view, cx| {
            view.enabled_sites.confirmation = Some(choice.clone());
            cx.notify();
        });
    })
}

impl GatewayView {
    fn site_accounts(&self, chain: u64) -> impl Iterator<Item = &ConnectAccount> {
        self.accounts
            .iter()
            .chain(&self.public_view.other_chain_accounts)
            .filter(move |account| account.chain_id.is_none_or(|id| id == chain))
    }

    fn site_chain_enabled(&self, chain: u64) -> bool {
        self.chains.iter().any(|choice| choice.id == chain)
    }

    fn grant_details(&self, grant: &SitePermission) -> Div {
        let account = self
            .site_accounts(grant.chain)
            .find(|account| account.uuid == grant.account);
        div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .when_some(account, |row, account| {
                row.child(identicon(&account.address, rems(0.2857)))
                    .child(note(name(account)).flex_1().min_w_0().truncate())
                    .child(note(short_address(&account.address)).font_family(MONO))
            })
            .when(account.is_none(), |row| {
                let label = if grant.different_wallet {
                    "Different wallet"
                } else {
                    "Account unavailable"
                };
                row.child(note(label).flex_1())
            })
            .child(chain_icon(grant.chain))
            .child(note(chain_name(&self.chains, grant.chain)))
    }

    pub(super) fn manage_grant(&self, id: &str, forget: bool, cx: &Context<'_, Self>) -> Div {
        let mut body = div().flex().flex_col().gap_3();
        let Some(grant) = self
            .permissions
            .iter()
            .find(|grant| grant.id == id && self.status == "unlocked")
        else {
            return body.child(note("Site access changed. Go back to review your sites."));
        };
        let origin = grant.origin.trim_end_matches('/').to_owned();
        body = body
            .child(app_strong_text(origin).whitespace_normal())
            .child(self.grant_details(grant));
        if forget {
            let id = id.to_owned();
            let sites = self.enabled_sites.state.as_ref();
            let all = sites.is_some_and(|state| state.all);
            let prompt = if all {
                "Disconnect from the DApp and remove this saved site? RailOxide stays visible while all-sites access is on."
            } else {
                "Disconnect from the DApp and hide RailOxide from this site? Reload open tabs to finish hiding RailOxide."
            };
            let forget = app_button("forget-site", disconnect_and_remove_label(all))
                .primary()
                .disabled(sites.is_none_or(|state| state.busy))
                .on_click(cx.listener(move |view, _, _, cx| {
                    command(&json!({"type": "forget_site", "permission_id": id}));
                    view.enabled_sites.confirmation = None;
                    cx.notify();
                }));
            body = body.child(app_text(prompt)).child(forget);
        } else if !self.site_chain_enabled(grant.chain) {
            body = body.child(note(
                "Enable this network in the wallet to change accounts.",
            ));
        } else {
            body = body
                .child(app_text(
                    "Choose an account to share instead. The network stays the same.",
                ))
                .children(
                    self.site_accounts(grant.chain)
                        .filter(|account| account.uuid != grant.account)
                        .map(|account| self.replacement_account(id, account, cx)),
                );
        }
        body.child(
            app_button("cancel-grant", "Cancel")
                .outline()
                .on_click(cx.listener(|view, _, window, cx| view.leave_enabled_sites(window, cx))),
        )
    }

    fn replacement_account(
        &self,
        id: &str,
        account: &ConnectAccount,
        cx: &Context<'_, Self>,
    ) -> Div {
        let id = id.to_owned();
        let uuid = account.uuid.clone();
        let active = self.public_view.selected_account.as_ref() == Some(&uuid);
        let choose = app_button(SharedString::from(format!("use-{uuid}")), "Use")
            .small()
            .outline()
            .accessibility_label(format!("Use {}", name(account)))
            .on_click(cx.listener(move |view, _, _, cx| {
                command(&json!({
                    "type": "reissue_permission",
                    "permission_id": id,
                    "public_account_uuid": uuid,
                }));
                view.enabled_sites.confirmation = None;
                cx.notify();
            }));
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(identicon(&account.address, rems(0.4)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(app_strong_text(name(account)).truncate())
                    .child(note(short_address(&account.address)).font_family(MONO)),
            )
            .when(active, |row| {
                row.child(note("Active").text_color(cx.theme().primary))
            })
            .child(choose)
    }
}
