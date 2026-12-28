//! Admin & account modal dialogs for [`ShellView`]: API key, library, user, task, and backup restore.

use gpui::{Context, SharedString, Window, div, prelude::*, px};
use vundabar_types::{
    ApiKeyScope, CreateUserRequest, LibraryKind, LibraryUpsertRequest, MediaSpace,
    PathValidationRequest, UpdateTaskRequest, UpdateUserRequest,
};

use crate::protocol::UiRequest;
use crate::ui::components::{filled_btn, filter_chip, outlined_btn, tonal_btn};
use crate::ui::shell::ShellView;
use crate::ui::state::ModalState;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{checkbox_row, destructive_btn, toggle_chip};

impl ShellView {
    pub(crate) fn modal_create_api_key(
        &self,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut scope_row = div().flex().flex_wrap().gap(px(6.0));
        for scope in ApiKeyScope::all() {
            let checked = self.nav.data.new_key_scopes.contains(&scope);
            scope_row = scope_row.child(
                checkbox_row(
                    format!("ak-sc-{}", scope.as_str()),
                    scope.as_str(),
                    checked,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.nav.data.new_key_scopes.insert(scope) {
                        this.nav.data.new_key_scopes.remove(&scope);
                    }
                    cx.notify();
                })),
            );
        }
        let allow_ext = self.nav.data.new_key_allow_external;
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header("Create API Key", t, cx))
            .child(self.form_a.render_box(
                "ak-name",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_a.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("Scopes"),
            )
            .child(scope_row)
            .child(
                toggle_chip("ak-ext", "Allow External Bridge", allow_ext, t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.nav.data.new_key_allow_external =
                            !this.nav.data.new_key_allow_external;
                        cx.notify();
                    },
                )),
            )
            .child(
                filled_btn("ak-create-ok", "Create Key", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        let name = this.form_a.value.trim().to_owned();
                        if name.is_empty() {
                            return;
                        }
                        let scopes: Vec<ApiKeyScope> =
                            this.nav.data.new_key_scopes.iter().copied().collect();
                        let allow_external = this.nav.data.new_key_allow_external;
                        this.create_api_key_rpc(name, scopes, allow_external, cx);
                        this.form_a.clear();
                        this.nav.data.modal = None;
                    },
                )),
            )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "admin library upsert form tracks explicit toggles"
    )]
    pub(crate) fn modal_admin_library(
        &self,
        editing_id: Option<i64>,
        space: MediaSpace,
        kind: &str,
        auto_match: bool,
        trickplay: bool,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let kind_owned = kind.to_owned();
        let kinds = match space {
            MediaSpace::Watch => vec!["films", "series", "anime"],
            MediaSpace::Read => vec!["manga", "novels", "books"],
        };
        let mut kind_row = div().flex().flex_wrap().gap(px(6.0));
        for k in kinds {
            let k_str = k.to_owned();
            kind_row = kind_row.child(
                filter_chip(format!("alib-k-{k}"), k, kind == k, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.modal = Some(ModalState::AdminLibrary {
                            editing_id,
                            space,
                            kind: k_str.clone(),
                            auto_match,
                            trickplay,
                        });
                        cx.notify();
                    },
                )),
            );
        }
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(self.modal_header(
                if editing_id.is_some() {
                    "Edit Library"
                } else {
                    "Add Library"
                },
                t,
                cx,
            ))
            .child(self.form_a.render_box(
                "alib-name",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_a.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(self.form_b.render_box(
                "alib-path",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_b.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        filter_chip("alib-sp-w", "Watch", space == MediaSpace::Watch, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.nav.data.modal = Some(ModalState::AdminLibrary {
                                    editing_id,
                                    space: MediaSpace::Watch,
                                    kind: "films".to_owned(),
                                    auto_match,
                                    trickplay,
                                });
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        filter_chip("alib-sp-r", "Read", space == MediaSpace::Read, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.nav.data.modal = Some(ModalState::AdminLibrary {
                                    editing_id,
                                    space: MediaSpace::Read,
                                    kind: "manga".to_owned(),
                                    auto_match,
                                    trickplay,
                                });
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(kind_row)
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        toggle_chip("alib-am", "Auto-match metadata", auto_match, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let k = match this.nav.data.modal {
                                    Some(ModalState::AdminLibrary { ref kind, .. }) => kind.clone(),
                                    _ => "films".to_owned(),
                                };
                                this.nav.data.modal = Some(ModalState::AdminLibrary {
                                    editing_id,
                                    space,
                                    kind: k,
                                    auto_match: !auto_match,
                                    trickplay,
                                });
                                cx.notify();
                            }),
                        ),
                    )
                    .child(toggle_chip("alib-tp", "Trickplay", trickplay, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let k = match this.nav.data.modal {
                                Some(ModalState::AdminLibrary { ref kind, .. }) => kind.clone(),
                                _ => "films".to_owned(),
                            };
                            this.nav.data.modal = Some(ModalState::AdminLibrary {
                                editing_id,
                                space,
                                kind: k,
                                auto_match,
                                trickplay: !trickplay,
                            });
                            cx.notify();
                        }),
                    )),
            );

        if let Some(ref msg) = self.nav.data.admin_validation_msg {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(msg.clone())),
            );
        }

        col.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .child(
                    outlined_btn("alib-val", "Validate Path", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let root_path = this.form_b.value.trim().to_owned();
                            this.validate_admin_library_path(
                                PathValidationRequest {
                                    root_path,
                                    space: Some(space),
                                    exclude_library_id: editing_id,
                                },
                                cx,
                            );
                        },
                    )),
                )
                .child(
                    filled_btn("alib-save", "Save Library", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let name = this.form_a.value.trim().to_owned();
                            let root_path = this.form_b.value.trim().to_owned();
                            if name.is_empty() || root_path.is_empty() {
                                return;
                            }
                            let parsed_kind =
                                LibraryKind::parse(&kind_owned).unwrap_or(LibraryKind::Films);
                            let req = LibraryUpsertRequest {
                                name,
                                space,
                                kind: parsed_kind,
                                root_path,
                                options: serde_json::json!({
                                    "auto_match_metadata": auto_match,
                                    "trickplay_enabled": trickplay,
                                }),
                            };
                            if let Some(id) = editing_id {
                                this.bridge.send(UiRequest::UpdateAdminLibrary {
                                    library_id: id,
                                    req,
                                });
                            } else {
                                this.bridge.send(UiRequest::CreateAdminLibrary { req });
                            }
                            this.nav.data.modal = None;
                            this.bridge.set_toast("Library saved");
                            this.load_route_data(cx);
                        },
                    )),
                ),
        )
    }

    pub(crate) fn modal_admin_user(
        &self,
        editing_id: Option<i64>,
        is_admin: bool,
        disabled: bool,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header(
                if editing_id.is_some() {
                    "Edit User"
                } else {
                    "Create User"
                },
                t,
                cx,
            ))
            .child(self.form_a.render_box(
                "ausr-name",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_a.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(self.form_pass.render_box(
                "ausr-pass",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_pass.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(toggle_chip("ausr-adm", "Admin role", is_admin, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.nav.data.modal = Some(ModalState::AdminUser {
                                editing_id,
                                is_admin: !is_admin,
                                disabled,
                            });
                            cx.notify();
                        }),
                    ))
                    .child(
                        toggle_chip("ausr-dis", "Disabled", disabled, t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.nav.data.modal = Some(ModalState::AdminUser {
                                    editing_id,
                                    is_admin,
                                    disabled: !disabled,
                                });
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                filled_btn("ausr-save", "Save User", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let role = if is_admin {
                            vundabar_types::AccountRole::Admin
                        } else {
                            vundabar_types::AccountRole::Member
                        };
                        let pw = this.form_pass.value.clone();
                        if let Some(uid) = editing_id {
                            this.bridge.send(UiRequest::UpdateAdminUser {
                                user_id: uid,
                                req: UpdateUserRequest {
                                    role: Some(role),
                                    disabled: Some(disabled),
                                    password: (!pw.is_empty()).then_some(pw),
                                    library_ids: None,
                                    revoke_credentials: None,
                                },
                            });
                        } else {
                            let username = this.form_a.value.trim().to_owned();
                            if username.is_empty() || pw.is_empty() {
                                return;
                            }
                            this.bridge.send(UiRequest::CreateAdminUser {
                                req: CreateUserRequest {
                                    username,
                                    password: pw,
                                    role: Some(role),
                                    library_ids: Vec::new(),
                                },
                            });
                        }
                        this.form_pass.clear();
                        this.nav.data.modal = None;
                        this.bridge.set_toast("User saved");
                        this.load_route_data(cx);
                    },
                )),
            )
    }

    pub(crate) fn modal_admin_task(
        &self,
        task_id: i64,
        name: &str,
        enabled: bool,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let name_owned = name.to_owned();
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header(&format!("Edit Task: {name}"), t, cx))
            .child(
                toggle_chip("atask-en", "Enabled", enabled, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.modal = Some(ModalState::AdminTaskEdit {
                            task_id,
                            name: name_owned.clone(),
                            enabled: !enabled,
                        });
                        cx.notify();
                    },
                )),
            )
            .child(self.form_a.render_box(
                "atask-int",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_a.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                filled_btn("atask-save", "Save Task", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let interval = this.form_a.value.trim().parse::<i64>().ok();
                        this.bridge.send(UiRequest::UpdateAdminTask {
                            task_id,
                            req: UpdateTaskRequest {
                                enabled: Some(enabled),
                                interval_secs: interval,
                                ..Default::default()
                            },
                        });
                        this.nav.data.modal = None;
                        this.bridge.set_toast("Task updated");
                        this.load_route_data(cx);
                    },
                )),
            )
    }

    pub(crate) fn modal_backup_restore(
        &self,
        file_name: &str,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let fname = file_name.to_owned();
        let fname2 = file_name.to_owned();
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header(&format!("Restore Backup: {file_name}"), t, cx))
            .child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("Run a dry-run validation first, then confirm to overwrite accounts, libraries, ACLs, and settings."),
            );
        if let Some(ref prev) = self.nav.data.admin_restore_preview {
            col = col.child(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(t.surface_container_low)
                    .text_xs()
                    .text_color(t.on_surface)
                    .child(SharedString::from(format!(
                        "{} (validated={}, accounts={}, libraries={}, grants={}, settings={})",
                        prev.message,
                        prev.validated,
                        prev.accounts,
                        prev.libraries,
                        prev.access_grants,
                        prev.settings
                    ))),
            );
        }
        col.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .child(
                    tonal_btn("bk-dry", "Dry-Run Validate", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.restore_backup_rpc(fname.clone(), false, cx);
                        },
                    )),
                )
                .child(
                    destructive_btn("bk-apply", "Confirm Restore", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.restore_backup_rpc(fname2.clone(), true, cx);
                            this.nav.data.modal = None;
                        },
                    )),
                ),
        )
    }
}
