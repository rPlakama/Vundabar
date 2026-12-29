//! `vundabar-desktop` — standalone Tauri 2 desktop binary.

use std::collections::HashSet;
use std::process::ExitCode;
use std::sync::Arc;

use tauri::{Manager, WebviewWindowBuilder};
use tokio::sync::RwLock;

use vundabar_desktop::bridge::{AppState, resolve_startup_url};
use vundabar_desktop::config::DesktopConfig;
use vundabar_desktop::paths::DesktopPaths;
use vundabar_desktop::player::DesktopPlayer;
use vundabar_desktop::trace;

const BRIDGE_JS: &str = include_str!("bridge_script.js");

fn main() -> ExitCode {
    trace::mark("main");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("vundabar-desktop {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let paths = match DesktopPaths::resolve() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("vundabar-desktop: failed to resolve XDG paths: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = paths.ensure_dirs() {
        eprintln!("vundabar-desktop: failed to prepare config dirs: {err}");
        return ExitCode::FAILURE;
    }

    let config_path = paths.config_dir.join("config.json");
    let cfg = DesktopConfig::load(&config_path);
    let state = Arc::new(AppState {
        config_path,
        config: RwLock::new(cfg),
        player: DesktopPlayer::new(&paths.config_dir),
        granted_origins: RwLock::new(HashSet::new()),
        last_playback: RwLock::new(None),
    });

    let state_for_setup = Arc::clone(&state);
    let app = tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            vundabar_desktop::bridge::get_config,
            vundabar_desktop::bridge::probe_and_connect,
            vundabar_desktop::bridge::save_mpv_prefs,
            vundabar_desktop::bridge::open_connect_screen,
            vundabar_desktop::bridge::mpv_play,
            vundabar_desktop::bridge::mpv_control,
            vundabar_desktop::bridge::mpv_state,
            vundabar_desktop::bridge::set_fullscreen,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let startup_url =
                tauri::async_runtime::block_on(resolve_startup_url(&handle, &state_for_setup));
            let win_state = Arc::clone(&state_for_setup);
            let win = WebviewWindowBuilder::new(app, "main", startup_url)
                .title("Vundabar")
                .inner_size(1280.0, 820.0)
                .min_inner_size(360.0, 480.0)
                .initialization_script(BRIDGE_JS)
                .on_navigation(move |url| {
                    let scheme = url.scheme();
                    if scheme == "tauri"
                        || scheme == "asset"
                        || scheme == "about"
                        || (url.host_str() == Some("tauri.localhost")
                            && (scheme == "http" || scheme == "https"))
                    {
                        return true;
                    }
                    if scheme != "http" && scheme != "https" {
                        return false;
                    }
                    if let Ok(cfg) = win_state.config.try_read()
                        && !cfg.server_url.is_empty()
                    {
                        return vundabar_desktop::client::is_same_origin(
                            &cfg.server_url,
                            url.as_str(),
                        );
                    }
                    false
                })
                .build()?;
            #[cfg(target_os = "linux")]
            {
                use webkit2gtk::{HardwareAccelerationPolicy, SettingsExt, WebViewExt};
                if let Err(err) = win.with_webview(|wv| {
                    let view = wv.inner();
                    if let Some(settings) = WebViewExt::settings(&view) {
                        settings
                            .set_hardware_acceleration_policy(HardwareAccelerationPolicy::Always);
                        settings.set_enable_smooth_scrolling(true);
                        settings.set_enable_page_cache(true);
                        settings.set_enable_webgl(true);
                        settings.set_enable_developer_extras(cfg!(debug_assertions));
                    }
                }) {
                    eprintln!("vundabar-desktop: failed to tune WebKitGTK settings: {err}");
                }
            }
            let _ = win.set_focus();
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                let state = window.state::<Arc<AppState>>().inner().clone();
                tauri::async_runtime::block_on(state.player.stop());
            }
        })
        .build(tauri::generate_context!());

    let app = match app {
        Ok(a) => a,
        Err(err) => {
            eprintln!("vundabar-desktop: failed to start Tauri app: {err}");
            return ExitCode::FAILURE;
        }
    };

    app.run(|_, _| {});
    ExitCode::SUCCESS
}
