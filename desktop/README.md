# Vundabar Desktop Linux

Clean-room Linux desktop client following the **Musika** headless-core + disposable GPUI window architecture and reusing Vundabar's shared [`vundabar-types`](../server/crates/vundabar-types) DTOs and [`vundabar-theme`](../server/crates/vundabar-theme) Material 3 HCT palette engine.

## Architecture

```text
vundabar-desktop        headless core daemon + launcher:
                        SQLite WAL local store (desktop_prefs + bounded LRU cover cache),
                        Vundabar /api/v1/* HTTP client + 5s silent health probe,
                        live /api/v1/events SSE stream (scans, jobs, capability gates),
                        separate mpv JSON IPC player (mpv.sock),
                        private Unix sockets (ipc.sock + daemon.sock)
  └─ vundabar-desktop-ui  disposable GPUI window child (Wayland / X11 / Vulkan):
                          speaks framed daemon.sock v2, paints full M3 Watch/Read/Admin UI
```

Closing the window stops `vundabar-desktop-ui` while leaving the core daemon alive. Launching `vundabar-desktop` again raises the live window or spawns a fresh UI child against the running core. Press `Ctrl+Q` (or click **Quit** / run `vundabar-desktop --ipc quit`) for a true core shutdown with SQLite `TRUNCATE` checkpointing and socket cleanup.

## Highlights

- **Full Watch / Read / Admin Parity**: Watch catalog, movie/series/episode detail, skip segments, metadata Identify, Playback prefs; Read catalog, series/work detail, collections, reading lists, bookmarks & annotations; AO3 search/tags/works/session handoff/cookie import/login; Translation jobs & glossary; 6-tab Jellyfin-style Admin Dashboard with backups & dry-run restore.
- **`mpv` Playback Modal**: Launches hardware-accelerated native `mpv` controlled via JSON IPC (`mpv.sock`), paired with an in-app playback modal and compact Now Playing mini-dock (`p`). Supports audio/subtitle tracks, subtitle delay, speed, volume, mute, chapters, skip segments, HLS fallback, and auto-play next.
- **Android-Parity Readers**: Reflowable Novel reader (`novel_blocks`, `novel_paginator`, `novel_prefs`, 6 presets, 6 fonts, 3 margins, 2-column spread, continuous scroll, TOC/Bookmarks/Notes drawer, find-in-chapter, translation toggle) and Fixed-page Manga/CBZ/PDF reader (`manga_layout`, spreads, solo cover, landscape isolation, RTL auto-detect, tap zones, zoom, windowed Webtoon, LTR transport bar invariant).
- **Streaming-First Storage**: No offline work sync queue or permanent chapter downloads. Only user preferences (`desktop_prefs`) and a bounded LRU artwork/page `CoverCache` (configurable limit + **Purge Cache**) are stored locally.
- **Theme & i18n**: Material 3 HCT dynamic cover palettes, `Auto` polarity via `gsettings` (`org.gnome.desktop.interface color-scheme`), Dark/AMOLED/Light overrides, and English + Brazilian Portuguese (`en` / `pt-BR`) UI strings.

## Keyboard Shortcuts

- `1` / `2`: Switch to Watch / Read space
- `/`: Focus universal search (never hijacks text inputs)
- `Alt+Left`: Navigate back
- `Ctrl+R` / `r`: Refresh current view & server home
- `p`: Open / toggle `mpv` Playback Modal
- `?`: Open keyboard shortcuts overlay
- `Esc`: Close modal or exit immersive reader
- `Ctrl+Q`: Quit core daemon

## Sockets & Security

- Config & sockets default to `$XDG_CONFIG_HOME/vundabar-desktop` (mode `0700`); cache lives in `$XDG_CACHE_HOME/vundabar-desktop` (`0700`).
- `ipc.sock` (`0600`, `SO_PEERCRED` same-UID): line-based control commands (`ping`, `status`, `show`, `refresh`, `space watch`, `space read`, `quit`), capped at 64 KiB.
- `daemon.sock` (`0600`, `SO_PEERCRED` same-UID): 8-byte little-endian header (`u32 len | u8 kind | u8 flags | u16 reserved`) + JSON payload (max 4 MiB), strict protocol version handshake (`Hello` → `Welcome` / `Reject`, `PROTO_VERSION = 2`), and 5 s heartbeat.

## Build & Run (Nix)

```sh
# Build the desktop package (both binaries + validated .desktop entry + hicolor icons)
nix build .#desktop

# Launch (starts/connects to the core daemon and opens the GPUI window)
VUNDABAR_SERVER_URL=http://127.0.0.1:8097 VUNDABAR_API_KEY=<key> nix run .#desktop

# Inspect live core status via ipc.sock
nix run .#desktop -- --ipc status

# Measure startup phases
VUNDABAR_STARTUP_TRACE=1 nix run .#desktop -- --daemon --headless
```

## Testing

```sh
nix develop -c cargo test --manifest-path desktop/Cargo.toml
nix develop -c cargo clippy --manifest-path desktop/Cargo.toml --all-targets -- -D warnings
nix develop -c cargo check --manifest-path desktop/Cargo.toml --bin vundabar-desktop --no-default-features
nix develop -c bash scripts/check-modularity.sh
```
