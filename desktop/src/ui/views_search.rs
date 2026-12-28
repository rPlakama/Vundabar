//! Space-scoped & Universal Search view with removable `@`/`!@` directive chips
//! and warning/fallback banners.

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use vundabar_types::MediaSpace;

use crate::ui::components::{
    SearchRowProps, empty_state, error_state_with_action, filled_btn, filter_chip, loading_state,
    outlined_btn, search_result_row,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{directive_chip, warning_banner};

impl ShellView {
    pub(crate) fn render_search_view(
        &self,
        scope: &str,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0));
        col = col
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.on_surface)
                            .child("Search"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.on_surface_variant)
                            .child("Use @Library, @AO3, @tag or !@exclude directives to filter."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        filter_chip("sc-all", "All", scope == "all", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                let q = this.search_input.value.trim().to_owned();
                                this.navigate(Route::Search { query: q }, cx);
                            },
                        )),
                    )
                    .child(
                        filter_chip("sc-watch", "Watch", scope == "watch", t).on_click(
                            cx.listener(|this, _, _, cx| {
                                let q = this.search_input.value.trim().to_owned();
                                this.navigate(Route::WatchSearch { query: q }, cx);
                            }),
                        ),
                    )
                    .child(filter_chip("sc-read", "Read", scope == "read", t).on_click(
                        cx.listener(|this, _, _, cx| {
                            let q = this.search_input.value.trim().to_owned();
                            this.navigate(Route::ReadSearch { query: q }, cx);
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .max_w(px(896.0))
                    .child(self.search_input.render_box(
                        "page-search-input",
                        true,
                        window,
                        t,
                        |this, ev, _, cx| {
                            if this.search_input.handle_key_down(ev, cx) {
                                this.submit_search(cx);
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        filled_btn("page-search-submit", "Search", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.submit_search(cx);
                            },
                        )),
                    ),
            );

        // Quick suggestions
        let mut sug = div().flex().flex_wrap().gap(px(6.0));
        for token in ["@AO3", "@fantasy", "!@horror"] {
            sug = sug.child(
                filter_chip(format!("sug-{token}"), token, false, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.search_input.set_value(token);
                        this.submit_search(cx);
                    },
                )),
            );
        }
        col = col.child(sug);

        if d.loading {
            return col.child(loading_state("Searching library…", t));
        }
        if let Some(ref err) = d.error {
            let scope_owned = scope.to_owned();
            let retry = outlined_btn("sr-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let q = this.search_input.value.trim().to_owned();
                    this.load_search_scoped(scope_owned.clone(), q, cx);
                }))
                .into_any_element();
            return col.child(error_state_with_action(
                "Search failed",
                err,
                Some(retry),
                t,
            ));
        }
        let Some(ref resp) = d.search_response else {
            return col.child(empty_state(
                "Search your library",
                "Type a title, author, @Library, @AO3, @tag or !@exclude and press Enter.",
                t,
            ));
        };

        // Removable @include / !@exclude directive chips
        if !resp.include_tags.is_empty() || !resp.exclude_tags.is_empty() {
            let mut chips = div().flex().flex_wrap().gap(px(6.0));
            for tg in &resp.include_tags {
                let token = format!("@{tg}");
                let tok_rm = token.clone();
                chips = chips.child(
                    directive_chip(format!("dir-in-{tg}"), &token, false, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let next = remove_directive(&this.search_input.value, &tok_rm);
                            this.search_input.set_value(next);
                            this.submit_search(cx);
                        },
                    )),
                );
            }
            for tg in &resp.exclude_tags {
                let token = format!("!@{tg}");
                let tok_rm = token.clone();
                chips = chips.child(
                    directive_chip(format!("dir-ex-{tg}"), &token, true, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let next = remove_directive(&this.search_input.value, &tok_rm);
                            this.search_input.set_value(next);
                            this.submit_search(cx);
                        },
                    )),
                );
            }
            col = col.child(chips);
        }

        if let Some(ref warn) = resp.warning {
            col = col.child(warning_banner(
                if resp.fallback {
                    "Using FTS fallback"
                } else {
                    "Search notice"
                },
                warn,
                None,
                t,
            ));
        }

        col = col.child(div().text_xs().text_color(t.on_surface_variant).child(
            SharedString::from(format!(
                "{} result{} for “{}” ({:?})",
                resp.results.len(),
                if resp.results.len() == 1 { "" } else { "s" },
                resp.query,
                resp.mode
            )),
        ));

        if resp.results.is_empty() {
            return col.child(empty_state(
                "No matches",
                "Try fewer tags or a different phrase.",
                t,
            ));
        }

        let mut list = div().flex().flex_col().gap(px(8.0));
        for (idx, hit) in resp.results.iter().enumerate() {
            let space_badge = match hit.space {
                MediaSpace::Watch => "Watch",
                MediaSpace::Read => "Read",
            };
            let mut meta_parts = Vec::new();
            if let Some(ref sub) = hit.subtitle
                && !sub.is_empty()
            {
                meta_parts.push(sub.clone());
            }
            if let Some(y) = hit.year {
                meta_parts.push(y.to_string());
            }
            if !hit.library_name.is_empty() {
                meta_parts.push(hit.library_name.clone());
            }
            let cover = self.bridge.cover_path(hit.poster_url.as_deref());
            let target_route =
                Route::parse_client_route(&hit.route).unwrap_or_else(|| match hit.space {
                    MediaSpace::Watch => {
                        if hit.kind == "series" {
                            Route::WatchSeries { id: hit.entry_id }
                        } else {
                            Route::WatchItem { id: hit.entry_id }
                        }
                    }
                    MediaSpace::Read => {
                        if hit.kind == "series" {
                            Route::ReadSeries { id: hit.entry_id }
                        } else {
                            Route::ReadWork { id: hit.entry_id }
                        }
                    }
                });
            let meta_joined = meta_parts.join(" · ");
            list = list.child(
                search_result_row(
                    format!("sr-{idx}-{}", hit.entry_id),
                    SearchRowProps {
                        title: &hit.title,
                        kind_badge: &hit.kind,
                        space_badge,
                        meta: &meta_joined,
                        tags: &hit.matched_tags,
                        cover,
                    },
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(target_route.clone(), cx);
                })),
            );
        }
        col.child(list)
    }
}

fn remove_directive(query: &str, token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    query
        .split_whitespace()
        .filter(|part| part.to_ascii_lowercase() != lower)
        .collect::<Vec<_>>()
        .join(" ")
}
