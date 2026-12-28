//! Shared floating HUD tokens and chrome for both Novel and Manga readers.
//!
//! Mirrors Android `ReaderHud.kt` (`ReaderHudTokens`: 64px pill height, 48px
//! touch targets, 12px margins, 480px max cap, level-2 tonal elevation).

use gpui::{AnyElement, Div, FontWeight, SharedString, div, prelude::*, px};

use crate::ui::components::outlined_btn;
use crate::ui::theme::DesktopTheme;

pub const PILL_MAX_WIDTH_PX: f32 = 480.0;
pub const NOVEL_PILL_MAX_WIDTH_PX: f32 = 440.0;
pub const BOTTOM_MARGIN_PX: f32 = 14.0;

/// Centered bottom-anchored floating M3 pill container (exact Android parity).
pub fn reader_hud_pill(max_width: f32, content: Div, t: DesktopTheme) -> Div {
    div()
        .absolute()
        .bottom(px(BOTTOM_MARGIN_PX))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .px(px(12.0))
        .child(
            content
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .w_full()
                .max_w(px(max_width))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(999.0))
                .bg(t.surface_container_high)
                .border_1()
                .border_color(t.outline_variant),
        )
}

/// Top reader chrome bar (back button, title/subtitle, right-side action slots).
pub fn reader_top_chrome(
    back_btn: AnyElement,
    title: &str,
    subtitle: &str,
    right_actions: Div,
    t: DesktopTheme,
) -> Div {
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
                .child(back_btn)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.on_surface)
                                .child(SharedString::from(title.to_owned())),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child(SharedString::from(subtitle.to_owned())),
                        ),
                ),
        )
        .child(right_actions)
}

/// Reusable empty illustration/fallback status card (Android `NovelImageStatus` parity).
pub fn image_status_card(alt: &str, detail: &str, t: DesktopTheme) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .p(px(20.0))
        .w_full()
        .max_w(px(420.0))
        .rounded(px(12.0))
        .bg(t.surface_container_low)
        .border_1()
        .border_color(t.outline_variant)
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.on_surface)
                .child(SharedString::from(alt.to_owned())),
        )
        .child(
            div()
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(detail.to_owned())),
        )
}

/// Disabled-aware pill button used inside reader HUD transports.
pub fn reader_nav_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    t: DesktopTheme,
) -> gpui::Stateful<Div> {
    let btn = outlined_btn(id, label, t);
    if enabled {
        btn
    } else {
        btn.opacity(0.38).cursor_default()
    }
}
