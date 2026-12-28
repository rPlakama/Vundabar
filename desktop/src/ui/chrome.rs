//! Top App Bar, Offline Banner, Live SSE Scan/Job HUD, and Now Playing `mpv` mini-dock.

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::protocol::{DesktopSpace, ServerConnectivity, UiRequest};
use crate::ui::bridge::BridgeState;
use crate::ui::components::{format_duration, initials, outlined_btn, pill_badge, tonal_btn};
use crate::ui::i18n::tr;
use crate::ui::route::{Route, SettingsTab};
use crate::ui::shell::ShellView;
use crate::ui::state::ModalState;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::progress_bar;

impl ShellView {
    pub(crate) fn render_top_bar(
        &self,
        st: &BridgeState,
        compact: bool,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = self.nav.locale;
        let active_space = self.nav.route.space().unwrap_or(st.snapshot.active_space);
        let (status_label, status_bg, status_fg) = match st.snapshot.connectivity {
            ServerConnectivity::Online => (
                tr(locale, "status.online"),
                t.primary_container,
                t.on_primary_container,
            ),
            ServerConnectivity::Connecting => (
                tr(locale, "status.connecting"),
                t.secondary_container,
                t.on_secondary_container,
            ),
            ServerConnectivity::AuthRequired => (
                tr(locale, "status.auth_required"),
                t.secondary_container,
                t.on_secondary_container,
            ),
            ServerConnectivity::Offline => (
                tr(locale, "status.offline"),
                t.error_container,
                t.on_error_container,
            ),
        };
        let avatar_text = st
            .snapshot
            .username
            .as_deref()
            .map(initials)
            .unwrap_or_else(|| "?".to_owned());

        let mut left = div().flex().items_center().gap(px(10.0));
        if compact {
            left = left.child(outlined_btn("drawer-toggle", "☰", t).on_click(cx.listener(
                |this, _, _, cx| {
                    this.nav.data.nav_drawer_open = !this.nav.data.nav_drawer_open;
                    cx.notify();
                },
            )));
        }
        left = left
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
                    .child(self.space_pill(
                        tr(locale, "space.watch"),
                        DesktopSpace::Watch,
                        active_space,
                        t,
                        cx,
                    ))
                    .child(self.space_pill(
                        tr(locale, "space.read"),
                        DesktopSpace::Read,
                        active_space,
                        t,
                        cx,
                    )),
            );

