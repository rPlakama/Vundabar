//! RPC handlers for Shell, Auth, Prefs, Offline Cache, Account Security, and Search.

use std::sync::Arc;

use crate::client::{VundabarClient, normalize_origin};
use crate::daemon::CoreInner;
use crate::daemon_rpc::RpcReply;
use crate::protocol::{DaemonFrame, DesktopSpace, UiRequest};
use crate::secret::SecretString;
use crate::store::{ArtifactTier, AuthMode};

pub(crate) async fn handle_auth(core: &Arc<CoreInner>, req: &UiRequest) -> Option<RpcReply> {
    let reply = match req {
        UiRequest::SetSpace { space } => {
            {
                let mut p = core.profile.write().await;
                p.active_space = *space;
                let _ = core.store.save_profile(&p).await;
            }
            core.next_snapshot(|s| s.active_space = *space).await;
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
            let origin = match normalize_origin(server_url) {
                Ok(o) => o,
                Err(e) => return Some(RpcReply::err(e.to_string())),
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
        UiRequest::SetupAdmin {
            server_url,
            username,
            password,
        } => {
            let origin = match normalize_origin(server_url) {
                Ok(o) => o,
                Err(e) => return Some(RpcReply::err(e.to_string())),
            };
            let mut temp = core.profile.read().await.clone();
            temp.server_url = origin.clone();
            temp.auth_mode = AuthMode::None;
            temp.credential = SecretString::default();
            let client = match VundabarClient::from_profile(&temp) {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e.to_string())),
            };
            match client.auth_setup(username, password).await {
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
        UiRequest::Login {
            server_url,
            username,
            password,
        } => {
            let origin = match normalize_origin(server_url) {
                Ok(o) => o,
                Err(e) => return Some(RpcReply::err(e.to_string())),
            };
            let mut temp = core.profile.read().await.clone();
            temp.server_url = origin.clone();
            temp.auth_mode = AuthMode::None;
            temp.credential = SecretString::default();
            let client = match VundabarClient::from_profile(&temp) {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e.to_string())),
            };
            match client.login(username, password).await {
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
                s.active_scans.clear();
                s.active_jobs.clear();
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
        UiRequest::GetPrefs => RpcReply::from_res(core.store.load_prefs().await),
        UiRequest::SavePrefs { prefs } => match core.store.save_prefs(prefs).await {
            Ok(()) => {
                let next = prefs.clone();
                core.next_snapshot(|s| s.prefs = next).await;
                RpcReply::ok_json(prefs)
            }
            Err(e) => RpcReply::err(e.to_string()),
        },
        UiRequest::PurgeCache => match core.covers.purge_cache(&core.store).await {
            Ok(freed) => {
                let ledger = core.store.ledger_summary().await.unwrap_or_default();
                core.next_snapshot(|s| {
                    s.offline_permanent_count = ledger.permanent_count;
                    s.offline_cache_bytes = ledger.cache_bytes;
                })
                .await;
                RpcReply::ok_json(&serde_json::json!({ "freed_bytes": freed }))
            }
            Err(e) => RpcReply::err(e),
        },
        UiRequest::SetCacheLimit { bytes } => {
            let mut prefs = core.store.load_prefs().await.unwrap_or_default();
            prefs.cache_limit_bytes = (*bytes).max(32 * 1024 * 1024);
            let _ = core.store.save_prefs(&prefs).await;
            let _ = core
                .covers
                .evict_lru(&core.store, prefs.cache_limit_bytes)
                .await;
            let ledger = core.store.ledger_summary().await.unwrap_or_default();
            let next_prefs = prefs.clone();
            core.next_snapshot(|s| {
                s.prefs = next_prefs;
                s.offline_permanent_count = ledger.permanent_count;
                s.offline_cache_bytes = ledger.cache_bytes;
            })
            .await;
            RpcReply::ok_json(&prefs)
        }
        UiRequest::FetchAsset { path } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            let space = if path.contains("/watch/") {
                DesktopSpace::Watch
            } else {
                DesktopSpace::Read
            };
            match core
                .covers
                .fetch_with_ledger(
                    &client,
                    path,
                    Some(&core.store),
                    space,
                    ArtifactTier::Cache,
                    None,
                )
                .await
            {
                Ok(local_path) => RpcReply::ok_json(&serde_json::json!({
                    "path": local_path.to_string_lossy()
                })),
                Err(e) => RpcReply::err(e),
            }
        }
        UiRequest::Search { query, limit } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.search(query, *limit).await)
        }
        UiRequest::SearchScoped {
            space,
            query,
            limit,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.search_scoped(space, query, *limit).await)
        }
        UiRequest::ChangePassword {
            current_password,
            new_password,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.change_password(current_password, new_password).await)
        }
        UiRequest::SignOutAll => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.sign_out_all().await)
        }
        UiRequest::RevokeSession { session_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.revoke_session(*session_id).await)
        }
        UiRequest::ListApiKeys => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.list_api_keys().await)
        }
        UiRequest::CreateApiKey {
            name,
            scopes,
            allow_external,
        } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(
                client
                    .create_api_key(name, scopes.clone(), *allow_external)
                    .await,
            )
        }
        UiRequest::RevokeApiKey { key_id } => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.revoke_api_key(*key_id).await)
        }
        UiRequest::ListSessions => {
            let client = match core.client().await {
                Ok(c) => c,
                Err(e) => return Some(RpcReply::err(e)),
            };
            RpcReply::from_res(client.list_sessions().await)
        }
        _ => return None,
    };
    Some(reply)
}
