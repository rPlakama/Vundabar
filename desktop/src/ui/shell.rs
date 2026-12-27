//! Material Design 3 GPUI desktop shell (`vundabar-desktop-ui`).
//!
//! 1:1 native port of Vundabar Web Shell over Musika's headless-core +
//! disposable GPUI window architecture:
//! - Top App Bar: Brand, Watch|Read switcher, inline Universal Search input,
//!   Connectivity Pill, Account chip.
//! - Left Navigation Rail: Home, Libraries, Collections, Likes, History (+ AO3
//!   in Read), plus pinned Settings, Account, Admin (if admin), and Quit Core.
//! - Fullscreen Immersive Readers (Novel + Manga) that hide shell chrome.
//! - Native `mpv` Now Playing control bar at the bottom when a video is active.

use std::time::Duration;

use gpui::{Context, FocusHandle, FontWeight, SharedString, Window, actions, div, prelude::*, px};
use vundabar_types::AccountRole;

use crate::protocol::{DesktopSpace, ServerConnectivity, UiRequest};
use crate::ui::bridge::{BridgeState, DaemonBridge};
use crate::ui::components::{format_duration, initials, outlined_btn, pill_badge, tonal_btn};
use crate::ui::route::{AdminTab, Route, SettingsTab};
use crate::ui::state::NavState;
use crate::ui::text_input::TextField;
use crate::ui::theme::DesktopTheme;

actions!(
    vundabar_desktop,
    [
        SwitchToWatch,
        SwitchToRead,
        FocusSearch,
        GoBack,
        RefreshHome,
        QuitCore
    ]
);

/// Root GPUI view for Vundabar Desktop.
pub struct ShellView {
    pub(crate) focus_handle: FocusHandle,
    pub(crate) bridge: DaemonBridge,
    pub(crate) nav: NavState,
    pub(crate) search_input: TextField,
    pub(crate) ao3_input: TextField,
    pub(crate) auth_url: TextField,
    pub(crate) auth_user: TextField,
    pub(crate) auth_pass: TextField,
    pub(crate) auth_apikey: TextField,
    last_activate_seq: u64,
    last_snapshot_seq: u64,
    last_cover_seq: u64,
}

