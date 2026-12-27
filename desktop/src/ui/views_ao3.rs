//! AO3 Hub view (live search + one-click import into Read library).

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::protocol::UiRequest;
use crate::ui::components::{
    empty_state, error_state, filled_btn, loading_state, section_header, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;

impl ShellView {
    pub(crate) fn render_ao3_hub(
        &self,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut col = div().flex().flex_col().gap(px(16.0));
        col = col.child(section_header("AO3 Hub", None, t));
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .max_w(px(720.0))
                .child(self.ao3_input.render_box(
                    "ao3-query-input",
                    true,
                    window,
                    t,
                    |this, ev, _, cx| {
                        if this.ao3_input.handle_key_down(ev, cx) {
                            this.run_ao3_search(cx);
                        }
                        cx.notify();
                    },
                    cx,
                ))
                .child(
                    filled_btn("ao3-search-btn", "Search AO3", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.run_ao3_search(cx);
                        },
                    )),
                ),
        );

        if self.nav.data.loading {
            return col.child(loading_state("Searching AO3…", t));
        }
        if let Some(ref err) = self.nav.data.error {
            return col.child(error_state("AO3 search failed", err, t));
        }
        if let Some(ref resp) = self.nav.data.ao3_results {
            let mut list = div().flex().flex_col().gap(px(10.0));
            for w in &resp.results {
                let ao3_id = w.ao3_id.clone();
                let ao3_num = w.ao3_id.parse::<i64>().unwrap_or(0);
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .p(px(14.0))
                        .rounded(px(14.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.on_surface)
                                        .child(SharedString::from(w.title.clone())),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.on_surface_variant)
                                        .child(SharedString::from(format!(
                                            "{} · {} words",
                                            w.authors.join(", "),
                                            w.words
                                        ))),
                                ),
                        )
                        .child(
                            tonal_btn(format!("ao3-imp-{ao3_id}"), "Import", t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if ao3_num > 0 {
                                        this.import_ao3_work(ao3_num, cx);
                                    }
                                }),
                            ),
                        ),
                );
            }
            col = col.child(list);
        } else {
            col = col.child(empty_state(
                "Search Archive of Our Own",
                "Enter a fandom, title, or tag above to search and import directly into your Read library.",
                t,
            ));
        }
        col
    }

    fn run_ao3_search(&mut self, cx: &mut Context<Self>) {
        let q = self.ao3_input.value.trim().to_owned();
        if q.is_empty() {
            return;
        }
        self.nav.data.loading = true;
        self.nav.data.error = None;
        cx.notify();
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<vundabar_types::Ao3SearchResponse>(UiRequest::Ao3Search {
                    query: q,
                    page: 1,
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.nav.data.loading = false;
                match res {
                    Ok(r) => view.nav.data.ao3_results = Some(r),
                    Err(e) => view.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import_ao3_work(&mut self, ao3_work_id: i64, cx: &mut Context<Self>) {
        self.bridge.set_toast("Importing AO3 work…");
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<vundabar_types::Ao3ImportResponse>(UiRequest::Ao3Import { ao3_work_id })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(imp) => {
                        view.bridge.set_toast("Imported into Read library");
                        view.navigate(Route::ReadWork { id: imp.local_work_id }, cx);
                    }
                    Err(e) => view.bridge.set_toast(format!("Import failed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
