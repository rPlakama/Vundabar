//! Android-parity Reflowable Novel Reader (`NovelBlocks`, `NovelPaginator`,
//! `NovelReaderPrefs`, `NovelHudLogic`, `NovelImageView` ported to GPUI).

use gpui::{
    Context, FontStyle, FontWeight, HighlightStyle, ObjectFit, SharedString, StyledText,
    UnderlineStyle, Window, div, img, prelude::*, px, rgb,
};
use vundabar_types::CreateBookmarkRequest;

use crate::protocol::UiRequest;
use crate::ui::components::{
    empty_state, error_state_with_action, filter_chip, loading_state, outlined_btn, tonal_btn,
};
use crate::ui::novel_blocks::{InlineSpan, NovelBlock, parse_novel_html, slice_chars};
use crate::ui::novel_paginator::{PageGeometry, anchor_for_page, paginate, progress_for_page};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;
use crate::ui::views_reader_shared::{
    NOVEL_PILL_MAX_WIDTH_PX, image_status_card, reader_hud_pill, reader_nav_btn, reader_top_chrome,
};

impl ShellView {
    pub(crate) fn render_reader_novel(
        &self,
        work_id: i64,
        chapter_idx: i64,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let prefs = d.novel_prefs.clamped();
        let (bg, fg, muted) = prefs
            .preset
            .colors()
            .map(|(b, f, m)| (rgb(b), rgb(f), rgb(m)))
            .unwrap_or((
                t.surface_container_lowest,
                t.on_surface,
                t.on_surface_variant,
            ));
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

        let html_src = d.novel_chapter.as_ref().map(|ch| {
            if d.reader_show_original {
                ch.original_html.as_deref().unwrap_or(&ch.html)
            } else {
                &ch.html
            }
        });
        let res_base = d
            .novel_chapter
            .as_ref()
            .and_then(|ch| ch.resources_base.as_deref());
        let blocks = html_src
            .map(|h| parse_novel_html(h, work_id, res_base))
            .unwrap_or_default();

        let vp = window.viewport_size();
        let geo = PageGeometry::from_viewport(f32::from(vp.width), f32::from(vp.height), prefs);
        let paginated = paginate(&blocks, geo);
        let page_count = paginated.page_count().max(1);
        let cur_page = d.novel_page_idx.min(page_count.saturating_sub(1));

        let mut root = div()
            .id("reader-novel-stage")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg);

