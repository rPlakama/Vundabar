//! Global native GPUI views: Universal Search (`<cover> <info>` rows),
//! Auth / Sign-In, Tabbed Settings (`Appearance` / `Playback` / `Account`),
//! Collection Detail, and Admin Dashboard (`Overview` / `Libraries` / `Users` / `Tasks`).

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use vundabar_types::MediaSpace;

use crate::protocol::UiRequest;
use crate::ui::bridge::BridgeState;
use crate::ui::components::{
    SearchRowProps, empty_state, error_state, filled_btn, filter_chip, format_bytes, loading_state,
    outlined_btn, pill_badge, search_result_row, section_header, tonal_btn,
};
use crate::ui::route::{AdminTab, Route, SettingsTab};
use crate::ui::shell::ShellView;
use crate::ui::theme::{DesktopTheme, ThemeMode};

impl ShellView {
    /// Universal Search (`/search`) — 1:1 capped `<cover> <info>` horizontal rows.
    pub(crate) fn render_search_view(
        &self,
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
                            .child("Search across Watch and Read. Use @Library, @AO3, @tag or !@exclude to filter."),
                    ),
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

        // Quick filter suggestion chips
        let mut sug = div().flex().flex_wrap().gap(px(6.0));
        for token in ["@AO3", "@fantasy", "!@horror"] {
            sug = sug.child(
                filter_chip(format!("sug-{token}"), token, false, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.search_input.value = token.to_owned();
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
            return col.child(error_state("Search failed", err, t));
        }
        let Some(ref resp) = d.search_response else {
            return col.child(empty_state(
                "Search your library",
                "Type a title, author, @Library, @AO3, @tag or !@exclude and press Enter.",
                t,
            ));
        };

        col = col.child(
            div()
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(format!(
                    "{} result{} for “{}”",
                    resp.results.len(),
                    if resp.results.len() == 1 { "" } else { "s" },
                    resp.query
                ))),
        );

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
            let target_route = Route::parse_client_route(&hit.route).unwrap_or_else(|| {
                match hit.space {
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

    /// Auth / Server Connection view (Username + Password OR Bearer API Key).
    pub(crate) fn render_auth_view(
        &self,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .max_w(px(460.0))
            .gap(px(14.0))
            .p(px(24.0))
            .rounded(px(20.0))
            .bg(t.surface_container)
            .border_1()
            .border_color(t.outline_variant)
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.on_surface)
                    .child("Connect to Vundabar Server"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("Server URL"),
            )
            .child(self.auth_url.render_box(
                "auth-url",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.auth_url.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("Username"),
            )
            .child(self.auth_user.render_box(
                "auth-user",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.auth_user.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("Password"),
            )
            .child(self.auth_pass.render_box(
                "auth-pass",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    if this.auth_pass.handle_key_down(ev, cx) {
                        this.submit_login(cx);
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(
                filled_btn("auth-login-btn", "Sign in", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.submit_login(cx);
                    },
                )),
            )
            .child(
                div()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(t.outline_variant)
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("Or connect with a scoped API key (vnd_...)"),
            )
            .child(self.auth_apikey.render_box(
                "auth-apikey",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    if this.auth_apikey.handle_key_down(ev, cx) {
                        this.submit_api_key(cx);
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(
                tonal_btn("auth-apikey-btn", "Save Server & API Key", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.submit_api_key(cx);
                    },
                )),
            )
    }

    /// Tabbed Settings (`Appearance` | `Playback` | `Account` — 1:1 with Web & Mobile).
    pub(crate) fn render_settings_view(
        &self,
        tab: SettingsTab,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0)).max_w(px(780.0));
        col = col.child(section_header("Settings", None, t));

        let tabs = div()
            .flex()
            .gap(px(8.0))
            .child(
                filter_chip(
                    "set-tab-app",
                    "Appearance",
                    tab == SettingsTab::Appearance,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(
                        Route::Settings {
                            tab: SettingsTab::Appearance,
                        },
                        cx,
                    );
                })),
            )
            .child(
                filter_chip(
                    "set-tab-play",
                    "Playback",
                    tab == SettingsTab::Playback,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(
                        Route::Settings {
                            tab: SettingsTab::Playback,
                        },
                        cx,
                    );
                })),
            )
            .child(
                filter_chip(
                    "set-tab-acc",
                    "Account",
                    tab == SettingsTab::Account,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(
                        Route::Settings {
                            tab: SettingsTab::Account,
                        },
                        cx,
                    );
                })),
            );
        col = col.child(tabs);

