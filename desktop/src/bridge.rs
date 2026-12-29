//! Tauri IPC commands, dynamic remote capability scoping, and hybrid native `mpv` bridge.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::ipc::CapabilityBuilder;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindow};
use tokio::sync::RwLock;
use url::Url;

use crate::client::{VundabarClient, absolutize_url, normalize_origin};
use crate::config::{AuthMode, DesktopConfig, ServerProfile};
use crate::player::{DesktopPlayer, PlayLaunch};
use crate::prefs::MpvPrefs;
use crate::protocol::{MpvChapter, NowPlayingState};
use crate::secret::SecretString;

const REMOTE_PERMISSIONS: &[&str] = &[
    "allow-get-config",
    "allow-open-connect-screen",
    "allow-save-mpv-prefs",
    "allow-mpv-play",
    "allow-mpv-control",
    "allow-mpv-state",
    "allow-set-fullscreen",
    "core:event:allow-listen",
    "core:event:allow-unlisten",
];

/// Shared application state owned by Tauri.
pub struct AppState {
    pub config_path: PathBuf,
    pub config: RwLock<DesktopConfig>,
    pub player: DesktopPlayer,
    pub granted_origins: RwLock<HashSet<String>>,
    pub last_playback: RwLock<Option<NowPlayingState>>,
}

/// Public config snapshot returned to the connect screen and bridge (never leaks API keys).
#[derive(Debug, Clone, Serialize)]
pub struct ConfigView {
    pub server_url: String,
    pub has_api_key: bool,
    pub mpv_prefs: MpvPrefs,
    pub version: &'static str,
}

/// Result of `probe_and_connect`.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectResult {
    pub ok: bool,
    pub origin: String,
    pub server_version: Option<String>,
    pub message: Option<String>,
}

/// Request payload for `mpv_play`.
#[derive(Debug, Clone, Deserialize)]
pub struct MpvPlayRequest {
    pub item_id: i64,
    #[serde(default)]
    pub start_secs: f64,
    #[serde(default)]
    pub force_transcode: bool,
    #[serde(default)]
    pub audio_stream_index: Option<i32>,
    #[serde(default)]
    pub subtitle_stream_index: Option<i32>,
}

/// Typed command payload for `mpv_control`.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum MpvControlRequest {
    TogglePause,
    SeekRelative { delta_secs: f64 },
    SeekAbsolute { pos_secs: f64 },
    SetAudioTrack { aid: i64 },
    SetSubtitleTrack { sid: i64 },
    SetSubtitleDelay { delay_secs: f64 },
    SetSpeed { speed: f64 },
    SetVolume { volume: f64 },
    ToggleMute,
    JumpChapter { chapter_idx: i64 },
    SwitchFallbackHls,
    PlayNext,
    Stop,
}

/// Grant remote IPC access strictly to the user's configured server origin.
pub async fn grant_remote_origin(
    app: &AppHandle,
    state: &AppState,
    origin: &str,
) -> Result<(), String> {
    let norm = normalize_origin(origin).map_err(|e| e.to_string())?;
    {
        let mut set = state.granted_origins.write().await;
        if !set.insert(norm.clone()) {
            return Ok(());
        }
    }
    let id = format!(
        "remote-{}",
        norm.chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
    );
    let mut cap = CapabilityBuilder::new(id)
        .window("main")
        .local(false)
        .remote(norm.clone())
        .remote(format!("{norm}/*"));
    for perm in REMOTE_PERMISSIONS {
        cap = cap.permission(*perm);
    }
    app.add_capability(cap)
        .map_err(|e| format!("failed to register server capability: {e}"))?;
    Ok(())
}

/// Build an authenticated `VundabarClient` reusing API key config or live WebKitGTK cookies.
fn client_from_webview(
    cfg: &DesktopConfig,
    webview: &WebviewWindow,
) -> Result<VundabarClient, String> {
    let origin = normalize_origin(&cfg.server_url).map_err(|e| e.to_string())?;
    let profile = if cfg
        .api_key
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        cfg.profile_api_key()
    } else if let Ok(parsed) = Url::parse(&origin)
        && let Ok(cookies) = webview.cookies_for_url(parsed)
    {
        let mut cookie_parts = Vec::new();
        let mut csrf = String::new();
        for c in cookies {
            if c.name() == "vundabar_csrf" {
                csrf = c.value().to_owned();
            }
            cookie_parts.push(format!("{}={}", c.name(), c.value()));
        }
        if cookie_parts.is_empty() {
            ServerProfile {
                server_url: origin,
                auth_mode: AuthMode::None,
                credential: SecretString::default(),
            }
        } else {
            ServerProfile {
                server_url: origin,
                auth_mode: AuthMode::Session,
                credential: SecretString::new(format!("{}|{csrf}", cookie_parts.join("; "))),
            }
        }
    } else {
        ServerProfile {
            server_url: origin,
            auth_mode: AuthMode::None,
            credential: SecretString::default(),
        }
    };
    VundabarClient::from_profile(&profile).map_err(|e| e.to_string())
}

