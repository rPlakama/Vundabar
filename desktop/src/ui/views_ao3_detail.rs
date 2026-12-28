//! AO3 Work Detail & AO3 Tag Browse native GPUI views.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};

use crate::ui::components::{
    empty_state, error_state_with_action, filled_btn, filter_chip, loading_state, outlined_btn,
    pill_badge, section_header, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{section_card, warning_banner};

impl ShellView {
    pub(crate) fn render_ao3_work_detail(
        &self,
        ao3_id: &str,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        if d.loading {
            return div().child(loading_state("Loading AO3 work…", t));
        }
        if let Some(ref err) = d.error {
            let id_owned = ao3_id.to_owned();
            let retry = outlined_btn("ao3w-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.load_ao3_work(id_owned.clone(), cx);
                }))
                .into_any_element();
            return div().child(error_state_with_action(
                "Could not load AO3 work",
                err,
                Some(retry),
                t,
            ));
        }
        let Some(ref detail) = d.ao3_work_detail else {
            return div().child(empty_state("AO3 work not loaded", "Return to AO3 Hub.", t));
        };
        let w = &detail.work;
        let ao3_num = w.ao3_id.parse::<i64>().unwrap_or(0);
        let mut actions = div().flex().flex_wrap().gap(px(8.0));
        if let Some(local_id) = detail.local_work_id.or(w.local_work_id) {
            actions = actions.child(filled_btn("ao3w-local", "Read Locally", t).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.navigate(Route::ReadWork { id: local_id }, cx);
                }),
            ));
        }
        actions = actions
            .child(
                tonal_btn("ao3w-import", "Import to Read Library", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if ao3_num > 0 {
                            this.import_ao3_work(ao3_num, None, cx);
                        }
                    },
                )),
            )
            .child(
                outlined_btn("ao3w-imp-en", "Import + Translate (en)", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if ao3_num > 0 {
                            this.import_ao3_work(ao3_num, Some("en".to_owned()), cx);
                        }
                    },
                )),
            );

        let mut tags = div().flex().flex_wrap().gap(px(6.0));
        for tg in w.fandoms.iter().chain(w.tags.iter()).take(20) {
            let tg_name = tg.clone();
            tags = tags.child(
                filter_chip(format!("ao3wd-t-{tg_name}"), tg_name.clone(), false, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.navigate(
                            Route::ReadAo3Tag {
                                tag: tg_name.clone(),
                            },
                            cx,
                        );
                    }),
                ),
            );
        }

        let mut page = div().flex().flex_col().gap(px(14.0)).child(
            section_card(Some(&w.title), Some(&w.authors.join(", ")), t)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(pill_badge(
                            SharedString::from(w.rating.as_deref().unwrap_or("NR").to_owned()),
                            t.secondary_container,
                            t.on_secondary_container,
                        ))
                        .child(pill_badge(
                            SharedString::from(format!("{} words", w.words)),
                            t.surface_container_high,
                            t.on_surface_variant,
                        ))
                        .child(pill_badge(
                            SharedString::from(format!("{} chapters", w.chapters)),
                            t.surface_container_high,
                            t.on_surface_variant,
                        ))
                        .child(pill_badge(
                            SharedString::from(format!("{} kudos", w.kudos)),
                            t.surface_container_high,
                            t.on_surface_variant,
                        )),
                )
                .child(actions)
                .child(tags),
        );

        if let Some(ref summary) = w.summary {
            page = page.child(
                section_card(Some("Summary"), None, t).child(
                    div()
                        .text_sm()
                        .text_color(t.on_surface)
                        .child(SharedString::from(summary.clone())),
                ),
            );
        }

        if !detail.chapter_titles.is_empty() {
            let mut ch_card = section_card(Some("Chapters"), None, t);
            for (i, title) in detail.chapter_titles.iter().enumerate() {
                ch_card = ch_card.child(
                    div()
                        .text_xs()
                        .text_color(t.on_surface)
                        .child(SharedString::from(format!("{}. {}", i + 1, title))),
                );
            }
            page = page.child(ch_card);
        }
        page
    }

    pub(crate) fn render_ao3_tag_works(
        &self,
        tag: &str,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0)).child(section_header(
            format!("AO3 Tag: {tag}"),
            None,
            t,
        ));

        if d.loading {
            return col.child(loading_state("Loading tagged works…", t));
        }
        if let Some(ref err) = d.error {
            let tg_owned = tag.to_owned();
            let retry = outlined_btn("ao3tg-retry", "Retry", t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.load_ao3_tag_works(tg_owned.clone(), 1, cx);
                }))
                .into_any_element();
            return col.child(error_state_with_action(
                "Could not load tag works",
                err,
                Some(retry),
                t,
            ));
        }
        let Some(ref resp) = d.ao3_tag_works else {
            return col.child(empty_state("No works loaded", "Return to AO3 Hub.", t));
        };
        if let Some(ref warn) = resp.warning {
            col = col.child(warning_banner("Notice", warn, None, t));
        }
        for w in &resp.results {
            col = col.child(self.ao3_work_card(w, t, cx));
        }
        let cur_page = resp.page.max(1);
        let tg_prev = tag.to_owned();
        let tg_next = tag.to_owned();
        col.child(
            div()
                .flex()
                .justify_center()
                .gap(px(10.0))
                .child(outlined_btn("ao3t-prev", "‹ Prev", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if cur_page > 1 {
                            this.load_ao3_tag_works(tg_prev.clone(), cur_page - 1, cx);
                        }
                    },
                )))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(format!("Page {cur_page}"))),
                )
                .child(outlined_btn("ao3t-next", "Next ›", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.load_ao3_tag_works(tg_next.clone(), cur_page + 1, cx);
                    },
                ))),
        )
    }
}
