//! Shared Material Design 3 GPUI primitives (`/inherit` single source of truth).
//!
//! Every Watch, Read, Search, Settings, Admin and Reader view composes these
//! primitives so spacing, corner radii, tonal surface hierarchy, cover
//! rendering, badges, progress bars, and states stay 1:1 with Vundabar Web.

use std::path::PathBuf;

use gpui::{
    AnyElement, Div, FontWeight, ObjectFit, SharedString, Stateful, div, img, prelude::*, px,
};

use crate::ui::theme::DesktopTheme;

/// Extract 1-2 uppercase monogram initials for cover fallbacks.
#[must_use]
pub fn initials(label: &str) -> String {
    let words: Vec<&str> = label.split_whitespace().filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        [] => "V".to_owned(),
        [only] => only.chars().take(2).collect::<String>().to_uppercase(),
        [a, b, ..] => {
            let mut out = String::new();
            if let Some(c) = a.chars().next() {
                out.push(c);
            }
            if let Some(c) = b.chars().next() {
                out.push(c);
            }
            out.to_uppercase()
        }
    }
}

/// Format milliseconds into `H:MM:SS` or `M:SS`.
#[must_use]
pub fn format_duration(ms: i64) -> String {
    if ms <= 0 {
        return "0:00".to_owned();
    }
    let total_secs = ms / 1000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3600;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{}:{secs:02}", total_secs / 60)
    }
}

/// Format bytes into human-readable units.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

/// Render a capped cover/poster box with GPU image or M3 tonal monogram fallback.
pub fn cover_box(
    path: Option<PathBuf>,
    fallback_title: &str,
    width: f32,
    height: f32,
    radius: f32,
    t: DesktopTheme,
) -> Div {
    let base = div()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(t.secondary_container)
        .flex()
        .items_center()
        .justify_center();

    if let Some(p) = path {
        base.child(
            img(p)
                .w(px(width))
                .h(px(height))
                .object_fit(ObjectFit::Cover),
        )
    } else {
        base.child(
            div()
                .text_base()
                .font_weight(FontWeight::BOLD)
                .text_color(t.on_secondary_container)
                .child(SharedString::from(initials(fallback_title))),
        )
    }
}

/// Compact M3 pill badge (kind / space / status / tag).
pub fn pill_badge(label: impl Into<SharedString>, bg: gpui::Rgba, fg: gpui::Rgba) -> Div {
    div()
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(999.0))
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

/// Interactive M3 filter/navigation chip.
pub fn filter_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
    t: DesktopTheme,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .border_1()
        .border_color(if selected {
            t.primary
        } else {
            t.outline_variant
        })
        .bg(if selected {
            t.secondary_container
        } else {
            t.surface_container_low
        })
        .text_color(if selected {
            t.on_secondary_container
        } else {
            t.on_surface_variant
        })
        .text_xs()
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .child(label.into())
}

/// M3 primary filled button.
pub fn filled_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    t: DesktopTheme,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(16.0))
        .py(px(9.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .bg(t.primary)
        .text_color(t.on_primary)
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

/// M3 tonal button.
pub fn tonal_btn(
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
        .bg(t.secondary_container)
        .text_color(t.on_secondary_container)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(label.into())
}

/// M3 outlined button.
pub fn outlined_btn(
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
        .border_1()
        .border_color(t.outline)
        .bg(t.surface_container_low)
        .text_color(t.on_surface)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(label.into())
}

/// M3 poster media card (156×234 cover + optional badge/progress + title/subtitle).
pub fn media_card(
    id: impl Into<SharedString>,
    title: &str,
    subtitle: &str,
    badge: Option<&str>,
    progress_pct: Option<f32>,
    cover: Option<PathBuf>,
    t: DesktopTheme,
) -> Stateful<Div> {
    let mut card = div()
        .id(id.into())
        .flex()
        .flex_col()
        .w(px(156.0))
        .flex_none()
        .gap(px(6.0))
        .p(px(8.0))
        .rounded(px(14.0))
        .bg(t.surface_container_low)
        .border_1()
        .border_color(t.outline_variant)
        .cursor_pointer()
        .hover(move |s| s.bg(t.surface_container).border_color(t.outline));

    let mut art = cover_box(cover, title, 140.0, 210.0, 10.0, t).relative();
    if let Some(b) = badge {
        art = art.child(
            div()
                .absolute()
                .top(px(6.0))
                .left(px(6.0))
                .child(pill_badge(
                    SharedString::from(b.to_owned()),
                    t.surface_container_highest,
                    t.on_surface,
                )),
        );
    }
    if let Some(pct) = progress_pct.filter(|p| *p > 0.0) {
        let fill_w = (140.0 * (pct.clamp(0.0, 100.0) / 100.0)).max(4.0);
        art = art.child(
            div()
                .absolute()
                .bottom(px(0.0))
                .left(px(0.0))
                .w(px(140.0))
                .h(px(4.0))
                .bg(t.surface_container_highest)
                .child(div().h(px(4.0)).w(px(fill_w)).bg(t.primary)),
        );
    }

    card = card.child(art).child(
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.on_surface)
            .overflow_hidden()
            .whitespace_nowrap()
            .child(SharedString::from(title.to_owned())),
    );
    if !subtitle.is_empty() {
        card = card.child(
            div()
                .text_xs()
                .text_color(t.on_surface_variant)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(subtitle.to_owned())),
        );
    }
    card
}