/// Launch native `mpv` for `req` using the authenticated client.
fn launch_mpv_item(
    state: Arc<AppState>,
    client: VundabarClient,
    mpv_prefs: MpvPrefs,
    req: MpvPlayRequest,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<NowPlayingState, String>> + Send>> {
    Box::pin(async move {
        let origin = client.origin().to_owned();
        let detail = client
            .watch_item_detail(req.item_id)
            .await
            .map_err(|e| format!("failed to load item detail: {e}"))?;
        let prefs = client.watch_get_playback_prefs().await.ok();
        let info = client
            .watch_playback_info(
                req.item_id,
                req.audio_stream_index,
                req.subtitle_stream_index,
                req.force_transcode,
                prefs.as_ref(),
            )
            .await
            .map_err(|e| format!("failed to negotiate playback: {e}"))?;

        let use_hls =
            req.force_transcode || !matches!(info.tier, vundabar_types::PlaybackTier::DirectPlay);
        let (stream_rel, mode_str, fallback_hls) = if use_hls {
            let hls = info
                .hls_url
                .clone()
                .or(info.direct_url.clone())
                .ok_or_else(|| "server did not return a playable stream URL".to_owned())?;
            (hls, "hls".to_owned(), None)
        } else {
            let direct = info
                .direct_url
                .clone()
                .or(info.hls_url.clone())
                .ok_or_else(|| "server did not return a playable stream URL".to_owned())?;
            let fb = info
                .hls_url
                .as_deref()
                .map(|u| absolutize_url(&origin, u))
                .transpose()
                .map_err(|e| e.to_string())?;
            (direct, "direct".to_owned(), fb)
        };

        let chapters: Vec<MpvChapter> = detail
            .chapters
            .iter()
            .enumerate()
            .map(|(i, ch)| MpvChapter {
                index: i as i64,
                title: ch
                    .title
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Chapter {}", i + 1)),
                start_ms: ch.start_ms,
            })
            .collect();

        let resume_secs = if req.start_secs > 0.0 {
            req.start_secs
        } else {
            detail
                .item
                .progress
                .as_ref()
                .filter(|p| !p.watched && p.position_ms > 5_000)
                .map(|p| (p.position_ms as f64) / 1000.0)
                .unwrap_or(0.0)
        };

        let launch = PlayLaunch {
            item_id: req.item_id,
            title: detail.item.title.clone(),
            stream_url: absolutize_url(&origin, &stream_rel).map_err(|e| e.to_string())?,
            auth_header: client.auth_header_for_mpv(),
            start_secs: resume_secs,
            playback_mode: mode_str,
            fallback_hls_url: fallback_hls,
            chapters,
            skip_segments: detail.segments.clone(),
            next_item_id: detail.next_episode.as_ref().map(|e| e.id),
            next_item_title: detail.next_episode.as_ref().map(|e| e.title.clone()),
            auto_play_next: prefs.as_ref().is_some_and(|p| p.auto_play_next),
            mpv_prefs,
            preferred_audio_lang: prefs.as_ref().and_then(|p| p.audio_language.clone()),
            preferred_sub_lang: prefs.as_ref().and_then(|p| p.subtitle_language.clone()),
            initial_aid: req.audio_stream_index,
            initial_sid: req.subtitle_stream_index,
        };

        let st_update = Arc::clone(&state);
        let on_update = Arc::new(move |np: Option<NowPlayingState>| {
            let st = Arc::clone(&st_update);
            tauri::async_runtime::spawn(async move {
                *st.last_playback.write().await = np;
            });
        });
        let st_next = Arc::clone(&state);
        let client_next = client.clone();
        let mpv_prefs_next = launch.mpv_prefs.clone();
        let on_auto_next = Arc::new(move |next_id: i64| {
            let st_c = Arc::clone(&st_next);
            let cli_c = client_next.clone();
            let mp_c = mpv_prefs_next.clone();
            tauri::async_runtime::spawn(async move {
                let _ = launch_mpv_item(
                    st_c,
                    cli_c,
                    mp_c,
                    MpvPlayRequest {
                        item_id: next_id,
                        start_secs: 0.0,
                        force_transcode: false,
                        audio_stream_index: None,
                        subtitle_stream_index: None,
                    },
                )
                .await;
            });
        });

        let initial = state
            .player
            .play(client, launch, on_update, on_auto_next)
            .await?;
        *state.last_playback.write().await = Some(initial.clone());
        Ok(initial)
    })
}

#[tauri::command]
pub async fn get_config(state: State<'_, Arc<AppState>>) -> Result<ConfigView, String> {
    let cfg = state.config.read().await;
    Ok(ConfigView {
        server_url: cfg.server_url.clone(),
        has_api_key: cfg
            .api_key
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty()),
        mpv_prefs: cfg.mpv_prefs.clone(),
        version: env!("CARGO_PKG_VERSION"),
    })
}

