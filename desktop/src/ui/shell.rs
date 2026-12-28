//! Material Design 3 GPUI desktop shell (`vundabar-desktop-ui`).
//!
//! Coordinates top bar, responsive navigation rail/drawer, live SSE Scan HUD,
//! offline banner, modal overlay host (including **`mpv` Playback Modal**),
//! Android-parity fullscreen readers, and input-guarded keyboard shortcuts.

use std::time::Duration;

use gpui::{Context, FocusHandle, FontWeight, SharedString, Window, actions, div, prelude::*, px};
use vundabar_types::AccountRole;

use crate::protocol::{DesktopSpace, UiRequest};
use crate::ui::bridge::{BridgeState, DaemonBridge};
use crate::ui::components::outlined_btn;
use crate::ui::i18n::{DesktopLocale, tr};
use crate::ui::manga_layout::MangaReaderPrefs;
use crate::ui::novel_prefs::NovelReaderPrefs;
use crate::ui::route::{AdminTab, Route, SettingsTab};
use crate::ui::state::{ModalState, NavState};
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
        OpenMpvModal,
        OpenShortcuts,
        EscapeAction,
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
    pub(crate) ao3_fandom: TextField,
    pub(crate) ao3_tag: TextField,
    pub(crate) reader_find: TextField,
    pub(crate) auth_url: TextField,
    pub(crate) auth_user: TextField,
    pub(crate) auth_pass: TextField,
    pub(crate) auth_apikey: TextField,
    pub(crate) pb_audio_lang: TextField,
    pub(crate) pb_sub_lang: TextField,
    pub(crate) form_a: TextField,
    pub(crate) form_b: TextField,
    pub(crate) form_pass: TextField,
    pub(crate) form_pass2: TextField,
    pub(crate) form_multi: TextField,
    last_activate_seq: u64,
    last_snapshot_seq: u64,
    last_cover_seq: u64,
    last_event_seq: u64,
    prefs_hydrated: bool,
}

