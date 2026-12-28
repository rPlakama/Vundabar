//! Context-aware keyboard handlers for the **`mpv` Playback Modal**,
//! **Novel Reader**, and **Manga Reader**, plus smart `Esc` layering.
//!
//! Global navigation keys (`1`, `2`, `/`, `Alt+Left`, `Ctrl+R`, `p`, `?`,
//! `Esc`, `Ctrl+Q`) stay bound in `mod.rs`; this module handles modal- and
//! reader-scoped keys only when no text input has focus and no modifier
//! (`Ctrl`/`Alt`/`Meta`) is held.

use gpui::{Context, KeyDownEvent, Window};
use vundabar_types::CreateBookmarkRequest;

use crate::protocol::UiRequest;
use crate::ui::manga_layout::{self as mlayout, hud as mhud};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::state::ModalState;

impl ShellView {
    /// Layered `Esc`: close modal → close reader overlay → exit reader.
    pub(crate) fn handle_escape(&mut self, cx: &mut Context<Self>) {
        if self.nav.data.modal.is_some() {
            self.nav.data.modal = None;
            cx.notify();
            return;
        }
        if self.nav.route.is_immersive() {
            if self.nav.data.reader_show_search
                || self.nav.data.reader_show_settings
                || self.nav.data.reader_show_drawer
            {
                self.nav.data.reader_show_search = false;
                self.nav.data.reader_show_settings = false;
                self.nav.data.reader_show_drawer = false;
                cx.notify();
            } else {
                self.go_back(cx);
            }
        }
    }

    /// Dispatch context-scoped keyboard shortcuts for the `mpv` modal and readers.
    pub(crate) fn handle_context_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.any_input_focused(window) {
            return;
        }
        let mods = &ev.keystroke.modifiers;
        if mods.control || mods.alt || mods.platform || mods.function {
            return;
        }
        let key = ev.keystroke.key.as_str();
        let shift = mods.shift;

        if matches!(self.nav.data.modal, Some(ModalState::MpvPlayback)) {
            self.handle_mpv_modal_key(key, shift, cx);
            return;
        }
        if self.nav.data.modal.is_some() {
            return;
        }

