//! Async RPC loaders for Watch Space & Playback Preferences.

use gpui::Context;
use vundabar_types::{
    CollectionDetailDto, CollectionDto, PlaybackPreferencesDto, WatchFacetsDto, WatchItemDetail,
    WatchItemsPage, WatchItemsQuery, WatchListDto, WatchSeriesDetail, WatchSeriesSummary,
};

use crate::protocol::UiRequest;
use crate::ui::shell::ShellView;

impl ShellView {
    pub(crate) fn load_watch_library(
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
        let tab_series = self.nav.data.watch_lib_tab_series;
        let cursor = if append {
            self.nav
                .data
                .watch_items_page
                .as_ref()
                .and_then(|p| p.next_cursor.clone())
        } else {
            None
        };
        let query = WatchItemsQuery {
            sort: Some(self.nav.data.watch_lib_sort.clone()),
            order: Some(self.nav.data.watch_lib_order.clone()),
            unwatched: self.nav.data.watch_lib_unwatched.then_some(true),
            genre: self.nav.data.watch_lib_genre.clone(),
            year: self.nav.data.watch_lib_year,
            tag: self.nav.data.watch_lib_tag.clone(),
            cursor,
            limit: Some(48),
            ..Default::default()
        };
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
                    v.nav.data.loading_more = false;
                    match res {
                        Ok(list) => v.nav.data.watch_series_list = list,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            } else {
                let facets_res = if !append {
                    bridge
                        .call::<WatchFacetsDto>(UiRequest::GetWatchLibraryFacets { library_id })
                        .await
                        .ok()
                } else {
                    None
                };
                let res = bridge
                    .call::<WatchItemsPage>(UiRequest::GetWatchLibraryItems { library_id, query })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    v.nav.data.loading_more = false;
                    if let Some(f) = facets_res {
                        v.nav.data.watch_facets = Some(f);
                    }
                    match res {
                        Ok(mut page) => {
                            if append && let Some(ref mut existing) = v.nav.data.watch_items_page {
                                existing.items.append(&mut page.items);
                                existing.next_cursor = page.next_cursor;
                                existing.page = page.page;
                            } else {
                                v.nav.data.watch_items_page = Some(page);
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

    pub(crate) fn load_watch_item(&mut self, item_id: i64, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<WatchItemDetail>(UiRequest::GetWatchItem { item_id })
                .await;
            let cols = bridge
                .call::<Vec<CollectionDto>>(UiRequest::GetWatchCollections)
                .await
                .ok();
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                if let Some(c) = cols {
                    v.nav.data.watch_collections = c;
                }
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
            let cols = bridge
                .call::<Vec<CollectionDto>>(UiRequest::GetWatchCollections)
                .await
                .ok();
            let _ = this.update(cx, |v, cx| {
                v.nav.data.loading = false;
                if let Some(c) = cols {
                    v.nav.data.watch_collections = c;
                }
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
            let res = bridge
                .call::<WatchListDto>(UiRequest::GetWatchLikes { cursor: None })
                .await;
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
                .call::<WatchListDto>(UiRequest::GetWatchHistory { cursor: None })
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

    pub(crate) fn load_playback_prefs(&mut self, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<PlaybackPreferencesDto>(UiRequest::GetWatchPlaybackPrefs)
                .await;
            let _ = this.update(cx, |v, cx| {
                if let Ok(p) = res {
                    v.nav.data.watch_playback_prefs = p;
                }
                cx.notify();
            });
        })
        .detach();
    }
}