        // Top HUD
        if !d.reader_hud_hidden {
            let mut top_actions = div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(outlined_btn("nr-find-btn", "Find", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.nav.data.reader_show_search = !this.nav.data.reader_show_search;
                        cx.notify();
                    },
                )))
                .child(
                    tonal_btn("nr-typo-btn", "Aa Settings", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.nav.data.reader_show_settings =
                                !this.nav.data.reader_show_settings;
                            this.nav.data.reader_show_drawer = false;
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
            let back = outlined_btn("nr-back-btn", "← Back", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(Route::ReadWork { id: work_id }, cx);
                }))
                .into_any_element();
            let sub = if prefs.scroll_mode {
                format!(
                    "Ch. {} / {} · {}",
                    chapter_idx + 1,
                    total_chapters,
                    ch_title
                )
            } else {
                format!(
                    "Ch. {} / {} · Page {} / {} · {}",
                    chapter_idx + 1,
                    total_chapters,
                    cur_page + 1,
                    page_count,
                    ch_title
                )
            };
            root = root.child(reader_top_chrome(back, &title, &sub, top_actions, t));
        }

        // In-chapter search bar
        if !d.reader_hud_hidden && d.reader_show_search {
            let needle = d.reader_search_query.to_ascii_lowercase();
            let match_count = if needle.is_empty() {
                0
            } else {
                blocks
                    .iter()
                    .filter(|b| b.text().to_ascii_lowercase().contains(&needle))
                    .count()
            };
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .bg(t.surface_container_low)
                    .border_b_1()
                    .border_color(t.outline_variant)
                    .child(self.reader_find.render_box(
                        "nr-find-input",
                        true,
                        window,
                        t,
                        |this, ev, _, cx| {
                            let _ = this.reader_find.handle_key_down(ev, cx);
                            this.nav.data.reader_search_query = this.reader_find.value.clone();
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child(SharedString::from(format!("{match_count} matches"))),
                    )
                    .child(outlined_btn("nr-find-close", "×", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.nav.data.reader_show_search = false;
                            cx.notify();
                        },
                    ))),
            );
        }

        // Main reading canvas (click toggles HUD)
        let mut canvas = div()
            .id("nr-canvas")
            .flex_1()
            .overflow_y_scroll()
            .px(px(prefs.margin.horizontal_inset_px()))
            .py(px(24.0))
            .on_click(cx.listener(|this, _, _, cx| {
                this.nav.data.reader_hud_hidden = !this.nav.data.reader_hud_hidden;
                this.nav.data.reader_show_drawer = false;
                this.nav.data.reader_show_settings = false;
                cx.notify();
            }));

        if d.loading {
            canvas = canvas.child(loading_state("Loading chapter…", t));
        } else if let Some(ref err) = d.error {
            let retry = outlined_btn("nr-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.load_novel_chapter(work_id, chapter_idx, cx);
                }))
                .into_any_element();
            canvas = canvas.child(error_state_with_action(
                "Failed to load chapter",
                err,
                Some(retry),
                t,
            ));
        } else if blocks.is_empty() {
            canvas = canvas.child(empty_state(
                "Empty chapter",
                "No readable blocks found in this chapter.",
                t,
            ));
        } else if prefs.scroll_mode {
            let mut prose = div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(prefs.margin.max_width_px()))
                .mx_auto()
                .gap(px(14.0))
                .pb(px(108.0));
            for (idx, block) in blocks.iter().enumerate() {
                let highlighted = !d.reader_search_query.is_empty()
                    && block
                        .text()
                        .to_ascii_lowercase()
                        .contains(&d.reader_search_query.to_ascii_lowercase());
                prose = prose.child(self.render_novel_block(
                    idx,
                    block,
                    None,
                    prefs.font_size,
                    prefs.font_size * prefs.line_height,
                    fg,
                    muted,
                    highlighted,
                    t,
                ));
            }
            canvas = canvas.child(prose);
        } else {
            // Paginated mode (1-page or 2-column spread)
            let render_page_box = |page_idx: usize| -> gpui::Div {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .max_w(px(prefs.margin.max_width_px()))
                    .mx_auto()
                    .gap(px(12.0))
                    .pb(px(96.0));
                if let Some(pg) = paginated.pages.get(page_idx) {
                    for slice in &pg.slices {
                        if let Some(block) = blocks.get(slice.block_index) {
                            let slice_opt = Some((slice.start_char, slice.end_char));
                            col = col.child(self.render_novel_block(
                                slice.block_index,
                                block,
                                slice_opt,
                                prefs.font_size,
                                prefs.font_size * prefs.line_height,
                                fg,
                                muted,
                                false,
                                t,
                            ));
                        }
                    }
                }
                col
            };
            if prefs.two_column_spread && cur_page + 1 < page_count {
                canvas = canvas.child(
                    div()
                        .flex()
                        .gap(px(40.0))
                        .w_full()
                        .max_w(px(prefs.margin.max_width_px() * 2.0 + 40.0))
                        .mx_auto()
                        .child(render_page_box(cur_page))
                        .child(render_page_box(cur_page + 1)),
                );
            } else {
                canvas = canvas.child(render_page_box(cur_page));
            }
        }
        root = root.child(canvas);

        // Drawer (TOC / Bookmarks / Annotations)
        if !d.reader_hud_hidden && d.reader_show_drawer {
            root = root.child(self.render_novel_drawer(
                work_id,
                chapter_idx,
                cur_page,
                &paginated.pages,
                t,
                cx,
            ));
        }

        // Settings sheet (exact Android presets, fonts, margins, steppers, mode)
        if !d.reader_hud_hidden && d.reader_show_settings {
            root = root.child(self.render_novel_settings(t, cx));
        }

        // Bottom 6-slot floating pill (Android NovelHudMetrics parity)
        if !d.reader_hud_hidden {
            let can_prev = (!prefs.scroll_mode && cur_page > 0) || chapter_idx > 0;
            let can_next = (!prefs.scroll_mode && cur_page + 1 < page_count)
                || chapter_idx + 1 < total_chapters;
            let step = if prefs.two_column_spread && !prefs.scroll_mode {
                2
            } else {
                1
            };
            let pages_for_prev = paginated.pages.clone();
            let pages_for_next = paginated.pages.clone();
            let pages_for_bm = paginated.pages.clone();

            let pill_content = div()
                .child(
                    reader_nav_btn("nr-prev", "‹ Prev", can_prev, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if !this.nav.data.novel_prefs.scroll_mode && cur_page > 0 {
                                let target = cur_page.saturating_sub(step);
                                this.set_novel_page(
                                    work_id,
                                    chapter_idx,
                                    target,
                                    &pages_for_prev,
                                    total_chapters,
                                    cx,
                                );
                            } else if chapter_idx > 0 {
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
                    tonal_btn(
                        "nr-mode",
                        if prefs.scroll_mode { "Scroll" } else { "Paged" },
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.nav.data.novel_prefs.scroll_mode =
                            !this.nav.data.novel_prefs.scroll_mode;
                        this.persist_prefs();
                        cx.notify();
                    })),
                )
                .child(outlined_btn("nr-toc-btn", "TOC", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.nav.data.reader_show_drawer = !this.nav.data.reader_show_drawer;
                        this.nav.data.reader_show_settings = false;
                        cx.notify();
                    },
                )))
                .child(
                    outlined_btn("nr-bm-add", "Bookmark", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let anchor = anchor_for_page(&pages_for_bm, cur_page);
                            let pct = progress_for_page(&pages_for_bm, cur_page);
                            this.bridge.send(UiRequest::CreateReadBookmark {
                                work_id,
                                req: CreateBookmarkRequest {
                                    chapter_idx: Some(chapter_idx),
                                    block_idx: Some(anchor.block_idx as i64),
                                    char_offset: Some(anchor.char_offset as i64),
                                    pct: Some(pct),
                                    label: Some(format!(
                                        "Ch.{} p.{}",
                                        chapter_idx + 1,
                                        cur_page + 1
                                    )),
                                },
                            });
                            this.bridge.set_toast("Bookmark saved");
                            this.load_reader_extras(work_id, cx);
                        },
                    )),
                )
                .child(
                    reader_nav_btn("nr-next", "Next ›", can_next, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if !this.nav.data.novel_prefs.scroll_mode
                                && cur_page + step < page_count
                            {
                                let target = (cur_page + step).min(page_count.saturating_sub(1));
                                this.set_novel_page(
                                    work_id,
                                    chapter_idx,
                                    target,
                                    &pages_for_next,
                                    total_chapters,
                                    cx,
                                );
                            } else if chapter_idx + 1 < total_chapters {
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
                );
            root = root.child(reader_hud_pill(NOVEL_PILL_MAX_WIDTH_PX, pill_content, t));
        }

        root
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "block renderer takes typography and slice context"
    )]
    fn render_novel_block(
        &self,
        _idx: usize,
        block: &NovelBlock,
        slice: Option<(usize, usize)>,
        font_size: f32,
        line_px: f32,
        fg: gpui::Rgba,
        muted: gpui::Rgba,
        highlighted: bool,
        t: DesktopTheme,
    ) -> gpui::Div {
        let mut wrapper = div().w_full();
        if highlighted {
            wrapper = wrapper
                .bg(t.secondary_container)
                .rounded(px(6.0))
                .px(px(6.0));
        }
        match block {
            NovelBlock::Divider => wrapper
                .py(px(10.0))
                .flex()
                .justify_center()
                .child(div().w(px(120.0)).h(px(1.0)).bg(t.outline_variant)),
            NovelBlock::Image { src, alt } => {
                let alt_lbl = if alt.is_empty() { "Illustration" } else { alt };
                if let Some(local) = self.bridge.cover_path(Some(src)) {
                    wrapper.flex().justify_center().py(px(8.0)).child(
                        img(local)
                            .max_w_full()
                            .max_h(px(620.0))
                            .object_fit(ObjectFit::Contain),
                    )
                } else {
                    wrapper
                        .flex()
                        .justify_center()
                        .py(px(12.0))
                        .child(image_status_card(alt_lbl, "Loading illustration…", t))
                }
            }
            NovelBlock::Heading { level, text, .. } => {
                let shown = slice
                    .map(|(s, e)| slice_chars(text, s, e).to_owned())
                    .unwrap_or_else(|| text.clone());
                let size = match level {
                    1 => font_size * 1.65,
                    2 => font_size * 1.4,
                    3 => font_size * 1.2,
                    _ => font_size * 1.1,
                };
                wrapper
                    .text_size(px(size))
                    .font_weight(FontWeight::BOLD)
                    .text_color(fg)
                    .pt(px(6.0))
                    .child(SharedString::from(shown))
            }
            NovelBlock::Quote { text, .. } => {
                let shown = slice
                    .map(|(s, e)| slice_chars(text, s, e).to_owned())
                    .unwrap_or_else(|| text.clone());
                wrapper
                    .pl(px(14.0))
                    .border_l_2()
                    .border_color(t.primary)
                    .text_size(px(font_size * 0.96))
                    .line_height(px(line_px))
                    .text_color(muted)
                    .child(SharedString::from(shown))
            }
            NovelBlock::Preformatted { text } => {
                let shown = slice
                    .map(|(s, e)| slice_chars(text, s, e).to_owned())
                    .unwrap_or_else(|| text.clone());
                wrapper
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(t.surface_container)
                    .text_size(px(font_size * 0.85))
                    .text_color(fg)
                    .child(SharedString::from(shown))
            }
            NovelBlock::ListItem {
                text,
                ordered,
                number,
                ..
            } => {
                let shown = slice
                    .map(|(s, e)| slice_chars(text, s, e).to_owned())
                    .unwrap_or_else(|| text.clone());
                let prefix = if *ordered {
                    format!("{number}. ")
                } else {
                    "• ".to_owned()
                };
                wrapper
                    .pl(px(18.0))
                    .text_size(px(font_size))
                    .line_height(px(line_px))
                    .text_color(fg)
                    .child(SharedString::from(format!("{prefix}{shown}")))
            }
            NovelBlock::Paragraph { text, spans } => {
                let rendered = styled_novel_text(spans, text, slice, t);
                wrapper
                    .text_size(px(font_size))
                    .line_height(px(line_px))
                    .text_color(fg)
                    .child(rendered)
            }
            NovelBlock::Table { headers, rows } => {
                let mut tbl = wrapper
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(t.outline_variant)
                    .rounded(px(8.0))
                    .overflow_hidden();
                if !headers.is_empty() {
                    let mut hrow = div()
                        .flex()
                        .bg(t.surface_container)
                        .p(px(6.0))
                        .gap(px(10.0));
                    for h in headers {
                        hrow = hrow.child(
                            div()
                                .flex_1()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .child(SharedString::from(h.clone())),
                        );
                    }
                    tbl = tbl.child(hrow);
                }
                for r in rows {
                    let mut drow = div()
                        .flex()
                        .border_t_1()
                        .border_color(t.outline_variant)
                        .p(px(6.0))
                        .gap(px(10.0));
                    for cell in r {
                        drow = drow.child(
                            div()
                                .flex_1()
                                .text_xs()
                                .child(SharedString::from(cell.clone())),
                        );
                    }
                    tbl = tbl.child(drow);
                }
                tbl
            }
        }
    }

    pub(crate) fn set_novel_page(
        &mut self,
        work_id: i64,
        chapter_idx: i64,
        page_idx: usize,
        pages: &[crate::ui::novel_blocks::NovelPage],
        total_chapters: i64,
        cx: &mut Context<Self>,
    ) {
        self.nav.data.novel_page_idx = page_idx;
        let anchor = anchor_for_page(pages, page_idx);
        let ch_frac = progress_for_page(pages, page_idx);
        let overall = ((chapter_idx as f64) + ch_frac) / (total_chapters.max(1) as f64);
        self.bridge.send(UiRequest::UpdateReadProgress {
            work_id,
            chapter_idx: Some(chapter_idx),
            block_idx: Some(anchor.block_idx as i64),
            char_offset: Some(anchor.char_offset as i64),
            page: Some(page_idx as i64),
            pct: Some(overall.clamp(0.0, 1.0)),
        });
        cx.notify();
    }
}