impl ShellView {
    /// Construct the root shell view and schedule periodic state sync with the core bridge.
    pub fn new(window: &mut Window, cx: &mut Context<Self>, bridge: DaemonBridge) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle);

        let mut auth_url = TextField::new("http://127.0.0.1:8097", false, cx);
        let st = bridge.state();
        if !st.snapshot.server_url.is_empty() {
            auth_url.value = st.snapshot.server_url.clone();
        } else {
            auth_url.value = "http://127.0.0.1:8097".to_owned();
        }

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let keep_going = this.update(cx, |view, cx| {
                    let st = view.bridge.state();
                    if st.should_exit {
                        cx.quit();
                        return false;
                    }
                    if st.activate_seq != view.last_activate_seq {
                        view.last_activate_seq = st.activate_seq;
                        cx.activate(true);
                    }
                    let mut dirty = false;
                    if st.snapshot.seq != view.last_snapshot_seq {
                        view.last_snapshot_seq = st.snapshot.seq;
                        dirty = true;
                    }
                    if st.cover_seq != view.last_cover_seq {
                        view.last_cover_seq = st.cover_seq;
                        dirty = true;
                    }
                    if dirty {
                        cx.notify();
                    }
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();

        Self {
            focus_handle,
            bridge,
            nav: NavState::default(),
            search_input: TextField::new("Search titles, @Library, @AO3, @tag…", false, cx),
            ao3_input: TextField::new("Search AO3 works, fandoms, tags…", false, cx),
            auth_url,
            auth_user: TextField::new("Username", false, cx),
            auth_pass: TextField::new("Password", true, cx),
            auth_apikey: TextField::new("vnd_...", true, cx),
            last_activate_seq: 0,
            last_snapshot_seq: 0,
            last_cover_seq: 0,
        }
    }

    pub(crate) fn active_theme(&self) -> DesktopTheme {
        if let Some(ref scheme) = self.nav.data.active_palette {
            DesktopTheme::from_scheme(self.nav.theme_mode, scheme)
        } else {
            DesktopTheme::for_mode(self.nav.theme_mode, None)
        }
    }

    pub(crate) fn set_space(&mut self, space: DesktopSpace, cx: &mut Context<Self>) {
        self.bridge.send(UiRequest::SetSpace { space });
        let target = match space {
            DesktopSpace::Watch => Route::WatchHome,
            DesktopSpace::Read => Route::ReadHome,
        };
        self.navigate(target, cx);
    }

    pub(crate) fn navigate(&mut self, next: Route, cx: &mut Context<Self>) {
        if self.nav.route != next {
            self.nav.history.push(self.nav.route.clone());
            if self.nav.history.len() > 64 {
                self.nav.history.remove(0);
            }
            self.nav.route = next;
        }
        self.nav.data.primary_menu_open = false;
        self.nav.data.like_menu_open = false;
        self.nav.data.reader_hud_hidden = false;
        self.nav.data.reader_show_toc = false;
        self.nav.data.reader_show_settings = false;
        self.nav.data.active_palette = None;
        self.load_route_data(cx);
        cx.notify();
    }

    pub(crate) fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.nav.history.pop() {
            self.nav.route = prev;
            self.nav.data.active_palette = None;
            self.load_route_data(cx);
            cx.notify();
        }
    }

    pub(crate) fn submit_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.value.trim().to_owned();
        self.navigate(Route::Search { query }, cx);
    }

    pub(crate) fn submit_login(&mut self, cx: &mut Context<Self>) {
        let server_url = self.auth_url.value.trim().to_owned();
        let username = self.auth_user.value.trim().to_owned();
        let password = self.auth_pass.value.clone();
        if server_url.is_empty() || username.is_empty() || password.is_empty() {
            self.bridge.set_toast("Enter server URL, username, and password.");
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        self.bridge.set_toast("Signing in…");
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call_raw(UiRequest::Login {
                    server_url,
                    username,
                    password,
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(r) if r.ok => {
                        view.auth_pass.value.clear();
                        view.bridge.set_toast("Signed in");
                        view.navigate(Route::WatchHome, cx);
                    }
                    Ok(r) => view.bridge.set_toast(
                        r.message.unwrap_or_else(|| "Sign-in failed".to_owned()),
                    ),
                    Err(_) => view.bridge.set_toast("Core daemon disconnected"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn submit_api_key(&mut self, cx: &mut Context<Self>) {
        let server_url = self.auth_url.value.trim().to_owned();
        let key = self.auth_apikey.value.trim().to_owned();
        self.bridge.send(UiRequest::SetServer {
            server_url,
            api_key: Some(key),
        });
        self.auth_apikey.value.clear();
        self.bridge.set_toast("Server & API key saved");
        self.navigate(Route::WatchHome, cx);
    }

    pub(crate) fn load_route_data(&mut self, cx: &mut Context<Self>) {
        self.nav.data.error = None;
        match self.nav.route.clone() {
            Route::WatchLibrary { id, .. } => self.load_watch_library(id, cx),
            Route::WatchItem { id } => self.load_watch_item(id, cx),
            Route::WatchSeries { id } => self.load_watch_series(id, cx),
            Route::WatchLikes => self.load_watch_likes(cx),
            Route::WatchHistory => self.load_watch_history(cx),
            Route::WatchCollections => self.load_watch_collections(cx),
            Route::WatchCollection { id } => self.load_collection_detail(id, false, cx),
            Route::ReadLibrary { id, .. } => self.load_read_library(id, cx),
            Route::ReadWork { id } => self.load_read_work(id, cx),
            Route::ReadSeries { id } => self.load_read_series(id, cx),
            Route::ReadLikes => self.load_read_likes(cx),
            Route::ReadHistory => self.load_read_history(cx),
            Route::ReadCollections => self.load_read_collections(cx),
            Route::ReadCollection { id } => self.load_collection_detail(id, true, cx),
            Route::ReaderNovel {
                work_id,
                chapter_idx,
            } => self.load_novel_chapter(work_id, chapter_idx, cx),
            Route::ReaderManga { work_id, .. } => self.load_manga_manifest(work_id, cx),
            Route::Search { query } => {
                if !query.is_empty() {
                    self.load_search(query, cx);
                }
            }
            Route::Settings {
                tab: SettingsTab::Account,
            } => self.load_account_data(cx),
            Route::Admin { tab } => self.load_admin_tab(tab, cx),
            Route::Auth
            | Route::WatchHome
            | Route::WatchLibraries
            | Route::ReadHome
            | Route::ReadLibraries
            | Route::ReadAo3
            | Route::Settings { .. } => {
                self.nav.data.loading = false;
            }
        }
    }

    fn render_top_bar(
        &self,
        st: &BridgeState,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_space = self
            .nav
            .route
            .space()
            .unwrap_or(st.snapshot.active_space);
        let (status_label, status_bg, status_fg) = match st.snapshot.connectivity {
            ServerConnectivity::Online => ("Online", t.primary_container, t.on_primary_container),
            ServerConnectivity::Connecting => (
                "Connecting…",
                t.secondary_container,
                t.on_secondary_container,
            ),
            ServerConnectivity::AuthRequired => (
                "Sign in",
                t.secondary_container,
                t.on_secondary_container,
            ),
            ServerConnectivity::Offline => ("Offline", t.error_container, t.on_error_container),
        };
        let avatar_text = st
            .snapshot
            .username
            .as_deref()
            .map(initials)
            .unwrap_or_else(|| "?".to_owned());

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(14.0))
            .px(px(18.0))
            .py(px(10.0))
            .bg(t.surface_container_low)
            .border_b_1()
            .border_color(t.outline_variant)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .id("brand-home")
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_space(active_space, cx);
                            }))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.on_surface)
                                    .child("Vundabar"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.on_surface_variant)
                                    .child("Watch & Read"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .p(px(3.0))
                            .rounded(px(999.0))
                            .bg(t.surface_container_high)
                            .border_1()
                            .border_color(t.outline_variant)
                            .child(self.space_pill("Watch", DesktopSpace::Watch, active_space, t, cx))
                            .child(self.space_pill("Read", DesktopSpace::Read, active_space, t, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .max_w(px(440.0))
                    .gap(px(6.0))
                    .child(self.search_input.render_box(
                        "topbar-search",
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
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(pill_badge(status_label, status_bg, status_fg))
                    .child(
                        div()
                            .id("topbar-account")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(999.0))
                            .bg(t.primary_container)
                            .text_color(t.on_primary_container)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(
                                    Route::Settings {
                                        tab: SettingsTab::Account,
                                    },
                                    cx,
                                );
                            }))
                            .child(SharedString::from(avatar_text)),
                    ),
            )
    }

    fn space_pill(
        &self,
        label: &'static str,
        target: DesktopSpace,
        active: DesktopSpace,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = target == active;
        div()
            .id(SharedString::from(format!("space-{label}")))
            .px(px(14.0))
            .py(px(5.0))
            .rounded(px(999.0))
            .cursor_pointer()
            .bg(if selected {
                t.primary_container
            } else {
                t.surface_container_high
            })
            .text_color(if selected {
                t.on_primary_container
            } else {
                t.on_surface_variant
            })
            .text_sm()
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_space(target, cx);
            }))
            .child(label)
    }

    fn render_nav_rail(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_space = self
            .nav
            .route
            .space()
            .unwrap_or(st.snapshot.active_space);
        let is_admin = st.snapshot.role == Some(AccountRole::Admin);

        let mut primary_items: Vec<(&'static str, Route)> = match active_space {
            DesktopSpace::Watch => vec![
                ("Home", Route::WatchHome),
                ("Libraries", Route::WatchLibraries),
                ("Collections", Route::WatchCollections),
                ("Likes", Route::WatchLikes),
                ("History", Route::WatchHistory),
            ],
            DesktopSpace::Read => vec![
                ("Home", Route::ReadHome),
                ("Libraries", Route::ReadLibraries),
                ("Collections", Route::ReadCollections),
                ("Likes", Route::ReadLikes),
                ("History", Route::ReadHistory),
                ("AO3 Hub", Route::ReadAo3),
            ],
        };
        primary_items.push((
            "Search",
            Route::Search {
                query: self.search_input.value.clone(),
            },
        ));

        let mut rail = div()
            .flex()
            .flex_col()
            .justify_between()
            .w(px(200.0))
            .flex_none()
            .p(px(12.0))
            .bg(t.surface_container_low)
            .border_r_1()
            .border_color(t.outline_variant);

        let mut top = div().flex().flex_col().gap(px(4.0)).child(
            div()
                .px(px(12.0))
                .py(px(6.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.on_surface_variant)
                .child("NAVIGATION"),
        );

        for (label, target) in primary_items {
            let selected = std::mem::discriminant(&self.nav.route) == std::mem::discriminant(&target);
            top = top.child(self.rail_item(label, target, selected, t, cx));
        }

        let mut bottom = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(t.outline_variant);
        bottom = bottom
            .child(self.rail_item(
                "Settings",
                Route::Settings {
                    tab: SettingsTab::Appearance,
                },
                matches!(self.nav.route, Route::Settings { .. }),
                t,
                cx,
            ))
            .child(self.rail_item(
                "Account",
                Route::Settings {
                    tab: SettingsTab::Account,
                },
                matches!(
                    self.nav.route,
                    Route::Settings {
                        tab: SettingsTab::Account
                    }
                ),
                t,
                cx,
            ));
        if is_admin {
            bottom = bottom.child(self.rail_item(
                "Admin",
                Route::Admin {
                    tab: AdminTab::Overview,
                },
                matches!(self.nav.route, Route::Admin { .. }),
                t,
                cx,
            ));
        }
        bottom = bottom.child(
            div()
                .id("rail-quit")
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(999.0))
                .cursor_pointer()
                .text_xs()
                .text_color(t.on_surface_variant)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.bridge.send(UiRequest::QuitCore);
                    cx.quit();
                }))
                .child("Quit Core (Ctrl+Q)"),
        );

        rail = rail.child(top).child(bottom);
        rail
    }

    fn rail_item(
        &self,
        label: &'static str,
        target: Route,
        selected: bool,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("rail-{label}")))
            .px(px(14.0))
            .py(px(9.0))
            .rounded(px(999.0))
            .cursor_pointer()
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
            .text_sm()
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.navigate(target.clone(), cx);
            }))
            .child(label)
    }

    fn render_now_playing_bar(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let np = st.snapshot.now_playing.as_ref()?;
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(18.0))
                .py(px(10.0))
                .bg(t.surface_container_high)
                .border_t_1()
                .border_color(t.outline_variant)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(pill_badge("mpv", t.primary_container, t.on_primary_container))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.on_surface)
                                .child(SharedString::from(np.title.clone())),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child(SharedString::from(format!(
                                    "{} / {}",
                                    format_duration(np.position_ms),
                                    format_duration(np.duration_ms)
                                ))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(outlined_btn("np-back10", "−10s", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.bridge.send(UiRequest::PlayerSeek { delta_secs: -10.0 });
                                cx.notify();
                            },
                        )))
                        .child(
                            tonal_btn("np-pause", if np.paused { "Resume" } else { "Pause" }, t)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.bridge.send(UiRequest::PlayerTogglePause);
                                    cx.notify();
                                })),
                        )
                        .child(outlined_btn("np-fwd10", "+10s", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.bridge.send(UiRequest::PlayerSeek { delta_secs: 10.0 });
                                cx.notify();
                            },
                        )))
                        .child(outlined_btn("np-stop", "Stop", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.bridge.send(UiRequest::PlayerStop);
                                cx.notify();
                            },
                        ))),
                ),
        )
    }

    fn render_main_content(
        &self,
        st: &BridgeState,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut scroller = div()
            .id("main-scroll-area")
            .flex_1()
            .overflow_y_scroll()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(14.0));

        if !self.nav.history.is_empty() {
            scroller = scroller.child(
                div().flex().child(
                    outlined_btn("nav-back-btn", "← Back", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.go_back(cx);
                        },
                    )),
                ),
            );
        }

        let body: gpui::AnyElement = match self.nav.route {
            Route::Auth => self.render_auth_view(window, t, cx).into_any_element(),
            Route::WatchHome => self.render_watch_home(st, t, cx).into_any_element(),
            Route::WatchLibraries => self.render_watch_libraries(st, t, cx).into_any_element(),
            Route::WatchLibrary { id, ref name } => self
                .render_watch_library_browse(id, name, t, cx)
                .into_any_element(),
            Route::WatchItem { .. } => self.render_watch_item_detail(t, cx).into_any_element(),
            Route::WatchSeries { .. } => self.render_watch_series_detail(t, cx).into_any_element(),
            Route::WatchCollections => self.render_watch_collections(t, cx).into_any_element(),
            Route::WatchCollection { .. } => {
                self.render_collection_detail(false, t, cx).into_any_element()
            }
            Route::WatchLikes => self
                .render_watch_list(
                    "Watch Likes",
                    self.nav.data.watch_likes.as_ref().map(|l| l.items.as_slice()),
                    t,
                    cx,
                )
                .into_any_element(),
            Route::WatchHistory => self
                .render_watch_list(
                    "Watch History",
                    self.nav.data.watch_history.as_ref().map(|l| l.items.as_slice()),
                    t,
                    cx,
                )
                .into_any_element(),
            Route::ReadHome => self.render_read_home(st, t, cx).into_any_element(),
            Route::ReadLibraries => self.render_read_libraries(st, t, cx).into_any_element(),
            Route::ReadLibrary { id, ref name } => self
                .render_read_library_browse(id, name, t, cx)
                .into_any_element(),
            Route::ReadWork { .. } => self.render_read_work_detail(t, cx).into_any_element(),
            Route::ReadSeries { .. } => self.render_read_series_detail(t, cx).into_any_element(),
            Route::ReadCollections => self.render_read_collections(t, cx).into_any_element(),
            Route::ReadCollection { .. } => {
                self.render_collection_detail(true, t, cx).into_any_element()
            }
            Route::ReadLikes => self
                .render_read_list(
                    "Read Likes",
                    self.nav.data.read_likes.as_ref().map(|l| l.works.as_slice()),
                    t,
                    cx,
                )
                .into_any_element(),
            Route::ReadHistory => self
                .render_read_list(
                    "Read History",
                    self.nav.data.read_history.as_ref().map(|l| l.works.as_slice()),
                    t,
                    cx,
                )
                .into_any_element(),
            Route::ReadAo3 => self.render_ao3_hub(window, t, cx).into_any_element(),
            Route::Search { .. } => self.render_search_view(window, t, cx).into_any_element(),
            Route::Settings { tab } => self.render_settings_view(tab, st, t, cx).into_any_element(),
            Route::Admin { tab } => self.render_admin_view(tab, t, cx).into_any_element(),
            Route::ReaderNovel { .. } | Route::ReaderManga { .. } => div().into_any_element(),
        };

        scroller = scroller.child(body);
        if let Some(ref toast) = st.toast {
            scroller = scroller.child(
                div()
                    .mt(px(12.0))
                    .px(px(14.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(t.secondary_container)
                    .text_color(t.on_secondary_container)
                    .text_xs()
                    .child(SharedString::from(toast.clone())),
            );
        }
        scroller
    }
}