#[tauri::command]
pub async fn probe_and_connect(
    app: AppHandle,
    webview: WebviewWindow,
    state: State<'_, Arc<AppState>>,
    server_url: String,
    api_key: Option<String>,
    external_login: Option<bool>,
) -> Result<ConnectResult, String> {
    let external = external_login.unwrap_or(false);
    let origin = match normalize_origin(&server_url) {
        Ok(o) => o,
        Err(e) => {
            return Ok(ConnectResult {
                ok: false,
                origin: String::new(),
                server_version: None,
                message: Some(e.to_string()),
            });
        }
    };
    let clean_key = api_key
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty());
    if external && clean_key.is_none() {
        return Ok(ConnectResult {
            ok: false,
            origin,
            server_version: None,
            message: Some(
                "Enter a Bearer API key (vnd_…) with external access enabled to use External Vundabar Login."
                    .to_owned(),
            ),
        });
    }
    let temp_cfg = DesktopConfig {
        server_url: origin.clone(),
        api_key: clean_key.clone(),
        mpv_prefs: state.config.read().await.mpv_prefs.clone(),
    };
    let client = match VundabarClient::from_profile(&temp_cfg.profile_api_key()) {
        Ok(c) => c,
        Err(e) => {
            return Ok(ConnectResult {
                ok: false,
                origin,
                server_version: None,
                message: Some(e.to_string()),
            });
        }
    };
    let health = match client.health().await {
        Ok(h) => h,
        Err(e) => {
            return Ok(ConnectResult {
                ok: false,
                origin,
                server_version: None,
                message: Some(format!("Server unreachable: {e}")),
            });
        }
    };

    if external {
        let me = match client.me().await {
            Ok(me) => me,
            Err(crate::client::ApiClientError::Unauthorized(status)) => {
                return Ok(ConnectResult {
                    ok: false,
                    origin,
                    server_version: Some(health.version),
                    message: Some(format!(
                        "API key rejected (HTTP {status}). Verify the key and that external access is enabled."
                    )),
                });
            }
            Err(e) => {
                return Ok(ConnectResult {
                    ok: false,
                    origin,
                    server_version: Some(health.version),
                    message: Some(format!("Could not verify API key: {e}")),
                });
            }
        };
        if !client.has_web_ui().await {
            return Ok(ConnectResult {
                ok: false,
                origin,
                server_version: Some(health.version),
                message: Some(format!(
                    "External bridge verified for {} (API key accepted), but vundabar-external is API-only and does not serve the Web UI at /. Use the main server URL (e.g. over Tailscale) for Vundabar Desktop, or use Vundabar Mobile with this key.",
                    me.account.username
                )),
            });
        }
    } else if !client.has_web_ui().await {
        return Ok(ConnectResult {
            ok: false,
            origin,
            server_version: Some(health.version),
            message: Some(
                "Health check succeeded, but no Web UI was served at /. If this is a vundabar-external bridge, it is API-only — use the main server URL (e.g. over Tailscale) for Vundabar Desktop, or Vundabar Mobile with an API key."
                    .to_owned(),
            ),
        });
    }

    {
        let mut cfg = state.config.write().await;
        cfg.server_url = origin.clone();
        if clean_key.is_some() {
            cfg.api_key = clean_key;
        }
        let _ = cfg.save(&state.config_path);
    }

    grant_remote_origin(&app, &state, &origin).await?;
    let target = Url::parse(&origin).map_err(|e| format!("invalid server url: {e}"))?;
    webview
        .navigate(target)
        .map_err(|e| format!("failed to navigate to server: {e}"))?;

    Ok(ConnectResult {
        ok: true,
        origin,
        server_version: Some(health.version),
        message: None,
    })
}

#[tauri::command]
pub async fn open_connect_screen(webview: WebviewWindow) -> Result<(), String> {
    let url = Url::parse("tauri://localhost/index.html")
        .map_err(|e| format!("invalid local url: {e}"))?;
    webview
        .navigate(url)
        .map_err(|e| format!("failed to open connect screen: {e}"))
}

#[tauri::command]
pub async fn save_mpv_prefs(
    state: State<'_, Arc<AppState>>,
    prefs: MpvPrefs,
) -> Result<MpvPrefs, String> {
    let clamped = prefs.clamped();
    let mut cfg = state.config.write().await;
    cfg.mpv_prefs = clamped.clone();
    cfg.save(&state.config_path)
        .map_err(|e| format!("failed to save preferences: {e}"))?;
    Ok(clamped)
}

