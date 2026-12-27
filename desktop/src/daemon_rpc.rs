//! RPC request dispatch for the headless desktop core daemon (`daemon.sock`).
//!
//! Keeps [`crate::daemon`] focused on lifecycle/sockets while this module maps
//! every [`UiRequest`] onto [`VundabarClient`], [`CoverCache`], [`DesktopPlayer`]
//! and [`DesktopStore`].

use std::sync::Arc;

use serde::Serialize;
use vundabar_types::{MediaSpace, ReadProgressUpdate};

use crate::client::{VundabarClient, normalize_origin};
use crate::daemon::CoreInner;
use crate::protocol::{DaemonFrame, UiRequest};
use crate::secret::SecretString;
use crate::store::AuthMode;

/// Structured reply returned to a `daemon.sock` UI client.
pub(crate) struct RpcReply {
    pub ok: bool,
    pub message: Option<String>,
    pub payload: Option<serde_json::Value>,
}

impl RpcReply {
    fn ok_msg(msg: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: Some(msg.into()),
            payload: None,
        }
    }

    fn ok_json<T: Serialize>(value: &T) -> Self {
        match serde_json::to_value(value) {
            Ok(v) => Self {
                ok: true,
                message: None,
                payload: Some(v),
            },
            Err(e) => Self::err(format!("serialize reply: {e}")),
        }
    }

    fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(msg.into()),
            payload: None,
        }
    }

    fn from_res<T: Serialize, E: std::fmt::Display>(res: Result<T, E>) -> Self {
        match res {
            Ok(v) => Self::ok_json(&v),
            Err(e) => Self::err(e.to_string()),
        }
    }
}

