# Vundabar Server Workspace

Linux-only Rust workspace powering Vundabar's headless core, HTTP/JSON + SSE API (`/api/v1/*`), SQLite WAL storage (`library.db`, `media.db`), and WASM-safe shared crates.

## Crates

| Crate | Target | Responsibility |
| :--- | :--- | :--- |
| `vundabar-types` | Linux + `wasm32` | Shared wire DTOs for Watch, Read, Admin, Search, and SSE events |
| `vundabar-theme` | Linux + `wasm32` | Material 3 HCT dynamic palette engine derived from cover/poster artwork |
| `vundabar-wasm` | `wasm32` | `wasm-bindgen` client core (virtual grid, theme helpers, reader geometry; `< 350 KiB` gzipped) |
| `vundabar-probe` | Linux | Media container, stream, chapter, and attachment probe (`iviKwe` lineage) |
| `vundabar-metadata` | Linux | Local NFO/embedded metadata + external providers + SSRF-safe artwork fetch |
| `vundabar-ao3` | Linux | Passive rate-governed AO3 client & NMT/LLM translation (`Luthesca` lineage) |
| `vundabar-server` | Linux | Axum HTTP/SSE server, RBAC/ACL auth, scanners, playback/reader pipelines, embeds `/web` |

## Directories

- `migrations_library/` — SQLite migrations for `library.db` (accounts, ACLs, libraries, items/works, progress, collections, tasks)
- `migrations_media/` — SQLite migrations for `media.db` (artwork/covers, HCT palettes, archive entries, chapter cache)
- `nix/` — NixOS systemd module, settings schema, and reproducible source allowlists
