//! Top App Bar and Now Playing `mpv` bar for [`ShellView`].

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::protocol::{DesktopSpace, ServerConnectivity, UiRequest};
use crate::ui::bridge::BridgeState;
use crate::ui::components::{format_duration, initials, outlined_btn, pill_badge, tonal_btn};
use crate::ui::route::{Route, SettingsTab};
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;

impl ShellView {
    pub(crate) fn render_top_bar(
        &self,
        st: &BridgeState,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_space = self.nav.route.space().unwrap_or(st.snapshot.active_space);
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
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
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

    pub(crate) fn render_now_playing_bar(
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
                                this.bridge
                                    .send(UiRequest::PlayerSeek { delta_secs: -10.0 });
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
}
