# Vundabar Operator Guide

Everything needed to run Vundabar on a NixOS host or a local Linux workstation:
the hardened NixOS module, configuration reference, first-run flow, the
read-only media-root model, user/RBAC administration, backup/restore, scheduled
tasks, AO3 and translation providers, security posture, upgrades, quality gates
and troubleshooting.

Related documents: [API reference](api.md) · [Benchmarks](benchmarks.md) ·
[Web Shell design](web-shell.md) · [server README](../server/README.md).

---

## 1. Overview & Architecture

Vundabar is a single self-hosted binary, `vundabar-server`, serving one Linux
host with two strictly isolated media spaces:

| Space | Content | Read surface |
| :--- | :--- | :--- |
| **Watch** | Films, Series, Anime | `/watch/*` — catalog, home, playback (`/watch/play/:id`), trickplay previews |
| **Read** | Manga, Novels, Books, AO3 & Translations | `/read/*` — catalog, fixed-page and reflowable readers (`/read/open/:id`), AO3 hub, translations |

One binary embeds the Web Shell (`/web`, `/wasm/`), the `/api/v1/*` JSON/SSE
API, the SQLite schemas/migrations, and the scanners. Runtime helpers
(`ffmpeg`, `fd`, `mutool`, `ddjvu`, `unrar`) are located on `PATH`; the Nix
package wraps them from `runtimeDeps` (`flake.nix`).

Storage is two SQLite databases in WAL mode under `storage.data_dir`:

| File | Contents |
| :--- | :--- |
| `library.db` | Accounts, sessions, API keys, libraries + ACLs, settings, Watch/Read catalog + progress, bookmarks/annotations, collections, scheduled tasks/runs, activity log, AO3 sessions, translation jobs/cache/audit, metadata review queue |
| `media.db` | Caches and media metadata: artwork cache, HCT palettes, archive entries, EPUB resources, page cache, chapter HTML cache, subtitle cache, trickplay cache, translation cache |

Writes are batched: the `fsync_batcher` (`storage.fsync_interval_secs`, default
20 s) commits/fsyncs WAL write windows instead of fsyncing every row, and a
clean `SIGTERM`/`SIGINT` performs a `TRUNCATE` WAL checkpoint so the databases
shut down small and consistent.

Server-sent events on `GET /api/v1/events` carry scan progress, background job
progress, catalog invalidation and heartbeats to the Web Shell and Admin
dashboard. Every admin action and security-relevant event is recorded in the
activity log without secrets.

**Media library roots are strictly read-only.** Scanners, probes, artwork
extractors, page renderers and transcoders never write, rename or delete files
inside a configured root; all generated data lives under `data_dir`,
`cache_dir` and `transcode_dir` (see §6).

---

## 2. Requirements

- **Platform:** `x86_64-linux` only. The `vundabar-server` crate intentionally
  fails to compile on other targets.
- **Nix** (flakes enabled) for reproducible builds, the dev shell and the NixOS
  module. `flake.nix` pins nixpkgs (`rustc 1.98.1`, `wasm-bindgen-cli 0.2.127`,
  headless Chromium, ffmpeg, fd, mupdf, djvulibre, unrar).
- **Runtime CLIs** needed for full functionality — bundled by the Nix package
  and dev shell: `ffmpeg` (HLS remux/transcode, subtitles, trickplay),
  `fd` (fast discovery), `mutool` (PDF page rendering), `ddjvu` (DjVu), `unrar`
  (CBR). Missing CLIs degrade only the corresponding feature (see §15).
- **Storage dirs:** `data_dir`, `cache_dir`, `transcode_dir` must be writable by
  the service user and must not be inside (or contain) a library root.
- **Browser:** a current Chromium/Firefox/Safari with WebAssembly, ES modules,
  `OffscreenCanvas` (in a worker) and Media Source Extensions for HLS playback.

For the NixOS module the host needs nothing else: the module creates the
service user, directories, firewall rule (optional) and hardened systemd unit.

---

## 3. NixOS Module (`services.vundabar`)

`flake.nix` exports `nixosModules.default` from `server/nix/module.nix`.
Add the flake as an input and import the module:

```nix
{
  inputs.vundabar.url = "path:/path/to/vundabar"; # or a git ref

  outputs = { self, nixpkgs, vundabar, ... }: {
    nixosConfigurations.media = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        vundabar.nixosModules.default
      ];
    };
  };
}
```

Minimal configuration in `configuration.nix`:

```nix
services.vundabar = {
  enable = true;
  bind = "127.0.0.1:8097";       # reverse proxy in front for TLS
  secureCookies = true;          # default in the module; keep behind HTTPS
  openFirewall = false;          # true only for direct LAN exposure
  hwTranscode = "none";          # "vaapi" | "qsv" | "nvenc" | "auto"

  # Declarative libraries are upserted at boot and never auto-scanned.
  libraries = [
    {
      name = "Series";
      space = "watch";
      kind = "series";           # films | series | anime | manga | novels | books
      rootPath = "/srv/media/series";
      options = { trickplay_enabled = true; };
    }
    {
      name = "Manga";
      space = "read";
      kind = "manga";
      rootPath = "/srv/media/manga";
    }
    {
      name = "Novels";
      space = "read";
      kind = "novels";
      rootPath = "/srv/media/novels";
    }
  ];
  # Optional: extra media roots that are not (yet) libraries but must be
  # readable by the service (e.g. staged libraries, transcode inputs).
  libraryRoots = [ "/srv/media/staging" ];
  imperativeLibraries = true;    # allow Admin-UI library CRUD; false = declarative-only
};
```

Apply with `nixos-rebuild switch --flake .#media` and inspect:

```sh
systemctl status vundabar
journalctl -u vundabar -f
curl -fsS http://127.0.0.1:8097/api/v1/health
```

The Admin dashboard lives at `https://<host>/admin`; the first visit redirects
to `/setup` while no account exists.

### 3.1 Module options

| Option | Type | Default | Meaning |
| :--- | :--- | :--- | :--- |
| `enable` | bool | `false` | Enable the service, user, directories and unit. |
| `package` | package | `self.packages.<system>.vundabar-server` | Server package (embeds Web Shell + WASM). |
| `user` | string | `"vundabar"` | System user under which the service runs (auto-created when `"vundabar"`). |
| `group` | string | `"vundabar"` | Primary group under which the service runs (auto-created when `"vundabar"`). |
| `extraGroups` | list of strings | `[]` | Additional groups for the service user (e.g. `["media"]`). `render`/`video` are added automatically for `vaapi`/`qsv`. |
| `host` | string | `"127.0.0.1"` | Host/IP interface the Axum server binds to (IPv6 bracketed automatically). Ignored if `bind` is set. |
| `port` | port | `8097` | TCP port the Axum server listens on. Ignored if `bind` is set. |
| `bind` | null or string | `null` | Optional explicit `host:port` override. When `null`, uses `host` + `port`. |
| `openFirewall` | bool | `false` | Open the configured TCP port in `networking.firewall.allowedTCPPorts`. |
| `dataDir` | string | `"/var/lib/vundabar"` | `library.db`, `media.db`, `env.yaml` (0600), `ao3.key`, `backups/`. Mode `0700`. |
| `cacheDir` | string | `"/var/cache/vundabar"` | Artwork, pages, chapters, subtitles, fonts, trickplay, translation caches. Mode `0750`. |
| `transcodeDir` | string | `"/var/cache/vundabar/transcode"` | Per-session HLS temp dirs (mode `0700`, stale dirs cleaned by the cache-cleanup task). Mode `0750`. |
| `fsyncIntervalSecs` | int (0–3600) | `20` | Batched SQLite WAL fsync window (0–3600). |
| `searchIndexBudgetMib` | int (8–1024) | `64` | In-memory fuzzy search index budget; beyond it search falls back to SQLite FTS5 (8–1024). |
| `hwTranscode` | enum `auto\|none\|vaapi\|qsv\|nvenc` | `"none"` | Hardware transcode hint; a hint, not a guarantee — the planner probes supported encoders. |
| `renderDevice` | string | `"/dev/dri/renderD128"` | Render node passed through when `hwTranscode` is `vaapi` or `qsv`. |
| `secureCookies` | bool | `true` | `Secure` attribute on session/CSRF cookies. Keep `true` behind HTTPS; set `false` only for plain-HTTP loopback testing. |
| `allowPrivateProviderEndpoints` | bool | `false` | Allow explicitly configured provider endpoints (local Ollama/LibreTranslate/AO3) to resolve to private/loopback addresses. |
| `ao3.baseUrl` | string | `"https://archiveofourown.org"` | Base URL for the passive AO3 client (`ao3.base_url`). |
| `ao3.rateLimitRpm` | int (1–120) | `20` | Maximum AO3 requests per minute (`ao3.rate_limit_rpm`). |
| `ao3.flaresolverrUrl` | null or string | `null` | Optional FlareSolverr-compatible URL (`ao3.flaresolverr_url`). |
| `logLevel` | string | `"info"` | `tracing_subscriber::EnvFilter` passed via `VUNDABAR_LOG`. |
| `probeConcurrency` | null or int (1–64) | `null` | Optional Watch scanner `ffprobe` concurrency (`VUNDABAR_PROBE_CONCURRENCY`). |
| `startupTrace` | bool | `false` | Emit cold-start phase timings to stderr (`VUNDABAR_STARTUP_TRACE=1`). |
| `environmentFile` | null or path | `null` | Optional systemd `EnvironmentFile` for secret `VUNDABAR_*` overrides. |
| `extraEnvironment` | attrs of strings | `{}` | Additional environment variables passed to `vundabar-server`. |
| `extraSettings` | attrs | `{}` | Additional YAML keys recursively merged into the generated `env.yaml`. |
| `imperativeLibraries` | bool | `true` | Allow admins to create/edit/delete libraries from the UI/API. When `false`, only declarative libraries exist and CRUD returns `403`. |
| `libraryRoots` | list of paths | `[]` | Extra directories exposed read-only to the service (not libraries by themselves). |
| `libraries` | list of submodule | `[]` | Declarative libraries upserted at boot (see below). |
| `libraries[].name` | string | — | Display name; unique (case-insensitive), 1–64 chars. Renaming a declarative entry is not possible — the name is the upsert key; remove the old entry and add the new one. |
| `libraries[].space` | enum `watch\|read` | — | Must match `kind` (`films`/`series`/`anime` → watch; `manga`/`novels`/`books` → read). |
| `libraries[].kind` | enum `films\|series\|anime\|manga\|novels\|books` | — | Typed library kind. |
| `libraries[].rootPath` | string | — | Existing, readable directory; must not overlap another library root or the storage dirs. |
| `libraries[].options` | attrs | `{}` | Per-library JSON options, e.g. `{ trickplay_enabled = true; }`. |

