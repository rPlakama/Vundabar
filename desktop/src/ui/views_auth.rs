//! Auth / Server Connection and First-Run Admin Setup views.

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::ui::components::{filled_btn, tonal_btn};
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;

impl ShellView {
    /// First-run Admin bootstrap wizard (`POST /api/v1/auth/setup`).
    pub(crate) fn render_setup_view(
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
                    .child("First-Run Server Setup"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("No accounts exist yet on this Vundabar server. Create the initial administrator account."),
            )
            .child(div().text_xs().text_color(t.on_surface_variant).child("Server URL"))
            .child(self.auth_url.render_box(
                "setup-url",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.auth_url.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(div().text_xs().text_color(t.on_surface_variant).child("Admin Username"))
            .child(self.auth_user.render_box(
                "setup-user",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.auth_user.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(div().text_xs().text_color(t.on_surface_variant).child("Admin Password"))
            .child(self.auth_pass.render_box(
                "setup-pass",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    if this.auth_pass.handle_key_down(ev, cx) {
                        this.submit_setup(cx);
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(
                filled_btn("setup-submit-btn", "Create Admin Account", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.submit_setup(cx);
                    },
                )),
            )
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
                    .child(SharedString::from("Server URL")),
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
}