/// Props for one 1:1 Universal Search `<cover> <info>` row.
pub struct SearchRowProps<'a> {
    pub title: &'a str,
    pub kind_badge: &'a str,
    pub space_badge: &'a str,
    pub meta: &'a str,
    pub tags: &'a [String],
    pub cover: Option<PathBuf>,
}

/// 1:1 Universal Search `<cover> <info>` horizontal row (capped 56×84 cover).
pub fn search_result_row(
    id: impl Into<SharedString>,
    props: SearchRowProps<'_>,
    t: DesktopTheme,
) -> Stateful<Div> {
    let SearchRowProps {
        title,
        kind_badge,
        space_badge,
        meta,
        tags,
        cover,
    } = props;
    let mut info = div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(4.0))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.on_surface)
                        .child(SharedString::from(title.to_owned())),
                )
                .child(pill_badge(
                    SharedString::from(kind_badge.to_owned()),
                    t.secondary_container,
                    t.on_secondary_container,
                ))
                .child(pill_badge(
                    SharedString::from(space_badge.to_owned()),
                    t.surface_container_highest,
                    t.on_surface_variant,
                )),
        );

    if !meta.is_empty() {
        info = info.child(
            div()
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(meta.to_owned())),
        );
    }
    if !tags.is_empty() {
        let mut tag_row = div().flex().flex_wrap().gap(px(4.0));
        for tag in tags.iter().take(6) {
            tag_row = tag_row.child(pill_badge(
                SharedString::from(format!("@{tag}")),
                t.tertiary_container,
                t.on_tertiary_container,
            ));
        }
        info = info.child(tag_row);
    }

    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(14.0))
        .w_full()
        .max_w(px(896.0))
        .p(px(10.0))
        .rounded(px(14.0))
        .bg(t.surface_container_low)
        .border_1()
        .border_color(t.outline_variant)
        .cursor_pointer()
        .hover(move |s| s.bg(t.surface_container).border_color(t.outline))
        .child(cover_box(cover, title, 56.0, 84.0, 8.0, t))
        .child(info)
        .child(
            div()
                .text_sm()
                .text_color(t.on_surface_variant)
                .px(px(6.0))
                .child("›"),
        )
}

/// Library tile card matching Web Shell's `.watch-library-tile`.
pub fn library_tile(
    id: impl Into<SharedString>,
    name: &str,
    meta: &str,
    cover: Option<PathBuf>,
    t: DesktopTheme,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(12.0))
        .w(px(236.0))
        .flex_none()
        .p(px(10.0))
        .rounded(px(14.0))
        .bg(t.surface_container_low)
        .border_1()
        .border_color(t.outline_variant)
        .cursor_pointer()
        .hover(move |s| s.bg(t.surface_container_high).border_color(t.outline))
        .child(cover_box(cover, name, 52.0, 52.0, 10.0, t))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .overflow_hidden()
                .gap(px(2.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.on_surface)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(name.to_owned())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.on_surface_variant)
                        .child(SharedString::from(meta.to_owned())),
                ),
        )
}

/// Section header with title and optional right-side action element.
pub fn section_header(
    title: impl Into<SharedString>,
    action: Option<AnyElement>,
    t: DesktopTheme,
) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.on_surface)
                .child(title.into()),
        );
    if let Some(act) = action {
        row = row.child(act);
    }
    row
}

/// M3 empty state panel.
pub fn empty_state(title: &str, message: &str, t: DesktopTheme) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(20.0))
        .rounded(px(16.0))
        .bg(t.surface_container_low)
        .border_1()
        .border_color(t.outline_variant)
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.on_surface)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .text_sm()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(message.to_owned())),
        )
}

/// M3 loading status banner.
pub fn loading_state(label: &str, t: DesktopTheme) -> Div {
    div()
        .p(px(18.0))
        .rounded(px(14.0))
        .bg(t.surface_container)
        .text_sm()
        .text_color(t.on_surface_variant)
        .child(SharedString::from(label.to_owned()))
}

/// M3 error alert panel with optional Retry button element.
pub fn error_state(title: &str, message: &str, t: DesktopTheme) -> Div {
    error_state_with_action(title, message, None, t)
}

/// M3 error alert panel supporting an actionable Retry button.
pub fn error_state_with_action(
    title: &str,
    message: &str,
    action: Option<AnyElement>,
    t: DesktopTheme,
) -> Div {
    let mut row = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .p(px(16.0))
        .rounded(px(14.0))
        .bg(t.error_container)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.on_error_container)
                        .child(SharedString::from(title.to_owned())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.on_error_container)
                        .child(SharedString::from(message.to_owned())),
                ),
        );
    if let Some(act) = action {
        row = row.child(act);
    }
    row
}
