//! Watch Series Detail, Likes, History, and Collections GPUI views.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::{WatchItemCard, WatchSeriesDetail};

use crate::ui::components::{
    cover_box, empty_state, error_state, filled_btn, filter_chip, format_duration, loading_state,
    pill_badge, section_header, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;

impl ShellView {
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
            return col.child(empty_state(
                "Nothing here yet",
                "Items will appear here as you watch and like them.",
                t,
            ));
        };
        if slice.is_empty() {
            return col.child(empty_state(
                "Nothing here yet",
                "Items will appear here as you watch and like them.",
                t,
            ));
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
}
