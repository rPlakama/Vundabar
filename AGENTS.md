# AGENTS.md — Vundabar Engineering Contract

This file is the authoritative engineering contract for every agent and contributor working in the Vundabar monorepo. Read it before modifying any file. `TASKS.md` is the implementation plan; `docs/web-shell.md` is the Web Shell design spec.

Vundabar is a self-hosted, multi-user media library unifying **Watch** (Films, Series, Anime) and **Read** (Manga, Novels, Books, AO3 & Translations), with a separated Jellyfin-style Admin Dashboard.

---

## 1. Non-Negotiable Invariants

### 1.1 Clean-Room Implementation
- Local reference clones (`Luthesca/`, `ivikwe/`, `Musika/`, `jellyfin/`) are **behavioural specifications and edge-case references only**. Never copy source code, SQL, CSS, or JS from them into Vundabar.
- Reference libraries are strictly read-only. `/home/rplakama/Projects/moontier` is a **read-only** test library: never modify, write, rename, or delete anything inside it.

### 1.2 Linux-Only & Nix-First
- Target `x86_64-linux` only. `vundabar-server` must hard-fail to compile on non-Linux targets.
- All dev tools, builds, quality gates and packaging run reproducibly via `flake.nix`:
  - Dev shell: `nix develop`
  - Server package: `nix build .#server`
  - WASM assets: `nix build .#wasm-assets`
  - Local test server: `nix run .#localLibTest`
  - Full gate: `nix develop -c bash scripts/check-all.sh`
- Never depend on globally installed tools or unpinned downloads in build scripts.

### 1.3 Performance Budgets & Safety
- Never block the Tokio async runtime or the Android main thread with synchronous disk I/O, heavy parsing, or CPU work; use `spawn_blocking` / bounded worker pools.
- Zero N+1 SQLite queries; use batched queries, keyset pagination, and prepared/indexed lookups across unified `library.db` + `media.db` (SQLite WAL, 20s batched `fsync_batcher`, clean `SIGTERM`/`SIGINT` `TRUNCATE` checkpoint).
- `vundabar-wasm` gzipped bundle strictly **`< 350 KiB`** (`scripts/check-wasm-size.sh`).
- Web fixed-page reader `OffscreenCanvas` LRU bitmap ring strictly **`< 150 MiB`**.
- Media library roots are **strictly read-only**: scanners, probes, artwork/subtitle extractors and transcode caches must never write, rename or delete files inside configured library paths.

### 1.4 Code Hygiene & Modularity
- Every hand-maintained source file strictly **`< 800 LOC`** (`scripts/check-modularity.sh`); SQL migrations have a reviewed 2000-LOC data cap.
- Workspace Clippy lints (`server/Cargo.toml`, inherited from Luthesca): `unwrap_used = "deny"`, `todo = "deny"`, `unimplemented = "deny"`, `dbg_macro = "deny"`, `unused_result_ok = "deny"`, `allow_attributes_without_reason = "deny"`, `undocumented_unsafe_blocks = "deny"`, `multiple_unsafe_ops_per_block = "deny"`, `match_wildcard_for_single_variants = "deny"`. Prefer `#[expect(..., reason = "...")]`.
- Zero `.unwrap()`/`.expect()`/`panic!` in non-test Rust source; return `Result` with typed errors.
- Zero secret leaks in logs, errors or diagnostics (passwords, cookies, CSRF tokens, API keys, encrypted AO3 sessions). `SecretString` must redact as `[redacted]` and must not derive `Debug`.
- Local native CPU flags live in `.cargo/config.toml` (`target-cpu=native`, AVX2/AVX-512F) exactly like the iviKwe reference; `server/nix/source.nix` excludes `.cargo/` so packaged binaries stay portable.

### 1.5 Material Design 3 & WCAG 2.2 AA
- Semantic M3 color roles (`--md-sys-color-*`), cover-derived dynamic HCT palettes (`vundabar-theme`) scoped to item/detail/reader boundaries, tonal surface hierarchy over decorative shadows, zero glassmorphism/blur/glow on standard surfaces.
- Semantic HTML first (`<button>`, `<a>`, `<dialog>`, `<nav>`, `<main>`), visible `:focus-visible`, `<dialog>` focus trap/restore, global `/` search shortcut (never hijacking editable inputs), 200% text zoom, 320px reflow, `prefers-reduced-motion`.
- Strict CSP: `default-src 'self'; frame-ancestors 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'`. No inline scripts, no inline `style=""` attributes, no external fetches, no `@import` waterfalls.

### 1.6 Reuse (`/inherit`)
Search Vundabar's own codebase before writing. Define shared primitives once and call/generalize them:
- `vundabar-types` wire DTOs and error envelope.
- `vundabar-metadata::http_safe` SSRF-safe HTTP client (used by metadata, AO3 and any external fetch; never ad-hoc `reqwest::Client` for untrusted URLs).
- `vundabar-server` WAL/`fsync_batcher`, security headers, auth/RBAC/ACL helpers, scanner discovery/stat-gate/read-only guard.
- `web/js/core/components.js` M3 primitives, `views_shared.css` shelves/cards, `reader_edge_pull.js` for all readers.
- `vundabar-theme` HCT palette engine on server and WASM.