        match self.nav.route.clone() {
            Route::ReaderNovel {
                work_id,
                chapter_idx,
            } => self.handle_novel_key(key, shift, work_id, chapter_idx, window, cx),
            Route::ReaderManga { work_id, page_idx } => {
                self.handle_manga_key(key, shift, work_id, page_idx, cx);
            }
            _ => {}
        }
    }

    fn handle_mpv_modal_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) {
        let Some(np) = self.bridge.state().snapshot.now_playing else {
            return;
        };
        let step = if shift { 30.0 } else { 10.0 };
        match key {
            "space" => self.bridge.send(UiRequest::PlayerTogglePause),
            "left" => self
                .bridge
                .send(UiRequest::PlayerSeek { delta_secs: -step }),
            "right" => self.bridge.send(UiRequest::PlayerSeek { delta_secs: step }),
            "m" => self.bridge.send(UiRequest::PlayerToggleMute),
            "s" => {
                if let Some(seg) = np
                    .skip_segments
                    .iter()
                    .find(|s| np.position_ms >= s.start_ms && np.position_ms < s.end_ms)
                {
                    let pos_secs = (seg.end_ms as f64) / 1000.0;
                    self.bridge.send(UiRequest::PlayerSeekAbsolute { pos_secs });
                }
            }
            "[" => self.bridge.send(UiRequest::PlayerSetSpeed {
                speed: (np.speed - 0.25).clamp(0.5, 3.0),
            }),
            "]" => self.bridge.send(UiRequest::PlayerSetSpeed {
                speed: (np.speed + 0.25).clamp(0.5, 3.0),
            }),
            _ => return,
        }
        cx.notify();
    }

    fn handle_novel_key(
        &mut self,
        key: &str,
        shift: bool,
        work_id: i64,
        chapter_idx: i64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match key {
            "h" => {
                self.nav.data.reader_hud_hidden = !self.nav.data.reader_hud_hidden;
                cx.notify();
            }
            "t" => {
                self.nav.data.reader_hud_hidden = false;
                self.nav.data.reader_show_drawer = !self.nav.data.reader_show_drawer;
                self.nav.data.reader_show_settings = false;
                cx.notify();
            }
            "s" => {
                self.nav.data.reader_hud_hidden = false;
                self.nav.data.reader_show_settings = !self.nav.data.reader_show_settings;
                self.nav.data.reader_show_drawer = false;
                cx.notify();
            }
            "f" => {
                self.nav.data.reader_hud_hidden = false;
                self.nav.data.reader_show_search = !self.nav.data.reader_show_search;
                cx.notify();
            }
            "b" => {
                let page = self.nav.data.novel_page_idx;
                self.bridge.send(UiRequest::CreateReadBookmark {
                    work_id,
                    req: CreateBookmarkRequest {
                        chapter_idx: Some(chapter_idx),
                        block_idx: None,
                        char_offset: None,
                        pct: None,
                        label: Some(format!("Ch.{} p.{}", chapter_idx + 1, page + 1)),
                    },
                });
                self.bridge.set_toast("Bookmark saved");
                self.load_reader_extras(work_id, cx);
            }
            "left" | "k" => self.step_novel_page(-1, work_id, chapter_idx, window, cx),
            "right" | "j" => self.step_novel_page(1, work_id, chapter_idx, window, cx),
            "space" => {
                let dir = if shift { -1 } else { 1 };
                self.step_novel_page(dir, work_id, chapter_idx, window, cx);
            }
            _ => {}
        }
    }

    fn step_novel_page(
        &mut self,
        dir: i32,
        work_id: i64,
        chapter_idx: i64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let total_chapters = self
            .nav
            .data
            .novel_chapter
            .as_ref()
            .map(|c| c.total_chapters)
            .or_else(|| {
                self.nav
                    .data
                    .novel_work
                    .as_ref()
                    .map(|w| w.chapters.len() as i64)
            })
            .unwrap_or(1)
            .max(1);
        let prefs = self.nav.data.novel_prefs.clamped();
        let html = self.nav.data.novel_chapter.as_ref().map(|ch| {
            if self.nav.data.reader_show_original {
                ch.original_html.as_deref().unwrap_or(&ch.html)
            } else {
                &ch.html
            }
        });
        let res_base = self
            .nav
            .data
            .novel_chapter
            .as_ref()
            .and_then(|c| c.resources_base.as_deref());
        let blocks = html
            .map(|h| crate::ui::novel_blocks::parse_novel_html(h, work_id, res_base))
            .unwrap_or_default();
        let vp = window.viewport_size();
        let geo = crate::ui::novel_paginator::PageGeometry::from_viewport(
            f32::from(vp.width),
            f32::from(vp.height),
            prefs,
        );
        let paginated = crate::ui::novel_paginator::paginate(&blocks, geo);
        let page_count = paginated.page_count().max(1);
        let cur = self.nav.data.novel_page_idx.min(page_count - 1);
        let step = if prefs.two_column_spread && !prefs.scroll_mode {
            2
        } else {
            1
        };
        if dir < 0 {
            if !prefs.scroll_mode && cur > 0 {
                self.set_novel_page(
                    work_id,
                    chapter_idx,
                    cur.saturating_sub(step),
                    &paginated.pages,
                    total_chapters,
                    cx,
                );
            } else if chapter_idx > 0 {
                self.navigate(
                    Route::ReaderNovel {
                        work_id,
                        chapter_idx: chapter_idx - 1,
                    },
                    cx,
                );
            }
        } else if !prefs.scroll_mode && cur + step < page_count {
            self.set_novel_page(
                work_id,
                chapter_idx,
                (cur + step).min(page_count - 1),
                &paginated.pages,
                total_chapters,
                cx,
            );
        } else if chapter_idx + 1 < total_chapters {
            self.navigate(
                Route::ReaderNovel {
                    work_id,
                    chapter_idx: chapter_idx + 1,
                },
                cx,
            );
        }
    }

    fn handle_manga_key(
        &mut self,
        key: &str,
        shift: bool,
        work_id: i64,
        page_idx: i64,
        cx: &mut Context<Self>,
    ) {
        let Some(ref manifest) = self.nav.data.manga_manifest else {
            return;
        };
        let total = manifest.pages.len();
        if total == 0 {
            return;
        }
        let prefs = self.nav.data.manga_prefs;
        let lang = self
            .nav
            .data
            .manga_work
            .as_ref()
            .and_then(|w| w.language.as_deref());
        let rtl = prefs.effective_rtl(lang);
        let transport_rtl = mhud::transport_rtl(rtl, prefs.webtoon);
        let left_is_next = mhud::left_button_is_next(transport_rtl);
        let step_dir = match key {
            "left" => {
                if left_is_next {
                    1
                } else {
                    -1
                }
            }
            "right" => {
                if left_is_next {
                    -1
                } else {
                    1
                }
            }
            "space" => {
                if shift {
                    -1
                } else {
                    1
                }
            }
            "h" => {
                self.nav.data.reader_hud_hidden = !self.nav.data.reader_hud_hidden;
                cx.notify();
                return;
            }
            "t" => {
                self.nav.data.reader_hud_hidden = false;
                self.nav.data.reader_show_drawer = !self.nav.data.reader_show_drawer;
                self.nav.data.reader_show_settings = false;
                cx.notify();
                return;
            }
            "s" => {
                self.nav.data.reader_hud_hidden = false;
                self.nav.data.reader_show_settings = !self.nav.data.reader_show_settings;
                self.nav.data.reader_show_drawer = false;
                cx.notify();
                return;
            }
            "w" => {
                self.nav.data.manga_prefs.webtoon = !self.nav.data.manga_prefs.webtoon;
                self.persist_prefs();
                cx.notify();
                return;
            }
            "d" => {
                self.nav.data.manga_prefs.two_page_spread =
                    !self.nav.data.manga_prefs.two_page_spread;
                self.persist_prefs();
                cx.notify();
                return;
            }
            "r" => {
                self.nav.data.manga_prefs.rtl_override = Some(!rtl);
                self.persist_prefs();
                cx.notify();
                return;
            }
            "+" | "=" => {
                self.nav.data.manga_prefs.zoom = (prefs.zoom + 0.2).clamp(0.5, 3.0);
                cx.notify();
                return;
            }
            "-" => {
                self.nav.data.manga_prefs.zoom = (prefs.zoom - 0.2).clamp(0.5, 3.0);
                cx.notify();
                return;
            }
            "0" => {
                self.nav.data.manga_prefs.zoom = 1.0;
                cx.notify();
                return;
            }
            "b" => {
                self.bridge.send(UiRequest::CreateReadBookmark {
                    work_id,
                    req: CreateBookmarkRequest {
                        chapter_idx: Some(page_idx),
                        block_idx: None,
                        char_offset: None,
                        pct: Some(((page_idx + 1) as f64) / (total as f64)),
                        label: Some(format!("Page {}", page_idx + 1)),
                    },
                });
                self.bridge.set_toast("Bookmark saved");
                self.load_reader_extras(work_id, cx);
                return;
            }
            _ => return,
        };

        let slots = mlayout::build_slots(
            &manifest.pages,
            prefs.two_page_spread && !prefs.webtoon,
            prefs.cover_single,
        );
        let cur = (page_idx.max(0) as usize).min(total - 1);
        let cur_slot = mlayout::slot_index_for_page(&slots, cur);
        let target = if step_dir < 0 {
            if cur_slot > 0 {
                slots[cur_slot - 1].primary_page_index()
            } else {
                0
            }
        } else if cur_slot + 1 < slots.len() {
            slots[cur_slot + 1].primary_page_index()
        } else {
            total - 1
        };
        if target != cur {
            self.set_manga_page(work_id, target as i64, total as i64, cx);
        }
    }
}
