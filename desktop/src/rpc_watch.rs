//! RPC handlers for Watch Space, Identify, Playback Preferences, Collections, and `mpv`.

use std::sync::Arc;

use crate::daemon::CoreInner;
use crate::daemon_rpc::RpcReply;
use crate::player::PlayLaunch;
use crate::protocol::{MpvChapter, UiRequest};

pub(crate) async fn handle_watch(core: &Arc<CoreInner>, req: &UiRequest) -> Option<RpcReply> {
    let reply = match req {
        UiRequest::GetWatchLibraryFacets { library_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_library_facets(*library_id).await)
        }
        UiRequest::GetWatchLibraryItems { library_id, query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_library_items(*library_id, query).await)
        }
        UiRequest::GetWatchLibrarySeries { library_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_library_series(*library_id).await)
        }
        UiRequest::GetWatchItem { item_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_item_detail(*item_id).await)
        }
        UiRequest::GetWatchSeries { series_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_series_detail(*series_id).await)
        }
        UiRequest::SetWatchFavorite { item_id, favorite } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_set_favorite(*item_id, *favorite).await)
        }
        UiRequest::SetWatchSeriesFavorite {
            series_id,
            favorite,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(
                client
                    .watch_set_series_favorite(*series_id, *favorite)
                    .await,
            )
        }
        UiRequest::SetWatchPlayed { item_id, played } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_set_played(*item_id, *played).await)
        }
        UiRequest::BulkSetWatchPlayed { item_ids, played } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            let mut ok_count = 0usize;
            for id in item_ids {
                if client.watch_set_played(*id, *played).await.is_ok() {
                    ok_count += 1;
                }
            }
            RpcReply::ok_json(&serde_json::json!({ "updated": ok_count }))
        }
        UiRequest::GetWatchLikes { cursor } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_likes(cursor.as_deref()).await)
        }
        UiRequest::GetWatchHistory { cursor } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_history(cursor.as_deref()).await)
        }
        UiRequest::GetWatchCollections => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(
                client
                    .list_collections(vundabar_types::MediaSpace::Watch)
                    .await,
            )
        }
        UiRequest::GetWatchCollectionDetail { collection_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.collection_detail(*collection_id).await)
        }
        UiRequest::WatchItemIdentify { item_id, query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_item_identify(*item_id, query).await)
        }
        UiRequest::WatchItemIdentifyApply { item_id, req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_item_identify_apply(*item_id, req).await)
        }
        UiRequest::WatchSeriesIdentify { series_id, query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_series_identify(*series_id, query).await)
        }
        UiRequest::WatchSeriesIdentifyApply { series_id, req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_series_identify_apply(*series_id, req).await)
        }
        UiRequest::GetWatchPlaybackPrefs => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_get_playback_prefs().await)
        }
        UiRequest::SaveWatchPlaybackPrefs { prefs } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.watch_put_playback_prefs(prefs).await)
        }
        UiRequest::CreateCollection { space, name } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.create_collection(*space, name).await)
        }
        UiRequest::AddToCollection {
            collection_id,
            space,
            entry_id,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(
                client
                    .add_to_collection(*collection_id, *space, *entry_id)
                    .await,
            )
        }
        UiRequest::RemoveFromCollection {
            collection_id,
            entry_id,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(
                client
                    .remove_from_collection(*collection_id, *entry_id)
                    .await,
            )
        }
        UiRequest::DeleteCollection { collection_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.delete_collection(*collection_id).await)
        }
        UiRequest::PlayWatchItem {
            item_id,
            start_secs,
            audio_stream_index,
            subtitle_stream_index,
            force_transcode,
        } => {
            return Some(
                launch_watch_item(
                    core,
                    *item_id,
                    *start_secs,
                    *audio_stream_index,
                    *subtitle_stream_index,
                    *force_transcode,
                )
                .await,
            );
        }
        UiRequest::PlayerTogglePause => unit_reply(core.player.toggle_pause().await, "toggled"),
        UiRequest::PlayerSeek { delta_secs } => {
            unit_reply(core.player.seek_relative(*delta_secs).await, "seeked")
        }
        UiRequest::PlayerSeekAbsolute { pos_secs } => {
            unit_reply(core.player.seek_absolute(*pos_secs).await, "seeked")
        }
        UiRequest::PlayerSetAudioTrack { aid } => {
            unit_reply(core.player.set_audio_track(*aid).await, "audio changed")
        }
        UiRequest::PlayerSetSubtitleTrack { sid } => unit_reply(
            core.player.set_subtitle_track(*sid).await,
            "subtitle changed",
        ),
        UiRequest::PlayerSetSubtitleDelay { delay_secs } => unit_reply(
            core.player.set_subtitle_delay(*delay_secs).await,
            "delay updated",
        ),
        UiRequest::PlayerSetSpeed { speed } => {
            unit_reply(core.player.set_speed(*speed).await, "speed updated")
        }
        UiRequest::PlayerSetVolume { volume } => {
            unit_reply(core.player.set_volume(*volume).await, "volume updated")
        }
        UiRequest::PlayerToggleMute => unit_reply(core.player.toggle_mute().await, "mute toggled"),
        UiRequest::PlayerJumpChapter { chapter_idx } => {
            unit_reply(core.player.jump_chapter(*chapter_idx).await, "jumped")
        }
        UiRequest::PlayerSwitchFallbackHls => {
            let np = core.player.now_playing().await;
            let Some(url) = np.and_then(|s| s.fallback_hls_url) else {
                return Some(RpcReply::err("No HLS fallback stream available"));
            };
            unit_reply(core.player.load_stream(&url).await, "switched to HLS")
        }
        UiRequest::PlayerPlayNext => {
            let next_id = core.player.now_playing().await.and_then(|s| s.next_item_id);
            let Some(nid) = next_id else {
                return Some(RpcReply::err("No next episode queued"));
            };
            launch_watch_item(core, nid, 0.0, None, None, false).await
        }
        UiRequest::PlayerStop => {
            core.player.stop().await;
            core.next_snapshot(|s| s.now_playing = None).await;
            RpcReply::ok_msg("stopped")
        }
        _ => return None,
    };
    Some(reply)
}