---

## 2. Repository Map

| Path | Responsibility |
| :--- | :--- |
| `server/crates/vundabar-types` | Shared wire DTOs (Linux + `wasm32`) |
| `server/crates/vundabar-theme` | Pure-Rust M3 HCT palette extraction/schemes (WASM-safe) |
| `server/crates/vundabar-wasm` | `wasm-bindgen` client core (grid, theme, reader geometry) |
| `server/crates/vundabar-probe` | MKV/MP4 container, stream, chapter & attachment probe + naming |
| `server/crates/vundabar-metadata` | NFO/artwork/metadata providers, matcher, SSRF-safe HTTP |
| `server/crates/vundabar-ao3` | Passive rate-governed AO3 client/parser, encrypted sessions, translation |
| `server/crates/vundabar-server` | Axum HTTP/SSE server, auth, scanners, playback/reader pipelines, embeds `/web` |
| `server/migrations_library`, `server/migrations_media` | SQLite schemas |
| `web/` | Zero-bundler M3 Web Shell (ES modules + WASM) |
| `mobile/` | Native Android Compose/M3 client (1:1 parity) |
| `desktop/` | *Dropped — WebUI is good enough.* |
| `scripts/` | Quality gates, WASM build, fixture generation, visual audit |
| `tests/` | Integration tests, security suite, fixtures |
| `docs/` | Architecture, operator, API and benchmark docs |
| `release/` | Committed release artifacts + `README.md` (signed Android APK + SHA-256; server is Nix-only). Local signing material lives in gitignored `.nix-state/release/` (§4). |

---

## 3. Verification Commands

```sh
# Full quality gate (fmt, clippy, tests, modularity, WASM size, visual/WCAG audit)
nix develop -c bash scripts/check-all.sh

# Fast gates (skip the browser audit)
nix develop -c bash scripts/check-all.sh --no-visual

# Individual gates
nix develop -c cargo fmt --manifest-path server/Cargo.toml --all --check
nix develop -c cargo clippy --manifest-path server/Cargo.toml --all-targets -- -D warnings
nix develop -c cargo test --manifest-path server/Cargo.toml --workspace
nix develop -c bash scripts/check-modularity.sh
nix develop -c bash scripts/build-wasm.sh
nix develop -c bash scripts/check-wasm-size.sh
nix develop -c node scripts/visual-audit.mjs

# Local test server against the read-only moontier library + read fixtures
NIX_CONFIG='eval-cache = false' nix run .#localLibTest

# Reproducible packages
nix build .#server
nix build .#mobile-release   # unsigned R8 release APK; signing/publish: §4
nix build .#wasm-assets
nix flake check
```

Notes for this workstation:
- `nix` needs a writable cache directory; `scripts/check-all.sh` and the dev shell default `XDG_CACHE_HOME=$repo/.nix-cache`, `XDG_STATE_HOME=$repo/.nix-state`, `CARGO_HOME=$repo/.nix-state/cargo`. When invoking `nix` directly from a sandboxed shell, prefix `XDG_CACHE_HOME="$PWD/.nix-cache"`.
- Local dev state lives under `/tmp/vundabar-local` (`env.yaml` mode `0600`, `data/`, `cache/`, `transcode/`); never commit generated state.
- `niri` is available for interactive desktop checks: `niri msg --json windows` lists windows (JSON), `niri msg action screenshot-screen` / `screenshot-window` captures PNGs; the headless visual audit uses Chromium over CDP instead.

---

## 4. Release Pipeline (Android + Server)

The generic workflow in `.agents/skills/release/SKILL.md` defines the gates; this section is the
repo-specific contract and the post-0.0.4 hardening rules. Never tag or push a failing build.

1. **Version** — `git describe --tags --abbrev=0`; increment the patch (`v0.0.3` → `0.0.4`).
   Roll `*.*.9` over to the next minor and `.0` (e.g. `0.8.9` → `0.9.0`). An explicit version
   from the request wins.
2. **Bump every manifest in one `chore(release): bump version to <ver>` commit** (clean tree,
   before the build gate):
   - `server/Cargo.toml` `[workspace.package].version` + every `vundabar-*` entry in
     `server/Cargo.lock`.
   - `mobile/rust-core/Cargo.toml` + `mobile/rust-core/Cargo.lock`.
   - `mobile/app/build.gradle.kts`: `versionCode` +1 (monotonic), `versionName = "<ver>"`.
   - `mobile/package.nix`: automatically reads `mobileVersion` from `mobile/rust-core/Cargo.toml`.
   - `grep -rn "<old-version>"` may only hit generated/ignored paths
     (`server/crates/vundabar-wasm/pkg/`, `.nix-state/`, `release/`).
