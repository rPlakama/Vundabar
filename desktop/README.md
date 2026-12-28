# Vundabar Desktop (Linux — Tauri 2 + Native `mpv`)

Standalone single-binary Linux desktop client built with **Tauri 2** (WebKitGTK 4.1). Loads the configured Vundabar server's live Web UI directly for zero-drift 1:1 parity (all M3 tokens, dynamic palettes, animations, readers, AO3, translations, and Admin dashboard) while injecting a hybrid native **`mpv` JSON IPC** bridge for HDR10 / Dolby Vision / TrueHD / DTS-HD playback.

## Architecture

- **`desktop/src/main.rs` + `bridge.rs`**: Single Tauri 2 binary (`vundabar-desktop`). Probes `/api/v1/health` on startup, shows the local connect screen (`desktop/ui/`) when unconfigured or offline, and dynamically scopes Tauri remote IPC capabilities (`CapabilityBuilder`) strictly to the user's configured server origin.
- **`desktop/src/bridge_script.js`**: Privileged Tauri initialization script injected on the configured server origin. Adds **Play in mpv** / **Open in mpv** triggers on Watch item and player routes, an animated Now Playing mini-dock, and a full `mpv` controls modal (`p`/`P`). Reuses live WebKitGTK session cookies (`cookies_for_url`) or an optional saved API key (`VUNDABAR_API_KEY`).
- **`desktop/src/player.rs` + `client.rs` + `client_watch.rs` + `config.rs` + `prefs.rs` + `secret.rs`**: Reused native `mpv` JSON IPC engine, progress syncing, redacted `SecretString`, and user-private `0600` JSON config (`$XDG_CONFIG_HOME/vundabar-desktop/config.json`).

## Shortcuts

- **`P` / `p`** (outside editable inputs): Toggle the native `mpv` controls modal (or toast if idle)
- **`Space` / `←` / `→` / `M`** (when `mpv` modal is open): Pause, seek ±10s (`Shift` ±30s), mute
- **`Ctrl+Shift+S`**: Open the Server Connect screen
- **`F11`**: Toggle fullscreen
- **`Alt+Left` / `Alt+Right`**: History back / forward
- **`Ctrl+R`**: Reload current view

## Build & Verify

```sh
nix build .#desktop
nix run .#desktop
nix develop -c cargo test --manifest-path desktop/Cargo.toml
nix develop -c cargo clippy --manifest-path desktop/Cargo.toml --all-targets -- -D warnings
```

## Environment Overrides

- `VUNDABAR_SERVER_URL`: Override configured server origin on launch.
- `VUNDABAR_API_KEY`: Optional Bearer API key for `mpv` auth (otherwise reuses the Web UI session cookie).
- `VUNDABAR_DESKTOP_CONFIG_DIR` / `VUNDABAR_DESKTOP_CACHE_DIR`: Isolated XDG dirs.