/// Dispatch one typed [`UiRequest`] inside the headless core daemon.
pub(crate) async fn handle_rpc(core: &Arc<CoreInner>, req: UiRequest) -> RpcReply {
    match req {
        UiRequest::SetSpace { space } => {
            {
                let mut p = core.profile.write().await;
                p.active_space = space;
                let _ = core.store.save_profile(&p).await;
            }
            core.next_snapshot(|s| s.active_space = space).await;
            RpcReply::ok_msg(format!("space={}", space.as_str()))
        }
        UiRequest::RefreshHome => {
            core.refresh_from_server().await;
            RpcReply::ok_msg("refreshed")
        }
        UiRequest::SetServer {
            server_url,
            api_key,
        } => {
            let origin = match normalize_origin(&server_url) {
                Ok(o) => o,
                Err(e) => return RpcReply::err(e.to_string()),
            };
            {
                let mut p = core.profile.write().await;
                p.server_url = origin;
                if let Some(key) = api_key {
                    let trimmed = key.trim().to_owned();
                    if trimmed.is_empty() {
                        p.auth_mode = AuthMode::None;
                        p.credential = SecretString::default();
                    } else {
                        p.auth_mode = AuthMode::ApiKey;
                        p.credential = SecretString::new(trimmed);
                    }
                }
                let _ = core.store.save_profile(&p).await;
            }
            core.refresh_from_server().await;
            RpcReply::ok_msg("server updated")
        }
        UiRequest::Login {
            server_url,
            username,
            password,
        } => {
            let origin = match normalize_origin(&server_url) {
                Ok(o) => o,
                Err(e) => return RpcReply::err(e.to_string()),
            };
            let mut temp = core.profile.read().await.clone();
            temp.server_url = origin.clone();
            temp.auth_mode = AuthMode::None;
            temp.credential = SecretString::default();
            let client = match VundabarClient::from_profile(&temp) {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e.to_string()),
            };
            match client.login(&username, &password).await {
                Ok((me, cred)) => {
                    {
                        let mut p = core.profile.write().await;
                        p.server_url = origin;
                        p.auth_mode = AuthMode::Session;
                        p.credential = cred;
                        p.username = me.account.username.clone();
                        let _ = core.store.save_profile(&p).await;
                    }
                    core.refresh_from_server().await;
                    RpcReply::ok_json(&me)
                }
                Err(e) => RpcReply::err(e.to_string()),
            }
        }
        UiRequest::Logout => {
            if let Ok(client) = core.client().await {
                let _ = client.logout().await;
            }
            {
                let mut p = core.profile.write().await;
                p.auth_mode = AuthMode::None;
                p.credential = SecretString::default();
                p.username.clear();
                let _ = core.store.save_profile(&p).await;
            }
            core.next_snapshot(|s| {
                s.authenticated = false;
                s.username = None;
                s.role = None;
                s.watch_home = None;
                s.read_home = None;
            })
            .await;
            core.refresh_from_server().await;
            RpcReply::ok_msg("signed out")
        }
        UiRequest::QuitCore => {
            core.player.stop().await;
            let _ = core.events.send(DaemonFrame::Bye {
                reason: "quit".to_owned(),
            });
            let _ = core.shutdown_tx.send(true);
            RpcReply::ok_msg("quitting")
        }
        UiRequest::FetchAsset { path } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            match core.covers.fetch(&client, &path).await {
                Ok(local_path) => RpcReply::ok_json(&serde_json::json!({
                    "path": local_path.to_string_lossy()
                })),
                Err(e) => RpcReply::err(e),
            }
        }
        UiRequest::Search { query, limit } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.search(&query, limit).await)
        }
        UiRequest::GetWatchLibraryItems {
            library_id,
            sort,
            unwatched,
            cursor,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(
                client
                    .watch_library_items(library_id, sort.as_deref(), unwatched, cursor.as_deref())
                    .await,
            )
        }
        UiRequest::GetWatchLibrarySeries { library_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.watch_library_series(library_id).await)
        }
        UiRequest::GetWatchItem { item_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.watch_item_detail(item_id).await)
        }
        UiRequest::GetWatchSeries { series_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.watch_series_detail(series_id).await)
        }
        UiRequest::SetWatchFavorite { item_id, favorite } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.watch_set_favorite(item_id, favorite).await)
        }
        UiRequest::SetWatchPlayed { item_id, played } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.watch_set_played(item_id, played).await)
        }
        UiRequest::GetWatchLikes => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.watch_likes().await)
        }
        UiRequest::GetWatchHistory => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.watch_history().await)
        }
        UiRequest::GetWatchCollections => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.list_collections(MediaSpace::Watch).await)
        }
        UiRequest::GetWatchCollectionDetail { collection_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.collection_detail(collection_id).await)
        }
        UiRequest::PlayWatchItem {
            item_id,
            start_secs,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            let detail = match client.watch_item_detail(item_id).await {
                Ok(d) => d,
                Err(e) => return RpcReply::err(e.to_string()),
            };
            let info = match client.watch_playback_info(item_id).await {
                Ok(i) => i,
                Err(e) => return RpcReply::err(e.to_string()),
            };
            let stream_path = info
                .direct_url
                .or_else(|| info.hls.map(|h| h.playlist_url))
                .unwrap_or_else(|| format!("/api/v1/watch/items/{item_id}/stream"));
            let full_url = if stream_path.starts_with("http://") || stream_path.starts_with("https://") {
                stream_path
            } else {
                format!("{}{}", client.origin(), stream_path)
            };
            let resume_secs = if start_secs > 0.0 {
                start_secs
            } else {
                detail
                    .item
                    .progress
                    .as_ref()
                    .filter(|p| !p.watched)
                    .map(|p| (p.position_ms as f64) / 1000.0)
                    .unwrap_or(0.0)
            };
            let auth_header = client.auth_header_for_mpv();
            let core_cb = Arc::clone(core);
            let on_update = Arc::new(move |np| {
                let c = Arc::clone(&core_cb);
                tokio::spawn(async move {
                    c.next_snapshot(|s| s.now_playing = np).await;
                });
            });
            RpcReply::from_res(
                core.player
                    .play(
                        client,
                        crate::player::PlayLaunch {
                            item_id,
                            title: detail.item.title,
                            stream_url: full_url,
                            auth_header,
                            start_secs: resume_secs,
                        },
                        on_update,
                    )
                    .await,
            )
        }
        UiRequest::PlayerTogglePause => {
            match core.player.toggle_pause().await {
                Ok(()) => RpcReply::ok_msg("toggled"),
                Err(e) => RpcReply::err(e),
            }
        }
        UiRequest::PlayerSeek { delta_secs } => {
            match core.player.seek_relative(delta_secs).await {
                Ok(()) => RpcReply::ok_msg("seeked"),
                Err(e) => RpcReply::err(e),
            }
        }
        UiRequest::PlayerStop => {
            core.player.stop().await;
            core.next_snapshot(|s| s.now_playing = None).await;
            RpcReply::ok_msg("stopped")
        }
        UiRequest::GetReadLibraryWorks {
            library_id,
            sort,
            unread,
            cursor,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(
                client
                    .read_library_works(library_id, sort.as_deref(), unread, cursor.as_deref())
                    .await,
            )
        }
        UiRequest::GetReadLibrarySeries { library_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_library_series(library_id).await)
        }
        UiRequest::GetReadWork { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_work_detail(work_id).await)
        }
        UiRequest::GetReadSeries { series_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_series_detail(series_id).await)
        }
        UiRequest::GetReadPages { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_pages_manifest(work_id).await)
        }
        UiRequest::GetReadChapter {
            work_id,
            chapter_idx,
            original,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_chapter(work_id, chapter_idx, original).await)
        }
        UiRequest::SetReadLike { work_id, liked } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_set_like(work_id, liked).await)
        }
        UiRequest::UpdateReadProgress {
            work_id,
            chapter_idx,
            page,
            pct,
            completed,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            let _ = completed;
            let update = ReadProgressUpdate {
                chapter_idx,
                page_idx: page,
                block_idx: None,
                char_offset: None,
                pct,
            };
            RpcReply::from_res(client.read_update_progress(work_id, &update).await)
        }
        UiRequest::GetReadLikes => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_likes().await)
        }
        UiRequest::GetReadHistory => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.read_history().await)
        }
        UiRequest::GetReadCollections => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.list_collections(MediaSpace::Read).await)
        }
        UiRequest::GetReadCollectionDetail { collection_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.collection_detail(collection_id).await)
        }
        UiRequest::Ao3Search { query, page } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.ao3_search(&query, page).await)
        }
        UiRequest::Ao3Import { ao3_work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.ao3_import(ao3_work_id).await)
        }
        UiRequest::CreateCollection { space, name } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.create_collection(space, &name).await)
        }
        UiRequest::AddToCollection {
            collection_id,
            space,
            entry_id,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.add_to_collection(collection_id, space, entry_id).await)
        }
        UiRequest::DeleteCollection { collection_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.delete_collection(collection_id).await)
        }
        UiRequest::ListApiKeys => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.list_api_keys().await)
        }
        UiRequest::CreateApiKey { name } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.create_api_key(&name).await)
        }
        UiRequest::RevokeApiKey { key_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.revoke_api_key(key_id).await)
        }
        UiRequest::ListSessions => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.list_sessions().await)
        }
        UiRequest::GetAdminOverview => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.admin_overview().await)
        }
        UiRequest::GetAdminLibraries => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.admin_libraries().await)
        }
        UiRequest::TriggerLibraryScan { library_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.admin_trigger_scan(library_id).await)
        }
        UiRequest::GetAdminUsers => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.admin_users().await)
        }
        UiRequest::GetAdminTasks => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return RpcReply::err(e),
            };
            RpcReply::from_res(client.admin_tasks().await)
        }
    }
}
