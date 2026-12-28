//! Novel reader overlay panels: TOC / Bookmarks / Notes drawer and typography settings sheet.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};

use crate::protocol::UiRequest;
use crate::ui::components::{filter_chip, outlined_btn, tonal_btn};
use crate::ui::novel_prefs::{ReadingFont, ReadingMargin, ReadingPreset};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::state::ModalState;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{stepper_row, toggle_chip};

impl ShellView {
    pub(crate) fn render_novel_drawer(
        &self,
        work_id: i64,
        chapter_idx: i64,
        cur_page: usize,
        _pages: &[crate::ui::novel_blocks::NovelPage],
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let d = &self.nav.data;
        let tab = d.reader_drawer_tab;
        let mut panel =
            div()
                .id("nr-drawer-panel")
                .absolute()
                .top(px(62.0))
                .right(px(16.0))
                .w(px(340.0))
                .max_h(px(500.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(16.0))
                .bg(t.surface_container_high)
                .border_1()
                .border_color(t.outline_variant)
                .child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .child(
                            filter_chip("nrt-0", "TOC", tab == 0, t).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.nav.data.reader_drawer_tab = 0;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(filter_chip("nrt-1", "Bookmarks", tab == 1, t).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.nav.data.reader_drawer_tab = 1;
                                cx.notify();
                            }),
                        ))
                        .child(
                            filter_chip("nrt-2", "Notes", tab == 2, t).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.nav.data.reader_drawer_tab = 2;
                                    cx.notify();
                                },
                            )),
                        ),
                );

        if tab == 0 {
            if let Some(ref work) = d.novel_work {
                for ch in &work.chapters {
                    let cidx = ch.index;
                    let label = if ch.title.is_empty() {
                        format!("Chapter {}", cidx + 1)
                    } else {
                        ch.title.clone()
                    };
                    panel = panel.child(
                        filter_chip(format!("ntoc-{cidx}"), label, cidx == chapter_idx, t)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.nav.data.reader_show_drawer = false;
                                this.navigate(
                                    Route::ReaderNovel {
                                        work_id,
                                        chapter_idx: cidx,
                                    },
                                    cx,
                                );
                            })),
                    );
                }
            }
        } else if tab == 1 {
            for bm in &d.novel_bookmarks {
                let bid = bm.id;
                let cidx = bm.chapter_idx;
                panel =
                    panel.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                outlined_btn(format!("nbm-{bid}"), bm.label.clone(), t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.nav.data.reader_show_drawer = false;
                                        this.navigate(
                                            Route::ReaderNovel {
                                                work_id,
                                                chapter_idx: cidx,
                                            },
                                            cx,
                                        );
                                    }),
                                ),
                            )
                            .child(outlined_btn(format!("nbmd-{bid}"), "×", t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.bridge
                                        .send(UiRequest::DeleteReadBookmark { bookmark_id: bid });
                                    this.load_reader_extras(work_id, cx);
                                }),
                            )),
                    );
            }
        } else {
            panel = panel.child(tonal_btn("nann-add", "+ Add Note", t).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.form_multi.clear();
                    this.nav.data.modal = Some(ModalState::AnnotationEditor {
                        work_id,
                        chapter_idx,
                        editing_id: None,
                        quote: format!("Ch.{} p.{}", chapter_idx + 1, cur_page + 1),
                    });
                    cx.notify();
                },
            )));
            for an in &d.novel_annotations {
                let aid = an.id;
                panel =
                    panel.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .p(px(8.0))
                            .rounded(px(8.0))
                            .bg(t.surface_container_low)
                            .child(div().text_xs().child(SharedString::from(an.note.clone())))
                            .child(outlined_btn(format!("nand-{aid}"), "×", t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.bridge.send(UiRequest::DeleteReadAnnotation {
                                        annotation_id: aid,
                                    });
                                    this.load_reader_extras(work_id, cx);
                                }),
                            )),
                    );
            }
        }
        panel
    }

    pub(crate) fn render_novel_settings(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let prefs = self.nav.data.novel_prefs;
        let mut presets = div().flex().flex_wrap().gap(px(6.0));
        for p in ReadingPreset::ALL {
            presets = presets.child(
                filter_chip(format!("npreset-{p:?}"), p.label(), prefs.preset == p, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.novel_prefs.preset = p;
                        this.persist_prefs();
                        cx.notify();
                    }),
                ),
            );
        }
        let mut fonts = div().flex().flex_wrap().gap(px(6.0));
        for f in ReadingFont::ALL {
            fonts = fonts.child(
                filter_chip(format!("nfont-{f:?}"), f.label(), prefs.font == f, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.novel_prefs.font = f;
                        this.persist_prefs();
                        cx.notify();
                    }),
                ),
            );
        }
        let mut margins = div().flex().flex_wrap().gap(px(6.0));
        for m in ReadingMargin::ALL {
            margins = margins.child(
                filter_chip(format!("nmarg-{m:?}"), m.label(), prefs.margin == m, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.nav.data.novel_prefs.margin = m;
                        this.persist_prefs();
                        cx.notify();
                    }),
                ),
            );
        }

        div()
            .id("nr-settings-panel")
            .absolute()
            .top(px(62.0))
            .right(px(16.0))
            .w(px(360.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(16.0))
            .rounded(px(16.0))
            .bg(t.surface_container_high)
            .border_1()
            .border_color(t.outline_variant)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Surface"),
            )
            .child(presets)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Font"),
            )
            .child(fonts)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Measure"),
            )
            .child(margins)
            .child(stepper_row(
                "Font size",
                format!("{} px", prefs.font_size as i32),
                outlined_btn("nr-fs-dec", "A−", t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.nav.data.novel_prefs.font_size =
                            (this.nav.data.novel_prefs.font_size - 2.0).clamp(14.0, 28.0);
                        this.persist_prefs();
                        cx.notify();
                    }))
                    .into_any_element(),
                outlined_btn("nr-fs-inc", "A+", t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.nav.data.novel_prefs.font_size =
                            (this.nav.data.novel_prefs.font_size + 2.0).clamp(14.0, 28.0);
                        this.persist_prefs();
                        cx.notify();
                    }))
                    .into_any_element(),
                t,
            ))
            .child(stepper_row(
                "Line height",
                format!("{:.2}", prefs.line_height),
                outlined_btn("nr-lh-dec", "−", t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.nav.data.novel_prefs.line_height =
                            (this.nav.data.novel_prefs.line_height - 0.1).clamp(1.35, 2.0);
                        this.persist_prefs();
                        cx.notify();
                    }))
                    .into_any_element(),
                outlined_btn("nr-lh-inc", "+", t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.nav.data.novel_prefs.line_height =
                            (this.nav.data.novel_prefs.line_height + 0.1).clamp(1.35, 2.0);
                        this.persist_prefs();
                        cx.notify();
                    }))
                    .into_any_element(),
                t,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        toggle_chip("nr-2col", "2-Column Spread", prefs.two_column_spread, t)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.nav.data.novel_prefs.two_column_spread =
                                    !this.nav.data.novel_prefs.two_column_spread;
                                this.persist_prefs();
                                cx.notify();
                            })),
                    )
                    .child(
                        toggle_chip("nr-scr", "Continuous Scroll", prefs.scroll_mode, t).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.nav.data.novel_prefs.scroll_mode =
                                    !this.nav.data.novel_prefs.scroll_mode;
                                this.persist_prefs();
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }
}
