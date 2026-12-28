//! Read Space catalog views: Home, Libraries, Library Browse (facets/order/cursor),
//! Likes, History, Collections, and Read Extended tab strip (`Local | AO3 | Translations`).

use gpui::{Context, SharedString, div, prelude::*, px};
use vundabar_types::{ReadWorkCard, ReaderKind};

use crate::ui::bridge::BridgeState;
use crate::ui::components::{
    empty_state, error_state_with_action, filter_chip, library_tile, loading_state, media_card,
    outlined_btn, section_header,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::load_more_btn;

impl ShellView {
    /// Contextual Read Extended navigation strip (`Local | AO3 | Translations`).
    pub(crate) fn render_read_extended_tabs(
        &self,
        st: &BridgeState,
        active: usize,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut bar = div().flex().gap(px(8.0)).child(
            filter_chip("rext-local", "Local Library", active == 0, t).on_click(cx.listener(
                |this, _, _, cx| {
                    this.navigate(Route::ReadHome, cx);
                },
            )),
        );
        if st.snapshot.ao3_available {
            bar = bar.child(filter_chip("rext-ao3", "AO3 Hub", active == 1, t).on_click(
                cx.listener(|this, _, _, cx| {
                    this.navigate(Route::ReadAo3, cx);
                }),
            ));
        }
        if st.snapshot.translations_available {
            bar = bar.child(
                filter_chip("rext-tr", "Translations", active == 2, t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.navigate(Route::ReadTranslations, cx);
                    },
                )),
            );
        }
        bar
    }

    pub(crate) fn render_read_home(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .child(self.render_read_extended_tabs(st, 0, t, cx));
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
        col = col.child(section_header(
            SharedString::from(lib_name.to_owned()),
            None,
            t,
        ));

        let mut toolbar = div().flex().flex_wrap().items_center().gap(px(8.0));
        toolbar = toolbar
            .child(
                filter_chip("rlib-tab-works", "Works", !d.read_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.read_lib_tab_series = false;
                        this.load_read_library(lib_id, false, cx);
                    }),
                ),
            )
            .child(
                filter_chip("rlib-tab-series", "Series", d.read_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.read_lib_tab_series = true;
                        this.load_read_library(lib_id, false, cx);
                    }),
                ),
            );

        if !d.read_lib_tab_series {
            toolbar = toolbar.child(
                filter_chip("rlib-unread", "Unread", d.read_lib_unread, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.read_lib_unread = !this.nav.data.read_lib_unread;
                        this.load_read_library(lib_id, false, cx);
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
                            this.load_read_library(lib_id, false, cx);
                        }),
                    ),
                );
            }
            let is_asc = d.read_lib_order == "asc";
            toolbar = toolbar.child(
                outlined_btn("rlib-order", if is_asc { "↑ Asc" } else { "↓ Desc" }, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.read_lib_order =
                            if is_asc { "desc" } else { "asc" }.to_owned();
                        this.load_read_library(lib_id, false, cx);
                    }),
                ),
            );
        }
        col = col.child(toolbar);

        // Read facets (kinds, tags)
        if !d.read_lib_tab_series
            && let Some(ref facets) = d.read_facets
            && (!facets.tags.is_empty() || !facets.kinds.is_empty())
        {
            let mut frow = div().flex().flex_wrap().gap(px(6.0));
            for k in facets.kinds.iter().take(6) {
                let val = k.clone();
                let sel = d.read_lib_kind.as_deref() == Some(k.as_str());
                frow = frow.child(
                    filter_chip(format!("rf-k-{k}"), k.clone(), sel, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.nav.data.read_lib_kind = (!sel).then(|| val.clone());
                            this.load_read_library(lib_id, false, cx);
                        },
                    )),
                );
            }
            for tg in facets.tags.iter().take(12) {
                let val = tg.clone();
                let sel = d.read_lib_tag.as_deref() == Some(tg.as_str());
                frow = frow.child(
                    filter_chip(format!("rf-t-{tg}"), format!("#{tg}"), sel, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.nav.data.read_lib_tag = (!sel).then(|| val.clone());
                            this.load_read_library(lib_id, false, cx);
                        }),
                    ),
                );
            }
            if d.read_lib_tag.is_some() || d.read_lib_kind.is_some() {
                frow = frow.child(outlined_btn("rf-clear", "Clear filters", t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.read_lib_tag = None;
                        this.nav.data.read_lib_kind = None;
                        this.load_read_library(lib_id, false, cx);
                    }),
                ));
            }
            col = col.child(frow);
        }

        if d.loading {
            return col.child(loading_state("Loading library…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("rlib-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.load_read_library(lib_id, false, cx);
                }))
                .into_any_element();
            return col.child(error_state_with_action(
                "Failed to load library",
                err,
                Some(retry),
                t,
            ));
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
                            (s.progress_pct > 0.0).then_some(s.progress_pct as f32),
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
            if page.next_cursor.is_some() {
                col = col.child(div().flex().justify_center().pt(px(8.0)).child(
                    load_more_btn("rlib-more", d.loading_more, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.load_read_library(lib_id, true, cx);
                        },
                    )),
                ));
            }
        }

        col
    }

    pub(crate) fn render_read_likes(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header("Read Likes", None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading…", t));
        }
        let Some(ref list) = self.nav.data.read_likes else {
            return col.child(empty_state(
                "No liked works",
                "Like manga, novels, or books to see them here.",
                t,
            ));
        };
        if list.works.is_empty() {
            return col.child(empty_state(
                "No liked works",
                "Like manga, novels, or books to see them here.",
                t,
            ));
        }
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for w in &list.works {
            let wid = w.id;
            grid = grid.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(self.read_card_el("rlike", w, t, cx))
                    .child(
                        outlined_btn(format!("runlike-{wid}"), "Remove like", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_read_like(wid, false, cx);
                                this.load_read_likes(cx);
                            }),
                        ),
                    ),
            );
        }
        col.child(grid)
    }

    pub(crate) fn render_read_history(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(12.0));
        col = col.child(section_header("Read History", None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading…", t));
        }
        let Some(ref list) = self.nav.data.read_history else {
            return col.child(empty_state(
                "No reading history",
                "Open any work to start tracking progress.",
                t,
            ));
        };
        if list.works.is_empty() {
            return col.child(empty_state(
                "No reading history",
                "Open any work to start tracking progress.",
                t,
            ));
        }
        for w in &list.works {
            let wid = w.id;
            let is_fixed = w.reader_kind == ReaderKind::FixedPage;
            let ch_idx = w.progress.as_ref().map(|p| p.chapter_idx).unwrap_or(0);
            let pg_idx = w.progress.as_ref().map(|p| p.page_idx).unwrap_or(0);
            let sub = format!(
                "{} · {}%",
                w.author.as_deref().unwrap_or(w.kind.as_str()),
                w.progress_pct.round() as i64
            );
            col = col.child(self.history_row(
                format!("rhist-{wid}"),
                &w.title,
                &sub,
                w.progress_pct as f32,
                w.cover_url.as_deref(),
                "Resume",
                move |this, cx| this.navigate(Route::ReadWork { id: wid }, cx),
                move |this, cx| {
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
                },
                t,
                cx,
            ));
        }
        col
    }

    pub(crate) fn read_card_el(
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
}
