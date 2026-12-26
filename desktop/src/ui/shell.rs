//! Material Design 3 GPUI desktop shell (`vundabar-desktop-ui`).
//!
//! Renders the Watch | Read space switcher, connectivity pill (Online / Offline
//! / Auth Required), navigation rail, and live Watch/Read home shelves synced
//! from the headless core daemon over `daemon.sock`.

use std::time::Duration;

use gpui::{Context, FocusHandle, SharedString, Window, actions, div, prelude::*, px};

use crate::protocol::{DesktopSpace, ServerConnectivity, UiRequest};
use crate::ui::bridge::{BridgeState, DaemonBridge};
use crate::ui::theme::DesktopTheme;

actions!(
    vundabar_desktop,
    [SwitchToWatch, SwitchToRead, RefreshHome, QuitCore]
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavSection {
    Home,
    Libraries,
    Continue,
    Recent,
}

/// Root GPUI view for Vundabar Desktop.
pub struct ShellView {
    focus_handle: FocusHandle,
    theme: DesktopTheme,
    bridge: DaemonBridge,
    section: NavSection,
    last_activate_seq: u64,
    last_snapshot_seq: u64,
}

impl ShellView {
    /// Construct the root shell view and schedule periodic state sync with the core bridge.
    pub fn new(window: &mut Window, cx: &mut Context<Self>, bridge: DaemonBridge) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle);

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
                    if st.snapshot.seq != view.last_snapshot_seq {
                        view.last_snapshot_seq = st.snapshot.seq;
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
            theme: DesktopTheme::dark_default(),
            bridge,
            section: NavSection::Home,
            last_activate_seq: 0,
            last_snapshot_seq: 0,
        }
    }

    fn set_space(&mut self, space: DesktopSpace, cx: &mut Context<Self>) {
        self.bridge.send(UiRequest::SetSpace { space });
        cx.notify();
    }

    fn render_top_bar(&self, st: &BridgeState, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let active_space = st.snapshot.active_space;
        let (status_label, status_bg, status_fg) = match st.snapshot.connectivity {
            ServerConnectivity::Online => ("Online", t.primary_container, t.on_primary_container),
            ServerConnectivity::Connecting => (
                "Connecting…",
                t.secondary_container,
                t.on_secondary_container,
            ),
            ServerConnectivity::AuthRequired => (
                "Auth required",
                t.secondary_container,
                t.on_secondary_container,
            ),
            ServerConnectivity::Offline => ("Offline", t.error_container, t.on_error_container),
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(20.0))
            .py(px(12.0))
            .bg(t.surface_container_low)
            .border_b_1()
            .border_color(t.outline_variant)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(t.on_surface)
                            .child("Vundabar"),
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
                            .child(self.space_pill("Watch", DesktopSpace::Watch, active_space, cx))
                            .child(self.space_pill("Read", DesktopSpace::Read, active_space, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(999.0))
                            .bg(status_bg)
                            .text_color(status_fg)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(status_label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child(SharedString::from(st.snapshot.server_url.clone())),
                    )
                    .child(
                        div()
                            .id("refresh-btn")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(999.0))
                            .bg(t.surface_container_high)
                            .text_color(t.on_surface)
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bridge.send(UiRequest::RefreshHome);
                                cx.notify();
                            }))
                            .child("Refresh"),
                    )
                    .child(
                        div()
                            .id("quit-core-btn")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(999.0))
                            .border_1()
                            .border_color(t.outline)
                            .text_color(t.on_surface_variant)
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bridge.send(UiRequest::QuitCore);
                                cx.quit();
                            }))
                            .child("Quit"),
                    ),
            )
    }

    fn space_pill(
        &self,
        label: &'static str,
        target: DesktopSpace,
        active: DesktopSpace,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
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
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::MEDIUM
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_space(target, cx);
            }))
            .child(label)
    }

    fn render_nav_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let items = [
            (NavSection::Home, "Home"),
            (NavSection::Libraries, "Libraries"),
            (NavSection::Continue, "Continue"),
            (NavSection::Recent, "Recent"),
        ];
        let mut rail = div()
            .flex()
            .flex_col()
            .w(px(196.0))
            .p(px(12.0))
            .gap(px(6.0))
            .bg(t.surface_container_low)
            .border_r_1()
            .border_color(t.outline_variant);
        for (sec, label) in items {
            let selected = self.section == sec;
            rail = rail.child(
                div()
                    .id(SharedString::from(format!("nav-{label}")))
                    .px(px(14.0))
                    .py(px(10.0))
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
                        gpui::FontWeight::SEMIBOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = sec;
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        rail
    }

    fn render_body(&self, st: &BridgeState) -> impl IntoElement {
        let t = self.theme;
        let snap = &st.snapshot;
        let mut col = div()
            .flex()
            .flex_col()
            .flex_1()
            .p(px(24.0))
            .gap(px(16.0))
            .overflow_hidden();

        let title = match snap.active_space {
            DesktopSpace::Watch => "Watch",
            DesktopSpace::Read => "Read",
        };
        let subtitle = match snap.active_space {
            DesktopSpace::Watch => {
                "Films, series and anime — Musika headless-core + GPUI desktop client."
            }
            DesktopSpace::Read => {
                "Manga, novels, books, AO3 and translations — synced via headless core."
            }
        };
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_2xl()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.on_surface)
                        .child(title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(t.on_surface_variant)
                        .child(subtitle),
                ),
        );

        if let Some(ref err) = snap.last_error {
            col = col.child(
                div()
                    .p(px(12.0))
                    .rounded(px(12.0))
                    .bg(t.surface_container_high)
                    .border_1()
                    .border_color(t.outline_variant)
                    .text_sm()
                    .text_color(t.on_surface)
                    .child(SharedString::from(err.clone())),
            );
        }

        let summary = format!(
            "Core v{} · Local ledger: {} permanent item(s), {} KiB cache · Keys: 1 Watch · 2 Read · R Refresh · Ctrl+Q Quit Core",
            st.core_version
                .as_deref()
                .unwrap_or(env!("CARGO_PKG_VERSION")),
            snap.offline_permanent_count,
            snap.offline_cache_bytes / 1024
        );
        col = col.child(
            div()
                .p(px(12.0))
                .rounded(px(12.0))
                .bg(t.surface_container)
                .text_xs()
                .text_color(t.on_surface_variant)
                .child(SharedString::from(summary)),
        );

        match snap.active_space {
            DesktopSpace::Watch => {
                if let Some(ref home) = snap.watch_home {
                    let entries: Vec<(String, String)> = match self.section {
                        NavSection::Libraries => home
                            .libraries
                            .iter()
                            .map(|l| {
                                (
                                    l.name.clone(),
                                    format!("{} items", l.entry_count.unwrap_or(0)),
                                )
                            })
                            .collect(),
                        NavSection::Continue => home
                            .continue_watching
                            .iter()
                            .map(|i| {
                                (
                                    i.title.clone(),
                                    format!("{}% watched", i.progress_pct.round() as i64),
                                )
                            })
                            .collect(),
                        NavSection::Recent | NavSection::Home => home
                            .recently_added
                            .iter()
                            .take(12)
                            .map(|i| {
                                let sub = i
                                    .year
                                    .map(|y| y.to_string())
                                    .unwrap_or_else(|| i.kind.as_str().to_owned());
                                (i.title.clone(), sub)
                            })
                            .collect(),
                    };
                    col = col.child(self.render_card_grid(&entries));
                } else {
                    col = col.child(self.render_empty_card(
                        "No Watch snapshot cached yet. Point VUNDABAR_SERVER_URL + VUNDABAR_API_KEY at your Vundabar server and press R.",
                    ));
                }
            }
            DesktopSpace::Read => {
                if let Some(ref home) = snap.read_home {
                    let entries: Vec<(String, String)> = match self.section {
                        NavSection::Libraries => home
                            .libraries
                            .iter()
                            .map(|l| {
                                (
                                    l.name.clone(),
                                    format!("{} works", l.entry_count.unwrap_or(0)),
                                )
                            })
                            .collect(),
                        NavSection::Continue => home
                            .continue_reading
                            .iter()
                            .map(|w| {
                                (
                                    w.title.clone(),
                                    format!("{}% read", w.progress_pct.round() as i64),
                                )
                            })
                            .collect(),
                        NavSection::Recent | NavSection::Home => home
                            .recently_added
                            .iter()
                            .take(12)
                            .map(|w| {
                                let sub = w
                                    .author
                                    .clone()
                                    .unwrap_or_else(|| w.kind.as_str().to_owned());
                                (w.title.clone(), sub)
                            })
                            .collect(),
                    };
                    col = col.child(self.render_card_grid(&entries));
                } else {
                    col = col.child(self.render_empty_card(
                        "No Read snapshot cached yet. Point VUNDABAR_SERVER_URL + VUNDABAR_API_KEY at your Vundabar server and press R.",
                    ));
                }
            }
        }

        if let Some(ref toast) = st.toast {
            col = col.child(
                div()
                    .mt_auto()
                    .px(px(14.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(t.secondary_container)
                    .text_color(t.on_secondary_container)
                    .text_xs()
                    .child(SharedString::from(toast.clone())),
            );
        }

        col
    }

    fn render_card_grid(&self, entries: &[(String, String)]) -> impl IntoElement {
        let t = self.theme;
        if entries.is_empty() {
            return div().child(self.render_empty_card("No items in this section yet."));
        }
        let mut grid = div().flex().flex_wrap().gap(px(12.0));
        for (title, sub) in entries {
            grid = grid.child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(184.0))
                    .p(px(14.0))
                    .gap(px(6.0))
                    .rounded(px(14.0))
                    .bg(t.surface_container_high)
                    .border_1()
                    .border_color(t.outline_variant)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.on_surface)
                            .child(SharedString::from(title.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child(SharedString::from(sub.clone())),
                    ),
            );
        }
        grid
    }

    fn render_empty_card(&self, message: &'static str) -> impl IntoElement {
        let t = self.theme;
        div()
            .p(px(18.0))
            .rounded(px(14.0))
            .bg(t.surface_container)
            .border_1()
            .border_color(t.outline_variant)
            .text_sm()
            .text_color(t.on_surface_variant)
            .child(message)
    }
}

impl Render for ShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.bridge.state();
        let t = self.theme;
        div()
            .id("vundabar-desktop-root")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SwitchToWatch, _, cx| {
                this.set_space(DesktopSpace::Watch, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchToRead, _, cx| {
                this.set_space(DesktopSpace::Read, cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshHome, _, cx| {
                this.bridge.send(UiRequest::RefreshHome);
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
            .text_color(t.on_surface)
            .child(self.render_top_bar(&st, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.render_nav_rail(cx))
                    .child(self.render_body(&st)),
            )
    }
}
