//! Android-parity Fixed-Page Manga / Comic Reader (`MangaPageLayout` + `MangaHudLogic`).
//!
//! Features:
//! - Auto-detected RTL from work language (`ja`/`zh`) with manual RTL/LTR toggle.
//! - Dual-page spread pairing preserving cover page 0 and landscape double spreads.
//! - Windowed/virtualized Webtoon rendering (fixes hardcoded `.take(40)`).
//! - Fit mode (`Contain` / `Width` / `Cover`), tap-zone scheme (`Standard` / `L-Shaped` / `Off`),
//!   zoom + pan controls, bookmarks drawer, and Android-parity floating HUD pill.

use gpui::{Context, FontWeight, ObjectFit, SharedString, div, img, prelude::*, px};
use vundabar_types::CreateBookmarkRequest;

use crate::protocol::UiRequest;
use crate::ui::components::{
    error_state_with_action, filter_chip, loading_state, outlined_btn, tonal_btn,
};
use crate::ui::manga_layout::{
    MangaFitMode, MangaTapZoneScheme, build_slots, display_order_for_slot, hud,
    slot_index_for_page, webtoon_window,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;
use crate::ui::views_reader_shared::{
    PILL_MAX_WIDTH_PX, reader_hud_pill, reader_nav_btn, reader_top_chrome,
};
use crate::ui::widgets::{scrub_bar, toggle_chip};

impl ShellView {
    pub(crate) fn render_reader_manga(
        &self,
        work_id: i64,
        page_idx: i64,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let prefs = d.manga_prefs.clamped();
        let lang = d.manga_work.as_ref().and_then(|w| w.language.as_deref());
        let rtl = prefs.effective_rtl(lang);
        let transport_rtl = hud::transport_rtl(rtl, prefs.webtoon);

        let title = d
            .manga_work
            .as_ref()
            .map(|w| w.work.title.clone())
            .unwrap_or_else(|| format!("Manga #{work_id}"));
        let pages = d
            .manga_manifest
            .as_ref()
            .map(|m| m.pages.as_slice())
            .unwrap_or(&[]);
        let total = pages.len().max(1);
        let cur = (page_idx.max(0) as usize).min(total - 1);

        let slots = build_slots(
            pages,
            prefs.two_page_spread && !prefs.webtoon,
            prefs.cover_single,
        );
        let slot_count = slots.len().max(1);
        let cur_slot = slot_index_for_page(&slots, cur);

        // Prefetch surrounding window through bounded CoverCache
        let (pf_start, pf_end) = webtoon_window(cur, pages.len(), 5);
        for p in &pages[pf_start..pf_end] {
            let _ = self.bridge.cover_path(Some(&p.url));
        }

        let mut root = div()
            .id("reader-manga-stage")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.surface_container_lowest)
            .text_color(t.on_surface);

        // Top chrome
        if !d.reader_hud_hidden {
            let back = outlined_btn("mr-back-btn", "← Back", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(Route::ReadWork { id: work_id }, cx);
                }))
                .into_any_element();
            let sub = format!(
                "Page {} / {} · {}",
                cur + 1,
                total,
                if prefs.webtoon {
                    "Webtoon"
                } else if rtl {
                    "RTL"
                } else {
                    "LTR"
                }
            );
            let top_actions = div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    outlined_btn("mr-bm-btn", "Bookmark", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.bridge.send(UiRequest::CreateReadBookmark {
                                work_id,
                                req: CreateBookmarkRequest {
                                    chapter_idx: Some(0),
                                    block_idx: Some(cur as i64),
                                    char_offset: Some(0),
                                    pct: Some(((cur + 1) as f64) / (total as f64)),
                                    label: Some(format!("Page {}", cur + 1)),
                                },
                            });
                            this.bridge.set_toast("Page bookmarked");
                            this.load_reader_extras(work_id, cx);
                        },
                    )),
                )
                .child(
                    tonal_btn("mr-layout-btn", "Layout", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.nav.data.reader_show_settings =
                                !this.nav.data.reader_show_settings;
                            cx.notify();
                        },
                    )),
                );
            root = root.child(reader_top_chrome(back, &title, &sub, top_actions, t));
        }

        // Main canvas (click toggles HUD)
        let mut canvas = div()
            .id("mr-canvas")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .p(px(12.0))
            .pb(px(96.0))
            .on_click(cx.listener(|this, _, _, cx| {
                this.nav.data.reader_hud_hidden = !this.nav.data.reader_hud_hidden;
                this.nav.data.reader_show_settings = false;
                cx.notify();
            }));

        if d.loading {
            canvas = canvas.child(loading_state("Loading pages…", t));
        } else if let Some(ref err) = d.error {
            let retry = outlined_btn("mr-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| this.load_manga_manifest(work_id, cx)))
                .into_any_element();
            canvas = canvas.child(error_state_with_action(
                "Failed to load manga",
                err,
                Some(retry),
                t,
            ));
        } else if prefs.webtoon {
            // Windowed Webtoon rendering — no hardcoded .take(40)!
            let width_px = (820.0 * prefs.zoom).clamp(320.0, 1600.0);
            let (win_start, win_end) = webtoon_window(cur, pages.len(), 12);
            if win_start > 0 {
                canvas = canvas.child(
                    outlined_btn("mwt-earlier", "Load earlier pages ↑", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.set_manga_page(
                                work_id,
                                win_start.saturating_sub(8) as i64,
                                total as i64,
                                cx,
                            );
                        },
                    )),
                );
            }
            for (idx, p) in pages[win_start..win_end].iter().enumerate() {
                if let Some(local) = self.bridge.cover_path(Some(&p.url)) {
                    canvas = canvas.child(
                        div()
                            .id(SharedString::from(format!("mwt-{}", win_start + idx)))
                            .w(px(width_px))
                            .mb(px(4.0))
                            .child(img(local).w(px(width_px)).object_fit(ObjectFit::Contain)),
                    );
                }
            }
            if win_end < pages.len() {
                canvas = canvas.child(outlined_btn("mwt-more", "Load next pages ↓", t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.set_manga_page(work_id, win_end as i64, total as i64, cx);
                    }),
                ));
            }
        } else if let Some(slot) = slots.get(cur_slot) {
            let ordered = display_order_for_slot(slot, rtl);
            let per_page_w = if ordered.len() > 1 {
                (560.0 * prefs.zoom).clamp(260.0, 960.0)
            } else {
                (860.0 * prefs.zoom).clamp(320.0, 1600.0)
            };
            let mut row = div().flex().items_center().justify_center().gap(px(4.0));
            for pidx in ordered {
                if let Some(entry) = pages.get(pidx) {
                    if let Some(local) = self.bridge.cover_path(Some(&entry.url)) {
                        let fit = match prefs.fit_mode {
                            MangaFitMode::Contain => ObjectFit::Contain,
                            MangaFitMode::Width => ObjectFit::Fill,
                            MangaFitMode::Cover => ObjectFit::Cover,
                        };
                        row = row.child(img(local).w(px(per_page_w)).object_fit(fit));
                    } else {
                        row = row.child(loading_state("Fetching page…", t));
                    }
                }
            }
            canvas = canvas.child(row);
        }
        root = root.child(canvas);

        // Layout settings sheet
        if !d.reader_hud_hidden && d.reader_show_settings {
            let mut fit_row = div().flex().gap(px(6.0));
            for fm in MangaFitMode::ALL {
                fit_row = fit_row.child(
                    filter_chip(format!("mfit-{fm:?}"), fm.label(), prefs.fit_mode == fm, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.data.manga_prefs.fit_mode = fm;
                            this.persist_prefs();
                            cx.notify();
                        })),
                );
            }
            let mut tz_row = div().flex().gap(px(6.0));
            for tz in MangaTapZoneScheme::ALL {
                tz_row = tz_row.child(
                    filter_chip(
                        format!("mtz-{tz:?}"),
                        tz.label(),
                        prefs.tap_zone_scheme == tz,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.nav.data.manga_prefs.tap_zone_scheme = tz;
                        this.persist_prefs();
                        cx.notify();
                    })),
                );
            }
            root =
                root.child(
                    div()
                        .id("mr-settings-panel")
                        .absolute()
                        .top(px(62.0))
                        .right(px(16.0))
                        .w(px(340.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .p(px(16.0))
                        .rounded(px(16.0))
                        .bg(t.surface_container_high)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Layout"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(toggle_chip("mr-wt", "Webtoon", prefs.webtoon, t).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.nav.data.manga_prefs.webtoon =
                                            !this.nav.data.manga_prefs.webtoon;
                                        this.persist_prefs();
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    toggle_chip("mr-2p", "Dual Spread", prefs.two_page_spread, t)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.nav.data.manga_prefs.two_page_spread =
                                                !this.nav.data.manga_prefs.two_page_spread;
                                            this.persist_prefs();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    toggle_chip("mr-cov", "Solo Cover", prefs.cover_single, t)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.nav.data.manga_prefs.cover_single =
                                                !this.nav.data.manga_prefs.cover_single;
                                            this.persist_prefs();
                                            cx.notify();
                                        })),
                                )
                                .child(toggle_chip("mr-rtl", "RTL Direction", rtl, t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.nav.data.manga_prefs.rtl_override = Some(!rtl);
                                        this.persist_prefs();
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child("Fit Mode"),
                        )
                        .child(fit_row)
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child("Tap Zones"),
                        )
                        .child(tz_row)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(outlined_btn("mr-zout", "−", t).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.nav.data.manga_prefs.zoom =
                                            (this.nav.data.manga_prefs.zoom - 0.15).clamp(0.5, 3.0);
                                        this.persist_prefs();
                                        cx.notify();
                                    },
                                )))
                                .child(div().text_xs().child(SharedString::from(format!(
                                    "{:.0}%",
                                    prefs.zoom * 100.0
                                ))))
                                .child(outlined_btn("mr-zin", "+", t).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.nav.data.manga_prefs.zoom =
                                            (this.nav.data.manga_prefs.zoom + 0.15).clamp(0.5, 3.0);
                                        this.persist_prefs();
                                        cx.notify();
                                    },
                                )))
                                .child(outlined_btn("mr-z0", "Reset", t).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.nav.data.manga_prefs.zoom = 1.0;
                                        this.persist_prefs();
                                        cx.notify();
                                    },
                                ))),
                        ),
                );
        }

        // Bottom floating pill (Android MangaHudMetrics parity — honors RTL left/right swap)
        if !d.reader_hud_hidden {
            let prev_page = if cur_slot > 0 {
                slots[cur_slot - 1].primary_page_index()
            } else {
                0
            };
            let next_page = if cur_slot + 1 < slot_count {
                slots[cur_slot + 1].primary_page_index()
            } else {
                total - 1
            };
            let can_prev = cur_slot > 0;
            let can_next = cur_slot + 1 < slot_count;
            let frac = ((cur + 1) as f32) / (total as f32);
            let left_is_next = hud::left_button_is_next(transport_rtl);

            let left_btn = reader_nav_btn(
                "mr-left",
                if left_is_next { "‹ Next" } else { "‹ Prev" },
                if left_is_next { can_next } else { can_prev },
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let target = if left_is_next { next_page } else { prev_page };
                this.set_manga_page(work_id, target as i64, total as i64, cx);
            }));
            let right_btn = reader_nav_btn(
                "mr-right",
                if left_is_next { "Prev ›" } else { "Next ›" },
                if left_is_next { can_prev } else { can_next },
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let target = if left_is_next { prev_page } else { next_page };
                this.set_manga_page(work_id, target as i64, total as i64, cx);
            }));

            let pill_content = div()
                .child(left_btn)
                .child(div().flex_1().px(px(6.0)).child(scrub_bar(
                    "mr-scrub",
                    frac,
                    format!("{}", cur + 1),
                    format!("{total}"),
                    t,
                )))
                .child(right_btn);
            root = root.child(reader_hud_pill(PILL_MAX_WIDTH_PX, pill_content, t));
        }

        root
    }

    pub(crate) fn set_manga_page(
        &mut self,
        work_id: i64,
        next_page: i64,
        total: i64,
        cx: &mut Context<Self>,
    ) {
        let clamped = next_page.clamp(0, (total - 1).max(0));
        self.nav.route = Route::ReaderManga {
            work_id,
            page_idx: clamped,
        };
        let frac = ((clamped + 1) as f64) / (total.max(1) as f64);
        self.bridge.send(UiRequest::UpdateReadProgress {
            work_id,
            chapter_idx: None,
            block_idx: None,
            char_offset: None,
            page: Some(clamped),
            pct: Some(frac.clamp(0.0, 1.0)),
        });
        cx.notify();
    }
}
