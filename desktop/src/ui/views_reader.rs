//! Native fullscreen GPUI Readers: Reflowable Novel Reader & Fixed-Page Manga Reader.
//!
//! Features 1:1 parity with Vundabar Web & Android readers:
//! - Center-click HUD retract / restore (top bar + floating bottom pill).
//! - Novel Reader: HTML-to-blocks parser, surface presets (`App theme`,
//!   `Warm Paper`, `Sepia`, `Soft Sage`, `Deep Slate`, `OLED Black`), font size
//!   (`14..28px`), line height, column width, TOC drawer, Original/Translated
//!   toggle, and Prev/Next chapter with live progress sync.
//! - Manga Reader: GPU-rendered cached page images (`gpui::img`), adjacent page
//!   prefetching, Single-Page vs Webtoon continuous scroll mode, Zoom `-`/`+`,
//!   and Prev/Next page with live progress sync.

use gpui::{Context, FontWeight, ObjectFit, SharedString, div, img, prelude::*, px, rgb};

use crate::protocol::UiRequest;
use crate::ui::components::{
    empty_state, error_state, filter_chip, loading_state, outlined_btn, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::state::ReaderSurfacePreset;
use crate::ui::theme::DesktopTheme;

impl ShellView {
    /// Fullscreen immersive Novel Reader view.
    pub(crate) fn render_reader_novel(
        &self,
        work_id: i64,
        chapter_idx: i64,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let prefs = d.novel_prefs;
        let (bg, fg) = prefs
            .preset
            .colors()
            .map(|(b, f)| (rgb(b), rgb(f)))
            .unwrap_or((t.surface_container_lowest, t.on_surface));
        let title = d
            .novel_work
            .as_ref()
            .map(|w| w.work.title.clone())
            .unwrap_or_else(|| format!("Work #{work_id}"));
        let total_chapters = d
            .novel_chapter
            .as_ref()
            .map(|c| c.total_chapters)
            .or_else(|| d.novel_work.as_ref().map(|w| w.chapters.len() as i64))
            .unwrap_or(1)
            .max(1);
        let ch_title = d
            .novel_chapter
            .as_ref()
            .map(|c| c.title.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Chapter {}", chapter_idx + 1));
        let has_translation = d.novel_chapter.as_ref().is_some_and(|c| c.translated);

        let mut root = div()
            .id("reader-novel-stage")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg);

        // Top HUD (retracts when `reader_hud_hidden` is true)
        if !d.reader_hud_hidden {
            let mut top_actions = div().flex().items_center().gap(px(6.0));
            top_actions = top_actions
                .child(
                    tonal_btn("nr-toc-btn", "TOC", t).on_click(cx.listener(|this, _, _, cx| {
                        this.nav.data.reader_show_toc = !this.nav.data.reader_show_toc;
                        this.nav.data.reader_show_settings = false;
                        cx.notify();
                    })),
                )
                .child(
                    tonal_btn("nr-typo-btn", "Aa Settings", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.nav.data.reader_show_settings =
                                !this.nav.data.reader_show_settings;
                            this.nav.data.reader_show_toc = false;
                            cx.notify();
                        },
                    )),
                );
            if has_translation {
                let orig = d.reader_show_original;
                top_actions = top_actions.child(
                    filter_chip(
                        "nr-orig-btn",
                        if orig { "Original" } else { "Translated" },
                        !orig,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.nav.data.reader_show_original = !this.nav.data.reader_show_original;
                        this.load_novel_chapter(work_id, chapter_idx, cx);
                    })),
                );
            }

            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(t.surface_container)
                    .border_b_1()
                    .border_color(t.outline_variant)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                outlined_btn("nr-back-btn", "← Back", t).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.navigate(Route::ReadWork { id: work_id }, cx);
                                    },
                                )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.on_surface)
                                            .child(SharedString::from(title)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.on_surface_variant)
                                            .child(SharedString::from(format!(
                                                "Ch. {} / {} · {}",
                                                chapter_idx + 1,
                                                total_chapters,
                                                ch_title
                                            ))),
                                    ),
                            ),
                    )
                    .child(top_actions),
            );
        }

        // Scrollable reading canvas — clicking retracts/restores the floating HUD!
        let mut canvas = div()
            .id("nr-canvas")
            .flex_1()
            .overflow_y_scroll()
            .px(px(28.0))
            .py(px(28.0))
            .on_click(cx.listener(|this, _, _, cx| {
                this.nav.data.reader_hud_hidden = !this.nav.data.reader_hud_hidden;
                this.nav.data.reader_show_toc = false;
                this.nav.data.reader_show_settings = false;
                cx.notify();
            }));

        let mut prose = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(prefs.max_width_px))
            .mx_auto()
            .gap(px(14.0))
            .pb(px(96.0));

        if d.loading {
            prose = prose.child(loading_state("Loading chapter…", t));
        } else if let Some(ref err) = d.error {
            prose = prose.child(error_state("Failed to load chapter", err, t));
        } else if let Some(ref ch) = d.novel_chapter {
            prose = prose.child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(fg)
                    .pb(px(8.0))
                    .child(SharedString::from(ch_title)),
            );
            let html_src = if d.reader_show_original {
                ch.original_html.as_deref().unwrap_or(&ch.html)
            } else {
                &ch.html
            };
            let blocks = parse_html_paragraphs(html_src);
            if blocks.is_empty() {
                prose = prose.child(empty_state(
                    "Empty chapter",
                    "No readable text blocks found in this chapter.",
                    t,
                ));
            } else {
                let line_px = prefs.font_size * prefs.line_height;
                for block in blocks {
                    prose = prose.child(
                        div()
                            .text_size(px(prefs.font_size))
                            .line_height(px(line_px))
                            .text_color(fg)
                            .child(SharedString::from(block)),
                    );
                }
            }
        }
        canvas = canvas.child(prose);
        root = root.child(canvas);

        // Optional TOC overlay panel
        if !d.reader_hud_hidden && d.reader_show_toc {
            let mut toc = div()
                .id("nr-toc-panel")
                .absolute()
                .top(px(64.0))
                .right(px(16.0))
                .w(px(320.0))
                .max_h(px(460.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(12.0))
                .rounded(px(16.0))
                .bg(t.surface_container_high)
                .border_1()
                .border_color(t.outline_variant);
            if let Some(ref work) = d.novel_work {
                for ch in &work.chapters {
                    let cidx = ch.index;
                    let active = cidx == chapter_idx;
                    let label = if ch.title.is_empty() {
                        format!("Chapter {}", cidx + 1)
                    } else {
                        ch.title.clone()
                    };
                    toc = toc.child(
                        filter_chip(format!("ntoc-{cidx}"), label, active, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.nav.data.reader_show_toc = false;
                                this.navigate(
                                    Route::ReaderNovel {
                                        work_id,
                                        chapter_idx: cidx,
                                    },
                                    cx,
                                );
                            }),
                        ),
                    );
                }
            }
            root = root.child(toc);
        }

        // Optional Typography Settings overlay panel
        if !d.reader_hud_hidden && d.reader_show_settings {
            let mut presets = div().flex().flex_wrap().gap(px(6.0));
            for p in ReaderSurfacePreset::ALL {
                presets = presets.child(
                    filter_chip(format!("npreset-{:?}", p), p.label(), prefs.preset == p, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.data.novel_prefs.preset = p;
                            cx.notify();
                        })),
                );
            }
            root = root.child(
                div()
                    .id("nr-settings-panel")
                    .absolute()
                    .top(px(64.0))
                    .right(px(16.0))
                    .w(px(340.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .p(px(16.0))
                    .rounded(px(16.0))
                    .bg(t.surface_container_high)
                    .border_1()
                    .border_color(t.outline_variant)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.on_surface)
                            .child("Reading Surface"),
                    )
                    .child(presets)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(format!(
                                        "Font size: {} px",
                                        prefs.font_size as i32
                                    ))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.0))
                                    .child(outlined_btn("nr-fs-dec", "A−", t).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.nav.data.novel_prefs.font_size =
                                                (this.nav.data.novel_prefs.font_size - 2.0)
                                                    .clamp(14.0, 28.0);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(outlined_btn("nr-fs-inc", "A+", t).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.nav.data.novel_prefs.font_size =
                                                (this.nav.data.novel_prefs.font_size + 2.0)
                                                    .clamp(14.0, 28.0);
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(format!(
                                        "Line height: {:.2}",
                                        prefs.line_height
                                    ))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.0))
                                    .child(outlined_btn("nr-lh-dec", "−", t).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.nav.data.novel_prefs.line_height =
                                                (this.nav.data.novel_prefs.line_height - 0.1)
                                                    .clamp(1.3, 2.1);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(outlined_btn("nr-lh-inc", "+", t).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.nav.data.novel_prefs.line_height =
                                                (this.nav.data.novel_prefs.line_height + 0.1)
                                                    .clamp(1.3, 2.1);
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    ),
            );
        }

        // Bottom floating pill HUD
        if !d.reader_hud_hidden {
            let pct = (((chapter_idx + 1) as f64 / total_chapters as f64) * 100.0).round() as i64;
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .px(px(14.0))
                            .py(px(8.0))
                            .rounded(px(999.0))
                            .bg(t.surface_container_high)
                            .border_1()
                            .border_color(t.outline_variant)
                            .child(
                                tonal_btn("nr-prev", "‹ Prev", t).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if chapter_idx > 0 {
                                            this.navigate(
                                                Route::ReaderNovel {
                                                    work_id,
                                                    chapter_idx: chapter_idx - 1,
                                                },
                                                cx,
                                            );
                                        }
                                    },
                                )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(format!(
                                        "Chapter {} / {} · {}%",
                                        chapter_idx + 1,
                                        total_chapters,
                                        pct
                                    ))),
                            )
                            .child(
                                tonal_btn("nr-next", "Next ›", t).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if chapter_idx + 1 < total_chapters {
                                            this.navigate(
                                                Route::ReaderNovel {
                                                    work_id,
                                                    chapter_idx: chapter_idx + 1,
                                                },
                                                cx,
                                            );
                                        }
                                    },
                                )),
                            ),
                    ),
            );
        }

        root
    }

    /// Fullscreen immersive Fixed-Page Manga / Comic Reader view.
    pub(crate) fn render_reader_manga(
        &self,
        work_id: i64,
        page_idx: i64,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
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
        let total = pages.len().max(1) as i64;
        let cur = page_idx.clamp(0, total - 1);

        // Prefetch current + next 2 pages through the headless core cover cache.
        for offset in 0..3i64 {
            if let Some(entry) = pages.get((cur + offset) as usize) {
                let _ = self.bridge.cover_path(Some(&entry.url));
            }
        }

        let mut root = div()
            .id("reader-manga-stage")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.surface_container_lowest)
            .text_color(t.on_surface);

        if !d.reader_hud_hidden {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(t.surface_container)
                    .border_b_1()
                    .border_color(t.outline_variant)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                outlined_btn("mr-back-btn", "← Back", t).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.navigate(Route::ReadWork { id: work_id }, cx);
                                    },
                                )),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(title)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                filter_chip(
                                    "mr-mode-btn",
                                    if d.manga_webtoon {
                                        "Webtoon"
                                    } else {
                                        "Single Page"
                                    },
                                    d.manga_webtoon,
                                    t,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.nav.data.manga_webtoon = !this.nav.data.manga_webtoon;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(outlined_btn("mr-zout", "−", t).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.nav.data.manga_zoom =
                                        (this.nav.data.manga_zoom - 0.15).clamp(0.5, 2.0);
                                    cx.notify();
                                },
                            )))
                            .child(outlined_btn("mr-zin", "+", t).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.nav.data.manga_zoom =
                                        (this.nav.data.manga_zoom + 0.15).clamp(0.5, 2.0);
                                    cx.notify();
                                },
                            ))),
                    ),
            );
        }

        // Main manga canvas — clicking toggles floating HUD
        let mut canvas = div()
            .id("mr-canvas")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .p(px(12.0))
            .on_click(cx.listener(|this, _, _, cx| {
                this.nav.data.reader_hud_hidden = !this.nav.data.reader_hud_hidden;
                cx.notify();
            }));

        if d.loading {
            canvas = canvas.child(loading_state("Loading pages…", t));
        } else if let Some(ref err) = d.error {
            canvas = canvas.child(error_state("Failed to load manga", err, t));
        } else if d.manga_webtoon {
            let width_px = (780.0 * d.manga_zoom).clamp(320.0, 1400.0);
            for (idx, p) in pages.iter().take(40).enumerate() {
                if let Some(local) = self.bridge.cover_path(Some(&p.url)) {
                    canvas = canvas.child(
                        div()
                            .id(SharedString::from(format!("mwt-{idx}")))
                            .w(px(width_px))
                            .mb(px(6.0))
                            .child(img(local).w(px(width_px)).object_fit(ObjectFit::Contain)),
                    );
                }
            }
        } else if let Some(entry) = pages.get(cur as usize) {
            let width_px = (820.0 * d.manga_zoom).clamp(320.0, 1500.0);
            if let Some(local) = self.bridge.cover_path(Some(&entry.url)) {
                canvas = canvas.child(img(local).w(px(width_px)).object_fit(ObjectFit::Contain));
            } else {
                canvas = canvas.child(loading_state("Fetching page image…", t));
            }
        }
        root = root.child(canvas);

        if !d.reader_hud_hidden {
            let pct = (((cur + 1) as f64 / total as f64) * 100.0).round() as i64;
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .px(px(14.0))
                            .py(px(8.0))
                            .rounded(px(999.0))
                            .bg(t.surface_container_high)
                            .border_1()
                            .border_color(t.outline_variant)
                            .child(
                                tonal_btn("mr-prev", "‹ Prev", t).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if cur > 0 {
                                            this.set_manga_page(work_id, cur - 1, total, cx);
                                        }
                                    },
                                )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(format!(
                                        "Page {} / {} · {}%",
                                        cur + 1,
                                        total,
                                        pct
                                    ))),
                            )
                            .child(
                                tonal_btn("mr-next", "Next ›", t).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if cur + 1 < total {
                                            this.set_manga_page(work_id, cur + 1, total, cx);
                                        }
                                    },
                                )),
                            ),
                    ),
            );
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
        self.nav.route = Route::ReaderManga {
            work_id,
            page_idx: next_page,
        };
        let pct = ((next_page + 1) as f64 / total.max(1) as f64) * 100.0;
        self.bridge.send(UiRequest::UpdateReadProgress {
            work_id,
            chapter_idx: None,
            page: Some(next_page),
            pct: Some(pct),
            completed: Some(next_page + 1 >= total),
        });
        cx.notify();
    }
}

/// Clean HTML-to-paragraph extractor for the native GPUI Novel Reader.
fn parse_html_paragraphs(html: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current = String::new();
    let mut in_tag = false;
    let mut tag_buf = String::new();

    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag_buf.clear();
            }
            '>' => {
                in_tag = false;
                let tag = tag_buf
                    .trim()
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    tag.as_str(),
                    "p" | "div" | "br" | "h1" | "h2" | "h3" | "h4" | "li" | "blockquote" | "hr"
                ) {
                    let trimmed = decode_entities(&current).trim().to_owned();
                    if !trimmed.is_empty() {
                        blocks.push(trimmed);
                    }
                    current.clear();
                }
            }
            _ if in_tag => tag_buf.push(ch),
            _ => current.push(ch),
        }
    }
    let tail = decode_entities(&current).trim().to_owned();
    if !tail.is_empty() {
        blocks.push(tail);
    }
    blocks
}

fn decode_entities(raw: &str) -> String {
    raw.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&rsquo;", "’")
        .replace("&lsquo;", "‘")
        .replace("&rdquo;", "”")
        .replace("&ldquo;", "“")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
}
