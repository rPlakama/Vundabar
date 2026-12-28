//! Shared Watch & Read Collections, Collection Detail, Likes, and History views (`/inherit`).

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::MediaSpace;

use crate::ui::components::{
    cover_box, empty_state, filled_btn, format_duration, loading_state, outlined_btn,
    section_header,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::state::{ConfirmAction, ModalState};
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{destructive_btn, progress_bar};

impl ShellView {
    /// Collections list shared between Watch and Read spaces.
    pub(crate) fn render_collections_shared(
        &self,
        is_read: bool,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let space = if is_read {
            MediaSpace::Read
        } else {
            MediaSpace::Watch
        };
        let collections = if is_read {
            &self.nav.data.read_collections
        } else {
            &self.nav.data.watch_collections
        };
        let title = if is_read {
            "Read Collections"
        } else {
            "Watch Collections"
        };
        let create_btn = filled_btn("col-new-btn", "+ New Collection", t)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.form_a.clear();
                this.nav.data.modal = Some(ModalState::CreateCollection { space });
                cx.notify();
            }))
            .into_any_element();

        let mut col = div().flex().flex_col().gap(px(14.0));
        col = col.child(section_header(title, Some(create_btn), t));
        if self.nav.data.loading {
            return col.child(loading_state("Loading collections…", t));
        }
        if collections.is_empty() {
            return col.child(empty_state(
                "No collections yet",
                "Create a collection to organize your library.",
                t,
            ));
        }
        let mut list = div().flex().flex_col().gap(px(8.0));
        for c in collections {
            let cid = c.id;
            let cname = c.name.clone();
            let count_label = if is_read {
                format!("{} works", c.entry_count)
            } else {
                format!("{} items", c.entry_count)
            };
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
                            .id(SharedString::from(format!("col-open-{cid}")))
                            .flex_1()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let target = if is_read {
                                    Route::ReadCollection { id: cid }
                                } else {
                                    Route::WatchCollection { id: cid }
                                };
                                this.navigate(target, cx);
                            }))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(cname.clone())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.on_surface_variant)
                                    .child(SharedString::from(count_label)),
                            ),
                    )
                    .child(
                        destructive_btn(format!("col-del-{cid}"), "Delete", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.nav.data.modal = Some(ModalState::Confirm {
                                title: format!("Delete “{cname}”?"),
                                body:
                                    "Items remain in your library; only the collection is removed."
                                        .to_owned(),
                                confirm_label: "Delete".to_owned(),
                                action: ConfirmAction::DeleteCollection {
                                    collection_id: cid,
                                    is_read,
                                },
                            });
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        col.child(list)
    }

    /// Collection detail view (shared by Watch & Read collections) with Remove Entry.
    pub(crate) fn render_collection_detail(
        &self,
        is_read: bool,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let detail = if is_read {
            self.nav.data.read_collection_detail.as_ref()
        } else {
            self.nav.data.watch_collection_detail.as_ref()
        };
        let Some(cd) = detail else {
            return div().child(loading_state("Loading collection…", t));
        };
        let cid = cd.collection.id;
        let cname = cd.collection.name.clone();
        let del_btn = destructive_btn("cd-del-col", "Delete Collection", t)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.nav.data.modal = Some(ModalState::Confirm {
                    title: format!("Delete “{cname}”?"),
                    body: "Items remain in your library.".to_owned(),
                    confirm_label: "Delete".to_owned(),
                    action: ConfirmAction::DeleteCollection {
                        collection_id: cid,
                        is_read,
                    },
                });
                cx.notify();
            }))
            .into_any_element();

        let mut col = div().flex().flex_col().gap(px(14.0));
        col = col.child(section_header(
            SharedString::from(cd.collection.name.clone()),
            Some(del_btn),
            t,
        ));
        if cd.entries.is_empty() {
            return col.child(empty_state(
                "Empty collection",
                "Add entries from any Watch or Read detail page.",
                t,
            ));
        }
        let mut list = div().flex().flex_col().gap(px(8.0));
        for e in &cd.entries {
            let eid = e.entry_id;
            let route = Route::parse_client_route(&e.route).unwrap_or(if is_read {
                Route::ReadWork { id: eid }
            } else {
                Route::WatchItem { id: eid }
            });
            let cover = None;
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .p(px(10.0))
                    .rounded(px(12.0))
                    .bg(t.surface_container_low)
                    .border_1()
                    .border_color(t.outline_variant)
                    .child(
                        div()
                            .id(SharedString::from(format!("ce-{eid}")))
                            .flex()
                            .items_center()
                            .flex_1()
                            .gap(px(12.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(route.clone(), cx);
                            }))
                            .child(cover_box(cover, &e.title, 44.0, 66.0, 6.0, t))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(e.title.clone())),
                            ),
                    )
                    .child(outlined_btn(format!("ce-rm-{eid}"), "Remove", t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.bridge
                                .send(crate::protocol::UiRequest::RemoveFromCollection {
                                    collection_id: cid,
                                    entry_id: eid,
                                });
                            this.bridge.set_toast("Removed from collection");
                            this.load_route_data(cx);
                        }),
                    )),
            );
        }
        col.child(list)
    }

    /// Reusable horizontal History row for Watch items and Read works.
    #[expect(
        clippy::too_many_arguments,
        reason = "shared row helper renders both watch and read history"
    )]
    pub(crate) fn history_row(
        &self,
        id: impl Into<SharedString>,
        title: &str,
        subtitle: &str,
        progress_pct: f32,
        cover_url: Option<&str>,
        cta_label: &str,
        on_open: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        on_cta: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cover = self.bridge.cover_path(cover_url);
        let id_str: SharedString = id.into();
        let open_id = SharedString::from(format!("{id_str}-open"));
        let cta_id = SharedString::from(format!("{id_str}-cta"));
        div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .p(px(10.0))
            .rounded(px(14.0))
            .bg(t.surface_container_low)
            .border_1()
            .border_color(t.outline_variant)
            .child(
                div()
                    .id(open_id)
                    .flex()
                    .items_center()
                    .flex_1()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| on_open(this, cx)))
                    .child(cover_box(cover, title, 52.0, 78.0, 8.0, t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(title.to_owned())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.on_surface_variant)
                                    .child(SharedString::from(subtitle.to_owned())),
                            )
                            .child(progress_bar(progress_pct, 4.0, t)),
                    ),
            )
            .child(
                filled_btn(cta_id, cta_label.to_owned(), t)
                    .on_click(cx.listener(move |this, _, _, cx| on_cta(this, cx))),
            )
    }

    /// Helper formatting Watch history subtitle cleanly.
    #[must_use]
    pub(crate) fn watch_history_sub(pos_ms: i64, dur_ms: i64, pct: f64) -> String {
        if dur_ms > 0 {
            format!(
                "{} / {} · {}%",
                format_duration(pos_ms),
                format_duration(dur_ms),
                pct.round() as i64
            )
        } else {
            format!("{}% watched", pct.round() as i64)
        }
    }
}
