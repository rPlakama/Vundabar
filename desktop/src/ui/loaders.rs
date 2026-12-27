//! Async RPC data loaders for [`ShellView`] (keeps `shell.rs` under 800 LOC).

use gpui::Context;
use vundabar_types::{
    AdminOverview, AdminUserDto, ApiKeyDto, CollectionDetailDto, CollectionDto, LibraryDto,
    PageManifestDto, ReadChapterContent, ReadListDto, ReadSeriesDetail, ReadSeriesPage,
    ReadWorkDetail, ReadWorksPage, ScheduledTaskDto, SearchResponse, SessionDto, WatchItemDetail,
    WatchItemsPage, WatchListDto, WatchSeriesDetail, WatchSeriesSummary,
};

use crate::protocol::UiRequest;
use crate::ui::route::AdminTab;
use crate::ui::shell::ShellView;

impl ShellView {
    pub(crate) fn load_watch_library(&mut self, library_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let tab_series = self.nav.data.watch_lib_tab_series;
        let sort = Some(self.nav.data.watch_lib_sort.clone());
        let unwatched = self.nav.data.watch_lib_unwatched.then_some(true);
        let bridge = self.bridge.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            if tab_series {
                let res = bridge
                    .call::<Vec<WatchSeriesSummary>>(UiRequest::GetWatchLibrarySeries {
                        library_id,
                    })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(list) => v.nav.data.watch_series_list = list,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            } else {
                let res = bridge
                    .call::<WatchItemsPage>(UiRequest::GetWatchLibraryItems {
                        library_id,
                        sort,
                        unwatched,
                        cursor: None,
                    })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(page) => v.nav.data.watch_items_page = Some(page),
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn load_watch_item(&mut self, item_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<WatchItemDetail>(UiRequest::GetWatchItem { item_id })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(detail) => {
                        v.nav.data.active_palette = detail.palette.clone();
                        v.nav.data.watch_item = Some(detail);
                    }
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_watch_series(&mut self, series_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        self.nav.data.watch_series_season_idx = 0;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<WatchSeriesDetail>(UiRequest::GetWatchSeries { series_id })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(detail) => {
                        v.nav.data.active_palette = detail.palette.clone();
                        v.nav.data.watch_series = Some(detail);
                    }
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_watch_likes(&mut self, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge.call::<WatchListDto>(UiRequest::GetWatchLikes).await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(list) => v.nav.data.watch_likes = Some(list),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_watch_history(&mut self, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<WatchListDto>(UiRequest::GetWatchHistory)
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(list) => v.nav.data.watch_history = Some(list),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_watch_collections(&mut self, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<Vec<CollectionDto>>(UiRequest::GetWatchCollections)
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(list) => v.nav.data.watch_collections = list,
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_read_library(&mut self, library_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let tab_series = self.nav.data.read_lib_tab_series;
        let sort = Some(self.nav.data.read_lib_sort.clone());
        let unread = self.nav.data.read_lib_unread.then_some(true);
        let bridge = self.bridge.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            if tab_series {
                let res = bridge
                    .call::<ReadSeriesPage>(UiRequest::GetReadLibrarySeries { library_id })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(sp) => v.nav.data.read_series_page = Some(sp),
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            } else {
                let res = bridge
                    .call::<ReadWorksPage>(UiRequest::GetReadLibraryWorks {
                        library_id,
                        sort,
                        unread,
                        cursor: None,
                    })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(page) => v.nav.data.read_works_page = Some(page),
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
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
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
            let res = bridge.call::<ReadListDto>(UiRequest::GetReadLikes).await;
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
            let res = bridge.call::<ReadListDto>(UiRequest::GetReadHistory).await;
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

    pub(crate) fn load_collection_detail(
        &mut self,
        collection_id: i64,
        is_read: bool,
        cx: &mut Context<Self>,
    ) {
        self.nav.data.loading = true;
        let bridge = self.bridge.clone();
        let req = if is_read {
            UiRequest::GetReadCollectionDetail { collection_id }
        } else {
            UiRequest::GetWatchCollectionDetail { collection_id }
        };
        cx.spawn(async move |this, cx| {
            let res = bridge.call::<CollectionDetailDto>(req).await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(detail) => {
                        if is_read {
                            v.nav.data.read_collection_detail = Some(detail);
                        } else {
                            v.nav.data.watch_collection_detail = Some(detail);
                        }
                    }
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
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                if let Ok(w) = work_res {
                    v.nav.data.active_palette = w.palette.clone();
                    v.nav.data.novel_work = Some(w);
                }
                match ch_res {
                    Ok(ch) => {
                        let pct = ((chapter_idx + 1) as f64 / ch.total_chapters.max(1) as f64) * 100.0;
                        v.bridge.send(UiRequest::UpdateReadProgress {
                            work_id,
                            chapter_idx: Some(chapter_idx),
                            page: None,
                            pct: Some(pct),
                            completed: None,
                        });
                        v.nav.data.novel_chapter = Some(ch);
                    }
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_manga_manifest(&mut self, work_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let work_res = bridge
                .call::<ReadWorkDetail>(UiRequest::GetReadWork { work_id })
                .await;
            let man_res = bridge
                .call::<PageManifestDto>(UiRequest::GetReadPages { work_id })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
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

    pub(crate) fn load_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<SearchResponse>(UiRequest::Search { query, limit: 36 })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                match res {
                    Ok(r) => v.nav.data.search_response = Some(r),
                    Err(e) => v.nav.data.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_account_data(&mut self, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let keys = bridge.call::<Vec<ApiKeyDto>>(UiRequest::ListApiKeys).await;
            let sessions = bridge
                .call::<Vec<SessionDto>>(UiRequest::ListSessions)
                .await;
            let _ = this.update(cx, |v, cx| {
                if let Ok(k) = keys {
                    v.nav.data.api_keys = k;
                }
                if let Ok(s) = sessions {
                    v.nav.data.sessions = s;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_admin_tab(&mut self, tab: AdminTab, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| match tab {
            AdminTab::Overview => {
                let res = bridge
                    .call::<AdminOverview>(UiRequest::GetAdminOverview)
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(ov) => v.nav.data.admin_overview = Some(ov),
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Libraries => {
                let res = bridge
                    .call::<Vec<LibraryDto>>(UiRequest::GetAdminLibraries)
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(libs) => v.nav.data.admin_libraries = libs,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Users => {
                let res = bridge
                    .call::<Vec<AdminUserDto>>(UiRequest::GetAdminUsers)
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(users) => v.nav.data.admin_users = users,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Tasks => {
                let res = bridge
                    .call::<Vec<ScheduledTaskDto>>(UiRequest::GetAdminTasks)
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(tasks) => v.nav.data.admin_tasks = tasks,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
