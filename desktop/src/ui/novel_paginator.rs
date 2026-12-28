//! Pure deterministic paginator, layout geometry, and HUD math for the Novel Reader.
//!
//! Direct port of Android `NovelPaginator.kt`, `NovelLayout.kt`, and `NovelHudLogic.kt`.

use crate::ui::novel_blocks::{NovelAnchor, NovelBlock, NovelPage, PageSlice};
use crate::ui::novel_prefs::NovelReaderPrefs;

/// Typography/viewport geometry inputs for [`paginate`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageGeometry {
    pub content_width: f32,
    pub content_height: f32,
    pub font_size: f32,
    pub line_height_mult: f32,
    pub avg_char_width_em: f32,
    pub paragraph_spacing: f32,
    pub heading_line_scale: f32,
}

impl Default for PageGeometry {
    fn default() -> Self {
        Self {
            content_width: 680.0,
            content_height: 620.0,
            font_size: NovelReaderPrefs::DEFAULT_FONT_SIZE,
            line_height_mult: 1.55,
            avg_char_width_em: 0.52,
            paragraph_spacing: 14.0,
            heading_line_scale: 1.45,
        }
    }
}

impl PageGeometry {
    #[must_use]
    pub fn line_height(self) -> f32 {
        (self.font_size * self.line_height_mult).max(8.0)
    }

    #[must_use]
    pub fn chars_per_line(self) -> usize {
        let denom = (self.font_size * self.avg_char_width_em).max(1.0);
        (self.content_width / denom).floor().max(8.0) as usize
    }

    #[must_use]
    pub fn lines_per_page(self) -> f32 {
        (self.content_height / self.line_height()).max(2.0)
    }

    #[must_use]
    pub fn paragraph_gap_lines(self) -> f32 {
        (self.paragraph_spacing / self.line_height()).max(0.0)
    }

    /// Build geometry from a desktop viewport and active [`NovelReaderPrefs`].
    #[must_use]
    pub fn from_viewport(viewport_w: f32, viewport_h: f32, prefs: NovelReaderPrefs) -> Self {
        let clean = prefs.clamped();
        let avail_w = (viewport_w - clean.margin.horizontal_inset_px() * 2.0)
            .min(clean.margin.max_width_px())
            .max(160.0);
        let avail_h = (viewport_h - 196.0).max(160.0);
        Self {
            content_width: avail_w,
            content_height: avail_h,
            font_size: clean.font_size,
            line_height_mult: clean.line_height,
            ..Self::default()
        }
    }
}

/// Output of [`paginate`].
#[derive(Debug, Clone, PartialEq)]
pub struct PaginationResult {
    pub pages: Vec<NovelPage>,
    pub geometry: PageGeometry,
}

impl PaginationResult {
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}

/// Illustration sizing invariants (matching Android `NovelImageLayout`).
pub mod image_layout {
    pub const PLACEHOLDER_ASPECT_RATIO: f32 = 1.5;
    pub const MIN_ASPECT_RATIO: f32 = 1.0 / 50.0;
    pub const MAX_ASPECT_RATIO: f32 = 50.0;

    #[must_use]
    pub fn aspect_ratio(width: i32, height: i32) -> Option<f32> {
        if width <= 0 || height <= 0 {
            return None;
        }
        Some((width as f32 / height as f32).clamp(MIN_ASPECT_RATIO, MAX_ASPECT_RATIO))
    }
}

/// HUD navigation helpers (matching Android `NovelHudLogic`).
pub mod hud {
    pub const SCROLL_STEP_PX: f32 = 580.0;

    #[must_use]
    pub fn paged_prev_target(current_page: usize) -> Option<usize> {
        current_page.checked_sub(1)
    }

    #[must_use]
    pub fn paged_next_target(current_page: usize, page_count: usize) -> Option<usize> {
        (current_page + 1 < page_count).then_some(current_page + 1)
    }

    #[must_use]
    pub fn prev_enabled(scroll_mode: bool, current_page: usize, can_prev_chapter: bool) -> bool {
        if scroll_mode {
            can_prev_chapter
        } else {
            current_page > 0 || can_prev_chapter
        }
    }

    #[must_use]
    pub fn next_enabled(
        scroll_mode: bool,
        current_page: usize,
        page_count: usize,
        can_next_chapter: bool,
    ) -> bool {
        if scroll_mode {
            can_next_chapter
        } else {
            current_page + 1 < page_count || can_next_chapter
        }
    }
}

