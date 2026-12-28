//! Read Work Detail & Read Series Detail native GPUI views.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::{MediaSpace, ReadWorkDetail, ReaderKind};

use crate::protocol::UiRequest;
use crate::ui::components::{
    empty_state, error_state_with_action, filled_btn, loading_state, outlined_btn, section_header,
    tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::state::{ConfirmAction, ModalState};
use crate::ui::theme::DesktopTheme;
use crate::ui::views_detail_shared::{clickable_tag_row, detail_hero_card};
use crate::ui::widgets::{checkbox_row, progress_bar, section_card};

impl ShellView {
    pub(crate) fn render_read_work_detail(
        &self,
        work_id: i64,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading work…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("rw-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| this.load_read_work(work_id, cx)))
                .into_any_element();
            return div().child(error_state_with_action(
                "Could not load work",
                err,
                Some(retry),
                t,
            ));
        }
        let Some(ref detail) = d.read_work else {
            return div().child(empty_state("Work not found", "Return to Read home.", t));
        };
        self.render_read_work_body(detail, t, cx)
    }

    fn render_read_work_body(
        &self,
        detail: &ReadWorkDetail,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let work = &detail.work;
        let work_id = work.id;
        let title = work.title.clone();
        let title_col = title.clone();
        let title_tr = title.clone();
        let title_id = title.clone();
        let cover = self.bridge.cover_path(work.cover_url.as_deref());
        let is_fixed = work.reader_kind == ReaderKind::FixedPage;
        let liked = work.liked;
        let resume_chapter = work.progress.as_ref().map(|p| p.chapter_idx).unwrap_or(0);
        let resume_page = work.progress.as_ref().map(|p| p.page_idx).unwrap_or(0);
        let cta_label = if work.progress_pct >= 99.0 {
            "Read again"
        } else if work.progress_pct > 0.0 {
            "Resume"
        } else {
            "Start reading"
        };

        let mut meta_parts = Vec::new();
        if let Some(ref a) = work.author {
            meta_parts.push(a.clone());
        }
        if let Some(y) = work.year {
            meta_parts.push(y.to_string());
        }
        meta_parts.push(work.format.as_str().to_uppercase());
        if is_fixed {
            meta_parts.push(format!("{} pages", work.page_count));
        } else {
            meta_parts.push(format!("{} chapters", detail.chapters.len()));
        }

        let action_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        filled_btn("read-open-btn", format!("📖  {cta_label}"), t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if is_fixed {
                                    this.navigate(
                                        Route::ReaderManga {
                                            work_id,
                                            page_idx: resume_page,
                                        },
                                        cx,
                                    );
                                } else {
                                    this.navigate(
                                        Route::ReaderNovel {
                                            work_id,
                                            chapter_idx: resume_chapter,
                                        },
                                        cx,
                                    );
                                }
                            }),
                        ),
                    )
                    .child(
                        tonal_btn("read-open-menu-btn", "▾", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.nav.data.primary_menu_open = !this.nav.data.primary_menu_open;
                                this.nav.data.like_menu_open = false;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        outlined_btn("read-like-btn", if liked { "♥ Liked" } else { "♡ Like" }, t)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_read_like(work_id, !liked, cx);
                            })),
                    )
                    .child(
                        outlined_btn("read-like-menu-btn", "▾", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.nav.data.like_menu_open = !this.nav.data.like_menu_open;
                                this.nav.data.primary_menu_open = false;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                outlined_btn("read-add-col", "+ Collection", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.modal = Some(ModalState::AddToCollection {
                            space: MediaSpace::Read,
                            entry_id: work_id,
                            title: title_col.clone(),
                        });
                        cx.notify();
                    },
                )),
            )
            .child(
                outlined_btn("read-identify", "Identify", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.form_a.set_value(title_id.clone());
                        this.nav.data.identify_read_results.clear();
                        this.nav.data.identify_error = None;
                        this.nav.data.modal = Some(ModalState::Identify {
                            space: MediaSpace::Read,
                            is_series: false,
                            target_id: work_id,
                            initial_query: title_id.clone(),
                        });
                        cx.notify();
                    },
                )),
            );

        let mut hero_info = div();
        if let Some(ref ser) = detail.series {
            let sid = ser.id;
            hero_info = hero_info.child(
                div()
                    .id("rw-series-link")
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.primary)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(Route::ReadSeries { id: sid }, cx);
                    }))
                    .child(SharedString::from(format!("← {}", ser.title))),
            );
        }
        hero_info = hero_info
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.on_surface)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(meta_parts.join(" · "))),
            )
            .child(action_row);

        if self.nav.data.primary_menu_open {
            let mut menu = div()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    tonal_btn("read-mark-done", "Mark as Read", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.nav.data.primary_menu_open = false;
                            this.bridge.send(UiRequest::UpdateReadProgress {
                                work_id,
                                chapter_idx: None,
                                block_idx: None,
                                char_offset: None,
                                page: None,
                                pct: Some(1.0),
                            });
                            this.bridge.set_toast("Marked as read");
                            this.load_read_work(work_id, cx);
                        },
                    )),
                )
                .child(
                    tonal_btn("read-reset", "Reset Progress", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.nav.data.primary_menu_open = false;
                            this.nav.data.modal = Some(ModalState::Confirm {
                                title: "Reset reading progress?".to_owned(),
                                body: "Clears your saved chapter/page position for this work."
                                    .to_owned(),
                                confirm_label: "Reset".to_owned(),
                                action: ConfirmAction::ResetReadProgress { work_id },
                            });
                            cx.notify();
                        },
                    )),
                );
            if !is_fixed {
                menu = menu.child(tonal_btn("read-queue-tr", "Queue Translation", t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.primary_menu_open = false;
                        this.form_a.set_value("en");
                        this.nav.data.modal = Some(ModalState::QueueTranslation {
                            work_id,
                            work_title: title_tr.clone(),
                        });
                        cx.notify();
                    }),
                ));
            }
            hero_info = hero_info.child(menu);
        }

        // Functional Like dropdown menu (fixes previous empty stub)
        if self.nav.data.like_menu_open {
            let title_lm = work.title.clone();
            hero_info = hero_info.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        tonal_btn(
                            "rlm-toggle",
                            if liked {
                                "Remove from Likes"
                            } else {
                                "Add to Likes"
                            },
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.data.like_menu_open = false;
                            this.toggle_read_like(work_id, !liked, cx);
                        })),
                    )
                    .child(
                        tonal_btn("rlm-col", "Add to Collection…", t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.nav.data.like_menu_open = false;
                                this.nav.data.modal = Some(ModalState::AddToCollection {
                                    space: MediaSpace::Read,
                                    entry_id: work_id,
                                    title: title_lm.clone(),
                                });
                                cx.notify();
                            },
                        )),
                    ),
            );
        }

        if work.progress_pct > 0.0 {
            hero_info = hero_info.child(progress_bar(work.progress_pct as f32, 4.0, t));
        }

        if !work.tags.is_empty() {
            hero_info = hero_info.child(clickable_tag_row(
                "rtag",
                &work.tags,
                true,
                ShellView::navigate,
                t,
                cx,
            ));
        }
        if let Some(ref desc) = work.overview {
            hero_info = hero_info.child(
                div()
                    .text_sm()
                    .text_color(t.on_surface)
                    .max_w(px(720.0))
                    .child(SharedString::from(desc.clone())),
            );
        }

        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .child(detail_hero_card(cover, &work.title, hero_info, t));

        // Neighbors (Prev / Next volume/work)
        if detail.neighbors.prev_work.is_some() || detail.neighbors.next_work.is_some() {
            let mut nrow = div().flex().flex_wrap().gap(px(10.0));
            if let Some(ref prev) = detail.neighbors.prev_work {
                let pid = prev.id;
                nrow = nrow.child(
                    outlined_btn("rw-prev-nb", format!("‹ Prev: {}", prev.title), t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.navigate(Route::ReadWork { id: pid }, cx);
                        }),
                    ),
                );
            }
            if let Some(ref next) = detail.neighbors.next_work {
                let nid = next.id;
                nrow = nrow.child(
                    tonal_btn("rw-next-nb", format!("Next: {} ›", next.title), t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.navigate(Route::ReadWork { id: nid }, cx);
                        }),
                    ),
                );
            }
            page = page.child(nrow);
        }

        // Bookmarks & Annotations summary
        if !detail.bookmarks.is_empty() || !detail.annotations.is_empty() {
            let mut card = section_card(Some("Bookmarks & Annotations"), None, t);
            for bm in &detail.bookmarks {
                let bid = bm.id;
                let cidx = bm.chapter_idx;
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("wbm-{bid}")))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(t.primary)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(
                                        Route::ReaderNovel {
                                            work_id,
                                            chapter_idx: cidx,
                                        },
                                        cx,
                                    );
                                }))
                                .child(SharedString::from(format!(
                                    "Bookmark Ch.{} · {}",
                                    cidx + 1,
                                    bm.label
                                ))),
                        )
                        .child(outlined_btn(format!("wbmdel-{bid}"), "Delete", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.bridge
                                    .send(UiRequest::DeleteReadBookmark { bookmark_id: bid });
                                this.load_read_work(work_id, cx);
                            }),
                        )),
                );
            }
            for an in &detail.annotations {
                let aid = an.id;
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child(SharedString::from(format!("Note: {}", an.note))),
                        )
                        .child(outlined_btn(format!("wandel-{aid}"), "Delete", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.bridge
                                    .send(UiRequest::DeleteReadAnnotation { annotation_id: aid });
                                this.load_read_work(work_id, cx);
                            }),
                        )),
                );
            }
            page = page.child(card);
        }

        if !is_fixed && !detail.chapters.is_empty() {
            page = page.child(section_header("Chapters", None, t));
            let mut list = div().flex().flex_col().gap(px(6.0));
            for ch in &detail.chapters {
                let cidx = ch.index;
                let ch_title = if ch.title.is_empty() {
                    format!("Chapter {}", cidx + 1)
                } else {
                    ch.title.clone()
                };
                list = list.child(
                    div()
                        .id(SharedString::from(format!("rch-{cidx}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(10.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.surface_container))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate(
                                Route::ReaderNovel {
                                    work_id,
                                    chapter_idx: cidx,
                                },
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .text_sm()
                                .text_color(t.on_surface)
                                .child(SharedString::from(ch_title)),
                        )
                        .child(div().text_xs().text_color(t.on_surface_variant).child(
                            SharedString::from(format!(
                                "{} words{}",
                                ch.word_count,
                                if ch.has_translation {
                                    " · translated"
                                } else {
                                    ""
                                }
                            )),
                        )),
                );
            }
            page = page.child(list);
        }

        page
    }

    pub(crate) fn render_read_series_detail(
        &self,
        series_id: i64,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading series…", t));
        }
        let Some(ref detail) = d.read_series else {
            return div().child(empty_state("Series not found", "Return to Read home.", t));
        };
        let s = &detail.series;
        let title_id = s.title.clone();
        let cover = self.bridge.cover_path(s.cover_url.as_deref());

        let mut hero_info = div()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.on_surface)
                    .child(SharedString::from(s.title.clone())),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(format!("{} works", detail.works.len()))),
            )
            .child(progress_bar(s.progress_pct as f32, 4.0, t));

        let mut actions = div().flex().flex_wrap().gap(px(8.0));
        if let Some(ref rw) = detail.resume_work {
            let wid = rw.id;
            let is_fixed = rw.reader_kind == ReaderKind::FixedPage;
            let ch_idx = rw.progress.as_ref().map(|p| p.chapter_idx).unwrap_or(0);
            let pg_idx = rw.progress.as_ref().map(|p| p.page_idx).unwrap_or(0);
            actions = actions.child(
                filled_btn("rser-resume", format!("Resume: {}", rw.title), t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if is_fixed {
                            this.navigate(
                                Route::ReaderManga {
                                    work_id: wid,
                                    page_idx: pg_idx,
                                },
                                cx,
                            );
                        } else {
                            this.navigate(
                                Route::ReaderNovel {
                                    work_id: wid,
                                    chapter_idx: ch_idx,
                                },
                                cx,
                            );
                        }
                    }),
                ),
            );
        }
        actions = actions.child(
            outlined_btn("rser-ident", "Identify", t).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.form_a.set_value(title_id.clone());
                    this.nav.data.identify_read_results.clear();
                    this.nav.data.modal = Some(ModalState::Identify {
                        space: MediaSpace::Read,
                        is_series: true,
                        target_id: series_id,
                        initial_query: title_id.clone(),
                    });
                    cx.notify();
                },
            )),
        );
        hero_info = hero_info.child(actions);

        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(detail_hero_card(cover, &s.title, hero_info, t));

        // Multi-select bulk toolbar
        let selected_ids: Vec<i64> = d.read_series_selected.iter().copied().collect();
        let all_ids: Vec<i64> = detail.works.iter().map(|w| w.id).collect();
        let sel_read = selected_ids.clone();
        let sel_unread = selected_ids.clone();
        let mut bulk = div()
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                outlined_btn("rsel-all", "Select all", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.read_series_selected = all_ids.iter().copied().collect();
                        cx.notify();
                    },
                )),
            )
            .child(
                outlined_btn("rsel-clr", "Clear", t).on_click(cx.listener(|this, _, _, cx| {
                    this.nav.data.read_series_selected.clear();
                    cx.notify();
                })),
            );
        if !selected_ids.is_empty() {
            bulk = bulk
                .child(
                    tonal_btn("rsel-read", "Mark selected read", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.bridge.send(UiRequest::BulkUpdateReadProgress {
                                work_ids: sel_read.clone(),
                                mark_read: true,
                            });
                            this.nav.data.read_series_selected.clear();
                            this.bridge.set_toast("Marked selected read");
                            this.load_read_series(series_id, cx);
                        },
                    )),
                )
                .child(
                    outlined_btn("rsel-unread", "Mark selected unread", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.bridge.send(UiRequest::BulkUpdateReadProgress {
                                work_ids: sel_unread.clone(),
                                mark_read: false,
                            });
                            this.nav.data.read_series_selected.clear();
                            this.bridge.set_toast("Marked selected unread");
                            this.load_read_series(series_id, cx);
                        },
                    )),
                );
        }
        page = page.child(bulk);

        let mut rows = div().flex().flex_col().gap(px(6.0));
        for (idx, w) in detail.works.iter().enumerate() {
            let wid = w.id;
            let checked = d.read_series_selected.contains(&wid);
            let up_to: Vec<i64> = detail.works[..=idx].iter().map(|x| x.id).collect();
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(10.0))
                    .rounded(px(12.0))
                    .bg(t.surface_container_low)
                    .border_1()
                    .border_color(t.outline_variant)
                    .child(
                        checkbox_row(format!("rschk-{wid}"), "", checked, t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                if !this.nav.data.read_series_selected.insert(wid) {
                                    this.nav.data.read_series_selected.remove(&wid);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("rsopen-{wid}")))
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(Route::ReadWork { id: wid }, cx);
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(w.title.clone())),
                            )
                            .child(progress_bar(w.progress_pct as f32, 3.0, t)),
                    )
                    .child(
                        outlined_btn(format!("rsupto-{wid}"), "Read up to here", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.bridge.send(UiRequest::BulkUpdateReadProgress {
                                    work_ids: up_to.clone(),
                                    mark_read: true,
                                });
                                this.bridge.set_toast("Progress updated");
                                this.load_read_series(series_id, cx);
                            }),
                        ),
                    ),
            );
        }
        page.child(rows)
    }

    pub(crate) fn toggle_read_like(&mut self, work_id: i64, liked: bool, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call_raw(UiRequest::SetReadLike { work_id, liked })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(r) = res
                    && r.ok
                {
                    if let Some(ref mut detail) = view.nav.data.read_work
                        && detail.work.id == work_id
                    {
                        detail.work.liked = liked;
                    }
                    view.bridge.set_toast(if liked {
                        "Added to Likes"
                    } else {
                        "Removed from Likes"
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }
}