impl Render for ShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.bridge.state();
        let t = self.active_theme();

        let mut root = div()
            .id("vundabar-desktop-root")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SwitchToWatch, _, cx| {
                this.set_space(DesktopSpace::Watch, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchToRead, _, cx| {
                this.set_space(DesktopSpace::Read, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                let fh = this.search_input.focus_handle.clone();
                window.focus(&fh);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| {
                this.go_back(cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshHome, _, cx| {
                this.bridge.send(UiRequest::RefreshHome);
                this.load_route_data(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &QuitCore, _, cx| {
                this.bridge.send(UiRequest::QuitCore);
                cx.quit();
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(t.surface)
            .text_color(t.on_surface);

        // Fullscreen immersive readers bypass top bar + nav rail.
        if self.nav.route.is_immersive() {
            return match self.nav.route {
                Route::ReaderNovel {
                    work_id,
                    chapter_idx,
                } => root.child(self.render_reader_novel(work_id, chapter_idx, t, cx)),
                Route::ReaderManga { work_id, page_idx } => {
                    root.child(self.render_reader_manga(work_id, page_idx, t, cx))
                }
                _ => root,
            };
        }

        root = root
            .child(self.render_top_bar(&st, window, t, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.render_nav_rail(&st, t, cx))
                    .child(self.render_main_content(&st, window, t, cx)),
            );

        if let Some(bar) = self.render_now_playing_bar(&st, t, cx) {
            root = root.child(bar);
        }
        root
    }
}