/// Deterministic greedy word-boundary paginator matching Android `NovelPaginator`.
#[must_use]
pub fn paginate(blocks: &[NovelBlock], geometry: PageGeometry) -> PaginationResult {
    if blocks.is_empty() {
        return PaginationResult {
            pages: Vec::new(),
            geometry,
        };
    }

    let lines_per_page = geometry.lines_per_page();
    let chars_per_line = geometry.chars_per_line();
    let gap = geometry.paragraph_gap_lines().min(lines_per_page * 0.25);

    let mut pages: Vec<NovelPage> = Vec::new();
    let mut current: Vec<PageSlice> = Vec::new();
    let mut used: f32 = 0.0;

    let flush = |pages: &mut Vec<NovelPage>, current: &mut Vec<PageSlice>, used: &mut f32| {
        if !current.is_empty() {
            let first = current[0];
            pages.push(NovelPage {
                slices: std::mem::take(current),
                start_block: first.block_index,
                start_char: first.start_char,
            });
        }
        *used = 0.0;
    };

    let append_text = |text: &str,
                       block_index: usize,
                       cpl: usize,
                       line_weight: f32,
                       pages: &mut Vec<NovelPage>,
                       current: &mut Vec<PageSlice>,
                       used: &mut f32| {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return;
        }
        let safe_cpl = cpl.max(4);
        let weight = line_weight.min(lines_per_page);
        let mut cursor = 0usize;
        let mut first_chunk = true;

        while cursor < chars.len() {
            if first_chunk {
                if *used > 0.0 && *used + gap + weight > lines_per_page {
                    flush(pages, current, used);
                } else if *used > 0.0 {
                    *used += gap;
                }
                first_chunk = false;
            }
            let mut remaining = lines_per_page - *used;
            if remaining < weight {
                flush(pages, current, used);
                remaining = lines_per_page;
            }
            let max_lines = (remaining / weight).floor().max(1.0) as usize;
            let max_chars = max_lines.saturating_mul(safe_cpl).max(1);
            let mut end = (cursor + max_chars).min(chars.len());
            if end < chars.len() && max_chars > 4 {
                let search_start = (cursor + 1).max(cursor + (max_chars * 3) / 4);
                let mut i = end;
                while i > search_start {
                    if chars[i - 1].is_whitespace() {
                        end = i - 1;
                        break;
                    }
                    i -= 1;
                }
            }
            let slice_end = end.max(cursor + 1);
            current.push(PageSlice {
                block_index,
                start_char: cursor,
                end_char: slice_end,
            });
            let slice_len = slice_end - cursor;
            *used += ((slice_len as f32) / (safe_cpl as f32)).ceil() * weight;
            cursor = slice_end;
            if *used >= lines_per_page - 0.0001 && cursor < chars.len() {
                flush(pages, current, used);
            }
        }
    };

    for (block_index, block) in blocks.iter().enumerate() {
        match block {
            NovelBlock::Divider => {
                let weight = 1.5_f32.min(lines_per_page);
                if used > 0.0 && used + weight > lines_per_page {
                    flush(&mut pages, &mut current, &mut used);
                }
                used += weight;
            }
            NovelBlock::Image { .. } => {
                flush(&mut pages, &mut current, &mut used);
                pages.push(NovelPage {
                    slices: vec![PageSlice {
                        block_index,
                        start_char: 0,
                        end_char: 1,
                    }],
                    start_block: block_index,
                    start_char: 0,
                });
            }
            NovelBlock::Paragraph { text, .. } => {
                append_text(
                    text,
                    block_index,
                    chars_per_line,
                    1.0,
                    &mut pages,
                    &mut current,
                    &mut used,
                );
            }
            NovelBlock::Heading { text, .. } => {
                let cpl = ((chars_per_line as f32) / geometry.heading_line_scale)
                    .floor()
                    .max(8.0) as usize;
                append_text(
                    text,
                    block_index,
                    cpl,
                    geometry.heading_line_scale,
                    &mut pages,
                    &mut current,
                    &mut used,
                );
            }
            NovelBlock::Quote { text, .. } => {
                let cpl = ((chars_per_line as f32) * 0.9).floor().max(8.0) as usize;
                append_text(
                    text,
                    block_index,
                    cpl,
                    1.0,
                    &mut pages,
                    &mut current,
                    &mut used,
                );
            }
            NovelBlock::Preformatted { text } => {
                let cpl = ((chars_per_line as f32) * 0.78).floor().max(8.0) as usize;
                append_text(
                    text,
                    block_index,
                    cpl,
                    1.0,
                    &mut pages,
                    &mut current,
                    &mut used,
                );
            }
            NovelBlock::ListItem { text, .. } => {
                let cpl = ((chars_per_line as f32) * 0.94).floor().max(8.0) as usize;
                append_text(
                    text,
                    block_index,
                    cpl,
                    1.0,
                    &mut pages,
                    &mut current,
                    &mut used,
                );
            }
            NovelBlock::Table { rows, .. } => {
                let est = (rows.len() as f32 + 1.5).min(lines_per_page);
                if used > 0.0 && used + est > lines_per_page {
                    flush(&mut pages, &mut current, &mut used);
                }
                current.push(PageSlice {
                    block_index,
                    start_char: 0,
                    end_char: 1,
                });
                used += est;
            }
        }
    }
    flush(&mut pages, &mut current, &mut used);
    if pages.is_empty() {
        pages.push(NovelPage {
            slices: Vec::new(),
            start_block: 0,
            start_char: 0,
        });
    }
    PaginationResult { pages, geometry }
}

