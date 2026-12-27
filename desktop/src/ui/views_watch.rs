//! Watch Space native GPUI views (1:1 with `web/js/spaces/watch/`).
//!
//! Renders Watch Home shelves, Libraries, Library Browse (Items/Series tabs +
//! sort + Unwatched filter), Item Detail (cover-derived HCT palette, codec/HDR
//! badges, `[ ▶ Play | ▾ ]` + `[ ♡ Like | ▾ ]` split buttons, chapters, Next
//! Episode), Series Detail (season tabs + episode rows), Collections, Likes,
//! and History.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::{WatchItemCard, WatchItemDetail, WatchSeriesDetail};

use crate::protocol::UiRequest;
use crate::ui::bridge::BridgeState;
use crate::ui::components::{
    cover_box, empty_state, error_state, filled_btn, filter_chip, format_duration, library_tile,
    loading_state, media_card, outlined_btn, pill_badge, section_header, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;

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

        // Continue Watching shelf
        if !home.continue_watching.is_empty() {
            col = col.child(section_header("Continue Watching", None, t));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for item in &home.continue_watching {
                row = row.child(self.watch_card_el("cw", item, t, cx));
            }
            col = col.child(row);
        }

        // Next Up shelf
        if !home.next_up.is_empty() {
            col = col.child(section_header("Next Up", None, t));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for item in &home.next_up {
                row = row.child(self.watch_card_el("nu", item, t, cx));
            }
            col = col.child(row);
        }

        // Libraries shelf
        if !home.libraries.is_empty() {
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

        // Recently Added shelf
        if !home.recently_added.is_empty() {
            col = col.child(section_header("Recently Added", None, t));
            let mut row = div().flex().flex_wrap().gap(px(12.0));
            for item in home.recently_added.iter().take(18) {
                row = row.child(self.watch_card_el("ra", item, t, cx));
            }
            col = col.child(row);
        }

        // Per-library shelves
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
        col = col.child(section_header(SharedString::from(lib_name.to_owned()), None, t));

        // Tabs + Sort + Unwatched chips
        let mut toolbar = div().flex().flex_wrap().items_center().gap(px(8.0));
        toolbar = toolbar
            .child(
                filter_chip("wlib-tab-items", "Items", !d.watch_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_tab_series = false;
                        this.load_watch_library(lib_id, cx);
                    }),
                ),
            )
            .child(
                filter_chip("wlib-tab-series", "Series", d.watch_lib_tab_series, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_tab_series = true;
                        this.load_watch_library(lib_id, cx);
                    }),
                ),
            );

        if !d.watch_lib_tab_series {
            toolbar = toolbar.child(
                filter_chip("wlib-unwatched", "Unwatched", d.watch_lib_unwatched, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.watch_lib_unwatched = !this.nav.data.watch_lib_unwatched;
                        this.load_watch_library(lib_id, cx);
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
                            this.load_watch_library(lib_id, cx);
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
        }

        col
    }

    pub(crate) fn render_watch_item_detail(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading item…", t));
        }
        if let Some(ref err) = d.error {
            return div().child(error_state("Could not load item", err, t));
        }
        let Some(ref detail) = d.watch_item else {
            return div().child(empty_state("Item not found", "Return to Watch home.", t));
        };
        self.render_watch_item_hero(detail, t, cx)
    }

    fn render_watch_item_hero(
        &self,
        detail: &WatchItemDetail,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let item = &detail.item;
        let item_id = item.id;
        let cover = self.bridge.cover_path(item.poster_url.as_deref());
        let watched = item.progress.as_ref().is_some_and(|p| p.watched);
        let favorite = item.favorite;
        let play_label = if watched {
            "Play again".to_owned()
        } else if let Some(ref p) = item.progress
            && p.position_ms > 0
        {
            format!("Resume · {}", format_duration(p.position_ms))
        } else {
            "Play".to_owned()
        };

        let mut meta_parts = Vec::new();
        if let Some(y) = item.year {
            meta_parts.push(y.to_string());
        }
        if item.duration_ms > 0 {
            meta_parts.push(format_duration(item.duration_ms));
        }
        if let Some(r) = detail.rating {
            meta_parts.push(format!("★ {r:.1}"));
        }

        // Codec & HDR stream badges (TrueHD/DTS/HDR10/Dolby Vision parity!)
        let mut badges = div().flex().flex_wrap().gap(px(6.0));
        if let Some(ref mf) = detail.media_file {
            if let (Some(w), Some(h)) = (mf.width, mf.height) {
                badges = badges.child(pill_badge(
                    SharedString::from(format!("{w}×{h}")),
                    t.surface_container_high,
                    t.on_surface,
                ));
            }
            if let Some(ref vc) = mf.video_codec {
                badges = badges.child(pill_badge(
                    SharedString::from(vc.to_uppercase()),
                    t.surface_container_high,
                    t.on_surface,
                ));
            }
            if let Some(ref ac) = mf.audio_codec {
                badges = badges.child(pill_badge(
                    SharedString::from(ac.to_uppercase()),
                    t.secondary_container,
                    t.on_secondary_container,
                ));
            }
        }
        for s in &detail.streams {
            if let Some(ref hdr) = s.hdr_format {
                badges = badges.child(pill_badge(
                    SharedString::from(hdr.to_uppercase()),
                    t.tertiary_container,
                    t.on_tertiary_container,
                ));
                break;
            }
        }

        // Split action row: [ ▶ Play / Resume | ▾ ] + [ ♡ Like / Liked | ▾ ]
        let mut action_row = div().flex().flex_wrap().items_center().gap(px(10.0));
        action_row = action_row
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        filled_btn("watch-play-btn", format!("▶  {play_label}"), t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.play_watch_item(item_id, 0.0, cx);
                            }),
                        ),
                    )
                    .child(
                        tonal_btn("watch-play-menu-btn", "▾", t).on_click(cx.listener(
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
                            "watch-like-btn",
                            if favorite { "♥  Liked" } else { "♡  Like" },
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_watch_favorite(item_id, !favorite, cx);
                        })),
                    )
                    .child(
                        outlined_btn("watch-like-menu-btn", "▾", t).on_click(cx.listener(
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
                    tonal_btn("watch-play-start", "Play from start", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.nav.data.primary_menu_open = false;
                            this.play_watch_item(item_id, 0.0, cx);
                        },
                    )),
                )
                .child(
                    tonal_btn(
                        "watch-toggle-played-1",
                        if watched { "Mark unplayed" } else { "Mark played" },
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.nav.data.primary_menu_open = false;
                        this.toggle_watch_played(item_id, !watched, cx);
                    })),
                );
        }
        if self.nav.data.like_menu_open {
            dropdown_area = dropdown_area.child(
                tonal_btn(
                    "watch-toggle-played-2",
                    if watched { "Mark unplayed" } else { "Mark played" },
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav.data.like_menu_open = false;
                    this.toggle_watch_played(item_id, !watched, cx);
                })),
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
                    .child(SharedString::from(item.title.clone())),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(meta_parts.join(" · "))),
            )
            .child(badges)
            .child(action_row);

        if self.nav.data.primary_menu_open || self.nav.data.like_menu_open {
            hero_info = hero_info.child(dropdown_area);
        }
        if let Some(ref ov) = detail.overview {
            hero_info = hero_info.child(
                div()
                    .text_sm()
                    .text_color(t.on_surface)
                    .max_w(px(720.0))
                    .child(SharedString::from(ov.clone())),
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
                .child(cover_box(cover, &item.title, 180.0, 270.0, 14.0, t))
                .child(hero_info),
        );

        if !detail.chapters.is_empty() {
            page = page.child(section_header("Chapters", None, t));
            let mut list = div().flex().flex_col().gap(px(6.0));
            for (idx, ch) in detail.chapters.iter().enumerate() {
                let start_s = (ch.start_ms as f64) / 1000.0;
                list = list.child(
                    div()
                        .id(SharedString::from(format!("wch-{idx}")))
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
                            this.play_watch_item(item_id, start_s, cx);
                        }))
                        .child(
                            div()
                                .text_sm()
                                .text_color(t.on_surface)
                                .child(SharedString::from(
                                    ch.title
                                        .clone()
                                        .unwrap_or_else(|| format!("Chapter {}", idx + 1)),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child(SharedString::from(format_duration(ch.start_ms))),
                        ),
                );
            }
            page = page.child(list);
        }

        page
    }

    pub(crate) fn render_watch_series_detail(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading series…", t));
        }
        if let Some(ref err) = d.error {
            return div().child(error_state("Could not load series", err, t));
        }
        let Some(ref detail) = d.watch_series else {
            return div().child(empty_state("Series not found", "Return to Watch home.", t));
        };
        self.render_watch_series_body(detail, t, cx)
    }

    fn render_watch_series_body(
        &self,
        detail: &WatchSeriesDetail,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let s = &detail.series;
        let cover = self.bridge.cover_path(s.poster_url.as_deref());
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
                    .child(SharedString::from(s.title.clone())),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(format!(
                        "{} seasons · {} episodes",
                        detail.seasons.len(),
                        s.episode_count
                    ))),
            );
        if let Some(ref nu) = detail.next_up {
            let nu_id = nu.id;
            hero_info = hero_info.child(
                filled_btn("ws-next-up", format!("▶  Next Up · {}", nu.title), t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.play_watch_item(nu_id, 0.0, cx);
                    }),
                ),
            );
        }
        if let Some(ref ov) = s.overview {
            hero_info = hero_info.child(
                div()
                    .text_sm()
                    .text_color(t.on_surface)
                    .max_w(px(720.0))
                    .child(SharedString::from(ov.clone())),
            );
        }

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
                .child(hero_info),
        );

        // Season tabs
        let mut tabs = div().flex().flex_wrap().gap(px(8.0));
        let sel_idx = self
            .nav
            .data
            .watch_series_season_idx
            .min(detail.seasons.len().saturating_sub(1));
        for (i, group) in detail.seasons.iter().enumerate() {
            let label = format!("Season {}", group.season.season_number);
            tabs = tabs.child(
                filter_chip(format!("wseason-{i}"), label, i == sel_idx, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.watch_series_season_idx = i;
                        cx.notify();
                    },
                )),
            );
        }
        page = page.child(tabs);

        if let Some(group) = detail.seasons.get(sel_idx) {
            let mut ep_list = div().flex().flex_col().gap(px(8.0));
            for ep in &group.episodes {
                let ep_id = ep.id;
                let code = ep
                    .episode_number
                    .map(|n| format!("E{n:02}"))
                    .unwrap_or_else(|| "EP".to_owned());
                ep_list = ep_list.child(
                    div()
                        .id(SharedString::from(format!("wep-{ep_id}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .p(px(12.0))
                        .rounded(px(12.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.surface_container))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate(Route::WatchItem { id: ep_id }, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .child(pill_badge(
                                    SharedString::from(code),
                                    t.primary_container,
                                    t.on_primary_container,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(t.on_surface)
                                                .child(SharedString::from(ep.title.clone())),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(t.on_surface_variant)
                                                .child(SharedString::from(format_duration(
                                                    ep.duration_ms,
                                                ))),
                                        ),
                                ),
                        )
                        .child(
                            tonal_btn(format!("wep-play-{ep_id}"), "▶ Play", t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.play_watch_item(ep_id, 0.0, cx);
                                }),
                            ),
                        ),
                );
            }
            page = page.child(ep_list);
        }

        page
    }

    pub(crate) fn render_watch_list(
        &self,
        title: &'static str,
        items: Option<&[WatchItemCard]>,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header(title, None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading…", t));
        }
        let Some(slice) = items else {
            return col.child(empty_state("Nothing here yet", "Items will appear here as you watch and like them.", t));
        };
        if slice.is_empty() {
            return col.child(empty_state("Nothing here yet", "Items will appear here as you watch and like them.", t));
        }
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for item in slice {
            grid = grid.child(self.watch_card_el(title, item, t, cx));
        }
        col.child(grid)
    }

    pub(crate) fn render_watch_collections(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(14.0));
        col = col.child(section_header("Watch Collections", None, t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading collections…", t));
        }
        if self.nav.data.watch_collections.is_empty() {
            return col.child(empty_state(
                "No collections yet",
                "Create collections to group films, series, and anime.",
                t,
            ));
        }
        let mut list = div().flex().flex_col().gap(px(8.0));
        for c in &self.nav.data.watch_collections {
            let cid = c.id;
            list = list.child(
                div()
                    .id(SharedString::from(format!("wcol-{cid}")))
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
                        this.navigate(Route::WatchCollection { id: cid }, cx);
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
                            .child(SharedString::from(format!("{} items ›", c.entry_count))),
                    ),
            );
        }
        col.child(list)
    }

    fn watch_card_el(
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

    pub(crate) fn toggle_watch_favorite(
        &mut self,
        item_id: i64,
        favorite: bool,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call_raw(UiRequest::SetWatchFavorite { item_id, favorite })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(r) = res
                    && r.ok
                {
                    if let Some(ref mut detail) = view.nav.data.watch_item
                        && detail.item.id == item_id
                    {
                        detail.item.favorite = favorite;
                    }
                    view.bridge.set_toast(if favorite { "Added to Likes" } else { "Removed from Likes" });
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_watch_played(
        &mut self,
        item_id: i64,
        played: bool,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call_raw(UiRequest::SetWatchPlayed { item_id, played })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(r) = res
                    && r.ok
                {
                    view.load_route_data(cx);
                    view.bridge.set_toast(if played { "Marked as played" } else { "Marked as unplayed" });
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn play_watch_item(
        &mut self,
        item_id: i64,
        start_secs: f64,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        bridge.set_toast("Launching native mpv player…");
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call_raw(UiRequest::PlayWatchItem {
                    item_id,
                    start_secs,
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(r) if r.ok => view.bridge.set_toast("Playing in mpv"),
                    Ok(r) => view.bridge.set_toast(
                        r.message.unwrap_or_else(|| "Failed to start playback".to_owned()),
                    ),
                    Err(_) => view.bridge.set_toast("Core daemon disconnected"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
