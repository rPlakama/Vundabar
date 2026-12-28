//! Pure layout, spread pairing, RTL, tap-zone, pan clamping, and HUD math
//! for the Fixed-Page Manga / Comic Reader.
//!
//! Direct port of Android `MangaPageLayout.kt` and `MangaHudLogic.kt`.

use serde::{Deserialize, Serialize};
use vundabar_types::ReadPageEntry;

/// Tap-zone preset matching Android `MangaTapZoneScheme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MangaTapZoneScheme {
    #[default]
    Standard,
    LShape,
    Disabled,
}

impl MangaTapZoneScheme {
    pub const ALL: [Self; 3] = [Self::Standard, Self::LShape, Self::Disabled];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::LShape => "L-Shaped",
            Self::Disabled => "Off",
        }
    }
}

/// Image fit strategy for manga canvas rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MangaFitMode {
    #[default]
    Contain,
    Width,
    Cover,
}

impl MangaFitMode {
    pub const ALL: [Self; 3] = [Self::Contain, Self::Width, Self::Cover];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Contain => "Fit",
            Self::Width => "Width",
            Self::Cover => "Cover",
        }
    }
}

/// Persisted Manga Reader preferences.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MangaReaderPrefs {
    /// `None` auto-detects from work language (`ja`/`ko`/`zh` => RTL).
    pub rtl_override: Option<bool>,
    pub two_page_spread: bool,
    pub cover_single: bool,
    pub webtoon: bool,
    pub fit_mode: MangaFitMode,
    pub tap_zone_scheme: MangaTapZoneScheme,
    pub zoom: f32,
}

impl Default for MangaReaderPrefs {
    fn default() -> Self {
        Self {
            rtl_override: None,
            two_page_spread: false,
            cover_single: true,
            webtoon: false,
            fit_mode: MangaFitMode::Contain,
            tap_zone_scheme: MangaTapZoneScheme::Standard,
            zoom: 1.0,
        }
    }
}

impl MangaReaderPrefs {
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            zoom: self.zoom.clamp(0.5, 3.0),
            ..self
        }
    }

    /// Resolve effective RTL reading direction given optional work language.
    #[must_use]
    pub fn effective_rtl(self, language: Option<&str>) -> bool {
        self.rtl_override.unwrap_or_else(|| detect_rtl(language))
    }
}

/// Auto-detect RTL reading direction for Japanese/Korean/Chinese manga works.
#[must_use]
pub fn detect_rtl(language: Option<&str>) -> bool {
    let Some(raw) = language else {
        return false;
    };
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("ja") || lower.starts_with("jpn") || lower.starts_with("zh")
}

/// Tap action mapped from normalized viewport coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MangaTapAction {
    Prev,
    Next,
    ToggleChrome,
}

/// Navigation target for a transport button or key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MangaHudTarget {
    Slot(usize),
    Edge,
}

/// One pager slot: either a single page or a 2-page spread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MangaSpreadSlot {
    pub page_indices: Vec<usize>,
}

impl MangaSpreadSlot {
    #[must_use]
    pub fn primary_page_index(&self) -> usize {
        self.page_indices.first().copied().unwrap_or(0)
    }
}

/// True when a page's probed dimensions indicate a landscape double-page spread.
#[must_use]
pub fn is_landscape_page(page: &ReadPageEntry) -> bool {
    let (Some(w), Some(h)) = (page.width, page.height) else {
        return false;
    };
    w > 0 && h > 0 && (w as f32) / (h as f32) >= 1.15
}

/// Partition pages into 1-page or 2-page pager slots (matching Android `MangaPageLayout.buildSlots`).
#[must_use]
pub fn build_slots(
    pages: &[ReadPageEntry],
    two_page_spread: bool,
    cover_single: bool,
) -> Vec<MangaSpreadSlot> {
    if pages.is_empty() {
        return Vec::new();
    }
    if !two_page_spread {
        return (0..pages.len())
            .map(|i| MangaSpreadSlot {
                page_indices: vec![i],
            })
            .collect();
    }
    let mut slots = Vec::new();
    let mut i = 0usize;
    if cover_single {
        slots.push(MangaSpreadSlot {
            page_indices: vec![0],
        });
        i = 1;
    }
    while i < pages.len() {
        let cur = &pages[i];
        if is_landscape_page(cur) || i + 1 >= pages.len() {
            slots.push(MangaSpreadSlot {
                page_indices: vec![i],
            });
            i += 1;
        } else {
            let next = &pages[i + 1];
            if is_landscape_page(next) {
                slots.push(MangaSpreadSlot {
                    page_indices: vec![i],
                });
                i += 1;
            } else {
                slots.push(MangaSpreadSlot {
                    page_indices: vec![i, i + 1],
                });
                i += 2;
            }
        }
    }
    slots
}

/// Visual left-to-right order of page indices inside a spread slot.
#[must_use]
pub fn display_order_for_slot(slot: &MangaSpreadSlot, rtl: bool) -> Vec<usize> {
    if rtl && slot.page_indices.len() > 1 {
        slot.page_indices.iter().copied().rev().collect()
    } else {
        slot.page_indices.clone()
    }
}

/// Locate the slot containing `page_index`, clamped to valid bounds.
#[must_use]
pub fn slot_index_for_page(slots: &[MangaSpreadSlot], page_index: usize) -> usize {
    if slots.is_empty() {
        return 0;
    }
    slots
        .iter()
        .position(|s| s.page_indices.contains(&page_index))
        .unwrap_or_else(|| slots.len() - 1)
}

