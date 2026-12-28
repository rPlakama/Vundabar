fn main() {
    let attrs =
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&[
            "get_config",
            "probe_and_connect",
            "save_mpv_prefs",
            "open_connect_screen",
            "mpv_play",
            "mpv_control",
            "mpv_state",
            "set_fullscreen",
        ]));
    if let Err(err) = tauri_build::try_build(attrs) {
        eprintln!("tauri_build failed: {err}");
        std::process::exit(1);
    }
}