fn unit_reply(res: Result<(), String>, ok_msg: &str) -> RpcReply {
    match res {
        Ok(()) => RpcReply::ok_msg(ok_msg),
        Err(e) => RpcReply::err(e),
    }
}

pub(crate) fn launch_watch_item(
    core: &Arc<CoreInner>,
    item_id: i64,
    start_secs: f64,
    audio_stream_index: Option<i32>,
    subtitle_stream_index: Option<i32>,
    force_transcode: bool,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = RpcReply> + Send + '_>> {
    Box::pin(async move {
        let client = match core.client().await {
            Ok(c) => c,
            Err(e) => return RpcReply::err(e),
        };
        let detail = match client.watch_item_detail(item_id).await {
            Ok(d) => d,
            Err(e) => return RpcReply::err(e.to_string()),
        };
        let server_prefs = client.watch_get_playback_prefs().await.ok();
        let local_prefs = core.store.load_prefs().await.unwrap_or_default();
        let info = match client
            .watch_playback_info(
                item_id,
                audio_stream_index,
                subtitle_stream_index,
                force_transcode,
                server_prefs.as_ref(),
            )
            .await
        {
            Ok(i) => i,
            Err(e) => return RpcReply::err(e.to_string()),
        };

        let hls_url = info
            .hls
            .as_ref()
            .map(|h| absolutize(client.origin(), &h.playlist_url));
        let (stream_url, playback_mode) =
            if !force_transcode && let Some(ref direct) = info.direct_url {
                (absolutize(client.origin(), direct), "direct".to_owned())
            } else if let Some(ref hls) = hls_url {
                (hls.clone(), "hls".to_owned())
            } else {
                (
                    format!("{}/api/v1/watch/items/{item_id}/stream", client.origin()),
                    "direct".to_owned(),
                )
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

        let chapters = detail
            .chapters
            .iter()
            .enumerate()
            .map(|(i, c)| MpvChapter {
                index: i as i64,
                title: c
                    .title
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Chapter {}", i + 1)),
                start_ms: c.start_ms,
            })
            .collect();

        let next_item_id = detail.next_episode.as_ref().map(|e| e.id);
        let next_item_title = detail.next_episode.as_ref().map(|e| e.title.clone());
        let auto_play_next = server_prefs.as_ref().is_none_or(|p| p.auto_play_next);
        let preferred_audio_lang = server_prefs.as_ref().and_then(|p| p.audio_language.clone());
        let preferred_sub_lang = server_prefs
            .as_ref()
            .and_then(|p| p.subtitle_language.clone());
        let auth_header = client.auth_header_for_mpv();

        let core_cb = Arc::clone(core);
        let on_update = Arc::new(move |np| {
            let c = Arc::clone(&core_cb);
            tokio::spawn(async move {
                c.next_snapshot(|s| s.now_playing = np).await;
            });
        });
        let core_next = Arc::clone(core);
        let on_auto_next = Arc::new(move |next_id| {
            let c = Arc::clone(&core_next);
            tokio::spawn(async move {
                let _ = launch_watch_item(&c, next_id, 0.0, None, None, false).await;
            });
        });

        RpcReply::from_res(
            core.player
                .play(
                    client,
                    PlayLaunch {
                        item_id,
                        title: detail.item.title,
                        stream_url,
                        auth_header,
                        start_secs: resume_secs,
                        playback_mode,
                        fallback_hls_url: hls_url,
                        chapters,
                        skip_segments: detail.segments,
                        next_item_id,
                        next_item_title,
                        auto_play_next,
                        mpv_prefs: local_prefs.mpv_prefs,
                        preferred_audio_lang,
                        preferred_sub_lang,
                        initial_aid: audio_stream_index,
                        initial_sid: subtitle_stream_index,
                    },
                    on_update,
                    on_auto_next,
                )
                .await,
        )
    })
}

fn absolutize(origin: &str, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path.to_owned()
    } else {
        format!("{origin}{path}")
    }
}