/// Map normalized tap coordinates `(0..1, 0..1)` to a navigation or chrome action.
#[must_use]
pub fn resolve_tap_action(
    x_fraction: f32,
    y_fraction: f32,
    scheme: MangaTapZoneScheme,
    rtl: bool,
) -> MangaTapAction {
    match scheme {
        MangaTapZoneScheme::Disabled => MangaTapAction::ToggleChrome,
        MangaTapZoneScheme::Standard => {
            if x_fraction < 0.30 {
                if rtl {
                    MangaTapAction::Next
                } else {
                    MangaTapAction::Prev
                }
            } else if x_fraction > 0.70 {
                if rtl {
                    MangaTapAction::Prev
                } else {
                    MangaTapAction::Next
                }
            } else {
                MangaTapAction::ToggleChrome
            }
        }
        MangaTapZoneScheme::LShape => {
            if (0.30..=0.70).contains(&x_fraction) && (0.30..=0.70).contains(&y_fraction) {
                MangaTapAction::ToggleChrome
            } else if (y_fraction < 0.30 && x_fraction < 0.70)
                || (x_fraction < 0.30 && y_fraction < 0.70)
            {
                MangaTapAction::Prev
            } else {
                MangaTapAction::Next
            }
        }
    }
}

/// Clamp pan translation so zoomed pages never drift off-screen.
#[must_use]
pub fn clamp_pan_offset(
    offset_x: f32,
    offset_y: f32,
    scale: f32,
    viewport_width: f32,
    viewport_height: f32,
) -> (f32, f32) {
    if scale <= 1.01 || viewport_width <= 0.0 || viewport_height <= 0.0 {
        return (0.0, 0.0);
    }
    let max_x = ((scale - 1.0) * viewport_width) / 2.0;
    let max_y = ((scale - 1.0) * viewport_height) / 2.0;
    (offset_x.clamp(-max_x, max_x), offset_y.clamp(-max_y, max_y))
}

/// Window range `(start_idx..end_idx)` for virtualized Webtoon rendering.
#[must_use]
pub fn webtoon_window(current_page: usize, total_pages: usize, radius: usize) -> (usize, usize) {
    if total_pages == 0 {
        return (0, 0);
    }
    let clamped = current_page.min(total_pages - 1);
    let start = clamped.saturating_sub(radius);
    let end = (clamped + radius + 1).min(total_pages);
    (start, end)
}

/// Transport & HUD rules mirroring Android `MangaHudLogic`.
pub mod hud {
    use super::MangaHudTarget;

    pub const WEBTOON_SCROLL_FRACTION: f32 = 0.85;
    pub const WEBTOON_FALLBACK_SCROLL_PX: f32 = 560.0;

    #[must_use]
    pub fn transport_rtl(paged_rtl: bool, webtoon: bool) -> bool {
        paged_rtl && !webtoon
    }

    #[must_use]
    pub fn left_button_is_next(rtl: bool) -> bool {
        rtl
    }

    #[must_use]
    pub fn paged_prev_target(current_slot: usize) -> MangaHudTarget {
        if current_slot > 0 {
            MangaHudTarget::Slot(current_slot - 1)
        } else {
            MangaHudTarget::Edge
        }
    }

    #[must_use]
    pub fn paged_next_target(current_slot: usize, slot_count: usize) -> MangaHudTarget {
        if current_slot + 1 < slot_count {
            MangaHudTarget::Slot(current_slot + 1)
        } else {
            MangaHudTarget::Edge
        }
    }

    #[must_use]
    pub fn webtoon_scroll_delta_px(viewport_height: f32) -> f32 {
        if viewport_height > 0.0 {
            viewport_height * WEBTOON_SCROLL_FRACTION
        } else {
            WEBTOON_FALLBACK_SCROLL_PX
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(index: i64, w: i32, h: i32) -> ReadPageEntry {
        ReadPageEntry {
            index,
            url: format!("/p/{index}"),
            width: Some(w),
            height: Some(h),
        }
    }

    #[test]
    fn spreads_keep_cover_single_and_isolate_landscape_pages() {
        let pages = vec![
            page(0, 800, 1200),
            page(1, 800, 1200),
            page(2, 800, 1200),
            page(3, 1800, 1200),
            page(4, 800, 1200),
        ];
        let slots = build_slots(&pages, true, true);
        assert_eq!(slots.len(), 4);
        assert_eq!(slots[0].page_indices, vec![0]);
        assert_eq!(slots[1].page_indices, vec![1, 2]);
        assert_eq!(display_order_for_slot(&slots[1], true), vec![2, 1]);
        assert_eq!(slots[2].page_indices, vec![3]);
        assert_eq!(slots[3].page_indices, vec![4]);
        assert_eq!(slot_index_for_page(&slots, 2), 1);
    }

    #[test]
    fn webtoon_transport_is_always_ltr_and_windowed() {
        assert!(hud::transport_rtl(true, false));
        assert!(!hud::transport_rtl(true, true));
        assert_eq!(webtoon_window(0, 200, 6), (0, 7));
        assert_eq!(webtoon_window(100, 200, 6), (94, 107));
        assert_eq!(
            clamp_pan_offset(999.0, -999.0, 2.0, 1000.0, 800.0),
            (500.0, -400.0)
        );
        assert_eq!(
            clamp_pan_offset(100.0, 100.0, 1.0, 1000.0, 800.0),
            (0.0, 0.0)
        );
    }
}