`flake.nix` exposes `nixosModules.default`, `packages.{default,server,wasmAssets,localLibTest}`,
`apps.localLibTest` and the pure-eval `checks` (`module-hardening-contract`).
`nix flake check` evaluates the module and asserts the hardening contract
(ProtectSystem=strict, UMask 0077, dedicated user, read-only roots, firewall
port, `install -m 0600` pre-start, TimeoutStopSec=30).

### 3.2 Generated `env.yaml` and hardening

The module generates `/var/lib/vundabar/env.yaml` from the options above and
installs it with `install -m 0600 -o vundabar -g vundabar` in `ExecStartPre`;
the service reads it via `VUNDABAR_CONFIG`. The unit applies:

| Hardening | Effect |
| :--- | :--- |
| Dedicated user/group `vundabar` (`isSystemUser`) | No login shell, no home. Added to `render`/`video` only for `vaapi`/`qsv`. |
| `UMask=0077` | Every file the server creates is owner-only (backups, caches, key file). |
| `ProtectSystem=strict` | The entire filesystem is read-only except `ReadWritePaths`. |
| `ProtectHome=true` | `/home` is hidden — declared/extra roots under `/home` remain reachable because each `libraryRoots`/`libraries[].rootPath` is re-bound read-only. |
| `ReadOnlyPaths` + `BindPaths=<root>:<root>:ro` | Every library root (and `libraryRoots`) is mounted read-only into the unit. |
| `ReadWritePaths=dataDir cacheDir transcodeDir` | The only writable locations. |
| `PrivateTmp=true`, `PrivateDevices` | Private `/tmp`; no device access unless `vaapi`/`qsv` needs the render node (`DeviceAllow=<renderDevice> rw`). |
| `NoNewPrivileges`, `LockPersonality`, `RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6` | Standard service hardening. |
| `TimeoutStopSec=30`, `Restart=on-failure`, `RestartSec=5s` | Graceful shutdown window is long enough for the `SIGTERM` WAL checkpoint. |
| tmpfiles: dataDir `0700`, cacheDir/transcodeDir `0750` | Directories are created before first start. |

Because the unit runs with `ProtectHome=true`, a library root outside
`/var/lib`, `/srv`, `/mnt` etc. (for example `/home/alice/media`) must be
listed explicitly in `libraries[].rootPath` or `libraryRoots` — the module
binds exactly those paths read-only.

### 3.3 Declarative vs. imperative libraries

- **Declarative** libraries come from `env.yaml` / module `libraries`. At every
  boot they are upserted by `name` (space, kind, root path, options refreshed)
  and declarative rows whose names disappeared from the config are deleted.
  They are **never auto-scanned** — trigger the first scan in Admin →
  Libraries & Scans (`POST /api/v1/admin/libraries/{id}/scan`).
- Declarative libraries are read-only over the Admin API: `PATCH`/`DELETE`
  return `403` with `reason: declarative_library_read_only`; create/update
  with an existing declarative name conflicts.
- **Imperative** libraries are created/edited/deleted in Admin → Libraries
  (validated against storage overlap, symlink-safe root canonicalization, and
  root overlap). Set `imperativeLibraries = false` to disable API/UI CRUD and
  manage everything declaratively.
- **Changing a library root** does not move data. A move looks like a new root
  + re-scan; previously indexed rows for paths no longer present are pruned by
  the scanner (only for that library). Deleting an imperative library removes
  its row (and cascades its catalog rows); its files are never touched.
- **Imperative libraries in a declarative-only deployment:** setting
  `imperativeLibraries = false` blocks new CRUD but does not delete existing
  imperative rows; remove them in Admin first if you want a purely declarative
  catalog.

---

## 4. Non-NixOS / Local Operation

### 4.1 Dev shell and local test server

```sh
nix develop                       # pinned Rust, wasm toolchain, runtime CLIs
nix run .#localLibTest            # writes /tmp/vundabar-local/env.yaml (0600) and runs the server
```

`nix run .#localLibTest` builds the package, writes:
`/tmp/vundabar-local/{data,cache,transcode}` and a 0600 `env.yaml` with
`bind_addr: 127.0.0.1:8097`, `secure_cookies: false`, `search_index_budget_mib: 64`,
`hw_transcode: none`, and three declarative libraries:

| Library | Space | Kind | Root | Options |
| :--- | :--- | :--- | :--- | :--- |
| `Test Films & Series` | watch | series | `/home/rplakama/Projects/moontier` | `trickplay_enabled: true` |
| `Test Manga` | read | manga | `tests/fixtures/read-library/manga` | `{}` |
| `Test Novels` | read | novels | `tests/fixtures/read-library/novels` | `{}` |

Overrides: `VUNDABAR_LOCAL_WATCH_PATH`, `VUNDABAR_LOCAL_MANGA_PATH`,
`VUNDABAR_LOCAL_NOVELS_PATH`, `VUNDABAR_LOCAL_BIND`. The script exports
`VUNDABAR_CONFIG`, prepends the runtime CLIs to `PATH`, and `exec`s the server
in the foreground (Ctrl-C triggers the graceful WAL checkpoint). Nothing is
auto-scanned; open `http://127.0.0.1:8097`, complete `/setup`, then scan from
Admin → Libraries & Scans.

> **Read-only reference library warning:** `/home/rplakama/Projects/moontier`
> is a shared, read-only test library. Never write, rename or delete anything
> inside it; `nix run .#localLibTest` and `scripts/bench.sh` only read it. The
> read-only guard in `scripts/bench.sh` verifies no file under any configured
> root gets a newer mtime during a benchmark run.

### 4.2 Running a built package or `cargo run`

```sh
nix build .#server && ./result/bin/vundabar-server     # PATH wrapped with runtimeDeps
# or, inside `nix develop`:
cargo run --manifest-path server/Cargo.toml -p vundabar-server
```

Build identity (`version`, `git_rev`) is compiled in by `build.rs`; it is
advertised in `/api/v1/health`, `/api/v1/meta`, the SSE `hello` event and the
Admin overview. Locally it falls back to the short git revision (with `-dirty`
when the tree has changes).

### 4.3 Configuration reference (`env.yaml` + environment)

Precedence: **built-in defaults < YAML file < `VUNDABAR_*` environment
variables**. Pass `VUNDABAR_CONFIG=/path/to/env.yaml`; without it the server
starts on defaults (relative storage dirs under the current working directory,
no libraries). `server/env.yaml.example` is a ready-to-copy template — keep the
file mode `0600` when it contains secrets.

| YAML key | Env override | Default | Notes |
| :--- | :--- | :--- | :--- |
| `server.bind_addr` | `VUNDABAR_BIND_ADDR` | `127.0.0.1:8097` | `host:port` socket address; must parse as a socket address. |
| `storage.data_dir` | `VUNDABAR_DATA_DIR` | `./vundabar-data` | `library.db`, `media.db`, `backups/`, `ao3.key`. Relative paths resolve against the process CWD. |
| `storage.cache_dir` | `VUNDABAR_CACHE_DIR` | `./vundabar-cache` | Artwork, pages, chapters, subtitles, fonts, trickplay, translation caches. |
| `storage.transcode_dir` | `VUNDABAR_TRANSCODE_DIR` | `./vundabar-transcode` | HLS session work dirs (`<id>/`, 0700). |
| `storage.fsync_interval_secs` | `VUNDABAR_FSYNC_INTERVAL_SECS` | `20` | WAL write window in seconds, `0–3600` (`0` = fsync every write window immediately). |
| `security.secure_cookies` | `VUNDABAR_SECURE_COOKIES` | `false` | `true` behind HTTPS. Module default is `true`. Boolean: `1/true/yes/on` or `0/false/no/off`. |
| `security.allow_private_provider_endpoints` | `VUNDABAR_ALLOW_PRIVATE_PROVIDER_ENDPOINTS` | `false` | Allow **explicitly configured** provider endpoints to resolve to loopback/private addresses (local Ollama/LibreTranslate, AO3 mock). Untrusted metadata/cover URLs stay strict. See §11/§12. |
| `search_index_budget_mib` | `VUNDABAR_SEARCH_BUDGET_MIB` | `64` | `8–1024`; exceeds → FTS5 fallback. |
| `hw_transcode` | `VUNDABAR_HW_TRANSCODE` | `none` | `auto｜none｜vaapi｜qsv｜nvenc`. |
| `imperative_libraries` | `VUNDABAR_IMPERATIVE_LIBRARIES` | `true` | Admin API/UI library CRUD gate. |
| `declarative_libraries[]` | — | `[]` | `name`, `space` (`watch｜read`), `kind` (`films｜series｜anime｜manga｜novels｜books`), `root_path`, optional `options` (JSON object). Validated at boot. |
| `ao3.base_url` | `VUNDABAR_AO3_BASE_URL` | `https://archiveofourown.org` | Must be `http(s)://`. Operator default for the AO3 client; runtime Admin setting `ao3.base_url` overrides it. |
| `ao3.rate_limit_rpm` | — | `20` | Clamped to `1–120`; passive governor for AO3 requests. |
| `ao3.flaresolverr_url` | `VUNDABAR_AO3_FLARESOLVERR_URL` | unset | Optional FlareSolverr-compatible endpoint for AO3 challenges. |
| — | `VUNDABAR_STARTUP_TRACE` | unset | `1` prints `vundabar-startup: <phase> <cumulative ms>ms` lines to stderr (cold-start benchmarks). Zero cost when unset. |
| — | `VUNDABAR_LOG` | `info` | `tracing_subscriber::EnvFilter` (e.g. `info`, `warn`, `vundabar_server=debug`); logs go to stderr. |
| — | `VUNDABAR_PROBE_CONCURRENCY` | `min(16, cores)` | Watch scanner `ffprobe` concurrency, clamped `1–64`; raise for latency-bound network mounts, lower to reduce load/IO contention. |
| — | `VUNDABAR_FFPROBE` | `ffprobe` | Override the `ffprobe` binary path (Nix/deploy wrapper). |

Boot validation (`config.rs`) fails fast with a clear message when:

- `bind_addr` is not a valid socket address, storage dirs are empty/unresolvable,
  `fsync_interval_secs > 3600`, `search_index_budget_mib` outside `8–1024`,
  `hw_transcode` not in the enum, or `ao3.base_url` is not `http(s)`;
- a declarative library has an unknown space/kind, `kind` does not belong to
  `space`, duplicate name (case-insensitive), duplicate root path, a root that
  does not exist/is not a directory/is not readable, or
- any storage dir (`data_dir`, `cache_dir`, `transcode_dir`) starts with a
  declarative library root — storage must never live inside read-only media.

