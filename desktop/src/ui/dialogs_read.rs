//! Read-side modal dialogs for [`ShellView`]: AO3 session, translation queue, and annotation editor.

use gpui::{Context, SharedString, Window, div, prelude::*, px};
use vundabar_types::{
    Ao3HandoffRequest, Ao3LoginRequest, CreateAnnotationRequest, CreateTranslationJobRequest,
    UpdateAnnotationRequest,
};

use crate::protocol::UiRequest;
use crate::ui::components::{filled_btn, filter_chip, tonal_btn};
use crate::ui::shell::ShellView;
use crate::ui::state::{ConfirmAction, ModalState};
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::destructive_btn;

impl ShellView {
    pub(crate) fn modal_ao3_session(
        &self,
        tab: usize,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header("AO3 Session", t, cx))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        filter_chip("ao3s-t0", "Cookie Handoff", tab == 0, t).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.nav.data.modal = Some(ModalState::Ao3Session { tab: 0 });
                                cx.notify();
                            }),
                        ),
                    )
                    .child(filter_chip("ao3s-t1", "Cookie File", tab == 1, t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.nav.data.modal = Some(ModalState::Ao3Session { tab: 1 });
                            cx.notify();
                        }),
                    ))
                    .child(
                        filter_chip("ao3s-t2", "Login", tab == 2, t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.nav.data.modal = Some(ModalState::Ao3Session { tab: 2 });
                                cx.notify();
                            },
                        )),
                    ),
            );

        if tab == 0 || tab == 1 {
            col = col
                .child(
                    div()
                        .text_xs()
                        .text_color(t.on_surface_variant)
                        .child("Paste Cookie header, cURL command, Netscape cookies.txt, or Cookie-Editor JSON."),
                )
                .child(self.form_multi.render_box(
                    "ao3s-payload",
                    false,
                    window,
                    t,
                    |this, ev, _, cx| {
                        let _ = this.form_multi.handle_key_down(ev, cx);
                        cx.notify();
                    },
                    cx,
                ))
                .child(filled_btn("ao3s-submit-cookie", "Import Session", t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let payload = this.form_multi.value.trim().to_owned();
                        if !payload.is_empty() {
                            let req = Ao3HandoffRequest {
                                payload: Some(payload),
                                ..Default::default()
                            };
                            let msg = if tab == 1 {
                                UiRequest::Ao3ImportCookies { req }
                            } else {
                                UiRequest::Ao3HandoffSession { req }
                            };
                            this.bridge.send(msg);
                            this.form_multi.clear();
                            this.nav.data.modal = None;
                            this.bridge.set_toast("AO3 session imported");
                            this.load_ao3_session(cx);
                        }
                        cx.notify();
                    }),
                ));
        } else {
            col = col
                .child(self.form_a.render_box(
                    "ao3s-user",
                    false,
                    window,
                    t,
                    |this, ev, _, cx| {
                        let _ = this.form_a.handle_key_down(ev, cx);
                        cx.notify();
                    },
                    cx,
                ))
                .child(self.form_pass.render_box(
                    "ao3s-pass",
                    false,
                    window,
                    t,
                    |this, ev, _, cx| {
                        let _ = this.form_pass.handle_key_down(ev, cx);
                        cx.notify();
                    },
                    cx,
                ))
                .child(
                    filled_btn("ao3s-login", "Sign in to AO3", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            let login = this.form_a.value.trim().to_owned();
                            let password = this.form_pass.value.clone();
                            if !login.is_empty() && !password.is_empty() {
                                this.bridge.send(UiRequest::Ao3LoginSession {
                                    req: Ao3LoginRequest { login, password },
                                });
                                this.form_pass.clear();
                                this.nav.data.modal = None;
                                this.bridge.set_toast("AO3 login submitted");
                                this.load_ao3_session(cx);
                            }
                            cx.notify();
                        },
                    )),
                );
        }

        col.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(t.outline_variant)
                .child(
                    tonal_btn("ao3s-ping", "Ping", t).on_click(cx.listener(|this, _, _, cx| {
                        this.bridge.send(UiRequest::Ao3PingSession);
                        this.bridge.set_toast("Pinging AO3 session…");
                        cx.notify();
                    })),
                )
                .child(
                    tonal_btn("ao3s-token", "Refresh Token", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.bridge.send(UiRequest::Ao3RefreshToken);
                            this.bridge.set_toast("Refreshing AO3 token…");
                            cx.notify();
                        },
                    )),
                )
                .child(
                    destructive_btn("ao3s-disc", "Disconnect", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.nav.data.modal = Some(ModalState::Confirm {
                                title: "Disconnect AO3 Session?".to_owned(),
                                body: "Removes your encrypted AO3 cookies from the server."
                                    .to_owned(),
                                confirm_label: "Disconnect".to_owned(),
                                action: ConfirmAction::DisconnectAo3,
                            });
                            cx.notify();
                        },
                    )),
                ),
        )
    }

    pub(crate) fn modal_queue_translation(
        &self,
        work_id: i64,
        work_title: &str,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header(&format!("Translate “{work_title}”"), t, cx))
            .child(
                div()
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child("Target language code (e.g. en, pt, es, ja):"),
            )
            .child(self.form_a.render_box(
                "tr-lang",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_a.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                filled_btn("tr-queue-ok", "Queue Translation Job", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let lang = this.form_a.value.trim().to_owned();
                        this.bridge.send(UiRequest::TranslationsCreateJob {
                            req: CreateTranslationJobRequest {
                                work_id,
                                chapter_idx: None,
                                source_language: None,
                                target_language: (!lang.is_empty()).then_some(lang),
                                provider: None,
                            },
                        });
                        this.nav.data.modal = None;
                        this.bridge.set_toast("Translation job queued");
                        cx.notify();
                    },
                )),
            )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "annotation editor modal takes target anchor fields"
    )]
    pub(crate) fn modal_annotation_editor(
        &self,
        work_id: i64,
        chapter_idx: i64,
        editing_id: Option<i64>,
        quote: &str,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let q_owned = quote.to_owned();
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header(
                if editing_id.is_some() {
                    "Edit Annotation"
                } else {
                    "New Annotation"
                },
                t,
                cx,
            ))
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(t.surface_container_low)
                    .text_xs()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(format!("“{quote}”"))),
            )
            .child(self.form_multi.render_box(
                "ann-note",
                false,
                window,
                t,
                |this, ev, _, cx| {
                    let _ = this.form_multi.handle_key_down(ev, cx);
                    cx.notify();
                },
                cx,
            ))
            .child(
                filled_btn("ann-save", "Save Annotation", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let note = this.form_multi.value.trim().to_owned();
                        if let Some(id) = editing_id {
                            this.bridge.send(UiRequest::UpdateReadAnnotation {
                                annotation_id: id,
                                req: UpdateAnnotationRequest {
                                    note: Some(note),
                                    color: None,
                                },
                            });
                        } else {
                            this.bridge.send(UiRequest::CreateReadAnnotation {
                                work_id,
                                req: CreateAnnotationRequest {
                                    chapter_idx: Some(chapter_idx),
                                    start_block: 0,
                                    start_char: 0,
                                    end_block: 0,
                                    end_char: q_owned.chars().count() as i64,
                                    quote: q_owned.clone(),
                                    note: Some(note),
                                    color: Some("primary".to_owned()),
                                },
                            });
                        }
                        this.form_multi.clear();
                        this.nav.data.modal = None;
                        this.load_reader_extras(work_id, cx);
                        cx.notify();
                    },
                )),
            )
    }
}