impl ShellView {
    /// Construct the root shell view and schedule periodic state sync with the core bridge.
    pub fn new(window: &mut Window, cx: &mut Context<Self>, bridge: DaemonBridge) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle);
        window.set_window_title("Vundabar");

        let mut auth_url = TextField::new("http://127.0.0.1:8097", false, cx);
        let st = bridge.state();
        if !st.snapshot.server_url.is_empty() {
            auth_url.set_value(st.snapshot.server_url.clone());
        } else {
            auth_url.set_value("http://127.0.0.1:8097");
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
                        if !view.prefs_hydrated && st.connected {
                            view.hydrate_prefs(&st);
                        }
                        if st.snapshot.needs_setup && view.nav.route != Route::Setup {
                            view.nav.route = Route::Setup;
                        }
                        dirty = true;
                    }
                    if st.cover_seq != view.last_cover_seq {
                        view.last_cover_seq = st.cover_seq;
                        dirty = true;
                    }
                    if st.event_seq != view.last_event_seq {
                        view.last_event_seq = st.event_seq;
                        if matches!(
                            st.last_event_kind.as_deref(),
                            Some("library_updated" | "scan_complete" | "translation_updated")
                        ) {
                            view.load_route_data(cx);
                        }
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
            ao3_input: TextField::new("Search AO3 works, titles…", false, cx),
            ao3_fandom: TextField::new("Fandom filter…", false, cx),
            ao3_tag: TextField::new("Tag filter…", false, cx),
            reader_find: TextField::new("Find in chapter…", false, cx),
            auth_url,
            auth_user: TextField::new("Username", false, cx),
            auth_pass: TextField::new("Password", true, cx),
            auth_apikey: TextField::new("vnd_...", true, cx),
            pb_audio_lang: TextField::new("e.g. jpn, eng, pt-BR", false, cx),
            pb_sub_lang: TextField::new("e.g. eng, pt-BR", false, cx),
            form_a: TextField::new("Enter value…", false, cx),
            form_b: TextField::new("Path / secondary value…", false, cx),
            form_pass: TextField::new("Current / password", true, cx),
            form_pass2: TextField::new("New password", true, cx),
            form_multi: TextField::new_multiline("Paste text…", cx),
            last_activate_seq: 0,
            last_snapshot_seq: 0,
            last_cover_seq: 0,
            last_event_seq: 0,
            prefs_hydrated: false,
        }
    }

    fn hydrate_prefs(&mut self, st: &BridgeState) {
        let p = &st.snapshot.prefs;
        self.nav.theme_mode = p.theme_mode;
        self.nav.locale = DesktopLocale::parse(&p.locale);
        self.nav.data.mpv_prefs = p.mpv_prefs.clone().clamped();
        if let Ok(np) = serde_json::from_str::<NovelReaderPrefs>(&p.novel_prefs_json) {
            self.nav.data.novel_prefs = np.clamped();
        }
        if let Ok(mp) = serde_json::from_str::<MangaReaderPrefs>(&p.manga_prefs_json) {
            self.nav.data.manga_prefs = mp.clamped();
        }
        self.prefs_hydrated = true;
    }

    pub(crate) fn any_input_focused(&self, window: &Window) -> bool {
        self.search_input.focus_handle.is_focused(window)
            || self.ao3_input.focus_handle.is_focused(window)
            || self.ao3_fandom.focus_handle.is_focused(window)
            || self.ao3_tag.focus_handle.is_focused(window)
            || self.reader_find.focus_handle.is_focused(window)
            || self.auth_url.focus_handle.is_focused(window)
            || self.auth_user.focus_handle.is_focused(window)
            || self.auth_pass.focus_handle.is_focused(window)
            || self.auth_apikey.focus_handle.is_focused(window)
            || self.pb_audio_lang.focus_handle.is_focused(window)
            || self.pb_sub_lang.focus_handle.is_focused(window)
            || self.form_a.focus_handle.is_focused(window)
            || self.form_b.focus_handle.is_focused(window)
            || self.form_pass.focus_handle.is_focused(window)
            || self.form_pass2.focus_handle.is_focused(window)
            || self.form_multi.focus_handle.is_focused(window)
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
        self.nav.data.reader_show_drawer = false;
        self.nav.data.reader_show_settings = false;
        self.nav.data.nav_drawer_open = false;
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
        let next = match self.nav.data.search_scope.as_str() {
            "watch" => Route::WatchSearch { query },
            "read" => Route::ReadSearch { query },
            _ => Route::Search { query },
        };
        self.navigate(next, cx);
    }

    pub(crate) fn submit_setup(&mut self, cx: &mut Context<Self>) {
        let server_url = self.auth_url.value.trim().to_owned();
        let username = self.auth_user.value.trim().to_owned();
        let password = self.auth_pass.value.clone();
        if server_url.is_empty() || username.is_empty() || password.is_empty() {
            self.bridge
                .set_toast("Enter server URL, admin username, and password.");
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call_raw(UiRequest::SetupAdmin {
                    server_url,
                    username,
                    password,
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(r) if r.ok => {
                        view.auth_pass.clear();
                        view.bridge.set_toast("Admin account created");
                        view.navigate(Route::WatchHome, cx);
                    }
                    Ok(r) => view
                        .bridge
                        .set_toast(r.message.unwrap_or_else(|| "Setup failed".to_owned())),
                    Err(_) => view.bridge.set_toast("Core daemon disconnected"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn submit_login(&mut self, cx: &mut Context<Self>) {
        let server_url = self.auth_url.value.trim().to_owned();
        let username = self.auth_user.value.trim().to_owned();
        let password = self.auth_pass.value.clone();
        if server_url.is_empty() || username.is_empty() || password.is_empty() {
            self.bridge
                .set_toast("Enter server URL, username, and password.");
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
                        view.auth_pass.clear();
                        view.bridge.set_toast("Signed in");
                        view.navigate(Route::WatchHome, cx);
                    }
                    Ok(r) => view
                        .bridge
                        .set_toast(r.message.unwrap_or_else(|| "Sign-in failed".to_owned())),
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
        self.auth_apikey.clear();
        self.bridge.set_toast("Server & API key saved");
        self.navigate(Route::WatchHome, cx);
    }

    pub(crate) fn load_route_data(&mut self, cx: &mut Context<Self>) {
        self.nav.data.error = None;
        match self.nav.route.clone() {
            Route::WatchLibrary { id, .. } => self.load_watch_library(id, false, cx),
            Route::WatchItem { id } => self.load_watch_item(id, cx),
            Route::WatchSeries { id } => self.load_watch_series(id, cx),
            Route::WatchLikes => self.load_watch_likes(cx),
            Route::WatchHistory => self.load_watch_history(cx),
            Route::WatchCollections => self.load_watch_collections(cx),
            Route::WatchCollection { id } => self.load_collection_detail(id, false, cx),
            Route::WatchSearch { query } => {
                if !query.is_empty() {
                    self.load_search_scoped("watch".to_owned(), query, cx);
                }
            }
            Route::ReadLibrary { id, .. } => self.load_read_library(id, false, cx),
            Route::ReadWork { id } => self.load_read_work(id, cx),
            Route::ReadSeries { id } => self.load_read_series(id, cx),
            Route::ReadLikes => self.load_read_likes(cx),
            Route::ReadHistory => self.load_read_history(cx),
            Route::ReadCollections => self.load_read_collections(cx),
            Route::ReadCollection { id } => self.load_collection_detail(id, true, cx),
            Route::ReadSearch { query } => {
                if !query.is_empty() {
                    self.load_search_scoped("read".to_owned(), query, cx);
                }
            }
            Route::ReadAo3 => self.load_ao3_session(cx),
            Route::ReadAo3Work { ao3_id } => self.load_ao3_work(ao3_id, cx),
            Route::ReadAo3Tag { tag } => self.load_ao3_tag_works(tag, 1, cx),
            Route::ReadTranslations => self.load_translations_data(cx),
            Route::ReaderNovel {
                work_id,
                chapter_idx,
            } => self.load_novel_chapter(work_id, chapter_idx, cx),
            Route::ReaderManga { work_id, .. } => self.load_manga_manifest(work_id, cx),
            Route::Search { query } => {
                if !query.is_empty() {
                    self.load_search_scoped("all".to_owned(), query, cx);
                }
            }
            Route::Settings {
                tab: SettingsTab::Account,
            } => self.load_account_data(cx),
            Route::Settings {
                tab: SettingsTab::Playback,
            } => self.load_playback_prefs(cx),
            Route::Admin { tab } => self.load_admin_tab(tab, cx),
            Route::Auth
            | Route::Setup
            | Route::WatchHome
            | Route::WatchLibraries
            | Route::ReadHome
            | Route::ReadLibraries
            | Route::Settings { .. } => {
                self.nav.data.loading = false;
            }
        }
    }

    fn render_nav_rail(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = self.nav.locale;
        let active_space = self.nav.route.space().unwrap_or(st.snapshot.active_space);
        let is_admin = st.snapshot.role == Some(AccountRole::Admin);

        let mut primary_items: Vec<(&'static str, Route)> = match active_space {
            DesktopSpace::Watch => vec![
                (tr(locale, "nav.home"), Route::WatchHome),
                (tr(locale, "nav.libraries"), Route::WatchLibraries),
                (tr(locale, "nav.collections"), Route::WatchCollections),
                (tr(locale, "nav.likes"), Route::WatchLikes),
                (tr(locale, "nav.history"), Route::WatchHistory),
            ],
            DesktopSpace::Read => {
                let mut v = vec![
                    (tr(locale, "nav.home"), Route::ReadHome),
                    (tr(locale, "nav.libraries"), Route::ReadLibraries),
                    (tr(locale, "nav.collections"), Route::ReadCollections),
                    (tr(locale, "nav.likes"), Route::ReadLikes),
                    (tr(locale, "nav.history"), Route::ReadHistory),
                ];
                if st.snapshot.ao3_available {
                    v.push((tr(locale, "nav.ao3"), Route::ReadAo3));
                }
                if st.snapshot.translations_available {
                    v.push((tr(locale, "nav.translations"), Route::ReadTranslations));
                }
                v
            }
        };
        primary_items.push((
            tr(locale, "nav.search"),
            Route::Search {
                query: self.search_input.value.clone(),
            },
        ));

        let rail = div()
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
            let selected =
                std::mem::discriminant(&self.nav.route) == std::mem::discriminant(&target);
            top = top.child(self.rail_item(label, target, selected, t, cx));
        }

        let mut bottom = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(t.outline_variant)
            .child(self.rail_item(
                tr(locale, "nav.settings"),
                Route::Settings {
                    tab: SettingsTab::Appearance,
                },
                matches!(self.nav.route, Route::Settings { .. }),
                t,
                cx,
            ))
            .child(self.rail_item(
                tr(locale, "nav.account"),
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
        if is_admin && !st.snapshot.external_bridge_limited {
            bottom = bottom.child(self.rail_item(
                tr(locale, "nav.admin"),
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
                .child(tr(locale, "nav.quit_core")),
        );

        rail.child(top).child(bottom)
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
            scroller = scroller.child(div().flex().child(
                outlined_btn("nav-back-btn", tr(self.nav.locale, "common.back"), t).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.go_back(cx);
                    }),
                ),
            ));
        }

        let body: gpui::AnyElement = match self.nav.route.clone() {
            Route::Auth => self.render_auth_view(window, t, cx).into_any_element(),
            Route::Setup => self.render_setup_view(window, t, cx).into_any_element(),
            Route::WatchHome => self.render_watch_home(st, t, cx).into_any_element(),
            Route::WatchLibraries => self.render_watch_libraries(st, t, cx).into_any_element(),
            Route::WatchLibrary { id, name } => self
                .render_watch_library_browse(id, &name, t, cx)
                .into_any_element(),
            Route::WatchItem { id } => self.render_watch_item_detail(id, t, cx).into_any_element(),
            Route::WatchSeries { id } => self
                .render_watch_series_detail(id, t, cx)
                .into_any_element(),
            Route::WatchCollections => self
                .render_collections_shared(false, t, cx)
                .into_any_element(),
            Route::WatchCollection { .. } => self
                .render_collection_detail(false, t, cx)
                .into_any_element(),
            Route::WatchLikes => self.render_watch_likes(t, cx).into_any_element(),
            Route::WatchHistory => self.render_watch_history(t, cx).into_any_element(),
            Route::WatchSearch { .. } => self
                .render_search_view("watch", window, t, cx)
                .into_any_element(),
            Route::ReadHome => self.render_read_home(st, t, cx).into_any_element(),
            Route::ReadLibraries => self.render_read_libraries(st, t, cx).into_any_element(),
            Route::ReadLibrary { id, name } => self
                .render_read_library_browse(id, &name, t, cx)
                .into_any_element(),
            Route::ReadWork { id } => self.render_read_work_detail(id, t, cx).into_any_element(),
            Route::ReadSeries { id } => {
                self.render_read_series_detail(id, t, cx).into_any_element()
            }
            Route::ReadCollections => self
                .render_collections_shared(true, t, cx)
                .into_any_element(),
            Route::ReadCollection { .. } => self
                .render_collection_detail(true, t, cx)
                .into_any_element(),
            Route::ReadLikes => self.render_read_likes(t, cx).into_any_element(),
            Route::ReadHistory => self.render_read_history(t, cx).into_any_element(),
            Route::ReadSearch { .. } => self
                .render_search_view("read", window, t, cx)
                .into_any_element(),
            Route::ReadAo3 => self.render_ao3_hub(st, window, t, cx).into_any_element(),
            Route::ReadAo3Work { ao3_id } => self
                .render_ao3_work_detail(&ao3_id, t, cx)
                .into_any_element(),
            Route::ReadAo3Tag { tag } => self.render_ao3_tag_works(&tag, t, cx).into_any_element(),
            Route::ReadTranslations => self
                .render_translations_view(st, window, t, cx)
                .into_any_element(),
            Route::Search { .. } => self
                .render_search_view("all", window, t, cx)
                .into_any_element(),
            Route::Settings { tab } => self
                .render_settings_view(tab, st, window, t, cx)
                .into_any_element(),
            Route::Admin { tab } => self.render_admin_view(tab, t, cx).into_any_element(),
            Route::ReaderNovel { .. } | Route::ReaderManga { .. } => div().into_any_element(),
        };

        scroller = scroller.child(body);
        if let Some(ref toast) = st.toast {
            scroller = scroller.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt(px(12.0))
                    .px(px(14.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(t.secondary_container)
                    .text_color(t.on_secondary_container)
                    .text_xs()
                    .child(SharedString::from(toast.clone()))
                    .child(outlined_btn("toast-dismiss", "×", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.bridge.clear_toast();
                            cx.notify();
                        },
                    ))),
            );
        }
        scroller
    }
}

impl Render for ShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.bridge.state();
        let t = self.active_theme();
        let compact = f32::from(window.viewport_size().width) < 820.0;

        let mut root = div()
            .id("vundabar-desktop-root")
            .relative()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SwitchToWatch, window, cx| {
                if !this.any_input_focused(window) {
                    this.set_space(DesktopSpace::Watch, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SwitchToRead, window, cx| {
                if !this.any_input_focused(window) {
                    this.set_space(DesktopSpace::Read, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if !this.any_input_focused(window) {
                    let fh = this.search_input.focus_handle.clone();
                    window.focus(&fh);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| {
                this.go_back(cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshHome, window, cx| {
                if !this.any_input_focused(window) {
                    this.bridge.send(UiRequest::RefreshHome);
                    this.load_route_data(cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenMpvModal, window, cx| {
                if !this.any_input_focused(window)
                    && this.bridge.state().snapshot.now_playing.is_some()
                {
                    this.nav.data.modal = Some(ModalState::MpvPlayback);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenShortcuts, window, cx| {
                if !this.any_input_focused(window) {
                    this.nav.data.modal = Some(ModalState::KeyboardShortcuts);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &EscapeAction, _, cx| {
                if this.nav.data.modal.is_some() {
                    this.nav.data.modal = None;
                    cx.notify();
                } else if this.nav.route.is_immersive() {
                    this.go_back(cx);
                }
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

        // Fullscreen immersive readers
        if self.nav.route.is_immersive() {
            root = match self.nav.route {
                Route::ReaderNovel {
                    work_id,
                    chapter_idx,
                } => root.child(self.render_reader_novel(work_id, chapter_idx, window, t, cx)),
                Route::ReaderManga { work_id, page_idx } => {
                    root.child(self.render_reader_manga(work_id, page_idx, t, cx))
                }
                _ => root,
            };
            if let Some(modal) = self.render_modal_overlay(&st, window, t, cx) {
                root = root.child(modal);
            }
            return root;
        }

        root = root.child(self.render_top_bar(&st, compact, window, t, cx));
        if let Some(banner) = self.render_offline_banner(&st, t, cx) {
            root = root.child(banner);
        }
        let mut body_row = div().flex().flex_1().overflow_hidden();
        if !compact || self.nav.data.nav_drawer_open {
            body_row = body_row.child(self.render_nav_rail(&st, t, cx));
        }
        body_row = body_row.child(self.render_main_content(&st, window, t, cx));
        root = root.child(body_row);

        if let Some(bar) = self.render_now_playing_bar(&st, t, cx) {
            root = root.child(bar);
        }
        if let Some(hud) = self.render_scan_hud(&st, t, cx) {
            root = root.child(hud);
        }
        if let Some(modal) = self.render_modal_overlay(&st, window, t, cx) {
            root = root.child(modal);
        }
        root
    }
}
