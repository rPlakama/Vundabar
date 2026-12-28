//! RPC handlers for Read Space, Bookmarks, Annotations, Identify, AO3 Extended & Translations.

use std::sync::Arc;

use vundabar_types::{MediaSpace, ReadProgressUpdate};

use crate::client::ApiClientError;
use crate::daemon::CoreInner;
use crate::daemon_rpc::RpcReply;
use crate::protocol::UiRequest;

pub(crate) async fn handle_read(core: &Arc<CoreInner>, req: &UiRequest) -> Option<RpcReply> {
    let reply = match req {
        UiRequest::GetReadLibraryFacets { library_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_library_facets(*library_id).await)
        }
        UiRequest::GetReadLibraryWorks { library_id, query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_library_works(*library_id, query).await)
        }
        UiRequest::GetReadLibrarySeries { library_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_library_series(*library_id).await)
        }
        UiRequest::GetReadWork { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_work_detail(*work_id).await)
        }
        UiRequest::GetReadWorkNeighbors { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_work_neighbors(*work_id).await)
        }
        UiRequest::GetReadSeries { series_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_series_detail(*series_id).await)
        }
        UiRequest::GetReadPages { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_pages_manifest(*work_id).await)
        }
        UiRequest::GetReadChapter {
            work_id,
            chapter_idx,
            original,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_chapter(*work_id, *chapter_idx, *original).await)
        }
        UiRequest::SetReadLike { work_id, liked } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_set_like(*work_id, *liked).await)
        }
        UiRequest::UpdateReadProgress {
            work_id,
            chapter_idx,
            block_idx,
            char_offset,
            page,
            pct,
        } => {
            let update = ReadProgressUpdate {
                chapter_idx: *chapter_idx,
                block_idx: *block_idx,
                char_offset: *char_offset,
                page_idx: *page,
                pct: *pct,
            };
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_update_progress(*work_id, &update).await)
        }
        UiRequest::ResetReadProgress { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_reset_progress(*work_id).await)
        }
        UiRequest::BulkUpdateReadProgress {
            work_ids,
            mark_read,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            let mut updated = 0usize;
            for wid in work_ids {
                let res = if *mark_read {
                    client
                        .read_update_progress(
                            *wid,
                            &ReadProgressUpdate {
                                chapter_idx: None,
                                block_idx: None,
                                char_offset: None,
                                page_idx: None,
                                pct: Some(1.0),
                            },
                        )
                        .await
                        .map(|_| ())
                } else {
                    client.read_reset_progress(*wid).await.map(|_| ())
                };
                if res.is_ok() {
                    updated += 1;
                }
            }
            RpcReply::ok_json(&serde_json::json!({ "updated": updated }))
        }
        UiRequest::GetReadLikes { cursor } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_likes(cursor.as_deref()).await)
        }
        UiRequest::GetReadHistory { cursor } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_history(cursor.as_deref()).await)
        }
        UiRequest::GetReadCollections => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.list_collections(MediaSpace::Read).await)
        }
        UiRequest::GetReadCollectionDetail { collection_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.collection_detail(*collection_id).await)
        }
        UiRequest::ListReadBookmarks { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_list_bookmarks(*work_id).await)
        }
        UiRequest::CreateReadBookmark { work_id, req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_create_bookmark(*work_id, req).await)
        }
        UiRequest::DeleteReadBookmark { bookmark_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_delete_bookmark(*bookmark_id).await)
        }
        UiRequest::ListReadAnnotations { work_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_list_annotations(*work_id).await)
        }
        UiRequest::CreateReadAnnotation { work_id, req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_create_annotation(*work_id, req).await)
        }
        UiRequest::UpdateReadAnnotation { annotation_id, req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_update_annotation(*annotation_id, req).await)
        }
        UiRequest::DeleteReadAnnotation { annotation_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_delete_annotation(*annotation_id).await)
        }
        UiRequest::ReadWorkIdentify { work_id, query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_work_identify(*work_id, query).await)
        }
        UiRequest::ReadWorkIdentifyApply { work_id, req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_work_identify_apply(*work_id, req).await)
        }
        UiRequest::ReadSeriesIdentify { series_id, query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_series_identify(*series_id, query).await)
        }
        UiRequest::ReadSeriesIdentifyApply { series_id, req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.read_series_identify_apply(*series_id, req).await)
        }
        UiRequest::Ao3GetSession => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            let res = client.ao3_get_session().await;
            if matches!(
                res,
                Err(ApiClientError::Http {
                    status: 404 | 503,
                    ..
                })
            ) {
                core.next_snapshot(|s| s.ao3_available = false).await;
            }
            RpcReply::from_res(res)
        }
        UiRequest::Ao3DeleteSession => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_delete_session().await)
        }
        UiRequest::Ao3HandoffSession { req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_handoff_session(req).await)
        }
        UiRequest::Ao3ImportCookies { req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_import_cookies(req).await)
        }
        UiRequest::Ao3LoginSession { req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_login_session(req).await)
        }
        UiRequest::Ao3PingSession => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_ping_session().await)
        }
        UiRequest::Ao3RefreshToken => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_refresh_token().await)
        }
        UiRequest::Ao3Search { query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_search(query).await)
        }
        UiRequest::Ao3GetWork { ao3_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_work_detail(ao3_id).await)
        }
        UiRequest::Ao3Import {
            ao3_work_id,
            target_language,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(
                client
                    .ao3_import(*ao3_work_id, target_language.clone())
                    .await,
            )
        }
        UiRequest::Ao3Autocomplete { term, kind } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_autocomplete(term, kind.as_deref()).await)
        }
        UiRequest::Ao3KnownTags => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_known_tags().await)
        }
        UiRequest::Ao3SearchTags { query } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_search_tags(query).await)
        }
        UiRequest::Ao3TagWorks { tag, page } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.ao3_tag_works(tag, *page).await)
        }
        UiRequest::TranslationsGetPrefs => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            let res = client.translations_get_prefs().await;
            if matches!(
                res,
                Err(ApiClientError::Http {
                    status: 404 | 503,
                    ..
                })
            ) {
                core.next_snapshot(|s| s.translations_available = false)
                    .await;
            }
            RpcReply::from_res(res)
        }
        UiRequest::TranslationsSavePrefs { update } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.translations_put_prefs(update).await)
        }
        UiRequest::TranslationsListJobs => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.translations_list_jobs().await)
        }
        UiRequest::TranslationsCreateJob { req } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.translations_create_job(req).await)
        }
        UiRequest::TranslationsCancelJob { job_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.translations_cancel_job(job_id).await)
        }
        UiRequest::TranslationsRetryJob { job_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.translations_retry_job(job_id).await)
        }
        UiRequest::TranslationsAudit => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.translations_audit().await)
        }
        _ => return None,
    };
    Some(reply)
}