        let mut right = div().flex().items_center().flex_none().gap(px(6.0));
        if compact {
            right = right.child(
                div()
                    .id("topbar-search-btn")
                    .w(px(36.0))
                    .h(px(36.0))
                    .rounded(px(999.0))
                    .border_1()
                    .border_color(t.outline)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.surface_container_highest))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let q = this.search_input.value.trim().to_owned();
                        this.navigate(Route::Search { query: q }, cx);
                    }))
                    .child(
                        div()
                            .relative()
                            .w(px(14.0))
                            .h(px(14.0))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(0.0))
                                    .left(px(0.0))
                                    .w(px(10.0))
                                    .h(px(10.0))
                                    .rounded(px(999.0))
                                    .border_1()
                                    .border_color(t.on_surface),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .bottom(px(1.0))
                                    .right(px(0.0))
                                    .w(px(5.0))
                                    .h(px(2.0))
                                    .rounded(px(1.0))
                                    .bg(t.on_surface),
                            ),
                    ),
            );
        }
        right = right
            .child(pill_badge(status_label, status_bg, status_fg))
            .child(
                outlined_btn("topbar-help", "?", t).on_click(cx.listener(|this, _, _, cx| {
                    this.nav.data.modal = Some(ModalState::KeyboardShortcuts);
                    cx.notify();
                })),
            )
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
            );

        let mut bar = div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .min_w_0()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(10.0))
            .bg(t.surface_container_low)
            .border_b_1()
            .border_color(t.outline_variant)
            .child(left);
        if !compact {
            bar = bar.child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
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
            );
        }
        bar.child(right)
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

    /// Persistent slim banner shown when disconnected from Vundabar Server.
    pub(crate) fn render_offline_banner(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if st.snapshot.connectivity != ServerConnectivity::Offline {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(18.0))
                .py(px(6.0))
                .bg(t.error_container)
                .text_color(t.on_error_container)
                .text_xs()
                .child(SharedString::from(
                    st.snapshot
                        .last_error
                        .clone()
                        .unwrap_or_else(|| "Server unreachable.".to_owned()),
                ))
                .child(outlined_btn("off-retry", "Retry", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.bridge.send(UiRequest::RefreshHome);
                        cx.notify();
                    },
                ))),
        )
    }

    /// Live floating Scan & Job HUD fed by SSE `/api/v1/events`.
    pub(crate) fn render_scan_hud(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if st.snapshot.active_scans.is_empty() && st.snapshot.active_jobs.is_empty() {
            return None;
        }
        let mut hud = div()
            .absolute()
            .bottom(px(72.0))
            .right(px(20.0))
            .w(px(320.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(14.0))
            .bg(t.surface_container_high)
            .border_1()
            .border_color(t.outline_variant);

        for sc in &st.snapshot.active_scans {
            let pct = if sc.files_total > 0 {
                (sc.files_done as f32 / sc.files_total as f32) * 100.0
            } else {
                10.0
            };
            let lid = sc.library_id;
            hud = hud.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div().text_xs().font_weight(FontWeight::SEMIBOLD).child(
                                    SharedString::from(format!("Scanning {}", sc.library_name)),
                                ),
                            )
                            .child(outlined_btn(format!("hud-cx-{lid}"), "Cancel", t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.bridge.send(UiRequest::CancelScan {
                                        library_id: Some(lid),
                                    });
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(progress_bar(pct, 4.0, t))
                    .child(div().text_xs().text_color(t.on_surface_variant).child(
                        SharedString::from(format!(
                            "{} · {}/{}",
                            sc.phase, sc.files_done, sc.files_total
                        )),
                    )),
            );
        }
        for job in &st.snapshot.active_jobs {
            hud = hud.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(job.label.clone())),
                    )
                    .child(progress_bar(job.pct.unwrap_or(0.0), 4.0, t))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child(SharedString::from(job.status.clone())),
                    ),
            );
        }
        Some(hud)
    }

    /// Compact Now Playing mini-dock with button to open the full **`mpv` Playback Modal**.
    pub(crate) fn render_now_playing_bar(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let np = st.snapshot.now_playing.as_ref()?;
        let pct = if np.duration_ms > 0 {
            ((np.position_ms as f32) / (np.duration_ms as f32)) * 100.0
        } else {
            0.0
        };
        Some(
            div()
                .flex()
                .flex_col()
                .bg(t.surface_container_high)
                .border_t_1()
                .border_color(t.outline_variant)
                .child(progress_bar(pct, 3.0, t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(18.0))
                        .py(px(8.0))
                        .child(
                            div()
                                .id("np-open-modal-area")
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.nav.data.modal = Some(ModalState::MpvPlayback);
                                    cx.notify();
                                }))
                                .child(pill_badge(
                                    if np.playback_mode == "hls" {
                                        "mpv · HLS"
                                    } else {
                                        "mpv"
                                    },
                                    t.primary_container,
                                    t.on_primary_container,
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.on_surface)
                                        .child(SharedString::from(np.title.clone())),
                                )
                                .child(div().text_xs().text_color(t.on_surface_variant).child(
                                    SharedString::from(format!(
                                        "{} / {}",
                                        format_duration(np.position_ms),
                                        format_duration(np.duration_ms)
                                    )),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(outlined_btn("np-controls", "Controls (P)", t).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.nav.data.modal = Some(ModalState::MpvPlayback);
                                        cx.notify();
                                    }),
                                ))
                                .child(outlined_btn("np-back10", "−10s", t).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.bridge
                                            .send(UiRequest::PlayerSeek { delta_secs: -10.0 });
                                        cx.notify();
                                    },
                                )))
                                .child(
                                    tonal_btn(
                                        "np-pause",
                                        if np.paused { "Resume" } else { "Pause" },
                                        t,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.bridge.send(UiRequest::PlayerTogglePause);
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(outlined_btn("np-fwd10", "+10s", t).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.bridge
                                            .send(UiRequest::PlayerSeek { delta_secs: 10.0 });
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
                ),
        )
    }

    /// Floating auto-dismissing snackbar overlay (never hidden inside scroll).
    pub(crate) fn render_floating_toast(
        &self,
        st: &BridgeState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let toast = st.toast.as_ref()?;
        let bottom_px = if st.snapshot.now_playing.is_some() {
            72.0
        } else {
            20.0
        };
        let bottom_px =
            if !st.snapshot.active_scans.is_empty() || !st.snapshot.active_jobs.is_empty() {
                bottom_px + 96.0
            } else {
                bottom_px
            };
        Some(
            div()
                .absolute()
                .bottom(px(bottom_px))
                .right(px(24.0))
                .max_w(px(460.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(14.0))
                .py(px(8.0))
                .rounded(px(12.0))
                .bg(t.secondary_container)
                .border_1()
                .border_color(t.outline_variant)
                .text_color(t.on_secondary_container)
                .text_xs()
                .child(SharedString::from(toast.clone()))
                .child(outlined_btn("toast-dismiss", "×", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.bridge.clear_toast();
                        cx.notify();
                    },
                ))),
        )
    }
}