Imperative libraries are validated at create/update time with the same rules
plus a path-canonicalized overlap check against every existing library and the
storage dirs (`POST /api/v1/admin/libraries/validate` is the read-only preview).

Runtime-editable settings (Admin → Settings & Branding / `GET|PUT /api/v1/admin/settings`)
are stored in `server_settings` and override the config-derived defaults for:
`branding` (title 1–48 chars, tagline ≤ 96, optional `#RRGGBB` accent),
`search_index_budget_mib`, `hw_transcode`, `metadata_providers`,
`translation`, `ao3`, and `backup_retention` (1–365 days, default 7).
`ao3.base_url/rate_limit_rpm/flaresolverr_url` in `server_settings` take
precedence over `ao3.*` from `env.yaml` once saved.

---

## 5. First-Run Flow

1. **Start the server** (`systemctl start vundabar`, `nix run .#localLibTest`,
   or the packaged binary). Watch the logs for `listening on http://...`.
2. **Verify health:** `curl -fsS http://127.0.0.1:8097/api/v1/health` returns
   `{ "status": "ok", "version", "git_rev", "server_time_ms", "capabilities" }`.
3. **Complete setup:** open `http://<host>:8097/` → the shell redirects to
   `/setup` while no account exists. Create the initial admin (username
   1–32 chars `[A-Za-z0-9._-]`, password ≥ 8 chars). Or via API:
   `POST /api/v1/auth/setup` with `{ "username": "admin", "password": "..." }` —
   it creates the first admin, signs in, and sets the cookie session + CSRF
   token. Setup is refused (`setup_completed`, 409) once any account exists.
4. **Add or confirm libraries:** Admin → **Libraries & Scans**.
   - Declarative libraries are already listed (read-only rows; `declarative: true`).
   - For a new root, enter the path; the form calls
     `POST /api/v1/admin/libraries/validate` to show validity, readable/writable
     state, a shallow media-file count, and root-overlap warnings before saving.
   - Save with `POST /api/v1/admin/libraries` (or `PATCH .../libraries/{id}`).
5. **Scan:** press **Scan** for one library (`POST /api/v1/admin/libraries/{id}/scan`)
   or **Scan All** (`POST /api/v1/admin/scan`). The response is immediate
   (`scan_id` + `libraries`); progress streams over SSE (`scan_progress`) and is
   polled from `GET /api/v1/admin/scans`; the Admin overview and Home shelves
   refresh on `library_updated`. The scan phase reaches `completed` (or
   `failed`/`cancelled`), and the activity log records `scan.finished`.
6. **Browse:** Watch Home/`/watch/*` and Read Home/`/read/*` show the catalog.
   Change password, create members and API keys under the account menu; see
   §7 for RBAC/ACL administration.
7. **Optional:** configure AO3, translation and metadata providers in Admin →
   Settings (§10–§12); schedule automatic scans/trickplay/cache cleanup in
   Admin → Scheduled Tasks (§9); export a backup (§8).

First scans of large libraries are the slow path (probe + artwork extraction);
later scans are incremental: files are stat-gated by `(size, mtime_ns)` and
skipped unless changed, so a no-op re-scan is fast. A scan can be cancelled
from Admin or `POST /api/v1/admin/scan/cancel`.

---

## 6. Library Roots & the Read-Only Guarantee

**Invariant:** a configured library root is treated as immutable input. The
server never creates, writes, renames, deletes or chmods anything inside a
root. All derived state lands under the three storage dirs:

| Location | Written by |
| :--- | :--- |
| `data_dir/library.db`, `media.db` (+ `-wal`, `-shm`) | All catalog/auth/settings/queue state |
| `data_dir/backups/library-<UTC>.db` | Backup export (`VACUUM INTO`) |
| `data_dir/ao3.key` | AO3/translation secret encryption key (0600) |
| `cache_dir/artwork/`, `cache_dir/pages/`, `cache_dir/chapters/` | Artwork/palette extraction, fixed-page renders, reflowable sanitized chapters |
| `cache_dir/subtitles/`, `cache_dir/fonts/`, `cache_dir/trickplay/` | WebVTT conversions, MKV font extraction, trickplay sprites |
| `cache_dir/translation/` (or `translation_cache` table) | Provider translation cache |
| `transcode_dir/<session_id>/` | fMP4 HLS segments/playlists (mode 0700, cleaned when idle) |

Enforcement points:

- **Boot validation** rejects any storage dir inside a declarative library root.
- **Admin library create/update/validate** canonicalizes the root
  (`paths::validate_library_root`), checks it is an absolute existing readable
  directory, rejects roots inside/containing a storage dir (`storage_overlap`),
  and rejects a root that is the same as, inside, or contains another
  library's root (`root_overlap`: `same_root`, `inside_existing`,
  `contains_existing`).
- **Scanner path guard** (`paths::path_within` + symlink-safe
  `safe_join_within`): every discovered path is canonicalized and verified to
  resolve inside the canonical library root; caches and HLS paths are verified
  to stay under `cache_dir`/`transcode_dir` before writing. Watch discovery
  skips symlinks entirely (and hidden/system dirs such as `.trickplay`,
  `@eaDir`, `#recycle`, `lost+found`); Read discovery follows a file symlink
  only when its canonical target stays inside the root (directory symlinks are
  never followed) and rejects symlink escapes. A file that resolves outside
  the root is never opened for indexing/caching.
- **Empty-root prune guard:** a scan that finds zero supported files under a
  root does not wipe the existing catalog for that library (a vanished mount
  cannot silently empty a library); pruning only removes paths that were
  enumerated and are confirmed missing from a non-empty discovery pass. Watch
  discovery is capped at 200,000 files per pass as a runaway-mount guard.
- **Stat-gate:** unchanged files (`(fs_size, fs_mtime_ns)` match for Watch
  media files; `(fs_size, fs_mtime_ns)` on `read_works` for Read) are skipped
  without probing; Read also re-extracts when a `media.db` cache is missing.
  `items_skipped` reports the skipped count; `errors` counts per-file probe/
  persist failures that did not abort the scan.
- **Extractors/renderers** resolve cache paths under `cache_dir` (and HLS under
  `transcode_dir`) and verify the cache path stays within those roots before
  writing.
- **The NixOS unit** additionally mounts every root read-only (§3.2), so even a
  bug could not write to media; the application-level guard is the equivalent
  for non-NixOS runs.
- **`scripts/bench.sh`** asserts the guarantee empirically: a marker file is
  created before scans and `find <root> -xdev -newer <marker>` must return no
  files after scans and after shutdown (see [benchmarks.md](benchmarks.md)).

Do **not** place `data_dir`, `cache_dir` or `transcode_dir` under `/srv/media`,
a mount point used for media, or anywhere inside a library root. If a library
root is a network/FUSE mount (e.g. the sshfs `moontier` test library), scanning
reads over that mount and can be slow; the mount must be up and readable before
boot validation (declarative roots are checked at boot).

---

## 7. Users, RBAC, ACLs & API Keys

### 7.1 Roles and access rules

- **`admin`** — full access to every Watch/Read library (bypasses per-library
  ACLs), the Admin dashboard (`/admin/*`, `/api/v1/admin/*`), user/session/API
  key management, backup, settings and scheduled tasks. Cookie sessions of an
  admin carry every scope (`scopes: ["*"]` in `/auth/me`).
- **`member`** — sees only libraries explicitly granted in
  `account_library_access`; cookie sessions carry the user scopes
  `read:watch`, `read:read`, `write:progress`. Members have no Admin access.
- **Per-library ACLs** gate every catalog listing, detail, search hit, stream,
  page, subtitle, font, trickplay tile, artwork request and progress row.
  Admins are exempt. For ungranted libraries a member receives `403 forbidden`
  (library known) or `404 not_found` (resource not visible/does not exist) —
  access checks run before existence is disclosed for media resources.
