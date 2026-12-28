//! Shared Material Design 3 GPUI widgets (`/inherit` single source of truth).
//!
//! Companion to [`crate::ui::components`] keeping each file comfortably `< 800 LOC`.

use gpui::{AnyElement, Div, FontWeight, SharedString, Stateful, div, prelude::*, px};

use crate::ui::components::{filter_chip, outlined_btn, tonal_btn};
use crate::ui::theme::DesktopTheme;

/// M3 horizontal progress bar.
pub fn progress_bar(pct: f32, height: f32, t: DesktopTheme) -> Div {
    let clamped = pct.clamp(0.0, 100.0);
    div()
        .w_full()
        .h(px(height))
        .rounded(px(999.0))
        .overflow_hidden()
        .bg(t.surface_container_highest)
        .child(
            div()
                .h_full()
                .w(gpui::relative(clamped / 100.0))
                .rounded(px(999.0))
                .bg(t.primary),
        )
}

/// Interactive horizontal scrub/slider bar displaying `fraction` (`0.0..=1.0`).
pub fn scrub_bar(
    id: impl Into<SharedString>,
    fraction: f32,
    left_label: impl Into<SharedString>,
    right_label: impl Into<SharedString>,
    t: DesktopTheme,
) -> Stateful<Div> {
    let f = fraction.clamp(0.0, 1.0);
    div()
        .id(id.into())
        .flex()
        .flex_col()
        .gap(px(4.0))
        .w_full()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(8.0))
                .rounded(px(999.0))
                .bg(t.surface_container_highest)
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(f))
                        .rounded(px(999.0))
                        .bg(t.primary),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(left_label.into())
                .child(right_label.into()),
        )
}

/// M3 tonal surface card with optional title & subtitle.
pub fn section_card(title: Option<&str>, subtitle: Option<&str>, t: DesktopTheme) -> Div {
    let mut card = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(16.0))
        .rounded(px(16.0))
        .bg(t.surface_container_low)
        .border_1()
        .border_color(t.outline_variant);
    if let Some(ti) = title {
        card = card.child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.on_surface)
                .child(SharedString::from(ti.to_owned())),
        );
    }
    if let Some(sub) = subtitle {
        card = card.child(
            div()
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(sub.to_owned())),
        );
    }
    card
}

/// M3 stat card used in Admin Overview and storage summaries.
pub fn stat_card(label: &str, value: impl Into<SharedString>, t: DesktopTheme) -> Div {
    div()
        .w(px(200.0))
        .p(px(14.0))
        .rounded(px(14.0))
        .bg(t.surface_container)
        .border_1()
        .border_color(t.outline_variant)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(label.to_owned())),
        )
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .text_color(t.on_surface)
                .child(value.into()),
        )
}

/// Key/value metadata row.
pub fn kv_row(key: &str, value: impl Into<SharedString>, t: DesktopTheme) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .py(px(4.0))
        .border_b_1()
        .border_color(t.outline_variant)
        .child(
            div()
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(key.to_owned())),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.on_surface)
                .child(value.into()),
        )
}

/// M3 destructive filled button (`error_container` / `on_error_container`).
pub fn destructive_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    t: DesktopTheme,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(14.0))
        .py(px(8.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .bg(t.error_container)
        .text_color(t.on_error_container)
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

/// Warning banner with optional right-side action element.
pub fn warning_banner(
    title: &str,
    message: &str,
    action: Option<AnyElement>,
    t: DesktopTheme,
) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .p(px(12.0))
        .rounded(px(12.0))
        .bg(t.tertiary_container)
        .border_1()
        .border_color(t.outline_variant)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.on_tertiary_container)
                        .child(SharedString::from(title.to_owned())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.on_tertiary_container)
                        .child(SharedString::from(message.to_owned())),
                ),
        );
    if let Some(act) = action {
        row = row.child(act);
    }
    row
}

/// Removable `@include` / `!@exclude` directive chip.
pub fn directive_chip(
    id: impl Into<SharedString>,
    label: &str,
    excluded: bool,
    t: DesktopTheme,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .border_1()
        .border_color(if excluded { t.error } else { t.primary })
        .bg(if excluded {
            t.error_container
        } else {
            t.secondary_container
        })
        .text_color(if excluded {
            t.on_error_container
        } else {
            t.on_secondary_container
        })
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(SharedString::from(format!("{label}  ×")))
}

/// Stepper control (`label`, `-`, current value, `+`) returning `(dec_btn, inc_btn)` slots.
pub fn stepper_row(
    label: &str,
    display_value: impl Into<SharedString>,
    dec_btn: AnyElement,
    inc_btn: AnyElement,
    t: DesktopTheme,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .text_sm()
                .text_color(t.on_surface)
                .child(SharedString::from(label.to_owned())),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(dec_btn)
                .child(
                    div()
                        .min_w(px(56.0))
                        .flex()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.on_surface)
                        .child(display_value.into()),
                )
                .child(inc_btn),
        )
}

/// Simple toggle button styled as an M3 switch chip.
pub fn toggle_chip(
    id: impl Into<SharedString>,
    label: &str,
    checked: bool,
    t: DesktopTheme,
) -> Stateful<Div> {
    filter_chip(
        id,
        format!("{} {}", if checked { "●" } else { "○" }, label),
        checked,
        t,
    )
}

/// Cursor-based "Load more" footer bar.
pub fn load_more_btn(id: impl Into<SharedString>, loading: bool, t: DesktopTheme) -> Stateful<Div> {
    if loading {
        outlined_btn(id, "Loading…", t)
    } else {
        tonal_btn(id, "Load more", t)
    }
}

/// Checkbox row for multi-select, API key scopes, and ACL matrices.
pub fn checkbox_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    checked: bool,
    t: DesktopTheme,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .bg(if checked {
            t.secondary_container
        } else {
            t.surface_container
        })
        .border_1()
        .border_color(if checked {
            t.primary
        } else {
            t.outline_variant
        })
        .text_xs()
        .font_weight(if checked {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if checked {
            t.on_secondary_container
        } else {
            t.on_surface
        })
        .child(if checked { "☑" } else { "☐" })
        .child(label.into())
}
