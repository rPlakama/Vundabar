//! AO3 Hub view (session status card, rich filters, autocomplete, known tags,
//! pagination, 503 disabled notice, work detail link, and import actions).

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use vundabar_types::AccountRole;

use crate::protocol::UiRequest;
use crate::ui::bridge::BridgeState;
use crate::ui::components::{
    empty_state, error_state_with_action, filled_btn, filter_chip, loading_state, outlined_btn,
    pill_badge, section_header, tonal_btn,
};
use crate::ui::route::{AdminTab, Route};
use crate::ui::shell::ShellView;
use crate::ui::state::ModalState;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{section_card, warning_banner};

impl ShellView {
    pub(crate) fn render_ao3_hub(
        &self,
        st: &BridgeState,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_read_extended_tabs(st, 1, t, cx))
            .child(section_header("AO3 Hub", None, t));

        // 503 Disabled notice
        if let Some(ref notice) = d.ao3_disabled_notice {
            let admin_act = (st.snapshot.role == Some(AccountRole::Admin)).then(|| {
                outlined_btn("ao3-go-adm", "Open Admin Settings", t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(
                            Route::Admin {
                                tab: AdminTab::Settings,
                            },
                            cx,
                        );
                    }))
                    .into_any_element()
            });
            col = col.child(warning_banner(
                "AO3 integration unavailable",
                notice,
                admin_act,
                t,
            ));
        }

        // Session status card
        let sess_label = match d.ao3_session {
            Some(ref s) if s.authenticated => format!(
                "Connected ({}){}",
                s.username.as_deref().unwrap_or("AO3 user"),
                if s.state.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", s.state)
                }
            ),
            Some(ref s) if s.has_session => format!("Session stored · {}", s.state),
            _ => "Signed out (guest browse only)".to_owned(),
        };
        col = col.child(
            section_card(Some("AO3 Session"), Some(&sess_label), t).child(
                div().flex().flex_wrap().gap(px(8.0)).child(
                    tonal_btn("ao3-sess-btn", "Manage Session", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.form_multi.clear();
                            this.form_a.clear();
                            this.form_pass.clear();
                            this.nav.data.modal = Some(ModalState::Ao3Session { tab: 0 });
                            cx.notify();
                        },
                    )),
                ),
            ),
        );

        // Search + Filters
        let mut rating_row = div().flex().flex_wrap().gap(px(6.0));
        for (val, label) in [
            ("", "All Ratings"),
            ("general", "G"),
            ("teen", "T"),
            ("mature", "M"),
            ("explicit", "E"),
        ] {
            let active = d.ao3_rating_filter == val;
            let owned = val.to_owned();
            rating_row = rating_row.child(
                filter_chip(format!("ao3-rat-{label}"), label, active, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.ao3_rating_filter = owned.clone();
                        cx.notify();
                    },
                )),
            );
        }
        let mut sort_row = div().flex().flex_wrap().gap(px(6.0));
        for (val, label) in [
            ("", "Relevance"),
            ("kudos", "Kudos"),
            ("updated", "Updated"),
            ("words", "Words"),
        ] {
            let active = d.ao3_sort_filter == val;
            let owned = val.to_owned();
            sort_row = sort_row.child(
                filter_chip(format!("ao3-srt-{label}"), label, active, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.ao3_sort_filter = owned.clone();
                        cx.notify();
                    },
                )),
            );
        }

        col =
            col.child(
                section_card(Some("Search & Filters"), None, t)
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.ao3_input.render_box(
                                "ao3-query-input",
                                true,
                                window,
                                t,
                                |this, ev, _, cx| {
                                    if this.ao3_input.handle_key_down(ev, cx) {
                                        this.run_ao3_search(1, cx);
                                    }
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(filled_btn("ao3-search-btn", "Search", t).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.run_ao3_search(1, cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.ao3_fandom.render_box(
                                "ao3-fandom-input",
                                false,
                                window,
                                t,
                                |this, ev, _, cx| {
                                    if this.ao3_fandom.handle_key_down(ev, cx) {
                                        this.run_ao3_search(1, cx);
                                    }
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(self.ao3_tag.render_box(
                                "ao3-tag-input",
                                false,
                                window,
                                t,
                                |this, ev, _, cx| {
                                    if this.ao3_tag.handle_key_down(ev, cx) {
                                        this.run_ao3_search(1, cx);
                                    }
                                    cx.notify();
                                },
                                cx,
                            )),
                    )
                    .child(rating_row)
                    .child(sort_row),
            );

        // Known Tags strip
        if let Some(ref kt) = d.ao3_known_tags
            && !kt.tags.is_empty()
        {
            let mut trow = div().flex().flex_wrap().gap(px(6.0));
            for tg in kt.tags.iter().take(16) {
                let name = tg.name.clone();
                trow = trow.child(
                    filter_chip(format!("ao3-kt-{name}"), name.clone(), false, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.navigate(Route::ReadAo3Tag { tag: name.clone() }, cx);
                        }),
                    ),
                );
            }
            col = col.child(section_card(Some("Known Tags"), None, t).child(trow));
        }

        if d.loading {
            return col.child(loading_state("Searching AO3…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("ao3-retry", "Retry", t)
                .on_click(cx.listener(|this, _, _, cx| this.run_ao3_search(1, cx)))
                .into_any_element();
            return col.child(error_state_with_action(
                "AO3 search failed",
                err,
                Some(retry),
                t,
            ));
        }

        let Some(ref resp) = d.ao3_results else {
            return col.child(empty_state(
                "Search Archive of Our Own",
                "Enter a fandom, title, or tag above, or click a known tag to browse.",
                t,
            ));
        };

        if let Some(ref warn) = resp.warning {
            col = col.child(warning_banner(
                if resp.source == "cache" {
                    "Serving cached AO3 results"
                } else {
                    "Notice"
                },
                warn,
                None,
                t,
            ));
        }

        let mut list = div().flex().flex_col().gap(px(10.0));
        for w in &resp.results {
            list = list.child(self.ao3_work_card(w, t, cx));
        }
        col = col.child(list);

        // Pagination
        let cur_page = resp.page.max(1);
        col = col.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(
                    outlined_btn("ao3-prev-p", "‹ Prev", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if cur_page > 1 {
                                this.run_ao3_search(cur_page - 1, cx);
                            }
                        },
                    )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.on_surface_variant)
                        .child(SharedString::from(format!("Page {cur_page}"))),
                )
                .child(
                    outlined_btn("ao3-next-p", "Next ›", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.run_ao3_search(cur_page + 1, cx);
                        },
                    )),
                ),
        );
        col
    }

    pub(crate) fn ao3_work_card(
        &self,
        w: &vundabar_types::Ao3WorkCard,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ao3_id = w.ao3_id.clone();
        let ao3_id_open = ao3_id.clone();
        let ao3_num = w.ao3_id.parse::<i64>().unwrap_or(0);
        let local_id = w.local_work_id;
        let mut tags = div().flex().flex_wrap().gap(px(4.0));
        for tg in w.tags.iter().take(6) {
            let tg_name = tg.clone();
            tags = tags.child(
                filter_chip(
                    format!("ao3c-{ao3_id}-t-{tg_name}"),
                    tg_name.clone(),
                    false,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(
                        Route::ReadAo3Tag {
                            tag: tg_name.clone(),
                        },
                        cx,
                    );
                })),
            );
        }

        let action = if let Some(lid) = local_id {
            filled_btn(format!("ao3-open-{ao3_id}"), "Read locally", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(Route::ReadWork { id: lid }, cx);
                }))
                .into_any_element()
        } else {
            tonal_btn(format!("ao3-imp-{ao3_id}"), "Import", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if ao3_num > 0 {
                        this.import_ao3_work(ao3_num, None, cx);
                    }
                }))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(14.0))
            .rounded(px(14.0))
            .bg(t.surface_container_low)
            .border_1()
            .border_color(t.outline_variant)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("ao3-d-{ao3_id}")))
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(
                                    Route::ReadAo3Work {
                                        ao3_id: ao3_id_open.clone(),
                                    },
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.on_surface)
                                            .child(SharedString::from(w.title.clone())),
                                    )
                                    .child(pill_badge(
                                        SharedString::from(
                                            w.rating.as_deref().unwrap_or("NR").to_owned(),
                                        ),
                                        t.secondary_container,
                                        t.on_secondary_container,
                                    )),
                            )
                            .child(div().text_xs().text_color(t.on_surface_variant).child(
                                SharedString::from(format!(
                                    "{} · {} words · {} ch · {} kudos",
                                    w.authors.join(", "),
                                    w.words,
                                    w.chapters,
                                    w.kudos
                                )),
                            )),
                    )
                    .child(action),
            )
            .child(tags)
    }

    pub(crate) fn import_ao3_work(
        &mut self,
        ao3_work_id: i64,
        target_language: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.bridge.set_toast("Importing AO3 work…");
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<vundabar_types::Ao3ImportResponse>(UiRequest::Ao3Import {
                    ao3_work_id,
                    target_language,
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(imp) => {
                        view.bridge.set_toast("Imported into Read library");
                        view.navigate(
                            Route::ReadWork {
                                id: imp.local_work_id,
                            },
                            cx,
                        );
                    }
                    Err(e) => view.bridge.set_toast(format!("Import failed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