- **Search filters and ACLs:** `@<LibraryName>` / `!@<LibraryName>` resolve
  only against the caller's accessible libraries; an accessible library name
  wins over a same-named content tag. Inaccessible library names are treated as
  content tags, so a member's results are the same whether a hidden library
  with that name exists or not (no existence oracle, no entry leakage). In Read
  space `@AO3` covers AO3-cached works and, if present, an accessible Read
  library named `AO3`; `!@AO3` excludes both. Exclude-only queries return no
  results. Full grammar: [docs/api.md](api.md#5-search).
- **Spaces are isolated:** Watch endpoints never return Read entries and vice
  versa, and the scopes are split (`read:watch` vs `read:read`).
- **Disabled accounts** cannot sign in (`account_disabled`, 403) and their
  existing sessions are rejected (`resolve_session` checks the account state).
- **Session lifetime:** 30 days (`vundabar_session`), sliding `last_seen_at`.
  Session tokens and API key tokens are stored as hashes; raw tokens are never
  persisted or logged.

### 7.2 Cookie sessions + CSRF

- `POST /api/v1/auth/login` (or `/setup`) sets two cookies:
  `vundabar_session` (`HttpOnly`, `SameSite=Lax`, `Path=/`, `Max-Age=30d`,
  `Secure` when `secure_cookies`/`Secure` is on) and the readable companion
  `vundabar_csrf`.
- `/auth/me` and `/auth/status` also return the CSRF token in the JSON body.
- **Every cookie-authenticated mutation** (`POST`/`PUT`/`PATCH`/`DELETE` —
  including `/auth/logout`, `/auth/password`, `/auth/sign-out-all`, admin
  CRUD, scans, progress, collections, AO3 handoff, translation jobs) must send
  the session's CSRF token in the **`X-CSRF-Token`** header. The companion
  cookie alone is never sufficient; if present it must match too. Missing or
  wrong token → `401 invalid_csrf` with `details.header = "x-csrf-token"`.
- **Bearer API keys are exempt from CSRF** (no ambient browser credential).
- `/auth/login` and `/auth/setup` are unauthenticated (rate-limited only by
  Argon2 cost; the login path hashes a dummy password for unknown usernames so
  response timing does not reveal account existence). `GET /auth/status` is
  public bootstrap state. `GET /api/v1/health`, `/meta` and `/auth/status` are
  the only unauthenticated routes; `/api/v1/events` requires any credential.
- Cookie-session API-key management is browser-session-only: an API key cannot
  create or revoke API keys (`403`).

### 7.3 Scoped Bearer API keys

Create keys under the account menu (**API keys**) or `POST /api/v1/auth/api-keys`
with `{ "name": "...", "scopes": [...] }` (browser session + CSRF). The
response returns the raw token **once** (`vnd_...`); only its SHA-256 hash and
a short prefix are stored.

| Scope | Grants |
| :--- | :--- |
| `read:watch` | All Watch reads (catalog, home, detail, progress reads, artwork, streams, subtitles, trickplay, playback-info). |
| `read:read` | All Read reads (catalog, home, work/series, pages, chapters, resources, artwork, neighbors, bookmarks/annotations reads, AO3 search/detail, translation prefs/jobs/audit reads, identify search). |
| `write:progress` | User-state mutations: progress/played/favorite/like, bookmarks, annotations, collections, AO3 session handoff, translation jobs/prefs, trickplay regenerate. |
| `admin` | Admin API, in addition to the account being `admin`. An API key on an admin account **still needs the `admin` scope** for `/api/v1/admin/*`; a key without it gets `403`. |

Notes:

- Scopes are validated and de-duplicated at creation; at least one is
  required. A key can carry any subset, including `write:progress` alone.
- `read:watch` does not read Read space and vice versa; a `write:progress` key
  with neither read scope cannot list libraries but can write progress for
  visible items? — write endpoints require an authenticated account and item
  ACL; they do not require a read scope. Issue keys with the scopes the client
  actually needs (e.g. a mobile sync key: `read:watch`, `read:read`,
  `write:progress`).
- API keys act as the owning account for ACLs. When the account is disabled or
  deleted, its keys are rejected/removed.
- `DELETE /api/v1/auth/api-keys/{id}` revokes an own key; admins can list/revoke
  any key via `/api/v1/admin/api-keys`. `last_used` is updated on use.

### 7.4 Administering users, sessions and ACLs

Admin → **Users & ACLs** (or `/api/v1/admin/users*`):

- `GET /api/v1/admin/users` lists accounts with role, disabled flag, granted
  `library_ids`, active session count and key count.
- `POST /api/v1/admin/users` creates a user (`username`, `password`, optional
  `role` defaulting to `member`, `library_ids`). `PATCH` updates any of
  `role`, `disabled`, `password`, `library_ids` (full replacement of grants)
  and `revoke_credentials=true` (revokes all sessions + API keys).
- Guards: the last active admin can never be disabled, demoted or deleted
  (`409` `last_active_admin`); an admin cannot disable/demote/delete
  themselves or reset their own password through the admin API (`403`
  `self_*_forbidden`); deleting a user also removes their sessions/keys and
  grants, leaving their catalog items untouched.
- `GET /api/v1/admin/access-matrix` returns libraries + members for the ACL
  checkbox grid. Grants apply immediately; members see the new space on the
  next catalog/Home fetch (SSE `library_updated` after scans; ACL changes are
  picked up per request/`library_rev`).
- `GET /api/v1/admin/sessions` + `DELETE /api/v1/admin/sessions/{id}` revoke
  any session (e.g. a lost device). Own sessions: `GET /api/v1/auth/sessions`,
  `DELETE /api/v1/auth/sessions/{id}`. `POST /api/v1/auth/sign-out-all`
  revokes every session of the account (returns `{ revoked }`).
- Password change (`POST /api/v1/auth/password`, current + new) revokes the
  account's **other** sessions and keeps the current one.

---

## 8. Backup & Restore

Backups live under **`<data_dir>/backups/`** (mode `0700`) as
`library-<UTC-timestamp>.db`. They are consistent online snapshots of
**`library.db`** created with SQLite `VACUUM INTO` — safe while the server is
running and WAL-batched.

- **Export:** Admin → Settings & Branding → Backup, or
  `POST /api/v1/admin/backup/export`. Returns
  `{ backup: { file_name, path, bytes, created_at, sha256 }, download_url }`.
  The export also prunes backups older than `settings.backup_retention` days
  (default 7, range 1–365) — the just-created file is always kept.
- **List/download:** `GET /api/v1/admin/backup` → `Vec<BackupInfoDto>`;
  `GET /api/v1/admin/backup/download/{file_name}` streams the file
  (`Content-Disposition: attachment`, `nosniff`). File names must match the
  backups directory policy (`[A-Za-z0-9._-]+`, no path separators or `..`) and
  resolve inside `<data_dir>/backups`; any other name is `400`/`404`.
- **What is included:** accounts (with password hashes), libraries, ACL
  grants, `server_settings` (branding, provider/translation/AO3 defaults,
  search budget, hw transcode, backup retention), activity log, task
  definitions/runs, Watch/Read catalog and user state (progress, collections,
  bookmarks, annotations), AO3 session ciphertext and translation job/audit
  rows — i.e. everything in `library.db`, including encrypted secrets (never
  plaintext API keys or cookies).
- **What is NOT included:** `media.db` (artwork cache, palettes, archive/page
  caches, chapter HTML cache, subtitle/trickplay/translation caches),
  `cache_dir`, `transcode_dir` and `ao3.key`. After restoring an older
  `library.db`, cached media rows may be missing; pages/artwork/chapters are
  re-rendered or re-extracted on demand or by a re-scan. Keep `data_dir/ao3.key`
  (and `media.db`) with your backups if you need AO3 sessions/translation API
  keys to remain decryptable — without the matching `ao3.key`, restored
  ciphertext cannot be decrypted and the server treats the secrets as absent
  (re-enter them in the UI).
- **Restore:** `POST /api/v1/admin/backup/restore` with
  `{ "file_name": "library-<UTC>.db", "confirm": false }` first — a **dry-run**
  that validates the file (`SQLite format 3` header, required tables `accounts`,
  `libraries`, `account_library_access`, `server_settings` and required
  columns, every row's role/space/kind/JSON references) and reports counts
  without changing anything. Repeat with `"confirm": true` to import in a
  single transaction:
  - accounts: upsert by username — missing accounts are inserted; existing
    accounts get the backed-up password hash, role and disabled flag;
  - libraries: matched by name first, then by root path; space/kind/root
    path/options/declarative are updated; a root-path collision with a
    differently named library is skipped and named in the response message;
  - ACL grants: replaced for every imported account;
  - `server_settings`: upserted by key.
- **Restore safety:** accounts, sessions, API keys, libraries and catalog rows
  present in the current state but absent from the backup are **left
  untouched**, so the acting admin stays signed in and current data is not
  silently dropped. A restore that would leave zero active admins is rejected
  with `422 validation_failed` (`details.reason: no_active_admin`). Sessions
  and API keys are not restored from backups. Restoring bumps
  `library_rev`/`search_rev` so catalogs and search refresh.
- **Operational advice:** run `export` before upgrades or risky admin changes;
  copy backups plus `data_dir/ao3.key` off-host (encrypted at rest, mode 0600 —
  backups contain password hashes and encrypted secrets). The scheduled
  `cache_cleanup` task also prunes old backups past retention.

---

## 9. Scheduled Tasks & Activity Log

Admin → **Scheduled Tasks** (`/api/v1/admin/tasks*`). Three tasks are seeded
disabled at first migration; enable and tune them as needed:

| Task (seed name) | Kind | Default interval | What a run does |
| :--- | :--- | :--- | :--- |
| Library scan | `library_scan` | 6 h (21600 s) | Starts a scan for every library not already scanning, waits for all to finish, reports completed/failed/cancelled. |
| Trickplay generation | `trickplay` | 24 h (86400 s) | Queues background sprite generation for stale/missing sheets only for libraries with `options.trickplay_enabled == true` (bounded concurrency 2). |
| Cache cleanup | `cache_cleanup` | 24 h (86400 s) | Removes transcode session dirs whose files are all older than 1 h, backups beyond `settings.backup_retention`, and stale trickplay caches (`trickplay_cache` rows + sprite dirs whose media file is gone). Read page/artwork caches for deleted works are cleaned by the Read scanner's prune pass. |

- **Edit:** `PATCH /api/v1/admin/tasks/{id}` — `name` (1–64 chars, unique
  case-insensitively), `enabled`, `interval_secs` (60 s – 30 days). Enabling a
  task (or changing its interval) schedules `next_run_at = now + interval`;
  disabling clears it. Disabled tasks never run on schedule but can still be
  triggered manually.
- **Scheduler:** a background loop ticks every 25 s and triggers enabled tasks
  whose `next_run_at` is due (or null); if a task is already running, the
  attempt is deferred one interval. `next_run_at` advances on each trigger.
- **Manual run/cancel:** `POST /api/v1/admin/tasks/{id}/run` returns
  `{ run_id, task_id, job_id }` (`job_id = "task-<run_id>"`; running while
  already active → `409 task_running` with the active `run_id`);
  `POST /api/v1/admin/tasks/{id}/cancel` cancels the active run's job plus
  in-flight scans (`library_scan`) or trickplay jobs (`trickplay`), marks runs
  `cancelled` synchronously, and returns `{ ok: true }` even when nothing was
  running. Run progress streams as `job_progress` with `job_id = "task-<run_id>"`.
- **History:** `GET /api/v1/admin/tasks/runs?task_id=&limit=` → `Vec<TaskRunDto>`
  (`status` queued/running/completed/failed/cancelled, `triggered_by` =
  username for manual runs, `scheduler` for scheduled runs; default limit 20,
  max 100).
- Tasks run as the server (no user session); they log activity entries without
  an actor. Scheduled scans are recorded with trigger `"scheduled"` internally.

Admin → **Activity & Logs** (`/api/v1/admin/activity`):

- Keyset-paginated newest-first feed: `kind` (dotted prefix/substring match,
  e.g. `admin`, `scan`, `auth`, `task`, `backup`), `level`
  (`info`/`warn`/`error`), `limit` (default 20, max 100) and `cursor` (numeric
  activity id of the last entry of the previous page). Returns
  `{ entries, page, next_cursor }`.
- Events include logins/failed logins/logouts, user CRUD and credential
  revocations, library CRUD, scan start/finish/cancel, task start/cancel,
  backup export/restore/prune, settings updates, metadata approvals/rejections,
  translation starts/completions, AO3 handoff/logout and cache/cleanup runs.
- `POST /api/v1/admin/activity/prune` with optional `retention_days` (1–3650,
  default `settings.translation.audit_retention_days`) prunes the activity log
  and translation audit entries.
- Messages never include passwords, cookies, CSRF tokens, API keys, session
  tokens or decrypted AO3/translation secrets; database/IO internals are logged
  server-side only and never returned in error envelopes.

---

## 10. AO3 (Archive of Our Own)

The AO3 tab in the Read space uses a passive, rate-governed client
(`vundabar-ao3`) restricted to the configured base URL (default
`https://archiveofourown.org`). Requests are paced by a token bucket
(`rate_limit_rpm`, default 20, clamped 1–120) and back off on 429/5xx; the
client never scrapes in a tight loop.

**Operator settings** (`env.yaml` `ao3.*` or Admin → Settings `ao3`, which
takes precedence once saved):

- `ao3.enabled` (runtime setting, default `true`) — when off, AO3 handoff,
  search, work detail and import return `503 service_unavailable` with
  `"AO3 integration is disabled"`; `GET /read/ao3/session` still answers with
  `configured: false, authenticated: false`; locally imported/cached works
  remain readable.
- `ao3.base_url` — AO3 origin; must be `http(s)://`. An admin can repoint it
  (e.g. to a mock/stub). When `security.allow_private_provider_endpoints` is
  `true`, the AO3 client is built with an operator allowlist containing **only**
  that configured `host:port`, so a loopback AO3 mock works; otherwise the
  strict SSRF-safe client applies (loopback/private refused; a blocked endpoint
  surfaces as `502 upstream_error` "AO3 endpoint is not reachable").
- `ao3.rate_limit_rpm` — request budget (`1–120`, default `20`; the value is
  clamped on save).
- `ao3.flaresolverr_url` — optional FlareSolverr-compatible endpoint used when
  AO3 returns a challenge page; omit to disable challenge solving.

**Session handoff (encrypted cookies):**

1. The user signs in to AO3 in their browser, then posts the cookie pairs from
   the Read → AO3 tab or via
   `POST /api/v1/read/ao3/session/handoff` with
   `{ "cookies": [{ "name": "_otwarchive_session", "value": "..." }, ...] }`.
   Requires `write:progress` + CSRF. Empty names/values are skipped; at most 32
   cookies, names ≤ 128 chars, values ≤ 4096 chars; control characters and
   header separators are rejected (no cookie-header injection).
2. The cookies are serialized to JSON, encrypted with **AES-256-GCM**, and
   stored in `library.db:ao3_sessions` as ciphertext + auth tag with a random
   12-byte nonce in a separate column. The 32-byte key lives in
   **`<data_dir>/ao3.key`**, created atomically with mode `0600`, never logged
   or returned. Plaintext is wrapped in a zeroizing `SecretString` (redacted in
   `Debug`/`Display`); the `Cookie` header is rebuilt in memory only per
   request. `ao3.key` is shared by AO3 sessions and translation provider API
   keys (§11). The session is per-account: each member has their own AO3 row.
3. `GET /api/v1/read/ao3/session` (`read:read`) reports
   `{ configured, authenticated, username?, updated_at? }` — `configured` is
   `enabled && base_url` non-empty, `authenticated` flips to `true` after a
   handoff, and no cookie value is ever returned. `username` is not derived
   from the handoff (null unless set by a future login flow).
4. **Revoke/logout:** `DELETE /api/v1/read/ao3/session` (`write:progress` +
   CSRF) clears the account's stored cookies; the key file is kept so other
   encrypted secrets stay decryptable. To invalidate **all** encrypted secrets
   at rest (AO3 cookies and translation API keys), stop the server and remove
   `data_dir/ao3.key` (optionally also clear rows in `ao3_sessions` /
   `translation_prefs`). Without the key the ciphertext fails authentication
   and is treated as absent (stored AO3 sessions are treated as signed out,
   with a warning in the log); re-enter cookies/keys in the UI. Rotating the
   key file invalidates all old ciphertext by design.
5. **Search / detail / import:**
   - `GET /api/v1/read/ao3/search?q=&fandom=&tag=&rating=&sort=&page=&limit=`
     (`read:read`; `page` 1–1000, `limit` 1–50, default 20) queries AO3 with
     the account's stored cookie header when present. Hits are annotated with
     `local_work_id` when the work is already imported. If AO3 fails, the
     endpoint falls back to already-imported cached works with
     `source: "cache"` + a `warning`; it also serves cached matches when AO3
     returns zero results but cached works match. An empty remote result with
     no cache returns `source: "remote"`, `results: []`, `total: 0`.
   - `GET /api/v1/read/ao3/works/{ao3_id}` (`read:read`; numeric AO3 id)
     returns remote work detail + `chapter_titles` + `local_work_id`. On
     upstream failure it serves the cached work card/chapter titles when the
     work was imported; otherwise `502 upstream_error`.
   - `POST /api/v1/read/ao3/works/{ao3_id}/import` (`write:progress` + CSRF +
     `read:read`; empty body or `{ "target_language": "xx" }`) fetches the work
     and every published chapter through the governed client, sanitizes chapter
     HTML and stores it in `media.db:chapter_cache` + `library.db:read_chapters`,
     and creates a `read_works` row with `kind='ao3'`, `format='ao3'`,
     `source='ao3'`, `library_id=NULL`, `external_id=<ao3_id>`. The response is
     `{ local_work_id, title, chapter_count }`; the reader opens it at
     `/read/open/{local_work_id}` and it appears in Read lists/search/progress
     like any other reflowable work. A work with no chapters → `502`.
6. **Failure modes:** disabled AO3 → `503`; upstream/parse/challenge errors →
   `502 upstream_error` with a safe message (never cookies or response bodies);
   missing session for restricted works → AO3's own response surfaces as a
   safe upstream error and the UI prompts for handoff. Nothing in the AO3 path
   writes inside a library root.

---

## 11. Translation Providers

Vundabar can translate reflowable chapters (including imported AO3 works)
with a per-account provider preference and admin-level defaults. Configure
defaults in Admin → Settings (`translation`) and per-account preferences in
Read → Translations (or `GET/PUT /api/v1/read/translations/prefs`).

**Provider families** (`provider` in prefs / job request):

| Provider | Wire protocol (through `SafeHttpClient`) | Notes |
| :--- | :--- | :--- |
| `libre_translate` | `POST {endpoint}/translate` with `{ q, source, target, format }` → `{ translatedText }` | Self-hosted LibreTranslate; default endpoint `http://127.0.0.1:5000`. |
| `ollama` | OpenAI-compatible `POST {endpoint}/chat/completions` | Local LLM; model name in prefs. |
| `ctranslate2` | OpenAI-compatible `POST {endpoint}/chat/completions` | Local CTranslate2 server. |
| `openai` | `POST {endpoint}/chat/completions` | Cloud; API key in prefs. |
| `gemini` | OpenAI-compatible `POST {endpoint}/chat/completions` | Cloud; API key in prefs. |
| `claude` | OpenAI-compatible `POST {endpoint}/chat/completions` | Cloud; API key in prefs. |

**Defaults** (`settings.translation`): `default_provider: "libre_translate"`,
`default_source_language: "auto"`, `default_target_language: "en"`,
`default_model: ""`, `default_endpoint: "http://127.0.0.1:5000"`,
`audit_retention_days: 90`. Admin `PUT /api/v1/admin/settings` validates
`default_endpoint` (`http(s)://` or empty) and `default_target_language`
(non-empty); `audit_retention_days` outside 1–3650 keeps the previous value.

**Per-account preferences** (`TranslationPrefsDto`):

- `GET /api/v1/read/translations/prefs` (`read:read`) → `{ provider,
  source_language, target_language, model, endpoint, api_key_configured }`.
  Unset fields inherit the admin defaults; `api_key` is never returned.
- `PUT /api/v1/read/translations/prefs` (`write:progress` + CSRF) patches
  omitted fields; `source_language` empty resets to `auto`; `target_language`
  is a 1–16 char code (`[A-Za-z0-9_-]`); `model` ≤ 128 printable chars;
  `endpoint` must be `http(s)://` with an authority or empty to clear;
  `api_key` (write-only, ≤ 4096 printable chars) is encrypted with
  AES-256-GCM using `data_dir/ao3.key` (ciphertext + nonce columns); set
  `clear_api_key: true` to remove it. If the key file is missing/unreadable an
  existing ciphertext is treated as not configured (logged, never leaked).

**Jobs** (`TranslationJobDto`; job `id` is `translation-<uuid>`):

- `POST /api/v1/read/translations/jobs` (`write:progress` + CSRF) with
  `{ work_id, chapter_idx?, source_language?, target_language?, provider? }` —
  the work must be ACL-visible; omitted `chapter_idx` translates every
  chapter; an empty effective endpoint → `422 validation_failed`. The job is
  created `queued` and a background worker translates each chapter: cache hit
  (same `(work_id, chapter_idx, target_language)` and matching source
  `content_hash`) → no provider call, audit `cached: true`; miss → provider
  call, result cached in `library.db:translation_cache`, audit `cached: false`.
  Progress streams as SSE `job_progress` with `job_id` equal to the job id
  (`kind: "translation"`, `progress`/`total` chapter counts).
- `GET /api/v1/read/translations/jobs` (`read:read`) — own jobs, newest first;
  `GET .../jobs/{id}` — own job only (`404` for another account's job).
- `POST .../jobs/{id}/cancel` (`write:progress` + CSRF) — cancels a
  queued/running job (worker checks cancellation before/after each provider
  call and between chunks; returns the updated DTO); cancelling an already
  cancelled job is idempotent; `completed`/`failed` → `409`.
- `POST .../jobs/{id}/retry` (`write:progress` + CSRF) — only `failed` or
  `cancelled` jobs; resets the same job id to `queued` and starts a fresh
  worker (other states → `409`).
- `GET /api/v1/read/translations/audit?limit=` (`read:read`) — own audit rows,
  newest first (`limit` 1–500, default 100): `{ id, work_id, chapter_idx,
  provider, target_language, chars, cached, status, created_at }` (`status`
  `ok`/`error`; failed provider calls are audited without leaking request
  bodies or keys). Audit pruning follows `audit_retention_days` / the activity
  prune endpoint.
- **Reading translated chapters:**
  `GET /api/v1/read/works/{id}/chapters/{idx}?lang=xx` returns the cached
  translation when present (`translated: true`, `translated_lang: "xx"`);
  add `original=1` to also receive `original_html`; without a matching
  translation (or without `lang`) the original sanitized chapter is returned
  (`translated: false`). `?original=1` alone forces the original.

**Network boundary and the private-endpoint flag:** every provider call goes
through `SafeHttpClient`. With `security.allow_private_provider_endpoints:
false` (default), endpoints resolving to loopback/private/link-local
addresses are refused — a local provider returns a failed job with a safe
"endpoint is not allowed by server policy" message (and an audit error row).
Set `true` (`VUNDABAR_ALLOW_PRIVATE_PROVIDER_ENDPOINTS=1` or YAML
`security.allow_private_provider_endpoints: true`) for local LibreTranslate /
Ollama / CTranslate2 / a mock server. Even then, only the **configured
endpoint authority** is allowlisted for provider calls; redirects to other
private targets and all artwork/cover fetches remain strict and
SSRF-protected. `429`/`5xx` are retried with exponential backoff; `401`,
`403`, `404` and parse failures are not retried.

> **Warning:** with the flag enabled, the translation endpoint is chosen by
> each account's prefs (`endpoint`). Only enable this on trusted deployments
> where members may point their translation client at hosts on the server's
> network. For untrusted multi-user hosts, leave it `false` and use public
> HTTPS endpoints (or an admin default) instead.

---

## 12. Metadata Providers & Manual Identify

External metadata is **opt-in** and off by default. Six providers are seeded
with public base URLs and `enabled: false` in Admin → Settings
(`metadata_providers`):

| Provider id | Name | Default base URL | Supported kinds |
| :--- | :--- | :--- | :--- |
| `anilist` | AniList | `https://graphql.anilist.co` | manga, comic, novel, book |
| `mangadex` | MangaDex | `https://api.mangadex.org` | manga, comic |
| `mangaupdates` | MangaUpdates | `https://api.mangaupdates.com` | manga, comic |
| `ranobedb` | RanobeDB | `https://ranobedb.org` (client appends `/api/v0`; a base ending in `/api/v0` is also accepted) | novel |
| `openlibrary` | Open Library | `https://openlibrary.org` | book, novel |
| `hardcover` | Hardcover | `https://api.hardcover.app` (requires `VUNDABAR_HARDCOVER_API_KEY`) | book, novel |

- **Enable/edit** providers via `PUT /api/v1/admin/settings` with
  `metadata_providers: [...]` (`id`, `name`, `enabled`, `base_url` must be
  `http(s)://`, `supported_kinds`). Provider base URLs are
  operator-configured; when `security.allow_private_provider_endpoints` is
  `true`, only each configured provider's `host:port` is allowlisted (for mock
  servers), while candidate cover URLs are always fetched through the **strict**
  SSRF-safe client.
- **Hardcover token:** Hardcover's GraphQL API requires a personal bearer
  token. Set `VUNDABAR_HARDCOVER_API_KEY` in the server environment (read at
  request time, never persisted to the database, returned by the API or written
  to logs). Without a token the provider is reported as
  `provider_status.error = "missing_api_key"` and is **not** counted as a
  failed provider or contacted. The token path is not covered by automated
  tests (no CI token); verify it manually after setting the variable.
- **Scan-time metadata ingestion (Read):** the scanner fills metadata from the
  container first, then falls back deterministically (`docs/metadata-review.md`
  has the full matrix):
  - `ComicInfo.xml` in CBZ/CBR/CB7: `Title`, `Series`, `Volume`, `Number`,
    `Writer`/`Penciller`, `Summary`, `Genre`+`Tags`, `Language` (else
    `LanguageISO`), `Year`, `Publisher`, `Manga`, `Count`, `Web`, `Notes`;
    `Unknown`/`anonymous` authors and generic `<Series>` values (`original`,
    `various`, …) are ignored so doujinshi are not grouped into fake series.
  - EPUB OPF: `dc:title`, creators, `dc:language`, date, description, subjects,
    `dc:publisher`, `calibre:series` / `calibre:series_index`,
    `belongs-to-collection` / `group-position`; first raster image as cover
    fallback when no cover is declared. FB2 `<sequence>`; PDF `/Info`
    Title/Author; HTML/TXT/MOBI/DOCX/RTF title fallbacks.
  - Folder-derived series: the first directory under the library root that is
    not a generic container layer (`mangas`, `novels`, `books`, `articles`, …),
    with release suffixes/brackets stripped; a declared series wins when ≥ 60 %
    of the works in a folder agree on it. `books`/`articles` libraries stay
    standalone. File-name volume/chapter patterns (`Vol. 11`, `v01`, `Ch. 2`,
    `Capítulo 10`, `[Caps. 001-010]`, `_N` decimals, bare trailing numbers)
    drive series order and `sort_title` (numeric, so `Vol. 2 < Vol. 10`).
  - Fallback titles strip bracket/parenthesis release tags and release-tail
    suffixes; declared titles are never replaced by fallbacks. Provenance and
    extra fields (`source`/`sources`, `publisher`, `volume`, `number`, `manga`,
    `web`, `notes`, `series_source`, `series_order*`, `cover_source`, …) are
    kept in `read_works.metadata_json`; `docs/metadata-review.md` §3 lists every
    key.
  - **Rescan safety:** admin-applied external metadata (`metadata_source`,
    `metadata_json` keys, `read_authors`/tags), an external cover/palette and
    `do_not_match` locks survive a rescan; re-extraction only refreshes local
    source fields and content caches.
- **Identify search:** `GET /api/v1/read/works/{id}/identify?q=&limit=`
  (`read:read`; `limit` 1–25, default 10; `q` defaults to the **series title**
  when the work belongs to a series, otherwise the cleaned work title). The
  query parser understands `provider:id` prefixes, provider URLs and ISBNs
  (`parse_magic_input`); these resolve as **direct by-id / ISBN lookups** with
  score `1.0` (AniList, MangaDex, MangaUpdates, RanobeDB, OpenLibrary,
  Hardcover). `Title - Author` and `(year)` fragments only influence scoring;
  providers receive the title-only query. `supported_kinds` filters providers,
  only enabled providers are queried, and candidate cover URLs are **not**
  fetched during search. Response `{ work_id, query, candidates: [{ provider,
  provider_id, title, authors, year, overview, cover_url, score, format_hint }],
  providers_enabled, failed_providers, provider_status }`. `failed_providers`
  names providers whose request failed; `provider_status` records each
  provider's outcome (`ok`, `error`, candidate count) — e.g. Hardcover without
  a token reports `missing_api_key` there instead of failing.
  `providers_enabled: false` means no enabled provider applied to the query —
  point the admin at Settings. Search failures are reported without leaking
  upstream bodies.
- **Apply = review queue:** `POST /api/v1/read/works/{id}/identify/apply`
  (`write:progress` + CSRF) with `{ provider, provider_id, title?, overview?,
  year?, cover_url?, tags?, authors? }` validates (`provider_id` 1–128 chars;
  `title` 1–512 if given; `overview` ≤ 8000; `year` 1000–2999; `cover_url`
  `http(s)` ≤ 2048; ≤ 60 tags, each ≤ 100 chars; ≤ 16 authors, each ≤ 100
  chars) and **enqueues a pending review item; the work is not changed yet**.
  The response is
  `{ work, applied: false, queued_for_review: true }` and the activity log
  records `metadata.identify`.
- **Review queue (admin):**
  - `GET /api/v1/admin/metadata/queue?status=&limit=` (`admin` scope;
    `limit` 1–200, default 100) → `{ items, pending }`; pending items sort
    first, then newest; `status` filters (`pending`/`approved`/`rejected`).
  - `POST /api/v1/admin/metadata/queue/{id}/approve` (admin + CSRF; `409` if
    the item is not pending) applies the queued candidate: title + sort title,
    overview, year, authors, tags (the candidate's tags replace the work's when
    present), `palette_seed` from the downloaded cover, and `metadata_json`
    (`metadata_source`, `provider_id`, `identified_at`). The candidate cover
    URL is fetched only if it is `http(s)` and only through the strict
    SSRF-safe client; if the fetch is blocked or fails, **metadata is still
    applied**, the cover is skipped, a `metadata.cover` warning is logged, and
    the response is `{ work, applied: true, queued_for_review: false }`.
  - `POST /api/v1/admin/metadata/queue/{id}/reject` (admin + CSRF; `409` if not
    pending) marks the item rejected and returns `{ ok: true }`; the work is
    unchanged.
  - Both actions log an activity entry (`metadata.apply` / rejection) with the
    acting admin and the works' library (never URLs beyond safe messages).
- **Review, locks and auto-match (parity subset with Luthesca; see
  `docs/metadata-review.md` §6 for the exact gap matrix):**
  - `GET /api/v1/admin/metadata/review` lists pending candidates;
    `GET .../review/{work_id}` shows one work's candidates;
    `POST .../review/{work_id}/dismiss` rejects all pending candidates for a
    work (idempotent).
  - `GET|PATCH /api/v1/admin/metadata/locks` reads/sets whole-work
    *Do Not Match* locks (`{ work_ids, locked }`); locks persist in
    `metadata_json.do_not_match` across rescans and are skipped by auto-match.
  - `POST /api/v1/admin/metadata/match` starts a background match job
    (`MetadataMatchRequest { work_id?, library_id?, limit? }` → `{ job_id,
    works }`; progress via SSE `job_progress` and
    `GET .../match/{job_id}`). It uses the same series-aware query and matcher
    as identify, deduplicates equal normalized titles across providers
    (cross-provider consensus) and auto-accepts only unambiguous matches;
    auto-accept fills missing `overview`/`year`/`authors` and fetches the cover
    through the strict SSRF-safe client, but **never overwrites an existing
    title**. Works with `metadata_source` already set or `do_not_match` are
    skipped; no enabled provider or no eligible work returns `409`.
  - Not implemented (tracked in `docs/metadata-review.md` §10/§11): the full
    Luthesca auto-match worker (scan hook/scheduler, persistent queue, rate
    governor backoff, ambiguous auto-enqueue), provider ping/health endpoint,
    per-field locks, and identify/review/auto-match Web UI.
- **Security:** provider base URLs and AO3/translation endpoints are the only
  operator-configurable allowlisted authorities; every candidate-provided URL
  (cover images) is untrusted input and must pass the strict `SafeHttpClient`
  policy (public IPs only, per-hop redirect re-validation, byte caps, image
  magic-byte sniffing; never SVG served as a cover).

---

## 13. Security Posture

- **Transport:** run behind a TLS-terminating reverse proxy and keep
  `secureCookies = true`; bind `127.0.0.1` (default) unless the host is on a
  trusted LAN and `openFirewall` is intentional. The server speaks plain HTTP.
- **Headers (every response, via one middleware):**
  `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'`,
  `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`,
  `Referrer-Policy: same-origin`, `Permissions-Policy: camera=(), microphone=(), geolocation=(), payment=()`,
  `Cross-Origin-Resource-Policy: same-origin`. API responses are
  `Cache-Control: no-store`; media/artwork/page/asset responses set their own
  validators (`ETag`/`304`) and caching headers. No inline scripts, inline
  styles, external origins or `@import` are allowed by the Web Shell.
- **SSRF-safe external fetch:** all outbound HTTP for metadata, artwork, AO3
  and translations uses `vundabar_metadata::http_safe::SafeHttpClient`:
  DNS/IP validation against private/loopback/link-local/metadata ranges,
  per-hop redirect re-validation, IP pinning, byte caps before buffering, and
  magic-byte image sniffing. Loopback/private provider endpoints require the
  explicit `allow_private_provider_endpoints` operator opt-in (§11/§12); even
  then only the configured authority is allowlisted, never arbitrary URLs.
- **Secret handling:** passwords are Argon2id hashes; session/API-key tokens
  stored as SHA-256 hashes; CSRF tokens random; AO3 cookies and translation API
  keys AES-256-GCM encrypted with the `0600` `data_dir/ao3.key`; `SecretString`
  redacts in `Debug`/`Display` and zeroizes on drop. Logs, error envelopes,
  activity messages and API DTOs never contain raw cookies, tokens, keys or
  password material. API key tokens are shown exactly once at creation.
- **RBAC/ACL:** enforced in every handler through shared `auth::acl` /
  `watch::access` / `read::access` helpers; admin routes use the `AdminUser`
  extractor (admin role + `admin` scope). Cookie mutations require CSRF;
  Bearer keys are scope-checked and CSRF-exempt by design.
- **Uploads/SVG/XSS:** reflowable content (EPUB/FB2/HTML/DOCX/AO3/translated
  HTML) is sanitized server-side (scripts, event handlers, external refs
  removed; SVG resources sanitized with XML attribute preservation) before it
  is cached or served; resources are served same-origin with `nosniff`.
  Cover/artwork endpoints never serve SVG.
- **Backups** contain password hashes and encrypted secrets: keep
  `data_dir/backups` and `data_dir/ao3.key` private (mode 0600/0700) and
  encrypted at rest.
- **Logs:** `VUNDABAR_LOG` controls verbosity; logs go to stderr/journald.
  Startup tracing prints only phase names and timings.
- **Network exposure checklist:** bind loopback + reverse proxy; firewall only
  the proxy; `secureCookies=true`; strong admin password; least-privilege
  member ACLs; scoped API keys; `allow_private_provider_endpoints=false`
  unless using local providers; keep `ao3.key` and backups protected; run under
  the NixOS module's read-only media sandbox or equivalent.

---

## 14. Quality Gates

All gates run in the pinned dev shell. From the repo root:

```sh
nix develop -c bash scripts/check-all.sh             # full gate
nix develop -c bash scripts/check-all.sh --no-visual # fast (skip Chromium audit)
nix develop -c bash scripts/check-all.sh --strict    # a SKIP counts as failure
```

Gates (see the script header for all flags: `--only LIST`, `--no-tests`,
`--build-wasm`, `--fail-fast`, `--verbose`, env `VUNDABAR_AUDIT_BASE_URL`,
`VUNDABAR_AUDIT_ARGS`, `VUNDABAR_WASM`):

| Gate | Command / check |
| :--- | :--- |
| `fmt` | `cargo fmt --all --check` |
| `clippy` | `cargo clippy --all-targets -- -D warnings` (workspace lints include `unwrap_used`/`todo`/`dbg_macro` deny) |
| `js` | `node --check` on every `web/js/**/*.js` and `scripts/*.mjs` |
| `test` | `cargo test --workspace` |
| `modularity` | `scripts/check-modularity.sh`: hand-maintained files `< 800 LOC`, no `.unwrap()/.expect()/panic!` in non-test Rust, no secret leaks |
| `wasm` | `scripts/check-wasm-size.sh`: gzipped `vundabar_wasm` `< 350 KiB` (builds via `scripts/build-wasm.sh` if missing) |
| `visual` | `node scripts/visual-audit.mjs`: headless Chromium audit of routes, viewports, dark/light, focus, dialogs, offline/reconnect, 200% zoom; artifacts under `.nix-state/visual-audit/` (summary.json + screenshots) |

Individual gates: `nix develop -c bash scripts/check-modularity.sh`,
`nix develop -c bash scripts/build-wasm.sh`,
`nix develop -c bash scripts/check-wasm-size.sh`,
`nix develop -c node scripts/visual-audit.mjs`,
`nix develop -c cargo test --manifest-path server/Cargo.toml --workspace`.

Benchmark: `bash scripts/bench.sh` (see [benchmarks.md](benchmarks.md)) writes
`.nix-state/benchmarks/report-<UTC>.json` + `report.json` and prints a
markdown summary; exit 0 = all budgets pass, 1 = budget failure, 2 = tooling /
artifact missing.

`nix flake check` evaluates the NixOS module hardening contract and the
packages; `nix build .#server` / `nix build .#wasm-assets` produce reproducible
artifacts from the source allowlist (`server/nix/source.nix` excludes local
reference clones, build outputs and caches).

---

## 15. Hardware, Performance & Sizing

Budgets verified by [benchmarks.md](benchmarks.md):

| Budget | Target | How it is verified |
| :--- | :--- | :--- |
| WASM payload (gzip) | `< 350 KiB` (358,400 bytes) | `scripts/check-wasm-size.sh` / `scripts/bench.sh` |
| Fixed-page reader bitmap ring | `< 150 MiB` (157,286,400 bytes) | code default `128 MiB` in `web/js/readers/worker_ring.js` + `tests/web/worker_ring.test.mjs` (worker-enforced LRU cap) |
| Virtual grid columns | `2–6` responsive columns | `vundabar-wasm` `MIN_COLUMNS`/`MAX_COLUMNS` + `web/js/core/wasm.js` `columnsForWidth` clamp |
| `moontier` cold scan | `< 2 minutes` | `scripts/bench.sh` (read-only sshfs library; see benchmarks for measured time and conditions) |
| Read-only roots | zero writes during scans | marker + `find -newer` in `scripts/bench.sh` |

Sizing notes:

- **Disk:** `library.db` holds catalog + user state; `media.db` and caches grow
  with artwork, pages, chapters, trickplay and translation cache. `cache_dir`
  can be pruned safely (caches regenerate); `data_dir` is the source of truth.
- **Memory:** SQLite page cache + WAL, search index (bounded by
  `search_index_budget_mib`, default 64 MiB), artwork/page buffers and HLS
  transcode child processes. The Web Shell's fixed-page reader ring is bounded
  in the browser (128 MiB default, < 150 MiB hard budget) and spills nothing to
  the server beyond cached page images.
- **CPU:** scans are discovery/stat-bound with probe work on bounded worker
  pools (Watch: up to `min(16, cores)` concurrent `ffprobe` workers in a
  continuous pool with persistence overlapped as results land; override with
  `VUNDABAR_PROBE_CONCURRENCY=1..64` — a wide pool matters on latency-bound
  network filesystems such as sshfs/SMB/NFS. Read: format extraction in
  `spawn_blocking`); HLS transcode is the heavy path (bounded to 4 concurrent
  stream-copy/audio-remux or 2 concurrent video-encode sessions; the FFmpeg
  child is parked after 90 s without a segment request while session metadata
  lives for 30 min; hardware via `hwTranscode` + `renderDevice`, otherwise
  software). The full-timeline VOD runner sends `SIGSTOP`/`SIGCONT` around a
  ~90 s ahead runway and prunes segments >8 behind the playhead, so
  `transcode_dir` stays bounded for multi-hour remuxes.
  Trickplay generation is bounded (2 concurrent queue slots) and disabled
  unless a library opts in (`options.trickplay_enabled: true`); sprite sheets
  are 5×5 tiles of 320×180 JPEG at a 10 s interval.
- **fsync batching:** default 20 s trades at-most-20 s of acknowledged writes
  for far fewer fsyncs; set `fsync_interval_secs` lower for stricter durability
  on power loss. Clean shutdown always checkpoints.
- **Network/FUSE media:** scanning an sshfs library pays network latency per
  stat/open; keep the mount up and expect longer scans than local NVMe. The
  benchmark's moontier numbers are specific to this workstation (16 threads,
  sshfs mount) — see [benchmarks.md](benchmarks.md).

---

## 16. Upgrade & Downgrade Notes

- **Schema migrations are embedded** in the binary
  (`server/migrations_library/`, `server/migrations_media/`); at open, the
  server applies pending migrations transactionally and records them in
  `_migrations`. There is no external migration tool. Always **export a
  backup before upgrading** (Admin → Backup or `POST /api/v1/admin/backup/export`)
  and copy `data_dir/ao3.key` if you rely on encrypted secrets.
- **Builds are pinned:** `server/Cargo.lock` pins crates; `flake.lock` pins
  nixpkgs and the toolchain. `nix build .#server` rebuilds deterministically
  from the source allowlist. Bump `flake.lock` intentionally (`nix flake
  update`) and re-run `scripts/check-all.sh`.
- **Upgrade procedure (NixOS):** export backup → update the flake input →
  `nixos-rebuild switch --flake .#media` → check `systemctl status vundabar`
  and `journalctl -u vundabar`; the new binary migrates the DBs on start.
  Local/package: replace the binary, restart, watch startup trace/logs.
- **Rollback:** the server does not auto-downgrade databases. To roll back to
  an older binary, stop the service, restore the pre-upgrade `library.db`
  backup (`POST .../backup/restore` won't work if the old binary cannot open
  the new schema; replace the DB file while stopped) and the matching
  `media.db`/caches if you kept them. Keeping a copy of `data_dir` before
  upgrades is the simplest rollback.
- **Downgrade caveat:** older binaries may reject newer schema/version rows;
  restore the matching backup instead of pointing an old binary at a migrated
  DB.
- **Config compatibility:** `env.yaml` keys are stable; unknown keys are
  ignored by `serde` (default), so a newer config with extra keys may still
  load on an older build — verify with `nix run .#localLibTest` or a health
  check. Declarative libraries are reconciled at every boot (adds/updates and
  prunes removed names — review before switching configs so you do not remove
  libraries unintentionally; catalog rows persist unless the library is
  deleted).
- **Production build:** `nix build .#server` (release, LTO) is the supported
  artifact; `scripts/bench.sh --release` builds and measures the release
  profile.

---

## 17. Troubleshooting

| Symptom | Likely cause | Fix |
| :--- | :--- | :--- |
| `bind 127.0.0.1:8097: Address already in use` | Another process (or a previous server) owns the port | Stop it (`systemctl stop vundabar`, kill the stray process) or change `bind`/`VUNDABAR_BIND_ADDR`. `ss -ltnp | grep 8097`. |
| Startup exits with `configuration error: ...` | Invalid `env.yaml` / env override / missing library root / storage inside a root | Read the message; fix the path or value; `VUNDABAR_STARTUP_TRACE=1` prints phase progress; validate with `nix run .#localLibTest` or `POST /api/v1/admin/libraries/validate`. |
| `root_path is not an absolute path` / `not_found` / `not_readable` | Admin path validation or boot validation | Use an absolute path to an existing readable directory; ensure the service user can traverse parents (NixOS: `ReadOnlyPaths`/`BindPaths` cover roots; check `ProtectHome`). |
| `storage_overlap` / `root_overlap` on save | Storage dir inside a library root, or root equals/contains/is inside another library root | Move `data_dir`/`cache_dir`/`transcode_dir` outside all media roots; use non-overlapping library roots (or a parent library instead of nested ones). |
| Scan fails immediately or shows `failed` | Root disappeared/unmounted, permissions, or scanner error | Check `GET /api/v1/admin/scans` + activity log; ensure the mount is up and readable; re-run. Cancelled scans end `cancelled`. |
| Scan appears to hang on a large/sshfs library | Network/FUSE latency, `ffprobe` per file, many files | Let it run; watch `scan_progress` (`files_done/files_total`); cancel via Admin/`POST /api/v1/admin/scan/cancel`; re-run — incremental scans skip unchanged files. Raise `VUNDABAR_PROBE_CONCURRENCY` (e.g. 16–32) for sshfs/SMB/NFS. `scripts/bench.sh` time-boxes and cancels over-budget scans. |
| Playback falls back or fails with 503 | `ffmpeg` not on `PATH` for the server (`HLS`/remux/subtitles/trickplay) | Use the Nix package (wraps `runtimeDeps`) or install ffmpeg; `which ffmpeg` as the service user; check journald for `transcode` errors. Direct-play of browser-friendly MP4/WebM does not need ffmpeg. |
| `WASM`/`/wasm/*` 404 or UI degrades | `vundabar-wasm/pkg` was not built when the server binary was compiled | `bash scripts/build-wasm.sh` then `cargo build -p vundabar-server` (assets are embedded at compile time via `build.rs`); for the Nix package `nix build .#server` builds WASM as a dependency. |
| `permission denied` writing `data_dir`/`cache_dir`/`transcode_dir` | Service user cannot write the directory | NixOS module creates them (`0700`/`0750` owned by `vundabar`). Manual: `chown -R vundabar:vundabar` or run as the owning user. `/tmp` files created by another user are not reused. |
| `database is locked` / busy during heavy writes | Long exclusive operation or external tool holding the DB | Avoid `sqlite3` writes against live DBs; the server uses WAL + busy timeouts. Stop the server before manual DB edits; restore from backup if corrupt. |
| WAL files large (`library.db-wal`, `media.db-wal` huge) | Normal during heavy writes before a fsync/checkpoint window; large WAL if long-running with constant writes | Expected between checkpoints; a clean `SIGTERM`/`SIGINT` TRUNCATE-checkpoints (verify `shutdown_complete` in startup trace). `PRAGMA wal_checkpoint(TRUNCATE)` can be run while stopped if needed. |
| Web Shell shows **Offline** though the server is up | SSE disconnected (proxy buffering/timeout) | Reverse proxy must disable buffering/timeouts for `/api/v1/events` (`proxy_buffering off; proxy_read_timeout` long); the shell probes `/api/v1/health` every 5 s and reconnects SSE when healthy. Check `curl -N http://.../api/v1/events` with a session cookie. |
| `401 unauthorized` on API calls | Missing/expired session or invalid/revoked Bearer key | Sign in again; re-issue the key (`vnd_...` is shown once). An invalid Bearer is a hard 401 (never silently downgraded to cookie auth). |
| `401 invalid_csrf` on cookie mutations | Missing/mismatched `X-CSRF-Token` header | Send the session's CSRF token (from `/auth/me`, `/auth/status`, or the `vundabar_csrf` cookie) in the `X-CSRF-Token` header; Bearer keys are exempt. |
| `403 forbidden` for a member on a library/item | Per-library ACL not granted (or scope missing on an API key) | Grant the library in Admin → Users & ACLs (or `PATCH /admin/users/{id}` `library_ids`); check key scopes. |
| `422 validation_failed` / `400` envelopes | Bad input, invalid path, unknown kind/space, bad JSON body | Read `error.code`, `error.message`, `error.details` (fields); API reference in [api.md](api.md). |
| `503 service_unavailable` on AO3/translation | AO3 disabled/unreachable/no session; provider unreachable; loopback provider blocked; HLS warming up | Check Admin settings (`ao3.enabled`, provider endpoint), network, and `allow_private_provider_endpoints` for local providers; HLS warming returns retry hints — the player retries. |
| Port/URLs wrong behind a reverse proxy | Host/forwarded headers / cookies | Proxy `/` (assets + API + SSE) to `127.0.0.1:8097`; keep one origin; set `secureCookies=true` behind HTTPS; don't rewrite `Path`/cookies. |
| NixOS: media under `/home` invisible | `ProtectHome=true` without a read-only bind | Add the root to `libraries[].rootPath` or `libraryRoots` — the module binds it read-only. |
| NixOS: service can't read a root | Permissions for `vundabar` user; SELinux/AppArmor (not used by module) | Ensure `vundabar` can traverse/read the root (`namei -l`), or add `libraryRoots`; check `systemctl cat vundabar`. |
| `cargo`/`nix` fails with cache errors | Sandboxed shell without writable Nix cache | Prefix `XDG_CACHE_HOME="$PWD/.nix-cache" XDG_STATE_HOME="$PWD/.nix-state" NIX_CONFIG='eval-cache = false'`. |

---

## 18. FAQ

**Do I have to use Nix?** The supported build and NixOS module are Nix-first;
the server is a Linux binary and can be built with `cargo build --release`
inside the pinned toolchain. Runtime helpers (`ffmpeg`, `mutool`, `ddjvu`,
`fd`, `unrar`) must be on `PATH` for full functionality. Use the module or
replicate its systemd hardening manually.

**Why are my declarative libraries not scanned automatically?** Declarative
entries are upserted at boot only; this keeps boots fast and predictable.
Trigger scans from Admin or schedule the `library_scan` task. The first scan
populates items/works; later scans are incremental.

**Can I edit or delete a declarative library in the Admin UI?** No — declarative
rows are read-only over HTTP (`403 declarative_library_read_only`). Edit
`env.yaml`/the NixOS config and restart; removed names are pruned at boot.
Use imperative libraries (`imperativeLibraries = true`) for UI-managed roots.

**What happens if I delete a library or a media file?** Deleting an imperative
library removes its DB rows (cascades catalog/user state for that library) and
never touches files. Removing media files: the next scan prunes rows whose
paths are confirmed missing; artwork/page/trickplay caches for removed entries
are cleaned by `cache_cleanup`.

**Where are the files I should back up?** `data_dir/library.db` (export via
the UI/API), `data_dir/ao3.key` if you use AO3/translation API keys, and
optionally `media.db` to avoid re-rendering caches. `cache_dir` and
`transcode_dir` are disposable.

**I restored a backup and AO3/translation keys are gone.** The `ao3.key` was
not in the backup (it lives beside it in `data_dir`). Restore the key file or
re-enter the cookies/API keys.

**Does the server write thumbnail/artwork files into my media folders?** No.
Artwork, pages, chapters, trickplay, subtitles and HLS segments all go under
`cache_dir`/`transcode_dir`; library roots are never written (and are
read-only under the NixOS module). `scripts/bench.sh` asserts zero files newer
than a pre-scan marker.

**Where do the player runtime assets come from?** The pinned `hls.js` 1.7.5
and `jassub` 2.5.39 (libass WASM + module worker) files are fetched by Nix
(`web-vendor-assets`, fixed tarball SHA-256), embedded in `vundabar-server`
and served same-origin under `/vendor/`; no CDN or runtime network access is
needed. `nix build .#web-vendor-assets` exposes the staged set and
`nix develop` mirrors it into `.nix-state/vendor` for plain `cargo` builds.
The strict CSP is unchanged (`worker-src 'self'`, `script-src 'self'
'wasm-unsafe-eval'`, `connect-src 'self'`); do not add `'unsafe-eval'`.

**Can members see each other's progress/bookmarks?** No. Progress, likes,
collections, bookmarks, annotations, AO3 sessions and translation prefs are
per-account. Admins can see aggregate counts in the overview but not members'
private reading/playback positions.

**Can I expose the server to the internet directly?** Prefer a reverse proxy
with TLS and `secureCookies=true`; set strong admin credentials, keep API keys
scoped, leave `allow_private_provider_endpoints=false`, and consider keeping
`bind=127.0.0.1`. There is no built-in rate limiter for login beyond Argon2
cost; enforce proxy-level rate limits if exposed.

**Where do I report/log a bug?** Capture `journalctl -u vundabar` (or the bench
server log), the `/api/v1/health` + `/api/v1/meta` output, the failing request
(without secrets/cookies) and the `git_rev`; run `scripts/check-all.sh` and
`scripts/bench.sh` to attach current evidence.

---

## 18. Isolated External Bridge (`services.vundabar.externalBridge`)

> For full architecture diagrams, option tables, Cloudflare Tunnel + Caddy setup,
> exposed/blocked routes, and troubleshooting, see
> **[docs/external-bridge.md](external-bridge.md)**.

To safely expose a narrow read/playback API to remote clients without exposing
`vundabar-server`, its admin/auth/AO3 surface, or C/C++ media parsers to the
internet, enable the 3-tier privilege-separated external bridge:

```
Internet / Nginx -> /run/vundabar-external/http.sock
  -> vundabar-external (UID: vundabar-ext, pure Rust, PrivateNetwork=true)
  -> /run/vundabar-bridge/ext.sock (SO_PEERCRED)
  -> vundabar-internal (UID: vundabar-int, pure Rust, PrivateNetwork=true, AF_UNIX only)
  -> /run/vundabar-server/internal.sock (SO_PEERCRED)
  -> vundabar-server (UID: vundabar, internal_rpc_allow_subprocesses=false)
```

### Enabling on NixOS

```nix
services.vundabar.externalBridge = {
  enable = true;
  listenMode = "unix";      # default: keeps PrivateNetwork=true on edge
  proxyGroup = "nginx";     # grants Nginx access to /run/vundabar-external/http.sock
  allowWrites = false;      # default read-only; set true to allow progress sync
  allowSubprocesses = false; # default cache/direct-play only (no ffmpeg/unrar/mutool/ddjvu)
  allowAdmin = false;       # set true to expose /api/v1/admin/* to opted-in admin keys
};
```

### External API Keys & Emergency Kill-Switch

- By default (`allowAdmin = false`), only **member** accounts may mint API
  keys with `"allow_external": true`, and `"admin"` scope is rejected at
  creation time (`422`), inside `vundabar-server`'s internal RPC auth handler,
  and inside `vundabar-internal`.
- When `allowAdmin = true` is set across the bridge (`services.vundabar.externalBridge.allowAdmin = true`),
  **admin** accounts may also mint `"allow_external": true` keys carrying the
  `"admin"` scope to manage `/api/v1/admin/*` remotely. Member keys still
  cannot hold `"admin"`.
- Existing API keys default to `allow_external = 0` (LAN-only).
- Emergency revocation of all external keys (preserving LAN keys):
  `DELETE /api/v1/admin/api-keys/external` (admin session + CSRF or admin key).

### Nginx Reverse Proxy Snippet

Expose only the edge Unix socket on a dedicated API subdomain, keeping the
main Web Shell and Admin dashboard on Tailscale/LAN:

```nginx
location / {
  proxy_pass http://unix:/run/vundabar-external/http.sock;
  proxy_set_header X-Real-IP $remote_addr;
  client_max_body_size 64k;
  proxy_buffering off;
}
```