3. **Build gate** (clean tree at the bump commit; both must exit 0 — otherwise stop, no tag/push):
   - `nix build .#server` → `/nix/store/<hash>-vundabar-server-<ver>`. Smoke-test with a temp
     `VUNDABAR_CONFIG` YAML plus temp `data`/`cache`/`transcode` dirs: `/api/v1/health` reports
     `version` `<ver>` and the expected `git_rev`; a current web asset is served (e.g.
     `/css/reader_manga.css`); `SIGTERM` shuts down cleanly. Never start the server without a
     config from the repo root — it boots on defaults and rewrites tracked
     `vundabar-data/*.db` (restore with `git checkout -- vundabar-data/` if it happens).
   - `nix build .#mobile-release` → unsigned R8/lintVital universal release APK.
4. **Sign the Android APK — always** (an unsigned APK fails `adb install` with
   `INSTALL_PARSE_FAILED_NO_CERTIFICATES`; never publish unsigned):
   - Signing material is local-only: `.nix-state/release/vundabar-release.jks` (PKCS12, alias
     `vundabar`) and `.nix-state/release/release.env` (`0600`, exporting
     `VUNDABAR_RELEASE_STORE_FILE`, `VUNDABAR_RELEASE_STORE_PASSWORD`,
     `VUNDABAR_RELEASE_KEY_ALIAS`, `VUNDABAR_RELEASE_KEY_PASSWORD`). Both are gitignored and
     must never be committed, copied into `/nix/store`, or echoed into logs/commits.
   - If absent, generate once with `keytool` (RSA-4096, 10000 days, `CN=Vundabar, OU=Mobile,
     O=Vundabar`), write `release.env` `0600`, and back up `.nix-state/release/` — losing it
     makes in-place upgrades impossible.
   - `source .nix-state/release/release.env && nix run .#publish-mobile-release` → signed
     `releases/vundabar-mobile-v<ver>-universal-release.apk` (+ `.idsig`, `.sha256`).
   - Verify: `apksigner verify --verbose --print-certs` (`Verifies`, v2+v3; `v1: false` is
     expected on minSdk 26), `aapt2 dump badging` (`dev.vundabar.mobile`, versionCode/Name,
     `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`).
   - With adb: `adb install -r`, `am start -W`, confirm no `FATAL EXCEPTION` in logcat, capture a
     screenshot. Release (`dev.vundabar.mobile`) and debug (`dev.vundabar.mobile.debug`) are
     distinct package ids — no in-place upgrade between them.
   - "Universal" means the app ships its native libraries (`libvundabar_mobile_core.so` plus
     the AndroidX helper libs) for all four ABIs. `libvundabar_mobile_core.so` is the in-house
     Rust/NDK player core (Media3 remains the Jetpack Player/Session/PlayerView layer, while
     the Rust engine performs demux/decode/AAudio output/queueing); every ABI is built by
     `nix build .#mobile-rust-core` and packaged through `VUNDABAR_JNI_LIBS`.
5. **Document**:
   - Do **not** commit APKs into `.git` (historical APKs live on GitHub Releases since `v0.2.1`).
   - Record in `release/README.md`: artifact size/SHA-256, signer cert SHA-256, keystore path +
     backup warning, install/launch evidence and device/ABI, plus the server store path and
     smoke-test output. Update `mobile/README.md` status/risks if needed.
   - Point the tracked `result` symlink at the final `nix build .#mobile-release` store output.
   - Commit `Release <ver>` (or `fix(release): ...` for a follow-up artifact fix).
6. **Tag, push + GitHub Release publish**:
   - Annotated tag `v<ver>` on the final release commit; message = short lowercase technical
     phrase from `git log <last-tag>..HEAD` (e.g. `@Library/@AO3 search scoping, Actions split,
     floating reader HUDs, full-page EPUB illustrations, and the Linux desktop client`).
   - Push `master` **and** the tag to both remotes: `git push origin master v<ver>` and
     `git push github master v<ver>`; confirm with `git ls-remote`.
   - Publish the signed APK + `.sha256` (verified with `sha256sum -c`) to GitHub Releases with
     `gh release create v<ver> releases/vundabar-mobile-v<ver>-universal-release.apk releases/vundabar-mobile-v<ver>-universal-release.apk.sha256 --repo rPlakama/Vundabar --title "v<ver>" --notes "<title>"`
     (use `nix shell nixpkgs#gh` if `gh` is not in `PATH`), then delete the scratch `releases/` dir.
   - Broken released artifact: fix on `master` with a follow-up commit, move the tag
     (`git tag -f -a v<ver> ...`), `git push --force <remote> v<ver>` on both remotes, replace
     the GitHub Release assets (`gh release upload v<ver> ... --clobber`), and report the move.
     Never force-push `master`.
7. **Server artifacts are Nix-first**: no standalone server binary/tarball is committed — the
   Nix output is store-bound (glibc/OpenSSL RPATH; ffmpeg, mupdf, djvulibre and unrar added to
   `PATH`; closure ≈ 409 MiB). Delivery is the `v<ver>` tag + `nix build .#server`. If a portable
   archive is ever requested, bundle the Nix closure (never a bare copied wrapper/binary) and
   document the requirement.
