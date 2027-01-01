#[allow(clippy::wildcard_imports)]
use super::*;
use ui::dialog::action_first;

impl WalletRoot {
    pub(super) fn render_wallet_setup(&self, root: Entity<Self>) -> gpui::AnyElement {
        match self.wallet_setup_mode {
            WalletSetupMode::Choose => self.render_wallet_setup_choice(&root),
            WalletSetupMode::GeneratedReview => self.render_generated_wallet_review(root),
            WalletSetupMode::Import => self.render_import_wallet(root),
            WalletSetupMode::ViewOnly => self.render_viewing_key_import(root),
            WalletSetupMode::Hardware(device_kind) => {
                self.render_hardware_wallet_setup(root, device_kind)
            }
        }
    }

    fn render_wallet_setup_choice(&self, root: &Entity<Self>) -> gpui::AnyElement {
        let generate_root = root.clone();
        let import_root = root.clone();
        let viewing_key_root = root.clone();
        vault_dialog_column()
            .gap_2()
            .children(self.render_vault_error())
            .child(
                setup_choice_button(
                    "generate-vault-wallet",
                    setup_component_icon(IconName::Plus),
                    "Create new wallet",
                )
                .on_click(move |_event, _window, cx| {
                    generate_root.update(cx, Self::choose_generated_wallet);
                }),
            )
            .child(
                setup_choice_button(
                    "import-vault-wallet",
                    setup_embedded_icon(IMPORT_ICON_PATH),
                    "Import recovery phrase",
                )
                .on_click(move |_event, window, cx| {
                    import_root.update(cx, |root, cx| root.choose_import_wallet(window, cx));
                }),
            )
            .child(
                setup_choice_button(
                    "import-viewing-key",
                    setup_component_icon(IconName::Eye),
                    "Import viewing key",
                )
                .on_click(move |_event, window, cx| {
                    viewing_key_root
                        .update(cx, |root, cx| root.choose_viewing_key_import(window, cx));
                }),
            )
            .when(cfg!(feature = "hardware"), |body| {
                body.children(Self::hardware_setup_choices(root))
            })
            .into_any_element()
    }

    fn hardware_setup_choices(root: &Entity<Self>) -> impl Iterator<Item = Button> {
        [
            (
                "ledger-derived-vault-wallet",
                HardwareDeviceKind::Ledger,
                "Ledger-derived wallet",
            ),
            (
                "trezor-derived-vault-wallet",
                HardwareDeviceKind::Trezor,
                "Trezor-derived wallet",
            ),
        ]
        .into_iter()
        .map(move |(id, kind, label)| {
            let root = root.clone();
            setup_choice_button(id, hardware_device_symbol(kind), label).on_click(
                move |_event, window, cx| {
                    root.update(cx, |root, cx| root.choose_hardware_wallet(kind, window, cx));
                },
            )
        })
    }

    pub(super) fn wallet_name_field(&self, disabled: bool) -> gpui::Div {
        labeled_field(
            "Wallet name",
            app_input(&self.vault_inputs.wallet_name_input).disabled(disabled),
        )
    }

