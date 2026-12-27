//! Read Space native GPUI views (1:1 with `web/js/spaces/read/`).
//!
//! Renders Read Home shelves, Libraries, Library Browse (`Works` / `Series`
//! tabs + `Unread` + sort chips), Work Detail (cover-derived HCT palette,
//! `[ 📖 Read/Resume | ▾ ]` + `[ ♡ Like | ▾ ]` split buttons, chapters list),
//! Series Detail, Collections, Likes, History, and AO3 Hub (live search + import).

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::{ReadWorkCard, ReadWorkDetail, ReaderKind};

use crate::protocol::UiRequest;
use crate::ui::bridge::BridgeState;
use crate::ui::components::{
    cover_box, empty_state, error_state, filled_btn, filter_chip, library_tile, loading_state,
    media_card, outlined_btn, pill_badge, section_header, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;

impl ShellView {
    pub(crate) fn render_read_home(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(20.0));
        let Some(ref home) = st.snapshot.read_home else {
            return col.child(empty_state(
                "Read library not loaded",
                "Connect to your Vundabar server in Account / Sign in or press R to refresh.",
                t,
            ));
        };

        let mut has_any = false;
        if !home.continue_reading.is_empty() {
            has_any = true;
            col = col.child(section_header("Continue Reading", None, t));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for work in &home.continue_reading {
                row = row.child(self.read_card_el("cr", work, t, cx));
            }
            col = col.child(row);
        }

        if !home.libraries.is_empty() {
            has_any = true;
            col = col.child(section_header("Libraries", None, t));
            let mut row = div().flex().flex_wrap().gap(px(10.0));
            for lib in &home.libraries {
                let id = lib.id;
                let name = lib.name.clone();
                let meta = format!(
                    "{} · {} works",
                    lib.kind.as_str(),
                    lib.entry_count.unwrap_or(0)
                );
                let cover = self.bridge.cover_path(lib.cover_url.as_deref());
                row = row.child(
                    library_tile(format!("rlib-{id}"), &lib.name, &meta, cover, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.navigate(
                                Route::ReadLibrary {
                                    id,
                                    name: name.clone(),
                                },
                                cx,
                            );
                        }),
                    ),
                );
            }
            col = col.child(row);
        }

        if !home.recently_added.is_empty() {
            has_any = true;
            col = col.child(section_header("Recently Added", None, t));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for work in home.recently_added.iter().take(18) {
                row = row.child(self.read_card_el("rra", work, t, cx));
            }
            col = col.child(row);
        }

        if !has_any {
            col = col.child(empty_state(
                "Your Read library is empty",
                "Add a Manga, Novels, or Books library in Admin, or browse AO3 Hub to import works.",
                t,
            ));
        }

        for shelf in &home.library_shelves {
            if shelf.works.is_empty() {
                continue;
            }
            let lib_id = shelf.library.id;
            let lib_name = shelf.library.name.clone();
            let see_all = outlined_btn(format!("see-rlib-{lib_id}"), "See all", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(
                        Route::ReadLibrary {
                            id: lib_id,
                            name: lib_name.clone(),
                        },
                        cx,
                    );
                }))
                .into_any_element();
            col = col.child(section_header(
                SharedString::from(shelf.library.name.clone()),
                Some(see_all),
                t,
            ));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for work in shelf.works.iter().take(12) {
                row = row.child(self.read_card_el(&format!("rsh-{lib_id}"), work, t, cx));
            }
            col = col.child(row);
        }

        col
    }

    pub(crate) fn render_read_libraries(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header("Read Libraries", None, t));
        let libs = st
            .snapshot
            .read_home
            .as_ref()
            .map(|h| h.libraries.as_slice())
            .unwrap_or(&[]);
        if libs.is_empty() {
            return col.child(empty_state(
                "No Read libraries",
                "Add Manga, Novels, or Books libraries in Admin.",
                t,
            ));
        }
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for lib in libs {
            let id = lib.id;
            let name = lib.name.clone();
            let meta = format!(
                "{} · {} works",
                lib.kind.as_str(),
                lib.entry_count.unwrap_or(0)
            );
            let cover = self.bridge.cover_path(lib.cover_url.as_deref());
            grid = grid.child(
                library_tile(format!("rlibs-{id}"), &lib.name, &meta, cover, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.navigate(
                            Route::ReadLibrary {
                                id,
                                name: name.clone(),
                            },
                            cx,
                        );
                    }),
                ),
            );
        }
        col.child(grid)
    }

    pub(crate) fn render_read_library_browse(
        &self,
        lib_id: i64,
        lib_name: &str,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0));
        col = col.child(section_header(SharedString::from(lib_name.to_owned()), None, t));

        let mut toolbar = div().flex().flex_wrap().items_center().gap(px(8.0));
        toolbar = toolbar
            .child(
                filter_chip("rlib-tab-works", "Works", !d.read_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.read_lib_tab_series = false;
                        this.load_read_library(lib_id, cx);
                    }),
                ),
            )
            .child(
                filter_chip("rlib-tab-series", "Series", d.read_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.read_lib_tab_series = true;
                        this.load_read_library(lib_id, cx);
                    }),
                ),
            );

        if !d.read_lib_tab_series {
            toolbar = toolbar.child(
                filter_chip("rlib-unread", "Unread", d.read_lib_unread, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.read_lib_unread = !this.nav.data.read_lib_unread;
                        this.load_read_library(lib_id, cx);
                    },
                )),
            );
            for (sort_key, label) in [
                ("title", "Title"),
                ("year", "Year"),
                ("added", "Added"),
                ("author", "Author"),
            ] {
                let active = d.read_lib_sort == sort_key;
                toolbar = toolbar.child(
                    filter_chip(format!("rlib-sort-{sort_key}"), label, active, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.nav.data.read_lib_sort = sort_key.to_owned();
                            this.load_read_library(lib_id, cx);
                        }),
                    ),
                );
            }
        }
        col = col.child(toolbar);

        if d.loading {
            return col.child(loading_state("Loading library…", t));
        }
        if let Some(ref err) = d.error {
            return col.child(error_state("Failed to load library", err, t));
        }

        if d.read_lib_tab_series {
            if let Some(ref sp) = d.read_series_page {
                if sp.series.is_empty() {
                    return col.child(empty_state(
                        "No series in this library",
                        "Switch to Works to view individual entries.",
                        t,
                    ));
                }
                let mut grid = div().flex().flex_wrap().gap(px(12.0));
                for s in &sp.series {
                    let sid = s.id;
                    let sub = format!("{} works", s.work_count);
                    let cover = self.bridge.cover_path(s.cover_url.as_deref());
                    grid = grid.child(
                        media_card(
                            format!("rs-{sid}"),
                            &s.title,
                            &sub,
                            Some("Series"),
                            None,
                            cover,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate(Route::ReadSeries { id: sid }, cx);
                        })),
                    );
                }
                col = col.child(grid);
            }
        } else if let Some(ref page) = d.read_works_page {
            if page.works.is_empty() {
                return col.child(empty_state("No works matched", "Try clearing filters.", t));
            }
            let mut grid = div().flex().flex_wrap().gap(px(12.0));
            for w in &page.works {
                grid = grid.child(self.read_card_el("rl", w, t, cx));
            }
            col = col.child(grid);
        }

        col
    }

    pub(crate) fn render_read_work_detail(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading work…", t));
        }
        if let Some(ref err) = d.error {
            return div().child(error_state("Could not load work", err, t));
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

        let mut action_row = div().flex().flex_wrap().items_center().gap(px(10.0));
        action_row = action_row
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
                        outlined_btn(
                            "read-like-btn",
                            if liked { "♥  Liked" } else { "♡  Like" },
                            t,
                        )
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
            );

        let mut dropdown_area = div().flex().flex_wrap().gap(px(8.0));
        if self.nav.data.primary_menu_open {
            dropdown_area = dropdown_area
                .child(
                    tonal_btn("read-mark-done", "Mark as Read", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.nav.data.primary_menu_open = false;
                            this.bridge.send(UiRequest::UpdateReadProgress {
                                work_id,
                                chapter_idx: None,
                                page: None,
                                pct: Some(100.0),
                                completed: Some(true),
                            });
                            this.bridge.set_toast("Marked as read");
                            this.load_route_data(cx);
                        },
                    )),
                )
                .child(
                    tonal_btn("read-reset", "Reset Progress", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.nav.data.primary_menu_open = false;
                            this.bridge.send(UiRequest::UpdateReadProgress {
                                work_id,
                                chapter_idx: Some(0),
                                page: Some(0),
                                pct: Some(0.0),
                                completed: Some(false),
                            });
                            this.bridge.set_toast("Reading progress cleared");
                            this.load_route_data(cx);
                        },
                    )),
                );
        }

        let mut hero_info = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(10.0))
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.on_surface)
                    .child(SharedString::from(work.title.clone())),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(meta_parts.join(" · "))),
            )
            .child(action_row);

        if self.nav.data.primary_menu_open {
            hero_info = hero_info.child(dropdown_area);
        }
        if !work.tags.is_empty() {
            let mut tags = div().flex().flex_wrap().gap(px(6.0));
            for tag in work.tags.iter().take(12) {
                tags = tags.child(pill_badge(
                    SharedString::from(format!("#{tag}")),
                    t.tertiary_container,
                    t.on_tertiary_container,
                ));
            }
            hero_info = hero_info.child(tags);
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

        let mut page = div().flex().flex_col().gap(px(20.0)).child(
            div()
                .flex()
                .gap(px(20.0))
                .p(px(20.0))
                .rounded(px(20.0))
                .bg(t.surface_container)
                .border_1()
                .border_color(t.outline_variant)
                .child(cover_box(cover, &work.title, 180.0, 270.0, 14.0, t))
                .child(hero_info),
        );

        if !is_fixed && !detail.chapters.is_empty() {
            page = page.child(section_header("Chapters", None, t));
            let mut list = div().flex().flex_col().gap(px(6.0));
            for ch in &detail.chapters {
                let cidx = ch.index;
                let title = if ch.title.is_empty() {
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
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child(SharedString::from(format!("{} words", ch.word_count))),
                        ),
                );
            }
            page = page.child(list);
        }

        page
    }

    pub(crate) fn render_read_series_detail(
        &self,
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
        let cover = self.bridge.cover_path(s.cover_url.as_deref());
        let mut page = div().flex().flex_col().gap(px(16.0)).child(
            div()
                .flex()
                .gap(px(20.0))
                .p(px(20.0))
                .rounded(px(20.0))
                .bg(t.surface_container)
                .border_1()
                .border_color(t.outline_variant)
                .child(cover_box(cover, &s.title, 160.0, 240.0, 14.0, t))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(8.0))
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
                        ),
                ),
        );
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for w in &detail.works {
            grid = grid.child(self.read_card_el("rser", w, t, cx));
        }
        page = page.child(grid);
        page
    }

    pub(crate) fn render_read_list(
        &self,
        title: &'static str,
        works: Option<&[ReadWorkCard]>,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header(title, None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading…", t));
        }
        let Some(slice) = works else {
            return col.child(empty_state("Nothing here yet", "Works will appear here as you read and like them.", t));
        };
        if slice.is_empty() {
            return col.child(empty_state("Nothing here yet", "Works will appear here as you read and like them.", t));
        }
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for w in slice {
            grid = grid.child(self.read_card_el(title, w, t, cx));
        }
        col.child(grid)
    }

    pub(crate) fn render_read_collections(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(14.0));
        col = col.child(section_header("Read Collections", None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading collections…", t));
        }
        if self.nav.data.read_collections.is_empty() {
            return col.child(empty_state(
                "No collections yet",
                "Create collections to organize manga, novels, and books.",
                t,
            ));
        }
        let mut list = div().flex().flex_col().gap(px(8.0));
        for c in &self.nav.data.read_collections {
            let cid = c.id;
            list = list.child(
                div()
                    .id(SharedString::from(format!("rcol-{cid}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .p(px(14.0))
                    .rounded(px(14.0))
                    .bg(t.surface_container_low)
                    .border_1()
                    .border_color(t.outline_variant)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.surface_container))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(Route::ReadCollection { id: cid }, cx);
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.on_surface)
                            .child(SharedString::from(c.name.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child(SharedString::from(format!("{} works ›", c.entry_count))),
                    ),
            );
        }
        col.child(list)
    }

    fn read_card_el(
        &self,
        prefix: &str,
        work: &ReadWorkCard,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = work.id;
        let sub = work
            .author
            .clone()
            .unwrap_or_else(|| work.kind.as_str().to_owned());
        let pct = (work.progress_pct > 0.0).then_some(work.progress_pct as f32);
        let cover = self.bridge.cover_path(work.cover_url.as_deref());
        media_card(
            format!("{prefix}-rw-{id}"),
            &work.title,
            &sub,
            Some(work.kind.as_str()),
            pct,
            cover,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(Route::ReadWork { id }, cx);
        }))
    }

    fn toggle_read_like(&mut self, work_id: i64, liked: bool, cx: &mut Context<Self>) {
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
                    view.bridge.set_toast(if liked { "Added to Likes" } else { "Removed from Likes" });
                }
                cx.notify();
            });
        })
        .detach();
    }
}
