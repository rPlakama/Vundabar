# Vundabar Desktop Linux

Clean-room Linux desktop client following the **Musika** headless-core + disposable GPUI window architecture and reusing Vundabar's shared [`vundabar-types`](../server/crates/vundabar-types) DTOs and [`vundabar-theme`](../server/crates/vundabar-theme) Material 3 HCT palette engine.

## Architecture

```text
vundabar-desktop        headless core daemon + launcher:
                        SQLite WAL local store, two-tier offline ledger,
                        Vundabar /api/v1/* HTTP client + 5s silent health probe,
                        private Unix sockets (ipc.sock + daemon.sock)
  └─ vundabar-desktop-ui  disposable GPUI window child (Wayland / X11 / Vulkan):
                          speaks framed daemon.sock v1, paints M3 Watch/Read UI
```

Closing the window stops `vundabar-desktop-ui` while leaving the core daemon alive. Launching `vundabar-desktop` again raises the live window or spawns a fresh UI child against the running core. Press `Ctrl+Q` (or click **Quit** / run `vundabar-desktop --ipc quit`) for a true core shutdown with SQLite `TRUNCATE` checkpointing and socket cleanup.

## Sockets & Security

- Config & sockets default to `$XDG_CONFIG_HOME/vundabar-desktop` (mode `0700`); cache lives in `$XDG_CACHE_HOME/vundabar-desktop` (`0700`).
- `ipc.sock` (`0600`, `SO_PEERCRED` same-UID): line-based control commands (`ping`, `status`, `show`, `refresh`, `space watch`, `space read`, `quit`), capped at 64 KiB.
- `daemon.sock` (`0600`, `SO_PEERCRED` same-UID): 8-byte little-endian header (`u32 len | u8 kind | u8 flags | u16 reserved`) + JSON payload (max 4 MiB), strict protocol version handshake (`Hello` → `Welcome` / `Reject`), and 5 s heartbeat.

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
```
