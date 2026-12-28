//! Admin Dashboard shell + Tab 1 (`Overview`) & Tab 2 (`Libraries & Scans`).

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::{MediaSpace, MetadataMatchRequest};

use crate::protocol::UiRequest;
use crate::ui::components::{
    error_state_with_action, filled_btn, filter_chip, format_bytes, loading_state, outlined_btn,
    pill_badge, section_header, tonal_btn,
};
use crate::ui::route::{AdminTab, Route};
use crate::ui::shell::ShellView;
use crate::ui::state::{ConfirmAction, ModalState};
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{destructive_btn, section_card, stat_card};

impl ShellView {
    pub(crate) fn render_admin_view(
        &self,
        tab: AdminTab,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header("Admin Dashboard", None, t));

        let mut tabs = div().flex().flex_wrap().gap(px(8.0));
        for (tb, label) in AdminTab::ALL {
            tabs = tabs.child(
                filter_chip(format!("adm-tab-{label}"), label, tab == tb, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.navigate(Route::Admin { tab: tb }, cx);
                    },
                )),
            );
        }
        col = col.child(tabs);

        if d.loading {
            return col.child(loading_state("Loading admin data…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("adm-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| this.load_admin_tab(tab, cx)))
                .into_any_element();
            return col.child(error_state_with_action(
                "Admin request failed",
                err,
                Some(retry),
                t,
            ));
        }

        match tab {
            AdminTab::Overview => col.child(self.render_admin_overview(t, cx)),
            AdminTab::Libraries => col.child(self.render_admin_libraries(t, cx)),
            AdminTab::Users => col.child(self.render_admin_users(t, cx)),
            AdminTab::Tasks => col.child(self.render_admin_tasks(t, cx)),
            AdminTab::Activity => col.child(self.render_admin_activity(t, cx)),
            AdminTab::Settings => col.child(self.render_admin_settings(t, cx)),
        }
    }

    fn render_admin_overview(&self, t: DesktopTheme, cx: &mut Context<Self>) -> gpui::Div {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0));
        if let Some(ref ov) = d.admin_overview {
            let mut grid = div().flex().flex_wrap().gap(px(12.0));
            for (k, v) in [
                ("Server Version", format!("{} ({})", ov.version, ov.git_rev)),
                ("Watch Items", ov.watch_items.to_string()),
                ("Read Works", ov.read_works.to_string()),
                ("Accounts", ov.accounts.to_string()),
                ("Active Sessions", ov.active_sessions.to_string()),
                ("API Keys", ov.active_api_keys.to_string()),
                ("Data Size", format_bytes(ov.storage.data_dir_bytes)),
                ("Cache Size", format_bytes(ov.storage.cache_dir_bytes)),
                (
                    "Transcode Size",
                    format_bytes(ov.storage.transcode_dir_bytes),
                ),
            ] {
                grid = grid.child(stat_card(k, v, t));
            }
            col = col.child(grid);
        }
        col =
            col.child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(filled_btn("ov-scan-all", "Scan All Libraries", t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.bridge.send(UiRequest::TriggerScanAll);
                            this.bridge.set_toast("Scanning all libraries…");
                            cx.notify();
                        }),
                    ))
                    .child(outlined_btn("ov-cancel-scans", "Cancel Scans", t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.bridge.send(UiRequest::CancelScan { library_id: None });
                            this.bridge.set_toast("Scan cancel requested");
                            cx.notify();
                        }),
                    )),
            );
        if !d.admin_sessions.is_empty() {
            let mut card = section_card(Some("Active Sessions"), None, t);
            for s in d.admin_sessions.iter().take(12) {
                let sid = s.id;
                card =
                    card.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().text_color(t.on_surface).child(
                                SharedString::from(format!(
                                    "{} · {}",
                                    s.username,
                                    s.user_agent.as_deref().unwrap_or("client")
                                )),
                            ))
                            .child(
                                outlined_btn(format!("ovs-rev-{sid}"), "Revoke", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.nav.data.modal = Some(ModalState::Confirm {
                                            title: "Revoke user session?".to_owned(),
                                            body: "Session ends immediately.".to_owned(),
                                            confirm_label: "Revoke".to_owned(),
                                            action: ConfirmAction::RevokeAdminSession {
                                                session_id: sid,
                                            },
                                        });
                                        cx.notify();
                                    }),
                                ),
                            ),
                    );
            }
            col = col.child(card);
        }
        col
    }

    fn render_admin_libraries(&self, t: DesktopTheme, cx: &mut Context<Self>) -> gpui::Div {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0)).child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    filled_btn("alib-add", "+ Add Library", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.form_a.clear();
                            this.form_b.clear();
                            this.nav.data.admin_validation_msg = None;
                            this.nav.data.modal = Some(ModalState::AdminLibrary {
                                editing_id: None,
                                space: MediaSpace::Watch,
                                kind: "films".to_owned(),
                                auto_match: true,
                                trickplay: false,
                            });
                            cx.notify();
                        },
                    )),
                )
                .child(
                    tonal_btn("alib-scan-all", "Scan All", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.bridge.send(UiRequest::TriggerScanAll);
                            this.bridge.set_toast("All scans queued");
                            cx.notify();
                        },
                    )),
                )
                .child(
                    outlined_btn("alib-match", "Run Auto-Match Sweep", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.bridge.send(UiRequest::StartAdminMetadataMatch {
                                req: MetadataMatchRequest {
                                    limit: Some(25),
                                    ..Default::default()
                                },
                            });
                            this.bridge.set_toast("Auto-match job started");
                            cx.notify();
                        },
                    )),
                ),
        );

        for lib in &d.admin_libraries {
            let lid = lib.id;
            let lname = lib.name.clone();
            let lpath = lib.root_path.clone();
            let lspace = lib.space;
            let lkind = lib.kind.as_str().to_owned();
            col = col.child(
                section_card(None, None, t).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(SharedString::from(lib.name.clone())),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.on_surface_variant)
                                        .child(SharedString::from(format!(
                                            "{} · {} · {}",
                                            lib.space.as_str(),
                                            lib.kind.as_str(),
                                            lib.root_path
                                        ))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(tonal_btn(format!("scan-lib-{lid}"), "Scan", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge.send(UiRequest::TriggerLibraryScan {
                                            library_id: lid,
                                        });
                                        this.bridge.set_toast("Library scan queued");
                                        cx.notify();
                                    }),
                                ))
                                .child(outlined_btn(format!("edit-lib-{lid}"), "Edit", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.form_a.set_value(lname.clone());
                                        this.form_b.set_value(lpath.clone());
                                        this.nav.data.admin_validation_msg = None;
                                        this.nav.data.modal = Some(ModalState::AdminLibrary {
                                            editing_id: Some(lid),
                                            space: lspace,
                                            kind: lkind.clone(),
                                            auto_match: true,
                                            trickplay: false,
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    destructive_btn(format!("del-lib-{lid}"), "Delete", t).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.nav.data.modal = Some(ModalState::Confirm {
                                                title: format!("Delete library #{lid}?"),
                                                body: "Catalog metadata is removed; media files on disk are NEVER modified.".to_owned(),
                                                confirm_label: "Delete".to_owned(),
                                                action: ConfirmAction::DeleteAdminLibrary {
                                                    library_id: lid,
                                                },
                                            });
                                            cx.notify();
                                        }),
                                    ),
                                ),
                        ),
                ),
            );
        }

        // Metadata Queue
        if let Some(ref q) = d.admin_metadata_queue
            && !q.items.is_empty()
        {
            let mut qcard = section_card(Some("Metadata Approval Queue"), None, t);
            for item in &q.items {
                let qid = item.id;
                qcard = qcard.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(div().text_xs().child(SharedString::from(format!(
                            "{} ← {} ({})",
                            item.work_title, item.provider, item.status
                        ))))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(tonal_btn(format!("mq-ok-{qid}"), "Approve", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge
                                            .send(UiRequest::ApproveAdminMetadata { id: qid });
                                        this.load_admin_tab(AdminTab::Libraries, cx);
                                    }),
                                ))
                                .child(outlined_btn(format!("mq-rj-{qid}"), "Reject", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge
                                            .send(UiRequest::RejectAdminMetadata { id: qid });
                                        this.load_admin_tab(AdminTab::Libraries, cx);
                                    }),
                                )),
                        ),
                );
            }
            col = col.child(qcard);
        }

        if let Some(ref locks) = d.admin_metadata_locks
            && !locks.work_ids.is_empty()
        {
            col = col.child(
                section_card(Some("Do-Not-Match Locked Works"), None, t).child(pill_badge(
                    SharedString::from(format!("{} locked works", locks.work_ids.len())),
                    t.surface_container_high,
                    t.on_surface_variant,
                )),
            );
        }

        col
    }
}
