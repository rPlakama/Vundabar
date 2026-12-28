//! Admin Dashboard Tabs 3–5: `Users & ACLs`, `Scheduled Tasks`, and `Activity & Logs`.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::{AccountRole, UpdateUserRequest};

use crate::protocol::UiRequest;
use crate::ui::components::{filled_btn, filter_chip, outlined_btn, pill_badge, tonal_btn};
use crate::ui::route::AdminTab;
use crate::ui::shell::ShellView;
use crate::ui::state::{ConfirmAction, ModalState};
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{checkbox_row, destructive_btn, section_card};

impl ShellView {
    pub(crate) fn render_admin_users(&self, t: DesktopTheme, cx: &mut Context<Self>) -> gpui::Div {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0)).child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .child(filled_btn("ausr-add", "+ Create User", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.form_a.clear();
                        this.form_pass.clear();
                        this.nav.data.modal = Some(ModalState::AdminUser {
                            editing_id: None,
                            is_admin: false,
                            disabled: false,
                        });
                        cx.notify();
                    },
                )))
                .child(
                    destructive_btn("ak-kill-ext", "Revoke All External Keys", t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.nav.data.modal = Some(ModalState::Confirm {
                                title: "Emergency External Keys Kill-Switch".to_owned(),
                                body: "Immediately revokes EVERY API key marked allow_external across all accounts.".to_owned(),
                                confirm_label: "Revoke All External".to_owned(),
                                action: ConfirmAction::RevokeAllExternalKeys,
                            });
                            cx.notify();
                        }),
                    ),
                ),
        );

        for u in &d.admin_users {
            let uid = u.id;
            let uname = u.username.clone();
            let is_admin = u.role == AccountRole::Admin;
            let disabled = u.disabled;
            col = col.child(
                section_card(None, None, t).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(SharedString::from(u.username.clone())),
                                )
                                .child(pill_badge(
                                    SharedString::from(u.role.as_str()),
                                    t.secondary_container,
                                    t.on_secondary_container,
                                ))
                                .child(pill_badge(
                                    if u.disabled { "disabled" } else { "active" },
                                    if u.disabled {
                                        t.error_container
                                    } else {
                                        t.surface_container_high
                                    },
                                    if u.disabled {
                                        t.on_error_container
                                    } else {
                                        t.on_surface_variant
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(outlined_btn(format!("u-ed-{uid}"), "Edit", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.form_a.set_value(uname.clone());
                                        this.form_pass.clear();
                                        this.nav.data.modal = Some(ModalState::AdminUser {
                                            editing_id: Some(uid),
                                            is_admin,
                                            disabled,
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(destructive_btn(format!("u-del-{uid}"), "Delete", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.nav.data.modal = Some(ModalState::Confirm {
                                            title: format!("Delete user #{uid}?"),
                                            body: "All sessions and keys for this user will be removed.".to_owned(),
                                            confirm_label: "Delete".to_owned(),
                                            action: ConfirmAction::DeleteAdminUser { user_id: uid },
                                        });
                                        cx.notify();
                                    }),
                                )),
                        ),
                ),
            );
        }

        // Per-library ACL Matrix
        if let Some(ref matrix) = d.admin_access_matrix
            && !matrix.members.is_empty()
            && !matrix.libraries.is_empty()
        {
            let mut mcard = section_card(Some("Library ACL Matrix"), None, t);
            for member in &matrix.members {
                let uid = member.id;
                let mut lib_checks = div().flex().flex_wrap().gap(px(6.0));
                for lib in &matrix.libraries {
                    let lid = lib.id;
                    let has = member.library_ids.contains(&lid);
                    let mut next_ids = member.library_ids.clone();
                    if has {
                        next_ids.retain(|x| *x != lid);
                    } else {
                        next_ids.push(lid);
                    }
                    lib_checks = lib_checks.child(
                        checkbox_row(format!("acl-{uid}-{lid}"), lib.name.clone(), has, t)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.bridge.send(UiRequest::UpdateAdminUser {
                                    user_id: uid,
                                    req: UpdateUserRequest {
                                        library_ids: Some(next_ids.clone()),
                                        ..Default::default()
                                    },
                                });
                                this.load_admin_tab(AdminTab::Users, cx);
                            })),
                    );
                }
                mcard = mcard.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(SharedString::from(member.username.clone())),
                        )
                        .child(lib_checks),
                );
            }
            col = col.child(mcard);
        }

        // Admin API keys overview
        if !d.admin_api_keys.is_empty() {
            let mut kcard = section_card(Some("All API Keys"), None, t);
            for k in &d.admin_api_keys {
                let kid = k.id;
                kcard = kcard.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().child(SharedString::from(format!(
                            "{} · {} ({}…){}",
                            k.username,
                            k.name,
                            k.prefix,
                            if k.allow_external { " [EXTERNAL]" } else { "" }
                        ))))
                        .child(
                            destructive_btn(format!("adm-kr-{kid}"), "Revoke", t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.nav.data.modal = Some(ModalState::Confirm {
                                        title: "Revoke API key?".to_owned(),
                                        body: "Key stops working immediately.".to_owned(),
                                        confirm_label: "Revoke".to_owned(),
                                        action: ConfirmAction::RevokeAdminApiKey { key_id: kid },
                                    });
                                    cx.notify();
                                }),
                            ),
                        ),
                );
            }
            col = col.child(kcard);
        }

        col
    }

    pub(crate) fn render_admin_tasks(&self, t: DesktopTheme, cx: &mut Context<Self>) -> gpui::Div {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0));
        for task in &d.admin_tasks {
            let tid = task.id;
            let tname = task.name.clone();
            let enabled = task.enabled;
            let interval = task.interval_secs;
            col = col.child(
                section_card(None, None, t).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(SharedString::from(task.name.clone())),
                                )
                                .child(div().text_xs().text_color(t.on_surface_variant).child(
                                    SharedString::from(format!(
                                        "{} · {} · {}s · {}",
                                        task.kind,
                                        task.schedule_mode,
                                        task.interval_secs,
                                        task.last_status.as_deref().unwrap_or("idle")
                                    )),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(tonal_btn(format!("trun-{tid}"), "Run", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge.send(UiRequest::RunAdminTask { task_id: tid });
                                        this.bridge.set_toast("Task triggered");
                                        this.load_admin_tab(AdminTab::Tasks, cx);
                                    }),
                                ))
                                .child(outlined_btn(format!("tcan-{tid}"), "Cancel", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge
                                            .send(UiRequest::CancelAdminTask { task_id: tid });
                                        cx.notify();
                                    }),
                                ))
                                .child(outlined_btn(format!("ted-{tid}"), "Edit", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.form_a.set_value(interval.to_string());
                                        this.nav.data.modal = Some(ModalState::AdminTaskEdit {
                                            task_id: tid,
                                            name: tname.clone(),
                                            enabled,
                                        });
                                        cx.notify();
                                    }),
                                )),
                        ),
                ),
            );
        }

        if !d.admin_task_runs.is_empty() {
            let mut hcard = section_card(Some("Recent Run History"), None, t);
            for r in d.admin_task_runs.iter().take(20) {
                hcard = hcard.child(div().text_xs().text_color(t.on_surface_variant).child(
                    SharedString::from(format!(
                        "{} · {} · {}",
                        r.task_name,
                        r.status,
                        r.message.as_deref().unwrap_or("")
                    )),
                ));
            }
            col = col.child(hcard);
        }
        col
    }

    pub(crate) fn render_admin_activity(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let d = &self.nav.data;
        let mut filters = div().flex().flex_wrap().gap(px(6.0));
        for lvl in ["", "info", "warn", "error"] {
            let active = d.admin_activity_level.as_deref().unwrap_or("") == lvl;
            let val = (!lvl.is_empty()).then(|| lvl.to_owned());
            filters = filters.child(
                filter_chip(
                    format!("act-l-{lvl}"),
                    if lvl.is_empty() { "All" } else { lvl },
                    active,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav.data.admin_activity_level = val.clone();
                    this.load_admin_tab(AdminTab::Activity, cx);
                })),
            );
        }
        let mut col =
            div().flex().flex_col().gap(px(14.0)).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(filters)
                    .child(destructive_btn("act-prune", "Prune > 30 days", t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.nav.data.modal = Some(ModalState::Confirm {
                                title: "Prune old activity logs?".to_owned(),
                                body: "Deletes activity entries older than 30 days.".to_owned(),
                                confirm_label: "Prune".to_owned(),
                                action: ConfirmAction::PruneActivity { keep_days: 30 },
                            });
                            cx.notify();
                        }),
                    )),
            );

        if let Some(ref page) = d.admin_activity {
            for e in &page.entries {
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .p(px(10.0))
                        .rounded(px(10.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(pill_badge(
                                    SharedString::from(e.level.clone()),
                                    t.secondary_container,
                                    t.on_secondary_container,
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.on_surface)
                                        .child(SharedString::from(e.message.clone())),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child(SharedString::from(e.kind.clone())),
                        ),
                );
            }
        }
        col
    }
}
