//! Shared Watch & Read detail hero container and clickable tag chip helpers (`/inherit`).

use std::path::PathBuf;

use gpui::{Context, Div, FontWeight, SharedString, div, prelude::*, px};

use crate::ui::components::{cover_box, filter_chip};
use crate::ui::route::Route;
use crate::ui::theme::DesktopTheme;

/// M3 cover-tinted hero card wrapping poster artwork + detail info column.
pub fn detail_hero_card(
    cover: Option<PathBuf>,
    fallback_title: &str,
    info_col: Div,
    t: DesktopTheme,
) -> Div {
    div()
        .flex()
        .gap(px(20.0))
        .p(px(20.0))
        .rounded(px(20.0))
        .bg(t.surface_container)
        .border_1()
        .border_color(t.outline_variant)
        .child(cover_box(cover, fallback_title, 180.0, 270.0, 14.0, t))
        .child(info_col.flex().flex_col().flex_1().gap(px(10.0)))
}

/// Clickable tag chip row navigating to space-scoped `@tag` search.
pub fn clickable_tag_row<V: 'static>(
    id_prefix: &str,
    tags: &[String],
    is_read: bool,
    on_nav: impl Fn(&mut V, Route, &mut Context<V>) + Copy + 'static,
    t: DesktopTheme,
    cx: &mut Context<V>,
) -> Div {
    let mut row = div().flex().flex_wrap().gap(px(6.0));
    for (i, tag) in tags.iter().take(12).enumerate() {
        let query = format!("@{tag}");
        let target = if is_read {
            Route::ReadSearch { query }
        } else {
            Route::WatchSearch { query }
        };
        row = row.child(
            filter_chip(
                SharedString::from(format!("{id_prefix}-{i}")),
                format!("#{tag}"),
                false,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| on_nav(this, target.clone(), cx))),
        );
    }
    row
}

/// Section label heading helper for detail metadata blocks.
pub fn detail_section_label(label: &str, t: DesktopTheme) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.on_surface_variant)
        .child(SharedString::from(label.to_owned()))
}