        match tab {
            SettingsTab::Appearance => {
                let mut modes = div().flex().gap(px(8.0));
                for mode in [ThemeMode::Dark, ThemeMode::Amoled, ThemeMode::Light] {
                    modes = modes.child(
                        filter_chip(
                            format!("theme-mode-{:?}", mode),
                            mode.label(),
                            self.nav.theme_mode == mode,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.theme_mode = mode;
                            cx.notify();
                        })),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .p(px(18.0))
                        .rounded(px(16.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.on_surface)
                                .child("Theme Polarity"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child("Switch between Material 3 Dark, pure-black AMOLED, and Light themes. Cover-derived HCT palettes automatically adapt on detail views."),
                        )
                        .child(modes),
                );
            }
            SettingsTab::Playback => {
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(18.0))
                        .rounded(px(16.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.on_surface)
                                .child("Native Linux Video Playback (mpv)"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(t.on_surface_variant)
                                .child("Hardware decoding (--hwdec=auto-safe), TrueHD / DTS-HD / AC3 / EAC3 / FLAC audio, HDR10 / Dolby Vision direct play, and live JSON IPC progress sync back to Vundabar Server."),
                        ),
                );
            }
            SettingsTab::Account => {
                let user_label = st
                    .snapshot
                    .username
                    .clone()
                    .unwrap_or_else(|| "Not signed in".to_owned());
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .p(px(16.0))
                        .rounded(px(16.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.on_surface)
                                        .child(SharedString::from(user_label)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.on_surface_variant)
                                        .child(SharedString::from(st.snapshot.server_url.clone())),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(outlined_btn("acc-connect", "Switch Server / Sign in", t).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.navigate(Route::Auth, cx);
                                    }),
                                ))
                                .child(tonal_btn("acc-logout", "Sign out", t).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.bridge.send(UiRequest::Logout);
                                        this.navigate(Route::Auth, cx);
                                    }),
                                )),
                        ),
                );

                // API Keys list
                col = col.child(section_header("API Keys", None, t));
                if self.nav.data.api_keys.is_empty() {
                    col = col.child(empty_state(
                        "No API keys",
                        "Create scoped API keys in Vundabar Web or via the core daemon.",
                        t,
                    ));
                } else {
                    for k in &self.nav.data.api_keys {
                        let kid = k.id;
                        col = col.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .p(px(12.0))
                                .rounded(px(12.0))
                                .bg(t.surface_container_low)
                                .border_1()
                                .border_color(t.outline_variant)
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(t.on_surface)
                                        .child(SharedString::from(format!(
                                            "{} ({}…)",
                                            k.name, k.prefix
                                        ))),
                                )
                                .child(
                                    outlined_btn(format!("revoke-key-{kid}"), "Revoke", t)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.bridge.send(UiRequest::RevokeApiKey { key_id: kid });
                                            this.load_route_data(cx);
                                        })),
                                ),
                        );
                    }
                }
            }
        }

        col
    }

    /// Collection detail view (shared by Watch & Read collections).
    pub(crate) fn render_collection_detail(
        &self,
        is_read: bool,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let detail = if is_read {
            self.nav.data.read_collection_detail.as_ref()
        } else {
            self.nav.data.watch_collection_detail.as_ref()
        };
        let Some(cd) = detail else {
            return div().child(loading_state("Loading collection…", t));
        };
        let mut col = div().flex().flex_col().gap(px(14.0));
        col = col.child(section_header(
            SharedString::from(cd.collection.name.clone()),
            None,
            t,
        ));
        if cd.entries.is_empty() {
            return col.child(empty_state("Empty collection", "No entries in this collection yet.", t));
        }
        let mut list = div().flex().flex_col().gap(px(8.0));
        for e in &cd.entries {
            let route = Route::parse_client_route(&e.route).unwrap_or(if is_read {
                Route::ReadWork { id: e.entry_id }
            } else {
                Route::WatchItem { id: e.entry_id }
            });
            list = list.child(
                div()
                    .id(SharedString::from(format!("ce-{}", e.entry_id)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .p(px(12.0))
                    .rounded(px(12.0))
                    .bg(t.surface_container_low)
                    .border_1()
                    .border_color(t.outline_variant)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.surface_container))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(route.clone(), cx);
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.on_surface)
                            .child(SharedString::from(e.title.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child("Open ›"),
                    ),
            );
        }
        col.child(list)
    }

    /// Admin Dashboard (`Overview` | `Libraries` | `Users` | `Tasks`).
    pub(crate) fn render_admin_view(
        &self,
        tab: AdminTab,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header("Admin Dashboard", None, t));

        let mut tabs = div().flex().gap(px(8.0));
        for (tb, label) in [
            (AdminTab::Overview, "Overview"),
            (AdminTab::Libraries, "Libraries"),
            (AdminTab::Users, "Users"),
            (AdminTab::Tasks, "Tasks"),
        ] {
            tabs = tabs.child(
                filter_chip(format!("adm-tab-{label}"), label, tab == tb, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.navigate(Route::Admin { tab: tb }, cx);
                    },
                )),
            );
        }
        col = col.child(tabs);

        if d.loading {
            return col.child(loading_state("Loading admin data…", t));
        }
        if let Some(ref err) = d.error {
            return col.child(error_state("Admin request failed", err, t));
        }

        match tab {
            AdminTab::Overview => {
                if let Some(ref ov) = d.admin_overview {
                    let stats = [
                        ("Server Version", format!("{} ({})", ov.version, ov.git_rev)),
                        ("Watch Items", ov.watch_items.to_string()),
                        ("Read Works", ov.read_works.to_string()),
                        ("Accounts", ov.accounts.to_string()),
                        ("Active Sessions", ov.active_sessions.to_string()),
                        ("Cache Size", format_bytes(ov.storage.cache_dir_bytes)),
                    ];
                    let mut grid = div().flex().flex_wrap().gap(px(12.0));
                    for (k, v) in stats {
                        grid = grid.child(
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
                                        .child(k),
                                )
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(t.on_surface)
                                        .child(SharedString::from(v)),
                                ),
                        );
                    }
                    col = col.child(grid);
                }
            }
            AdminTab::Libraries => {
                for lib in &d.admin_libraries {
                    let lid = lib.id;
                    col = col.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(14.0))
                            .rounded(px(14.0))
                            .bg(t.surface_container_low)
                            .border_1()
                            .border_color(t.outline_variant)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.on_surface)
                                            .child(SharedString::from(lib.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.on_surface_variant)
                                            .child(SharedString::from(format!(
                                                "{} · {}",
                                                lib.kind.as_str(),
                                                lib.root_path
                                            ))),
                                    ),
                            )
                            .child(
                                tonal_btn(format!("scan-lib-{lid}"), "Scan now", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge
                                            .send(UiRequest::TriggerLibraryScan { library_id: lid });
                                        this.bridge.set_toast("Library scan queued");
                                        cx.notify();
                                    }),
                                ),
                            ),
                    );
                }
            }
            AdminTab::Users => {
                for u in &d.admin_users {
                    col = col.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(12.0))
                            .rounded(px(12.0))
                            .bg(t.surface_container_low)
                            .border_1()
                            .border_color(t.outline_variant)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(u.username.clone())),
                            )
                            .child(pill_badge(
                                SharedString::from(u.role.as_str()),
                                t.secondary_container,
                                t.on_secondary_container,
                            )),
                    );
                }
            }
            AdminTab::Tasks => {
                for task in &d.admin_tasks {
                    col = col.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(12.0))
                            .rounded(px(12.0))
                            .bg(t.surface_container_low)
                            .border_1()
                            .border_color(t.outline_variant)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.on_surface)
                                            .child(SharedString::from(task.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.on_surface_variant)
                                            .child(SharedString::from(format!(
                                                "{} · every {}s",
                                                task.kind, task.interval_secs
                                            ))),
                                    ),
                            )
                            .child(pill_badge(
                                if task.enabled { "Enabled" } else { "Disabled" },
                                t.surface_container_high,
                                t.on_surface_variant,
                            )),
                    );
                }
            }
        }

        col
    }
}
