//! Unified modal overlay host for [`ShellView`].
//!
//! Renders at most one modal dialog at a time (Confirm, Create/Add Collection,
//! Identify, AO3 Session, Queue Translation, Annotation Editor, Create API Key,
//! Admin Library/User/Task/Backup Restore, Keyboard Shortcuts, and dispatches
//! `MpvPlayback` to [`crate::ui::modal_mpv`]).

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use vundabar_types::{ApplyIdentifyRequest, MediaSpace, WatchApplyIdentifyRequest};

use crate::protocol::UiRequest;
use crate::ui::bridge::BridgeState;
use crate::ui::components::{empty_state, filled_btn, loading_state, outlined_btn, tonal_btn};
use crate::ui::shell::ShellView;
use crate::ui::state::{ConfirmAction, ModalState};
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::destructive_btn;

impl ShellView {
    /// Render the currently open modal overlay, if any.
    pub(crate) fn render_modal_overlay(
        &self,
        st: &BridgeState,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let modal = self.nav.data.modal.clone()?;
        if matches!(modal, ModalState::None) {
            return None;
        }
        if matches!(modal, ModalState::MpvPlayback) {
            let np = st.snapshot.now_playing.as_ref()?;
            return Some(self.render_mpv_modal(np, t, cx).into_any_element());
        }

        let inner: gpui::AnyElement = match modal {
            ModalState::KeyboardShortcuts => self.modal_shortcuts(t, cx).into_any_element(),
            ModalState::Confirm {
                title,
                body,
                confirm_label,
                action,
            } => self
                .modal_confirm(&title, &body, &confirm_label, action, t, cx)
                .into_any_element(),
            ModalState::CreateCollection { space } => self
                .modal_create_collection(space, window, t, cx)
                .into_any_element(),
            ModalState::AddToCollection {
                space,
                entry_id,
                title,
            } => self
                .modal_add_to_collection(space, entry_id, &title, t, cx)
                .into_any_element(),
            ModalState::Identify {
                space,
                is_series,
                target_id,
                initial_query,
            } => self
                .modal_identify(space, is_series, target_id, &initial_query, window, t, cx)
                .into_any_element(),
            ModalState::Ao3Session { tab } => self
                .modal_ao3_session(tab, window, t, cx)
                .into_any_element(),
            ModalState::QueueTranslation {
                work_id,
                work_title,
            } => self
                .modal_queue_translation(work_id, &work_title, window, t, cx)
                .into_any_element(),
            ModalState::AnnotationEditor {
                work_id,
                chapter_idx,
                editing_id,
                quote,
            } => self
                .modal_annotation_editor(work_id, chapter_idx, editing_id, &quote, window, t, cx)
                .into_any_element(),
            ModalState::CreateApiKey => self.modal_create_api_key(window, t, cx).into_any_element(),
            ModalState::AdminLibrary {
                editing_id,
                space,
                kind,
                auto_match,
                trickplay,
            } => self
                .modal_admin_library(
                    editing_id, space, &kind, auto_match, trickplay, window, t, cx,
                )
                .into_any_element(),
            ModalState::AdminUser {
                editing_id,
                is_admin,
                disabled,
            } => self
                .modal_admin_user(editing_id, is_admin, disabled, window, t, cx)
                .into_any_element(),
            ModalState::AdminTaskEdit {
                task_id,
                name,
                enabled,
            } => self
                .modal_admin_task(task_id, &name, enabled, window, t, cx)
                .into_any_element(),
            ModalState::BackupRestore { file_name } => self
                .modal_backup_restore(&file_name, t, cx)
                .into_any_element(),
            ModalState::None | ModalState::MpvPlayback => return None,
        };

        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .inset_0()
                .bg(gpui::rgba(0x000000A8))
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.nav.data.modal = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("modal-card")
                        .w_full()
                        .max_w(px(620.0))
                        .max_h(px(680.0))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .p(px(20.0))
                        .rounded(px(20.0))
                        .bg(t.surface_container)
                        .border_1()
                        .border_color(t.outline_variant)
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(inner),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn modal_header(
        &self,
        title: &str,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.on_surface)
                    .child(SharedString::from(title.to_owned())),
            )
            .child(
                outlined_btn("modal-close-x", "Close", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.nav.data.modal = None;
                        cx.notify();
                    },
                )),
            )
    }

    fn modal_confirm(
        &self,
        title: &str,
        body: &str,
        confirm_label: &str,
        action: ConfirmAction,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.modal_header(title, t, cx))
            .child(
                div()
                    .text_sm()
                    .text_color(t.on_surface_variant)
                    .child(SharedString::from(body.to_owned())),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        outlined_btn("conf-cancel", "Cancel", t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.nav.data.modal = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        destructive_btn("conf-ok", confirm_label.to_owned(), t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.execute_confirm_action(action.clone(), cx);
                                this.nav.data.modal = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }

    fn modal_shortcuts(&self, t: DesktopTheme, cx: &mut Context<Self>) -> gpui::Div {
        let rows = [
            ("1 / 2", "Switch to Watch / Read space"),
            ("/", "Focus Universal Search"),
            ("Alt+Left", "Navigate Back"),
            ("Ctrl+R / r", "Refresh current view & server home"),
            ("p", "Open / toggle mpv Playback Modal"),
            ("?", "Show keyboard shortcuts"),
            ("Esc", "Close modal or exit immersive reader"),
            ("Ctrl+Q", "Quit Core Daemon"),
            (
                "Reader: ← / → / Space",
                "Prev / Next page (honors RTL in Manga)",
            ),
            (
                "Reader: h / t / s / b / f",
                "HUD / TOC / Settings / Bookmark / Find",
            ),
            (
                "Manga: w / d / r / + / - / 0",
                "Webtoon / Dual spread / RTL / Zoom",
            ),
        ];
        let mut list = div().flex().flex_col().gap(px(6.0));
        for (k, d) in rows {
            list = list.child(
                div()
                    .flex()
                    .justify_between()
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(t.outline_variant)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.primary)
                            .child(k),
                    )
                    .child(div().text_xs().text_color(t.on_surface).child(d)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header("Keyboard Shortcuts", t, cx))
            .child(list)
    }

    fn modal_create_collection(
        &self,
        space: MediaSpace,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header("Create Collection", t, cx))
            .child(self.form_a.render_box(
                "col-create-name",
                false,
                window,
                t,
                move |this, ev, _, cx| {
                    if this.form_a.handle_key_down(ev, cx) {
                        let name = this.form_a.value.trim().to_owned();
                        if !name.is_empty() {
                            this.bridge
                                .send(UiRequest::CreateCollection { space, name });
                            this.form_a.clear();
                            this.nav.data.modal = None;
                            this.load_route_data(cx);
                        }
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(div().flex().justify_end().gap(px(8.0)).child(
                filled_btn("col-create-ok", "Create", t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let name = this.form_a.value.trim().to_owned();
                        if !name.is_empty() {
                            this.bridge
                                .send(UiRequest::CreateCollection { space, name });
                            this.form_a.clear();
                            this.nav.data.modal = None;
                            this.bridge.set_toast("Collection created");
                            this.load_route_data(cx);
                        }
                        cx.notify();
                    },
                )),
            ))
    }

    fn modal_add_to_collection(
        &self,
        space: MediaSpace,
        entry_id: i64,
        title: &str,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cols = if space == MediaSpace::Read {
            &self.nav.data.read_collections
        } else {
            &self.nav.data.watch_collections
        };
        let mut box_el = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header(&format!("Add “{title}” to Collection"), t, cx));
        if cols.is_empty() {
            box_el = box_el.child(empty_state(
                "No collections yet",
                "Create a new collection below.",
                t,
            ));
        } else {
            for c in cols {
                let cid = c.id;
                let cname = c.name.clone();
                box_el = box_el.child(
                    tonal_btn(
                        format!("add-col-{cid}"),
                        format!("{cname} ({})", c.entry_count),
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bridge.send(UiRequest::AddToCollection {
                            collection_id: cid,
                            space,
                            entry_id,
                        });
                        this.nav.data.modal = None;
                        this.bridge.set_toast(format!("Added to {cname}"));
                        cx.notify();
                    })),
                );
            }
        }
        box_el.child(
            outlined_btn("add-col-new", "+ Create New Collection", t).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.form_a.clear();
                    this.nav.data.modal = Some(ModalState::CreateCollection { space });
                    cx.notify();
                },
            )),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "modal render helper passes explicit route target state"
    )]
    fn modal_identify(
        &self,
        space: MediaSpace,
        is_series: bool,
        target_id: i64,
        _initial_query: &str,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.modal_header("Identify Metadata", t, cx))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(self.form_a.render_box(
                        "ident-query",
                        true,
                        window,
                        t,
                        move |this, ev, _, cx| {
                            if this.form_a.handle_key_down(ev, cx) {
                                this.run_identify_search(space, is_series, target_id, cx);
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        filled_btn("ident-search", "Search", t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.run_identify_search(space, is_series, target_id, cx);
                            },
                        )),
                    ),
            );

        if self.nav.data.identify_loading {
            return col.child(loading_state("Searching metadata providers…", t));
        }
        if let Some(ref err) = self.nav.data.identify_error {
            col = col.child(
                div()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(t.error_container)
                    .text_xs()
                    .text_color(t.on_error_container)
                    .child(SharedString::from(err.clone())),
            );
        }

        if space == MediaSpace::Watch {
            for (i, c) in self.nav.data.identify_watch_results.iter().enumerate() {
                let cand = c.clone();
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .p(px(10.0))
                        .rounded(px(12.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(SharedString::from(cand.title.clone())),
                                )
                                .child(div().text_xs().text_color(t.on_surface_variant).child(
                                    SharedString::from(format!(
                                        "{} · {}",
                                        cand.provider.as_str(),
                                        cand.year.map(|y| y.to_string()).unwrap_or_default()
                                    )),
                                )),
                        )
                        .child(tonal_btn(format!("ident-wa-{i}"), "Apply", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let req = WatchApplyIdentifyRequest {
                                    provider: cand.provider,
                                    provider_id: cand.provider_id.clone(),
                                    title: cand.title.clone(),
                                    year: cand.year,
                                    overview: cand.overview.clone(),
                                    poster_url: cand.poster_url.clone(),
                                    backdrop_url: cand.backdrop_url.clone(),
                                    rating: cand.rating,
                                    genres: cand.genres.clone(),
                                };
                                let msg = if is_series {
                                    UiRequest::WatchSeriesIdentifyApply {
                                        series_id: target_id,
                                        req,
                                    }
                                } else {
                                    UiRequest::WatchItemIdentifyApply {
                                        item_id: target_id,
                                        req,
                                    }
                                };
                                this.bridge.send(msg);
                                this.nav.data.modal = None;
                                this.bridge.set_toast("Metadata applied");
                                this.load_route_data(cx);
                            }),
                        )),
                );
            }
        } else {
            for (i, c) in self.nav.data.identify_read_results.iter().enumerate() {
                let cand = c.clone();
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .p(px(10.0))
                        .rounded(px(12.0))
                        .bg(t.surface_container_low)
                        .border_1()
                        .border_color(t.outline_variant)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(SharedString::from(cand.title.clone())),
                                )
                                .child(div().text_xs().text_color(t.on_surface_variant).child(
                                    SharedString::from(format!(
                                        "{} · {} · score {:.2}",
                                        cand.provider.as_str(),
                                        cand.authors.join(", "),
                                        cand.score
                                    )),
                                )),
                        )
                        .child(tonal_btn(format!("ident-ra-{i}"), "Apply", t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let req = ApplyIdentifyRequest {
                                    provider: cand.provider,
                                    provider_id: cand.provider_id.clone(),
                                    title: Some(cand.title.clone()),
                                    overview: cand.overview.clone(),
                                    year: cand.year,
                                    cover_url: cand.cover_url.clone(),
                                    tags: None,
                                    authors: (!cand.authors.is_empty())
                                        .then(|| cand.authors.clone()),
                                    apply_immediately: true,
                                };
                                let msg = if is_series {
                                    UiRequest::ReadSeriesIdentifyApply {
                                        series_id: target_id,
                                        req,
                                    }
                                } else {
                                    UiRequest::ReadWorkIdentifyApply {
                                        work_id: target_id,
                                        req,
                                    }
                                };
                                this.bridge.send(msg);
                                this.nav.data.modal = None;
                                this.bridge.set_toast("Metadata update sent");
                                this.load_route_data(cx);
                            }),
                        )),
                );
            }
        }
        col
    }
}
