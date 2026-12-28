//! Shared async RPC data loaders & confirm-action execution for [`ShellView`].

use gpui::Context;
use vundabar_types::{ApiKeyDto, ApiKeyScope, CreatedApiKeyResponse, SearchResponse, SessionDto};

use crate::prefs::DesktopPrefs;
use crate::protocol::UiRequest;
use crate::ui::shell::ShellView;
use crate::ui::state::ConfirmAction;

impl ShellView {
    pub(crate) fn persist_prefs(&self) {
        let novel_json =
            serde_json::to_string(&self.nav.data.novel_prefs).unwrap_or_else(|_| "{}".to_owned());
        let manga_json =
            serde_json::to_string(&self.nav.data.manga_prefs).unwrap_or_else(|_| "{}".to_owned());
        let prefs = DesktopPrefs {
            theme_mode: self.nav.theme_mode,
            locale: self.nav.locale.code().to_owned(),
            novel_prefs_json: novel_json,
            manga_prefs_json: manga_json,
            mpv_prefs: self.nav.data.mpv_prefs.clone(),
            cache_limit_bytes: self.bridge.state().snapshot.prefs.cache_limit_bytes,
            last_route_json: None,
            window_state_json: None,
        };
        self.bridge.send(UiRequest::SavePrefs { prefs });
    }

    pub(crate) fn load_search_scoped(
        &mut self,
        space: String,
        query: String,
        cx: &mut Context<Self>,
    ) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        self.nav.data.search_scope = space.clone();
        let bridge = self.bridge.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<SearchResponse>(UiRequest::SearchScoped {
                    space,
                    query,
                    limit: 48,
                })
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

    pub(crate) fn create_api_key_rpc(
        &mut self,
        name: String,
        scopes: Vec<ApiKeyScope>,
        allow_external: bool,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<CreatedApiKeyResponse>(UiRequest::CreateApiKey {
                    name,
                    scopes,
                    allow_external,
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                match res {
                    Ok(created) => {
                        v.nav.data.created_api_key_token = Some(created.token);
                        v.bridge.set_toast("API key created — copy it now");
                        v.load_account_data(cx);
                    }
                    Err(e) => v.bridge.set_toast(format!("API key failed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn run_identify_search(
        &mut self,
        space: vundabar_types::MediaSpace,
        is_series: bool,
        target_id: i64,
        cx: &mut Context<Self>,
    ) {
        let query = self.form_a.value.trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.nav.data.identify_loading = true;
        self.nav.data.identify_error = None;
        let bridge = self.bridge.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            if space == vundabar_types::MediaSpace::Watch {
                let req = if is_series {
                    UiRequest::WatchSeriesIdentify {
                        series_id: target_id,
                        query,
                    }
                } else {
                    UiRequest::WatchItemIdentify {
                        item_id: target_id,
                        query,
                    }
                };
                let res = bridge
                    .call::<vundabar_types::WatchIdentifySearchResponse>(req)
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.identify_loading = false;
                    match res {
                        Ok(r) => v.nav.data.identify_watch_results = r.candidates,
                        Err(e) => v.nav.data.identify_error = Some(e),
                    }
                    cx.notify();
                });
            } else {
                let req = if is_series {
                    UiRequest::ReadSeriesIdentify {
                        series_id: target_id,
                        query,
                    }
                } else {
                    UiRequest::ReadWorkIdentify {
                        work_id: target_id,
                        query,
                    }
                };
                let res = bridge
                    .call::<vundabar_types::IdentifySearchResponse>(req)
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.identify_loading = false;
                    match res {
                        Ok(r) => v.nav.data.identify_read_results = r.candidates,
                        Err(e) => v.nav.data.identify_error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn execute_confirm_action(&mut self, action: ConfirmAction, cx: &mut Context<Self>) {
        match action {
            ConfirmAction::DeleteCollection {
                collection_id,
                is_read,
            } => {
                self.bridge
                    .send(UiRequest::DeleteCollection { collection_id });
                self.bridge.set_toast("Collection deleted");
                let target = if is_read {
                    crate::ui::route::Route::ReadCollections
                } else {
                    crate::ui::route::Route::WatchCollections
                };
                self.navigate(target, cx);
            }
            ConfirmAction::RevokeApiKey { key_id } => {
                self.bridge.send(UiRequest::RevokeApiKey { key_id });
                self.bridge.set_toast("API key revoked");
                self.load_account_data(cx);
            }
            ConfirmAction::RevokeSession { session_id } => {
                self.bridge.send(UiRequest::RevokeSession { session_id });
                self.bridge.set_toast("Session revoked");
                self.load_account_data(cx);
            }
            ConfirmAction::SignOutAll => {
                self.bridge.send(UiRequest::SignOutAll);
                self.bridge.set_toast("Signed out all sessions");
                self.navigate(crate::ui::route::Route::Auth, cx);
            }
            ConfirmAction::DeleteAdminLibrary { library_id } => {
                self.bridge
                    .send(UiRequest::DeleteAdminLibrary { library_id });
                self.bridge.set_toast("Library deleted");
                self.load_route_data(cx);
            }
            ConfirmAction::DeleteAdminUser { user_id } => {
                self.bridge.send(UiRequest::DeleteAdminUser { user_id });
                self.bridge.set_toast("User deleted");
                self.load_route_data(cx);
            }
            ConfirmAction::RevokeAdminSession { session_id } => {
                self.bridge
                    .send(UiRequest::RevokeAdminSession { session_id });
                self.bridge.set_toast("Session revoked");
                self.load_route_data(cx);
            }
            ConfirmAction::RevokeAdminApiKey { key_id } => {
                self.bridge.send(UiRequest::RevokeAdminApiKey { key_id });
                self.bridge.set_toast("API key revoked");
                self.load_route_data(cx);
            }
            ConfirmAction::RevokeAllExternalKeys => {
                self.bridge.send(UiRequest::RevokeAllExternalApiKeys);
                self.bridge.set_toast("All external API keys revoked");
                self.load_route_data(cx);
            }
            ConfirmAction::PurgeCache => {
                self.bridge.send(UiRequest::PurgeCache);
                self.bridge.set_toast("Purgeable cache cleared");
            }
            ConfirmAction::ResetReadProgress { work_id } => {
                self.bridge.send(UiRequest::ResetReadProgress { work_id });
                self.bridge.set_toast("Reading progress cleared");
                self.load_route_data(cx);
            }
            ConfirmAction::PruneActivity { keep_days } => {
                self.bridge
                    .send(UiRequest::PruneAdminActivity { keep_days });
                self.bridge.set_toast("Old activity logs pruned");
                self.load_route_data(cx);
            }
            ConfirmAction::DisconnectAo3 => {
                self.bridge.send(UiRequest::Ao3DeleteSession);
                self.nav.data.ao3_session = None;
                self.bridge.set_toast("AO3 session disconnected");
            }
        }
    }
}