    fn render_generated_wallet_review(&self, root: Entity<Self>) -> gpui::AnyElement {
        let confirm_root = root.clone();
        let password_root = root.clone();
        let reveal_root = root.clone();
        let back_root = root;
        let phrase_for_clipboard = self
            .generated_seed
            .as_ref()
            .map_or_else(String::new, |seed| seed.mnemonic.to_string());
        let revealed = self.generated_seed_revealed;
        let phrase = if revealed {
            phrase_for_clipboard.clone()
        } else {
            phrase_for_clipboard
                .split_whitespace()
                .map(|_| "••••")
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut body =
            vault_dialog_body("Write down your recovery phrase and keep it somewhere safe.");
        if let Some(error) = self.render_vault_error() {
            body = body.child(error);
        }

        body = body.child(self.wallet_name_field(false));
        if matches!(self.vault_state, VaultState::ViewUnlocked) {
            body = body.child(self.render_add_wallet_password(password_root, false));
        }

        body.child(
            div()
                .w_full()
                .p(px(14.0))
                .rounded_md()
                .border_1()
                .border_color(rgb(theme::BORDER_STRONG))
                .bg(rgb(theme::SURFACE_ELEVATED))
                .text_color(rgb(theme::WARNING))
                .text_size(APP_TEXT_SIZE)
                .line_height(px(21.0))
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(SharedString::from(phrase)),
                )
                .when(!phrase_for_clipboard.is_empty(), |this| {
                    let visibility_label = if revealed {
                        "Hide recovery phrase"
                    } else {
                        "Show recovery phrase"
                    };
                    this.child(
                        Button::new("generated-wallet-recovery-phrase-visibility")
                            .icon(if revealed {
                                IconName::EyeOff
                            } else {
                                IconName::Eye
                            })
                            .ghost()
                            .xsmall()
                            .flex_none()
                            .accessibility_label(visibility_label)
                            .tooltip(visibility_label)
                            .on_click(move |_event, _window, cx| {
                                reveal_root.update(cx, |root, cx| {
                                    root.generated_seed_revealed = !root.generated_seed_revealed;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        div()
                            .id("generated-wallet-recovery-phrase-copy-action")
                            .flex_none()
                            .tooltip(|window, cx| {
                                Tooltip::new("Copy recovery phrase").build(window, cx)
                            })
                            .child(secret_clipboard_with_toast(
                                "generated-wallet-recovery-phrase-copy",
                                phrase_for_clipboard,
                            )),
                    )
                }),
        )
        .child(Self::wallet_setup_actions(
            back_root,
            "back-generated-wallet",
            app_button("confirm-generated-wallet", "I saved it, create wallet")
                .primary()
                .on_click(move |_event, window, cx| {
                    confirm_root.update(cx, |root, cx| {
                        root.store_generated_wallet(window, cx);
                    });
                }),
        ))
        .into_any_element()
    }

    fn render_import_wallet(&self, root: Entity<Self>) -> gpui::AnyElement {
        let import_root = root.clone();
        let password_root = root.clone();
        let back_root = root;
        vault_dialog_column()
            .children(self.render_vault_error())
            .child(self.wallet_name_field(false))
            .when(
                matches!(self.vault_state, VaultState::ViewUnlocked),
                |this| this.child(self.render_add_wallet_password(password_root, false)),
            )
            .child(ui::controls::app_textarea(
                &self.vault_inputs.import_mnemonic_input,
            ))
            .child(Self::wallet_setup_actions(
                back_root,
                "back-import-wallet",
                app_button("store-imported-wallet", "Import wallet")
                    .primary()
                    .on_click(move |_event, window, cx| {
                        import_root.update(cx, |root, cx| {
                            root.store_imported_wallet(window, cx);
                        });
                    }),
            ))
            .into_any_element()
    }

    fn render_viewing_key_import(&self, root: Entity<Self>) -> gpui::AnyElement {
        let Some(form) = &self.vault_inputs.viewing_key_import else {
            return self.render_wallet_setup_choice(&root);
        };
        let toggle = root.clone();
        let mut body = vault_dialog_body(
            "Anyone with this key can always see past and future private activity, but can't spend funds.",
        )
        .children(self.render_vault_error())
        .child(self.wallet_name_field(false))
        .child(app_masked_input(&form.input, false));
        if let Some(address) = form.address() {
            body = body
                .child(labeled_field(
                    "Check the private address",
                    app_strong_text(address.to_owned())
                        .font_family(ui::theme::APP_MONO_FONT_FAMILY)
                        .whitespace_normal(),
                ))
                .when(
                    matches!(self.vault_state, VaultState::ViewUnlocked),
                    |body| body.child(self.render_add_wallet_password(root.clone(), false)),
                );
        }
        let maintenance = gpui_component::switch::Switch::new("view-only-import-maintenance")
            .small()
            .checked(form.proof_maintenance)
            .label(crate::root::manage_wallets::PROOF_MAINTENANCE_LABEL)
            .on_click(move |enabled, _, cx| {
                toggle.update(cx, |root, cx| {
                    if let Some(form) = &mut root.vault_inputs.viewing_key_import {
                        form.proof_maintenance = *enabled;
                        cx.notify();
                    }
                });
            });
        body.child(maintenance)
            .child(Self::viewing_key_actions(root, form.address().is_some()))
            .into_any_element()
    }

    fn viewing_key_actions(root: Entity<Self>, confirming: bool) -> DialogFooter {
        let submit = root.clone();
        let action = if confirming {
            "Confirm address and import"
        } else {
            "Preview address"
        };
        Self::wallet_setup_actions(
            root,
            "back-viewing-key",
            app_button("submit-viewing-key", action).primary().on_click(
                move |_event, window, cx| {
                    submit.update(cx, |root, cx| {
                        if confirming {
                            root.confirm_viewing_key_import(window, cx);
                        } else {
                            root.preview_viewing_key(window, cx);
                        }
                    });
                },
            ),
        )
    }

    pub(super) fn wallet_setup_back(root: Entity<Self>, id: &'static str) -> Button {
        app_button(id, "Back").on_click(move |_event, window, cx| {
            root.update(cx, |root, cx| root.back_to_wallet_setup_choice(window, cx));
        })
    }

    fn wallet_setup_actions(
        root: Entity<Self>,
        back_id: &'static str,
        action: Button,
    ) -> DialogFooter {
        DialogFooter::new().child(action_first(Self::wallet_setup_back(root, back_id), action))
    }
}