fn styled_novel_text(
    spans: &[InlineSpan],
    fallback_text: &str,
    slice: Option<(usize, usize)>,
    t: DesktopTheme,
) -> StyledText {
    if spans.is_empty() {
        let shown = slice
            .map(|(s, e)| slice_chars(fallback_text, s, e).to_owned())
            .unwrap_or_else(|| fallback_text.to_owned());
        return StyledText::new(SharedString::from(shown));
    }
    let (win_start, win_end) = slice.unwrap_or((0, usize::MAX));
    let mut out = String::new();
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    let mut char_cursor = 0usize;

    for sp in spans {
        let raw = sp.text();
        let len = raw.chars().count();
        let sp_start = char_cursor;
        let sp_end = char_cursor + len;
        char_cursor = sp_end;
        if sp_end <= win_start || sp_start >= win_end {
            continue;
        }
        let local_s = win_start.saturating_sub(sp_start);
        let local_e = win_end.saturating_sub(sp_start).min(len);
        let seg = slice_chars(raw, local_s, local_e);
        if seg.is_empty() {
            continue;
        }
        let byte_start = out.len();
        out.push_str(seg);
        let byte_end = out.len();
        let style = match sp {
            InlineSpan::Plain(_) => None,
            InlineSpan::Bold(_) => Some(HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            }),
            InlineSpan::Italic(_) => Some(HighlightStyle {
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            }),
            InlineSpan::BoldItalic(_) => Some(HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            }),
            InlineSpan::Code(_) => Some(HighlightStyle {
                background_color: Some(t.surface_container_high.into()),
                ..Default::default()
            }),
            InlineSpan::Link { .. } => Some(HighlightStyle {
                color: Some(t.primary.into()),
                underline: Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(t.primary.into()),
                    wavy: false,
                }),
                ..Default::default()
            }),
        };
        if let Some(st) = style {
            highlights.push((byte_start..byte_end, st));
        }
    }
    if highlights.is_empty() {
        StyledText::new(SharedString::from(out))
    } else {
        StyledText::new(SharedString::from(out)).with_highlights(highlights)
    }
}
