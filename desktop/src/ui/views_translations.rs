//! Translations management view: prefs editor, live SSE jobs list (cancel/retry), and audit log.

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use vundabar_types::{TranslationJobStatus, TranslationPrefsUpdate};

use crate::protocol::UiRequest;
use crate::ui::bridge::BridgeState;
use crate::ui::components::{
    empty_state, error_state_with_action, filled_btn, loading_state, outlined_btn, pill_badge,
    section_header, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{destructive_btn, progress_bar, section_card};

impl ShellView {
    pub(crate) fn render_translations_view(
        &self,
        st: &BridgeState,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_read_extended_tabs(st, 2, t, cx))
            .child(section_header("Translations", None, t));

        if d.loading {
            return col.child(loading_state("Loading translations…", t));
        }
        if let Some(ref err) = d.error {
            let retry = outlined_btn("tr-retry", "Retry", t)
                .on_click(cx.listener(|this, _, _, cx| this.load_translations_data(cx)))
                .into_any_element();
            return col.child(error_state_with_action(
                "Translations unavailable",
                err,
                Some(retry),
                t,
            ));
        }

        // Preferences card
        if let Some(ref prefs) = d.tr_prefs {
            col = col.child(
                section_card(
                    Some("Default Translation Settings"),
                    Some(&format!(
                        "Provider: {} · {} → {} · Model: {}",
                        prefs.provider.as_str(),
                        prefs.source_language,
                        prefs.target_language,
                        prefs.model
                    )),
                    t,
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(self.form_a.render_box(
                            "tr-target-lang",
                            false,
                            window,
                            t,
                            |this, ev, _, cx| {
                                let _ = this.form_a.handle_key_down(ev, cx);
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(filled_btn("tr-save-pref", "Set Target Lang", t).on_click(
                            cx.listener(|this, _, _, cx| {
                                let lang = this.form_a.value.trim().to_owned();
                                if !lang.is_empty() {
                                    this.bridge.send(UiRequest::TranslationsSavePrefs {
                                        update: TranslationPrefsUpdate {
                                            target_language: Some(lang),
                                            ..Default::default()
                                        },
                                    });
                                    this.bridge.set_toast("Translation preference saved");
                                    this.load_translations_data(cx);
                                }
                            }),
                        )),
                ),
            );
        }

        // Live jobs list
        col = col.child(section_header("Translation Jobs", None, t));
        if d.tr_jobs.is_empty() {
            col = col.child(empty_state(
                "No translation jobs",
                "Queue a translation from any novel or AO3 work detail page.",
                t,
            ));
        } else {
            for job in &d.tr_jobs {
                let jid = job.id.clone();
                let jid2 = jid.clone();
                let wid = job.work_id;
                let pct = if job.total > 0 {
                    (job.progress as f32 / job.total as f32) * 100.0
                } else {
                    0.0
                };
                let can_cancel = matches!(
                    job.status,
                    TranslationJobStatus::Queued | TranslationJobStatus::Running
                );
                let can_retry = matches!(
                    job.status,
                    TranslationJobStatus::Failed | TranslationJobStatus::Cancelled
                );
                let mut acts = div().flex().gap(px(6.0));
                if can_cancel {
                    acts = acts.child(destructive_btn(format!("trc-{jid}"), "Cancel", t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.bridge.send(UiRequest::TranslationsCancelJob {
                                job_id: jid.clone(),
                            });
                            this.load_translations_data(cx);
                        }),
                    ));
                }
                if can_retry {
                    acts = acts.child(tonal_btn(format!("trr-{jid2}"), "Retry", t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.bridge.send(UiRequest::TranslationsRetryJob {
                                job_id: jid2.clone(),
                            });
                            this.load_translations_data(cx);
                        }),
                    ));
                }
                col = col.child(
                    section_card(None, None, t)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("trw-{wid}")))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.navigate(Route::ReadWork { id: wid }, cx);
                                        }))
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.on_surface)
                                        .child(SharedString::from(format!(
                                            "{} ({} → {})",
                                            job.work_title,
                                            job.source_language,
                                            job.target_language
                                        ))),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(pill_badge(
                                            SharedString::from(format!("{:?}", job.status)),
                                            t.secondary_container,
                                            t.on_secondary_container,
                                        ))
                                        .child(acts),
                                ),
                        )
                        .child(progress_bar(pct, 4.0, t))
                        .child(div().text_xs().text_color(t.on_surface_variant).child(
                            SharedString::from(format!(
                                "{} / {} · {}",
                                job.progress,
                                job.total,
                                job.error.as_deref().unwrap_or(job.provider.as_str())
                            )),
                        )),
                );
            }
        }

        // Audit log
        if !d.tr_audit.is_empty() {
            let mut card = section_card(Some("Recent Audit Log"), None, t);
            for a in d.tr_audit.iter().take(20) {
                card = card.child(div().text_xs().text_color(t.on_surface_variant).child(
                    SharedString::from(format!(
                        "{} · {} · {} chars · {} · cached={}",
                        a.provider, a.target_language, a.chars, a.status, a.cached
                    )),
                ));
            }
            col = col.child(card);
        }

        col
    }
}