/// Find the page containing a content anchor (`block_idx`, `char_offset`).
#[must_use]
pub fn page_for_anchor(pages: &[NovelPage], block_idx: usize, char_offset: usize) -> usize {
    if pages.is_empty() {
        return 0;
    }
    let mut fallback = 0usize;
    let mut max_block_seen: Option<usize> = None;

    for (page_index, page) in pages.iter().enumerate() {
        for slice in &page.slices {
            if slice.block_index == block_idx
                && char_offset >= slice.start_char
                && char_offset < slice.end_char
            {
                return page_index;
            }
            if slice.block_index == block_idx
                && char_offset >= slice.end_char
                && slice.start_char < slice.end_char
            {
                fallback = page_index;
            }
            if slice.block_index > block_idx {
                return page_index;
            }
            max_block_seen = Some(
                max_block_seen
                    .map(|m| m.max(slice.block_index))
                    .unwrap_or(slice.block_index),
            );
        }
    }
    if max_block_seen.is_some_and(|m| block_idx > m) {
        return pages.len().saturating_sub(1);
    }
    fallback.min(pages.len().saturating_sub(1))
}

/// Content anchor for the start of `page_index`.
#[must_use]
pub fn anchor_for_page(pages: &[NovelPage], page_index: usize) -> NovelAnchor {
    if pages.is_empty() {
        return NovelAnchor::default();
    }
    let safe = page_index.min(pages.len() - 1);
    match pages[safe].slices.first() {
        Some(slice) => NovelAnchor {
            block_idx: slice.block_index,
            char_offset: slice.start_char,
            page_idx: safe,
        },
        None => NovelAnchor {
            block_idx: 0,
            char_offset: 0,
            page_idx: safe,
        },
    }
}

/// Chapter completion fraction (`0.0..=1.0`) for `page_index`.
#[must_use]
pub fn progress_for_page(pages: &[NovelPage], page_index: usize) -> f64 {
    if pages.is_empty() {
        return 0.0;
    }
    let safe = page_index.min(pages.len() - 1);
    (((safe + 1) as f64) / (pages.len() as f64)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::novel_blocks::InlineSpan;

    fn para(s: &str) -> NovelBlock {
        NovelBlock::Paragraph {
            text: s.to_owned(),
            spans: vec![InlineSpan::Plain(s.to_owned())],
        }
    }

    #[test]
    fn satisfies_all_android_paginator_invariants() {
        let long_text = "word ".repeat(300);
        let blocks = vec![
            para("Intro paragraph with enough text to test ordering."),
            NovelBlock::Image {
                src: "/img/1.jpg".to_owned(),
                alt: "Illustration".to_owned(),
            },
            para(long_text.trim()),
            NovelBlock::Divider,
            para("Closing lines."),
        ];
        let geo = PageGeometry {
            content_width: 420.0,
            content_height: 360.0,
            ..PageGeometry::default()
        };
        let res = paginate(&blocks, geo);
        assert!(!res.pages.is_empty());

        // 1. Every page is non-empty.
        assert!(res.pages.iter().all(|p| !p.is_empty()));

        // 2. Every image block occupies its own single-slice page.
        let img_pages: Vec<_> = res
            .pages
            .iter()
            .filter(|p| p.slices.iter().any(|s| s.block_index == 1))
            .collect();
        assert_eq!(img_pages.len(), 1);
        assert_eq!(img_pages[0].slices.len(), 1);

        // 3. Every character of long text block 2 appears exactly once in order.
        let mut cursor = 0usize;
        for page in &res.pages {
            for slice in &page.slices {
                if slice.block_index == 2 {
                    assert_eq!(slice.start_char, cursor);
                    cursor = slice.end_char;
                }
            }
        }
        assert_eq!(cursor, blocks[2].text().chars().count());

        // 4. Long block splits across multiple pages.
        let block2_pages = res
            .pages
            .iter()
            .filter(|p| p.slices.iter().any(|s| s.block_index == 2))
            .count();
        assert!(block2_pages > 1);

        // 5. Shrinking viewport never decreases page count.
        let small = PageGeometry {
            content_width: 280.0,
            content_height: 240.0,
            ..geo
        };
        let small_res = paginate(&blocks, small);
        assert!(small_res.page_count() >= res.page_count());

        // Anchor round-trip.
        let mid_page = res.page_count() / 2;
        let anchor = anchor_for_page(&res.pages, mid_page);
        assert_eq!(
            page_for_anchor(&res.pages, anchor.block_idx, anchor.char_offset),
            mid_page
        );
    }
}
