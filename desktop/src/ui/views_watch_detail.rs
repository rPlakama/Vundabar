//! Watch Item Detail & Watch Series Detail native GPUI views.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::{MediaSpace, WatchItemDetail, WatchSeriesDetail};

use crate::protocol::UiRequest;
use crate::ui::components::{
    empty_state, error_state_with_action, filled_btn, filter_chip, format_duration, loading_state,
    outlined_btn, pill_badge, section_header, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::state::ModalState;
use crate::ui::theme::DesktopTheme;
use crate::ui::views_detail_shared::{clickable_tag_row, detail_hero_card};
use crate::ui::widgets::{progress_bar, section_card};

impl ShellView {
    pub(crate) fn render_watch_item_detail(
        &self,
        item_id: i64,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading item…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("wi-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| this.load_watch_item(item_id, cx)))
                .into_any_element();
            return div().child(error_state_with_retry_wrap(err, retry, t));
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
        let title = item.title.clone();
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

        let title_for_col = title.clone();
        let title_for_id = title.clone();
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
                        filled_btn("watch-play-btn", format!("▶  {play_label}"), t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.play_watch_item(item_id, 0.0, false, cx);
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
                outlined_btn(
                    "watch-like-btn",
                    if favorite { "♥ Liked" } else { "♡ Like" },
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_watch_favorite(item_id, !favorite, cx);
                })),
            )
            .child(
                outlined_btn("watch-add-col", "+ Collection", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.nav.data.modal = Some(ModalState::AddToCollection {
                            space: MediaSpace::Watch,
                            entry_id: item_id,
                            title: title_for_col.clone(),
                        });
                        cx.notify();
                    },
                )),
            )
            .child(
                outlined_btn("watch-identify", "Identify", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.form_a.set_value(title_for_id.clone());
                        this.nav.data.identify_watch_results.clear();
                        this.nav.data.identify_error = None;
                        this.nav.data.modal = Some(ModalState::Identify {
                            space: MediaSpace::Watch,
                            is_series: false,
                            target_id: item_id,
                            initial_query: title_for_id.clone(),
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
                    .id("wi-series-link")
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.primary)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(Route::WatchSeries { id: sid }, cx);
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
            .child(badges)
            .child(action_row);

        if self.nav.data.primary_menu_open {
            hero_info = hero_info.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        tonal_btn("watch-play-start", "Play from start", t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.nav.data.primary_menu_open = false;
                                this.play_watch_item(item_id, 0.01, false, cx);
                            },
                        )),
                    )
                    .child(
                        tonal_btn("watch-play-hls", "Force HLS transcode", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.nav.data.primary_menu_open = false;
                                this.play_watch_item(item_id, 0.0, true, cx);
                            }),
                        ),
                    )
                    .child(
                        tonal_btn(
                            "watch-toggle-played",
                            if watched {
                                "Mark unplayed"
                            } else {
                                "Mark played"
                            },
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.data.primary_menu_open = false;
                            this.toggle_watch_played(item_id, !watched, cx);
                        })),
                    ),
            );
        }

        if item.progress_pct > 0.0 {
            hero_info = hero_info.child(progress_bar(item.progress_pct as f32, 4.0, t));
        }

        let mut all_tags = detail.genres.clone();
        all_tags.extend(detail.tags.iter().cloned());
        if !all_tags.is_empty() {
            hero_info = hero_info.child(clickable_tag_row(
                "wtag",
                &all_tags,
                false,
                ShellView::navigate,
                t,
                cx,
            ));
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

        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .child(detail_hero_card(cover, &item.title, hero_info, t));

        // Previous / Next episode navigation
        if detail.previous_episode.is_some() || detail.next_episode.is_some() {
            let mut ep_nav = div().flex().flex_wrap().gap(px(10.0));
            if let Some(ref prev) = detail.previous_episode {
                let pid = prev.id;
                ep_nav = ep_nav.child(
                    outlined_btn("wi-prev-ep", format!("‹ Previous: {}", prev.title), t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.navigate(Route::WatchItem { id: pid }, cx);
                        }),
                    ),
                );
            }
            if let Some(ref next) = detail.next_episode {
                let nid = next.id;
                ep_nav = ep_nav.child(
                    tonal_btn("wi-next-ep", format!("Next: {} ›", next.title), t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.navigate(Route::WatchItem { id: nid }, cx);
                        }),
                    ),
                );
            }
            page = page.child(ep_nav);
        }

        // Skip segments summary
        if !detail.segments.is_empty() {
            let mut srow = div().flex().flex_wrap().gap(px(6.0));
            for seg in &detail.segments {
                srow = srow.child(pill_badge(
                    SharedString::from(format!(
                        "{}: {} – {}",
                        seg.kind,
                        format_duration(seg.start_ms),
                        format_duration(seg.end_ms)
                    )),
                    t.surface_container_high,
                    t.on_surface_variant,
                ));
            }
            page = page.child(section_card(Some("Markers"), None, t).child(srow));
        }

        // Streams table
        if !detail.streams.is_empty() {
            let mut card = section_card(Some("Media Streams"), None, t);
            for s in &detail.streams {
                let detail_txt = format!(
                    "#{} · {} · {} · {} {}",
                    s.index,
                    s.kind.to_uppercase(),
                    s.codec.to_uppercase(),
                    s.language.as_deref().unwrap_or("und"),
                    s.title.as_deref().unwrap_or("")
                );
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(t.on_surface_variant)
                        .child(SharedString::from(detail_txt)),
                );
            }
            page = page.child(card);
        }

        // Chapters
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
                            this.play_watch_item(item_id, start_s, false, cx);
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
        series_id: i64,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading series…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("ws-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| this.load_watch_series(series_id, cx)))
                .into_any_element();
            return div().child(error_state_with_retry_wrap(err, retry, t));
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
        let sid = s.id;
        let favorite = detail.favorite;
        let title_col = s.title.clone();
        let title_id = s.title.clone();
        let cover = self.bridge.cover_path(s.poster_url.as_deref());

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
                    .child(SharedString::from(format!(
                        "{} seasons · {} episodes",
                        detail.seasons.len(),
                        s.episode_count
                    ))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        outlined_btn(
                            "ws-fav",
                            if favorite {
                                "♥ Liked"
                            } else {
                                "♡ Like Series"
                            },
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.bridge.send(UiRequest::SetWatchSeriesFavorite {
                                series_id: sid,
                                favorite: !favorite,
                            });
                            this.load_watch_series(sid, cx);
                        })),
                    )
                    .child(
                        outlined_btn("ws-col", "+ Collection", t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.nav.data.modal = Some(ModalState::AddToCollection {
                                    space: MediaSpace::Watch,
                                    entry_id: sid,
                                    title: title_col.clone(),
                                });
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        outlined_btn("ws-ident", "Identify", t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.form_a.set_value(title_id.clone());
                                this.nav.data.identify_watch_results.clear();
                                this.nav.data.modal = Some(ModalState::Identify {
                                    space: MediaSpace::Watch,
                                    is_series: true,
                                    target_id: sid,
                                    initial_query: title_id.clone(),
                                });
                                cx.notify();
                            },
                        )),
                    ),
            );

        if let Some(ref nu) = detail.next_up {
            let nu_id = nu.id;
            hero_info = hero_info.child(
                filled_btn("ws-next-up", format!("▶  Next Up · {}", nu.title), t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.play_watch_item(nu_id, 0.0, false, cx);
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

        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(detail_hero_card(cover, &s.title, hero_info, t));

        let sel_idx = self
            .nav
            .data
            .watch_series_season_idx
            .min(detail.seasons.len().saturating_sub(1));
        let mut tabs = div().flex().flex_wrap().gap(px(8.0));
        for (i, group) in detail.seasons.iter().enumerate() {
            let watched_cnt = group
                .episodes
                .iter()
                .filter(|e| e.progress.as_ref().is_some_and(|p| p.watched))
                .count();
            let label = format!(
                "Season {} ({}/{})",
                group.season.season_number,
                watched_cnt,
                group.episodes.len()
            );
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
            let ep_ids: Vec<i64> = group.episodes.iter().map(|e| e.id).collect();
            let ep_ids_u = ep_ids.clone();
            page = page.child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        outlined_btn("ws-mark-all", "Mark season played", t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.bridge.send(UiRequest::BulkSetWatchPlayed {
                                    item_ids: ep_ids.clone(),
                                    played: true,
                                });
                                this.bridge.set_toast("Season marked played");
                                this.load_watch_series(sid, cx);
                            },
                        )),
                    )
                    .child(
                        outlined_btn("ws-unmark-all", "Mark season unplayed", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.bridge.send(UiRequest::BulkSetWatchPlayed {
                                    item_ids: ep_ids_u.clone(),
                                    played: false,
                                });
                                this.bridge.set_toast("Season marked unplayed");
                                this.load_watch_series(sid, cx);
                            }),
                        ),
                    ),
            );

            let mut ep_list = div().flex().flex_col().gap(px(8.0));
            for ep in &group.episodes {
                let ep_id = ep.id;
                let ep_watched = ep.progress.as_ref().is_some_and(|p| p.watched);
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
                                .flex_1()
                                .gap(px(12.0))
                                .child(pill_badge(
                                    SharedString::from(code),
                                    if ep_watched {
                                        t.secondary_container
                                    } else {
                                        t.primary_container
                                    },
                                    if ep_watched {
                                        t.on_secondary_container
                                    } else {
                                        t.on_primary_container
                                    },
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(t.on_surface)
                                                .child(SharedString::from(ep.title.clone())),
                                        )
                                        .child(
                                            div().text_xs().text_color(t.on_surface_variant).child(
                                                SharedString::from(format_duration(ep.duration_ms)),
                                            ),
                                        )
                                        .child(progress_bar(ep.progress_pct as f32, 3.0, t)),
                                ),
                        )
                        .child(
                            tonal_btn(format!("wep-play-{ep_id}"), "▶ Play", t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.play_watch_item(ep_id, 0.0, false, cx);
                                }),
                            ),
                        ),
                );
            }
            page = page.child(ep_list);
        }

        if !detail.similar.is_empty() {
            page = page.child(section_header("Similar", None, t));
            let mut srow = div().flex().flex_wrap().gap(px(12.0));
            for sim in detail.similar.iter().take(10) {
                srow = srow.child(self.watch_card_el("wsim", sim, t, cx));
            }
            page = page.child(srow);
        }

        page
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
                    view.bridge.set_toast(if favorite {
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
                    view.bridge.set_toast(if played {
                        "Marked as played"
                    } else {
                        "Marked as unplayed"
                    });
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
        force_transcode: bool,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        bridge.set_toast("Launching native mpv player…");
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call_raw(UiRequest::PlayWatchItem {
                    item_id,
                    start_secs,
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                    force_transcode,
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(r) if r.ok => {
                        view.bridge.set_toast("Playing in mpv");
                        view.nav.data.modal = Some(ModalState::MpvPlayback);
                    }
                    Ok(r) => view.bridge.set_toast(
                        r.message
                            .unwrap_or_else(|| "Failed to start playback".to_owned()),
                    ),
                    Err(_) => view.bridge.set_toast("Core daemon disconnected"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn error_state_with_retry_wrap(err: &str, retry: gpui::AnyElement, t: DesktopTheme) -> gpui::Div {
    error_state_with_action("Request failed", err, Some(retry), t)
}
