//! Async RPC loaders for Read Space, Readers, AO3 Extended, and Translations.

use gpui::Context;
use vundabar_types::{
    AnnotationDto, Ao3KnownTagsResponse, Ao3SearchQuery, Ao3SearchResponse, Ao3SessionStatus,
    Ao3TagWorksResponse, Ao3WorkDetail, BookmarkDto, CollectionDto, PageManifestDto,
    ReadChapterContent, ReadFacetsDto, ReadListDto, ReadSeriesDetail, ReadSeriesPage,
    ReadWorkDetail, ReadWorksPage, ReadWorksQuery, TranslationAuditDto, TranslationJobDto,
    TranslationPrefsDto,
};

use crate::protocol::UiRequest;
use crate::ui::novel_blocks::parse_novel_html;
use crate::ui::novel_paginator::{PageGeometry, page_for_anchor, paginate};
use crate::ui::shell::ShellView;

impl ShellView {
    pub(crate) fn load_read_library(
        &mut self,
        library_id: i64,
        append: bool,
        cx: &mut Context<Self>,
    ) {
        if append {
            self.nav.data.loading_more = true;
        } else {
            self.nav.data.loading = true;
            self.nav.data.error = None;
        }
        let tab_series = self.nav.data.read_lib_tab_series;
        let cursor = if append {
            self.nav
                .data
                .read_works_page
                .as_ref()
                .and_then(|p| p.next_cursor.clone())
        } else {
            None
        };
        let query = ReadWorksQuery {
            sort: Some(self.nav.data.read_lib_sort.clone()),
            order: Some(self.nav.data.read_lib_order.clone()),
            unread: self.nav.data.read_lib_unread.then_some(true),
            tag: self.nav.data.read_lib_tag.clone(),
            kind: self.nav.data.read_lib_kind.clone(),
            cursor,
            limit: Some(48),
            ..Default::default()
        };
        let bridge = self.bridge.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            if tab_series {
                let res = bridge
                    .call::<ReadSeriesPage>(UiRequest::GetReadLibrarySeries { library_id })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    v.nav.data.loading_more = false;
                    match res {
                        Ok(sp) => v.nav.data.read_series_page = Some(sp),
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            } else {
                let facets_res = if !append {
                    bridge
                        .call::<ReadFacetsDto>(UiRequest::GetReadLibraryFacets { library_id })
                        .await
                        .ok()
                } else {
                    None
                };
                let res = bridge
                    .call::<ReadWorksPage>(UiRequest::GetReadLibraryWorks { library_id, query })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    v.nav.data.loading_more = false;
                    if let Some(f) = facets_res {
                        v.nav.data.read_facets = Some(f);
                    }
                    match res {
                        Ok(mut page) => {
                            if append && let Some(ref mut existing) = v.nav.data.read_works_page {
                                existing.works.append(&mut page.works);
                                existing.next_cursor = page.next_cursor;
                                existing.page = page.page;
                            } else {
                                v.nav.data.read_works_page = Some(page);
                            }
                        }
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn load_read_work(&mut self, work_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<ReadWorkDetail>(UiRequest::GetReadWork { work_id })
                .await;
            let cols = bridge
                .call::<Vec<CollectionDto>>(UiRequest::GetReadCollections)
                .await
                .ok();
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                if let Some(c) = cols {
                    v.nav.data.read_collections = c;
                }
                match res {
                    Ok(detail) => {
                        v.nav.data.active_palette = detail.palette.clone();
                        v.nav.data.read_work = Some(detail);
                    }
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_read_series(&mut self, series_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.read_series_selected.clear();
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<ReadSeriesDetail>(UiRequest::GetReadSeries { series_id })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(detail) => {
                        v.nav.data.active_palette = detail.palette.clone();
                        v.nav.data.read_series = Some(detail);
                    }
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_read_likes(&mut self, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<ReadListDto>(UiRequest::GetReadLikes { cursor: None })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(list) => v.nav.data.read_likes = Some(list),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_read_history(&mut self, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<ReadListDto>(UiRequest::GetReadHistory { cursor: None })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(list) => v.nav.data.read_history = Some(list),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_read_collections(&mut self, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<Vec<CollectionDto>>(UiRequest::GetReadCollections)
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(list) => v.nav.data.read_collections = list,
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_novel_chapter(
        &mut self,
        work_id: i64,
        chapter_idx: i64,
        cx: &mut Context<Self>,
    ) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        self.nav.data.novel_page_idx = 0;
        let original = self.nav.data.reader_show_original;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let work_res = bridge
                .call::<ReadWorkDetail>(UiRequest::GetReadWork { work_id })
                .await;
            let ch_res = bridge
                .call::<ReadChapterContent>(UiRequest::GetReadChapter {
                    work_id,
                    chapter_idx,
                    original,
                })
                .await;
            let bm_res = bridge
                .call::<Vec<BookmarkDto>>(UiRequest::ListReadBookmarks { work_id })
                .await
                .ok();
            let an_res = bridge
                .call::<Vec<AnnotationDto>>(UiRequest::ListReadAnnotations { work_id })
                .await
                .ok();
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                if let Some(b) = bm_res {
                    v.nav.data.novel_bookmarks = b;
                }
                if let Some(a) = an_res {
                    v.nav.data.novel_annotations = a;
                }
                let mut restore_anchor: Option<(usize, usize)> = None;
                if let Ok(w) = work_res {
                    if let Some(ref p) = w.work.progress
                        && p.chapter_idx == chapter_idx
                    {
                        restore_anchor =
                            Some((p.block_idx.max(0) as usize, p.char_offset.max(0) as usize));
                    }
                    v.nav.data.active_palette = w.palette.clone();
                    v.nav.data.novel_work = Some(w);
                }
                match ch_res {
                    Ok(ch) => {
                        if let Some((b_idx, c_off)) = restore_anchor {
                            let html = if v.nav.data.reader_show_original {
                                ch.original_html.as_deref().unwrap_or(&ch.html)
                            } else {
                                &ch.html
                            };
                            let blocks =
                                parse_novel_html(html, work_id, ch.resources_base.as_deref());
                            let geo =
                                PageGeometry::from_viewport(1080.0, 760.0, v.nav.data.novel_prefs);
                            let res = paginate(&blocks, geo);
                            v.nav.data.novel_page_idx = page_for_anchor(&res.pages, b_idx, c_off);
                        }
                        v.nav.data.novel_chapter = Some(ch);
                    }
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_reader_extras(&mut self, work_id: i64, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let bms = bridge
                .call::<Vec<BookmarkDto>>(UiRequest::ListReadBookmarks { work_id })
                .await
                .ok();
            let anns = bridge
                .call::<Vec<AnnotationDto>>(UiRequest::ListReadAnnotations { work_id })
                .await
                .ok();
            let _ = this.update(cx, |v, cx| {
                if let Some(b) = bms {
                    v.nav.data.novel_bookmarks = b.clone();
                    v.nav.data.manga_bookmarks = b;
                }
                if let Some(a) = anns {
                    v.nav.data.novel_annotations = a;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_manga_manifest(&mut self, work_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        self.nav.data.manga_pan_x = 0.0;
        self.nav.data.manga_pan_y = 0.0;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let work_res = bridge
                .call::<ReadWorkDetail>(UiRequest::GetReadWork { work_id })
                .await;
            let man_res = bridge
                .call::<PageManifestDto>(UiRequest::GetReadPages { work_id })
                .await;
            let bms = bridge
                .call::<Vec<BookmarkDto>>(UiRequest::ListReadBookmarks { work_id })
                .await
                .ok();
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                if let Some(b) = bms {
                    v.nav.data.manga_bookmarks = b;
                }
                if let Ok(w) = work_res {
                    v.nav.data.active_palette = w.palette.clone();
                    v.nav.data.manga_work = Some(w);
                }
                match man_res {
                    Ok(m) => v.nav.data.manga_manifest = Some(m),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_ao3_session(&mut self, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let sess = bridge
                .call::<Ao3SessionStatus>(UiRequest::Ao3GetSession)
                .await;
            let tags = bridge
                .call::<Ao3KnownTagsResponse>(UiRequest::Ao3KnownTags)
                .await
                .ok();
            let _ = this.update(cx, |v, cx| {
                if let Some(tg) = tags {
                    v.nav.data.ao3_known_tags = Some(tg);
                }
                match sess {
                    Ok(s) => {
                        v.nav.data.ao3_session = Some(s);
                        v.nav.data.ao3_disabled_notice = None;
                    }
                    Err(e) => {
                        if e.contains("503") || e.contains("disabled") {
                            v.nav.data.ao3_disabled_notice = Some(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn run_ao3_search(&mut self, page: u32, cx: &mut Context<Self>) {
        let q = self.ao3_input.value.trim().to_owned();
        let fandom = self.ao3_fandom.value.trim().to_owned();
        let tag = self.ao3_tag.value.trim().to_owned();
        let rating = self.nav.data.ao3_rating_filter.clone();
        let sort = self.nav.data.ao3_sort_filter.clone();
        self.nav.data.ao3_page = page;
        self.nav.data.loading = true;
        self.nav.data.error = None;
        cx.notify();
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<Ao3SearchResponse>(UiRequest::Ao3Search {
                    query: Ao3SearchQuery {
                        q: (!q.is_empty()).then_some(q),
                        fandom: (!fandom.is_empty()).then_some(fandom),
                        tag: (!tag.is_empty()).then_some(tag),
                        rating: (!rating.is_empty()).then_some(rating),
                        sort: (!sort.is_empty()).then_some(sort),
                        page: Some(page),
                        limit: Some(20),
                    },
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(r) => v.nav.data.ao3_results = Some(r),
                    Err(e) => {
                        if e.contains("503") {
                            v.nav.data.ao3_disabled_notice = Some(e);
                        } else {
                            v.nav.data.error = Some(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_ao3_work(&mut self, ao3_id: String, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<Ao3WorkDetail>(UiRequest::Ao3GetWork { ao3_id })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(d) => v.nav.data.ao3_work_detail = Some(d),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_ao3_tag_works(&mut self, tag: String, page: u32, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        self.nav.data.ao3_tag_page = page;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<Ao3TagWorksResponse>(UiRequest::Ao3TagWorks { tag, page })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(r) => v.nav.data.ao3_tag_works = Some(r),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_translations_data(&mut self, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let prefs = bridge
                .call::<TranslationPrefsDto>(UiRequest::TranslationsGetPrefs)
                .await;
            let jobs = bridge
                .call::<Vec<TranslationJobDto>>(UiRequest::TranslationsListJobs)
                .await;
            let audit = bridge
                .call::<Vec<TranslationAuditDto>>(UiRequest::TranslationsAudit)
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match prefs {
                    Ok(p) => v.nav.data.tr_prefs = Some(p),
                    Err(e) => v.nav.data.error = Some(e),
                }
                if let Ok(j) = jobs {
                    v.nav.data.tr_jobs = j;
                }
                if let Ok(a) = audit {
                    v.nav.data.tr_audit = a;
                }
                cx.notify();
            });
        })
        .detach();
    }
}
