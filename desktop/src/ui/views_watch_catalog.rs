//! Watch Space catalog views: Home, Libraries, Library Browse (facets/order/cursor),
//! Likes (with unfavorite), History (progress rows + Resume), and Collections.

use gpui::{Context, SharedString, div, prelude::*, px};
use vundabar_types::WatchItemCard;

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
    pub(crate) fn render_watch_home(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(20.0));
        let Some(ref home) = st.snapshot.watch_home else {
            return col.child(empty_state(
                "Watch library not loaded",
                "Connect to your Vundabar server in Account / Sign in or press R to refresh.",
                t,
            ));
        };

        let mut has_any = false;
        if !home.continue_watching.is_empty() {
            has_any = true;
            col = col.child(section_header("Continue Watching", None, t));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for item in &home.continue_watching {
                row = row.child(self.watch_card_el("cw", item, t, cx));
            }
            col = col.child(row);
        }

        if !home.next_up.is_empty() {
            has_any = true;
            col = col.child(section_header("Next Up", None, t));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for item in &home.next_up {
                row = row.child(self.watch_card_el("nu", item, t, cx));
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
                    "{} · {} items",
                    lib.kind.as_str(),
                    lib.entry_count.unwrap_or(0)
                );
                let cover = self.bridge.cover_path(lib.cover_url.as_deref());
                row = row.child(
                    library_tile(format!("wlib-{id}"), &lib.name, &meta, cover, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.navigate(
                                Route::WatchLibrary {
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
            for item in home.recently_added.iter().take(18) {
                row = row.child(self.watch_card_el("ra", item, t, cx));
            }
            col = col.child(row);
        }

        if !has_any {
            col = col.child(empty_state(
                "Your Watch library is empty",
                "Add a Films, Series, or Anime library in Admin, or switch to Read.",
                t,
            ));
        }

        for shelf in &home.library_shelves {
            if shelf.items.is_empty() {
                continue;
            }
            let lib_id = shelf.library.id;
            let lib_name = shelf.library.name.clone();
            let see_all = outlined_btn(format!("see-wlib-{lib_id}"), "See all", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(
                        Route::WatchLibrary {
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
            for item in shelf.items.iter().take(12) {
                row = row.child(self.watch_card_el(&format!("sh-{lib_id}"), item, t, cx));
            }
            col = col.child(row);
        }

        col
    }

    pub(crate) fn render_watch_libraries(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header("Watch Libraries", None, t));
        let libs = st
            .snapshot
            .watch_home
            .as_ref()
            .map(|h| h.libraries.as_slice())
            .unwrap_or(&[]);
        if libs.is_empty() {
            return col.child(empty_state(
                "No Watch libraries",
                "Add Films, Series, or Anime libraries in Admin.",
                t,
            ));
        }
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for lib in libs {
            let id = lib.id;
            let name = lib.name.clone();
            let meta = format!(
                "{} · {} items",
                lib.kind.as_str(),
                lib.entry_count.unwrap_or(0)
            );
            let cover = self.bridge.cover_path(lib.cover_url.as_deref());
            grid = grid.child(
                library_tile(format!("wlibs-{id}"), &lib.name, &meta, cover, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.navigate(
                            Route::WatchLibrary {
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

    pub(crate) fn render_watch_library_browse(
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
                filter_chip("wlib-tab-items", "Items", !d.watch_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_tab_series = false;
                        this.load_watch_library(lib_id, false, cx);
                    }),
                ),
            )
            .child(
                filter_chip("wlib-tab-series", "Series", d.watch_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_tab_series = true;
                        this.load_watch_library(lib_id, false, cx);
                    }),
                ),
            );

        if !d.watch_lib_tab_series {
            toolbar = toolbar.child(
                filter_chip("wlib-unwatched", "Unwatched", d.watch_lib_unwatched, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_unwatched = !this.nav.data.watch_lib_unwatched;
                        this.load_watch_library(lib_id, false, cx);
                    }),
                ),
            );
            for (sort_key, label) in [
                ("title", "Title"),
                ("year", "Year"),
                ("added", "Added"),
                ("rating", "Rating"),
            ] {
                let active = d.watch_lib_sort == sort_key;
                toolbar = toolbar.child(
                    filter_chip(format!("wlib-sort-{sort_key}"), label, active, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.nav.data.watch_lib_sort = sort_key.to_owned();
                            this.load_watch_library(lib_id, false, cx);
                        }),
                    ),
                );
            }
            let is_asc = d.watch_lib_order == "asc";
            toolbar = toolbar.child(
                outlined_btn("wlib-order", if is_asc { "↑ Asc" } else { "↓ Desc" }, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_order =
                            if is_asc { "desc" } else { "asc" }.to_owned();
                        this.load_watch_library(lib_id, false, cx);
                    }),
                ),
            );
        }
        col = col.child(toolbar);

        // Facet chips row (genres, years, tags)
        if !d.watch_lib_tab_series
            && let Some(ref facets) = d.watch_facets
            && (!facets.genres.is_empty() || !facets.years.is_empty() || !facets.tags.is_empty())
        {
            let mut frow = div().flex().flex_wrap().gap(px(6.0));
            for g in facets.genres.iter().take(10) {
                let val = g.clone();
                let sel = d.watch_lib_genre.as_deref() == Some(g.as_str());
                frow = frow.child(
                    filter_chip(format!("wf-g-{g}"), g.clone(), sel, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.nav.data.watch_lib_genre = (!sel).then(|| val.clone());
                            this.load_watch_library(lib_id, false, cx);
                        },
                    )),
                );
            }
            for y in facets.years.iter().take(8) {
                let year = *y;
                let sel = d.watch_lib_year == Some(year);
                frow = frow.child(
                    filter_chip(format!("wf-y-{year}"), year.to_string(), sel, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.nav.data.watch_lib_year = (!sel).then_some(year);
                            this.load_watch_library(lib_id, false, cx);
                        }),
                    ),
                );
            }
            if d.watch_lib_genre.is_some()
                || d.watch_lib_year.is_some()
                || d.watch_lib_tag.is_some()
            {
                frow = frow.child(outlined_btn("wf-clear", "Clear filters", t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_genre = None;
                        this.nav.data.watch_lib_year = None;
                        this.nav.data.watch_lib_tag = None;
                        this.load_watch_library(lib_id, false, cx);
                    }),
                ));
            }
            col = col.child(frow);
        }

        if d.loading {
            return col.child(loading_state("Loading library…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("wlib-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.load_watch_library(lib_id, false, cx);
                }))
                .into_any_element();
            return col.child(error_state_with_action(
                "Failed to load library",
                err,
                Some(retry),
                t,
            ));
        }

        if d.watch_lib_tab_series {
            if d.watch_series_list.is_empty() {
                return col.child(empty_state(
                    "No series in this library",
                    "Switch to the Items tab to browse standalone films.",
                    t,
                ));
            }
            let mut grid = div().flex().flex_wrap().gap(px(12.0));
            for s in &d.watch_series_list {
                let sid = s.id;
                let sub = format!("{} episodes", s.episode_count);
                let cover = self.bridge.cover_path(s.poster_url.as_deref());
                grid = grid.child(
                    media_card(
                        format!("ws-{sid}"),
                        &s.title,
                        &sub,
                        Some("Series"),
                        None,
                        cover,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(Route::WatchSeries { id: sid }, cx);
                    })),
                );
            }
            col = col.child(grid);
        } else if let Some(ref page) = d.watch_items_page {
            if page.items.is_empty() {
                return col.child(empty_state("No items matched", "Try clearing filters.", t));
            }
            let mut grid = div().flex().flex_wrap().gap(px(12.0));
            for item in &page.items {
                grid = grid.child(self.watch_card_el("wl", item, t, cx));
            }
            col = col.child(grid);
            if page.next_cursor.is_some() {
                col = col.child(div().flex().justify_center().pt(px(8.0)).child(
                    load_more_btn("wlib-more", d.loading_more, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.load_watch_library(lib_id, true, cx);
                        },
                    )),
                ));
            }
        }

        col
    }

    pub(crate) fn render_watch_likes(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header("Watch Likes", None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading…", t));
        }
        let Some(ref list) = self.nav.data.watch_likes else {
            return col.child(empty_state(
                "No liked items",
                "Like films or episodes to see them here.",
                t,
            ));
        };
        if list.items.is_empty() {
            return col.child(empty_state(
                "No liked items",
                "Like films or episodes to see them here.",
                t,
            ));
        }
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for item in &list.items {
            let id = item.id;
            grid = grid.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(self.watch_card_el("wlike", item, t, cx))
                    .child(
                        outlined_btn(format!("wunfav-{id}"), "Remove like", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_watch_favorite(id, false, cx);
                                this.load_watch_likes(cx);
                            }),
                        ),
                    ),
            );
        }
        col.child(grid)
    }

    pub(crate) fn render_watch_history(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(12.0));
        col = col.child(section_header("Watch History", None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading…", t));
        }
        let Some(ref list) = self.nav.data.watch_history else {
            return col.child(empty_state(
                "No watch history",
                "Start watching something to see it here.",
                t,
            ));
        };
        if list.items.is_empty() {
            return col.child(empty_state(
                "No watch history",
                "Start watching something to see it here.",
                t,
            ));
        }
        for item in &list.items {
            let id = item.id;
            let pos = item.progress.as_ref().map(|p| p.position_ms).unwrap_or(0);
            let sub = Self::watch_history_sub(pos, item.duration_ms, item.progress_pct);
            col = col.child(self.history_row(
                format!("whist-{id}"),
                &item.title,
                &sub,
                item.progress_pct as f32,
                item.poster_url.as_deref(),
                "Resume",
                move |this, cx| this.navigate(Route::WatchItem { id }, cx),
                move |this, cx| this.play_watch_item(id, 0.0, false, cx),
                t,
                cx,
            ));
        }
        col
    }

    pub(crate) fn watch_card_el(
        &self,
        prefix: &str,
        item: &WatchItemCard,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = item.id;
        let sub = item
            .year
            .map(|y| y.to_string())
            .unwrap_or_else(|| item.kind.as_str().to_owned());
        let pct = (item.progress_pct > 0.0).then_some(item.progress_pct as f32);
        let cover = self.bridge.cover_path(item.poster_url.as_deref());
        media_card(
            format!("{prefix}-wi-{id}"),
            &item.title,
            &sub,
            Some(item.kind.as_str()),
            pct,
            cover,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(Route::WatchItem { id }, cx);
        }))
    }
}