#[tauri::command]
pub async fn mpv_play(
    webview: WebviewWindow,
    state: State<'_, Arc<AppState>>,
    req: MpvPlayRequest,
) -> Result<NowPlayingState, String> {
    state.player.set_app_handle(webview.app_handle().clone());
    let cfg = state.config.read().await.clone();
    let client = client_from_webview(&cfg, &webview)?;
    launch_mpv_item(state.inner().clone(), client, cfg.mpv_prefs, req).await
}

#[tauri::command]
pub async fn mpv_control(
    webview: WebviewWindow,
    state: State<'_, Arc<AppState>>,
    req: MpvControlRequest,
) -> Result<Option<NowPlayingState>, String> {
    state.player.set_app_handle(webview.app_handle().clone());
    match req {
        MpvControlRequest::TogglePause => state.player.toggle_pause().await?,
        MpvControlRequest::SeekRelative { delta_secs } => {
            state.player.seek_relative(delta_secs).await?
        }
        MpvControlRequest::SeekAbsolute { pos_secs } => {
            state.player.seek_absolute(pos_secs).await?
        }
        MpvControlRequest::SetAudioTrack { aid } => state.player.set_audio_track(aid).await?,
        MpvControlRequest::SetSubtitleTrack { sid } => state.player.set_subtitle_track(sid).await?,
        MpvControlRequest::SetSubtitleDelay { delay_secs } => {
            state.player.set_subtitle_delay(delay_secs).await?
        }
        MpvControlRequest::SetSpeed { speed } => state.player.set_speed(speed).await?,
        MpvControlRequest::SetVolume { volume } => state.player.set_volume(volume).await?,
        MpvControlRequest::ToggleMute => state.player.toggle_mute().await?,
        MpvControlRequest::JumpChapter { chapter_idx } => {
            state.player.jump_chapter(chapter_idx).await?
        }
        MpvControlRequest::SwitchFallbackHls => {
            if let Some(np) = state.player.now_playing().await
                && let Some(hls_url) = np.fallback_hls_url
            {
                state.player.load_stream(&hls_url).await?;
            }
        }
        MpvControlRequest::PlayNext => {
            if let Some(np) = state.player.now_playing().await
                && let Some(next_id) = np.next_item_id
            {
                let cfg = state.config.read().await.clone();
                let client = client_from_webview(&cfg, &webview)?;
                let started = launch_mpv_item(
                    state.inner().clone(),
                    client,
                    cfg.mpv_prefs,
                    MpvPlayRequest {
                        item_id: next_id,
                        start_secs: 0.0,
                        force_transcode: false,
                        audio_stream_index: None,
                        subtitle_stream_index: None,
                    },
                )
                .await?;
                return Ok(Some(started));
            }
        }
        MpvControlRequest::Stop => {
            state.player.stop().await;
            *state.last_playback.write().await = None;
            state.player.emit_state(None);
            return Ok(None);
        }
    }
    Ok(state.last_playback.read().await.clone())
}

#[tauri::command]
pub async fn mpv_state(state: State<'_, Arc<AppState>>) -> Result<Option<NowPlayingState>, String> {
    Ok(state.last_playback.read().await.clone())
}

#[tauri::command]
pub async fn set_fullscreen(webview: WebviewWindow, enabled: Option<bool>) -> Result<bool, String> {
    let next = match enabled {
        Some(v) => v,
        None => !webview
            .is_fullscreen()
            .map_err(|e| format!("query fullscreen: {e}"))?,
    };
    webview
        .set_fullscreen(next)
        .map_err(|e| format!("set fullscreen: {e}"))?;
    Ok(next)
}

/// Choose the initial WebView URL after probing the configured server (if any).
pub async fn resolve_startup_url(app: &AppHandle, state: &Arc<AppState>) -> WebviewUrl {
    state.player.set_app_handle(app.clone());
    let cfg = state.config.read().await.clone();
    if cfg.server_url.is_empty() {
        return WebviewUrl::App("index.html".into());
    }
    let Ok(origin) = normalize_origin(&cfg.server_url) else {
        return WebviewUrl::App("index.html".into());
    };
    let Ok(client) = VundabarClient::from_profile(&cfg.profile_api_key()) else {
        return WebviewUrl::App("index.html".into());
    };
    if client.health().await.is_ok()
        && client.has_web_ui().await
        && grant_remote_origin(app, state, &origin).await.is_ok()
        && let Ok(parsed) = Url::parse(&origin)
    {
        return WebviewUrl::External(parsed);
    }
    WebviewUrl::App("index.html".into())
}
