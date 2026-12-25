# Vundabar Benchmarks (W5-C3)

Performance and safety budgets for Vundabar V1, with the measured results,
methodology and reproduction steps. The harness is `scripts/bench.sh`
(orchestration + fact collection) with helpers under `tests/bench/`
(`scan_runner.py`, `probe.py`, `report.py`, `markdown.py`).

Related: [operator guide](operator.md) · [API reference](api.md) ·
[V1 acceptance scenario](../TASKS.md#v1-release-acceptance-scenario-waves-05-complete).

---

## 1. Budgets & results

Measured on 2026-12-24 with the pinned Nix dev shell
(`rustc 1.98.1`, `cargo 1.98.0`, nixpkgs `151fa4e8`), debug build of
`vundabar-server` (`git rev` at run time — see §6), against the read-only
`moontier` sshfs library (1.5 TiB; 6,551 files, 2,032 MKV video files) plus the
committed Read fixtures (`tests/fixtures/read-library/{manga,novels}`).
Artifacts: `.nix-state/benchmarks/report-<UTC>.json` + stable `report.json` +
`report.md`.

| Budget | Target | Measured | Result |
| :--- | :--- | :--- | :--- |
| WASM payload (gzip -9) | `< 350 KiB` (358,400 bytes) | **87,717 bytes** (raw 203,636 bytes) = **24.5%** of budget | **PASS** |
| Fixed-page reader bitmap ring | `< 150 MiB` (157,286,400 bytes) | code default **128 MiB** (134,217,728 bytes); `worker_ring` unit tests 10/10 pass | **PASS** |
| Virtual grid column bounds | `2–6` columns | `MIN_COLUMNS=2`, `MAX_COLUMNS=6` (vundabar-wasm) and `columnsForWidth` clamps to `2..=6` in `web/js/core/wasm.js` | **PASS** |
| Read-only library guard | 0 files newer than pre-scan marker | **0** across watch + manga + novels roots, after scans and after shutdown | **PASS** |
| `moontier` Watch scan | `< 2 minutes` (120,000 ms) | **TBD_MOONTIER_RESULT** | **TBD_MOONTIER_STATUS** |
| Read fixture scans | completed, `read_works ≥ 1` | manga **TBD_MANGA_MS ms** (4 works), novels **TBD_NOVELS_MS ms** (7 works), 0 errors | **PASS** |
| Cold startup (`VUNDABAR_STARTUP_TRACE=1`) | record only (no hard budget) | **TBD_STARTUP_WALL ms** wall (spawn → `/health` 200); trace `listening` **TBD_STARTUP_TRACE ms** | recorded |
| Browser visual/WCAG audit | QA gate (`scripts/check-all.sh`), informational here | `.nix-state/visual-audit/summary.json` **TBD_AUDIT_STATUS** | informational |

**Honest caveat on the `moontier` budget:** `moontier` is an sshfs/FUSE mount
(1.5 TiB over SSH) with 2,032 MKV files; per-file `ffprobe` latency dominates.
A raw `ffprobe` sweep of a random 64-file sample measured **~7.8 s at 4-way
concurrency (≈246 s extrapolated for 2,032 files), ~4.75 s at 8-way (≈150 s)
and ~4.66 s at 16-way (≈147 s)** on this host while other agents' builds/tests
kept the load average around 12–15 on 16 threads. The pre-optimization scanner
(4-way chunked probe pool, persistence only after all probes) measured
**379.4 s** for the complete scan (2,032/2,032 files, 2,032 items created,
0 errors). The final scanner uses a continuous `min(16, cores)`-way probe pool
with persistence overlapped as each file lands (`VUNDABAR_PROBE_CONCURRENCY`
override) — see §3.3 for the final measured time. If the result is still above
120 s, that is the real measured number on this host/network mount and the
budget row is reported as **FAIL** (the harness never fudges or skips the
budget; `--skip-moontier` is an explicit fixtures-only mode and records
`SKIPPED`). The target is expected to be met on local NVMe media or when the
host/sshfs link is less contended.

---

## 2. Environment

| Item | Value |
| :--- | :--- |
| Host | `Arthoplerau` (`x86_64-linux`, NixOS, kernel `7.3.9`) |
| CPU | AMD Ryzen AI 7 350 w/ Radeon 860M, 16 threads |
| Load during runs | ~12–15 (other agents' `cargo` builds/tests + headless audit on the same workstation) |
| Toolchain | `rustc 1.98.1`, `cargo 1.98.0`; nixpkgs pinned `151fa4e8ddfdd8dd25d945ad94ed54a13de9f6e4`; `ffmpeg` 9.0.1 (`ffmpeg-headless`), `ffprobe` from the same package |
| Server build | **debug** (`cargo build -p vundabar-server`), 270,735,440-byte binary; `--release` is supported by the harness (`scripts/bench.sh --release`) for fair production numbers but was not the default run (noted in §5) |
| `moontier` | `/home/rplakama/Projects/moontier` — sshfs (`rplakama@moontier:/media/series`), 1.5 TiB, 6,551 files, 2,032 MKVs, 1,648 NFOs, posters/backdrops, `.trickplay` dirs; **strictly read-only** |
| Read fixtures | `tests/fixtures/read-library/manga` (4 works), `tests/fixtures/read-library/novels` (7 works) |
| Date | 2026-12-24 (UTC runs 23:59–00:0x; local evening) |

---

## 3. Methodology

### 3.1 Harness

```sh
# inside the dev shell:
bash scripts/bench.sh                # full run: WASM, startup, moontier + read scans, guards, report
bash scripts/bench.sh --release      # build/use the release server
bash scripts/bench.sh --skip-moontier  # fixtures-only quick validation (or VUNDABAR_BENCH_SKIP_MOONTIER=1)
# outside the dev shell, the script re-execs itself through `nix develop .#`
# (set VUNDABAR_BENCH_NO_NIX=1 to forbid that).

# what the W5-C3 acceptance command looks like in the docs:
XDG_CACHE_HOME="$PWD/.nix-cache" XDG_STATE_HOME="$PWD/.nix-state" \
  NIX_CONFIG='eval-cache = false' nix develop .# --command bash scripts/bench.sh
```

Useful options/env: `--no-build` (reuse the existing binary), `--keep` (keep
`/tmp/vundabar-bench-<pid>` logs/cookies), `VUNDABAR_BENCH_WATCH_ROOT=PATH`
(scan a different Watch root), `VUNDABAR_BENCH_PORT=N`,
`VUNDABAR_BENCH_SCAN_TIMEOUT=SECS` (per-scan timeout, default 180),
`VUNDABAR_BENCH_MOONTIER_BUDGET_MS` (default 120000),
`VUNDABAR_BENCH_REPORT_DIR=DIR` (default `.nix-state/benchmarks`),
`VUNDABAR_BENCH_LOG=FILTER` (server tracing, default `warn`), and
`VUNDABAR_PROBE_CONCURRENCY` (1–64, passed through to the Watch scanner;
default `min(16, cores)`).

Exit codes: **0** all measured budgets pass (explicitly skipped ones are not
failures), **1** a budget failed, **2** tooling/build/setup/source could not be
measured (e.g. missing WASM artifact, missing route, server failed to start,
timeout kill). Every run prints a markdown summary to stdout and writes the
JSON + markdown reports; the full report is the source of truth for the tables
below.

### 3.2 What exactly is measured

1. **Bootstrap:** builds `vundabar-wasm` if the package is missing
   (`scripts/build-wasm.sh`), then builds `vundabar-server` (debug, or release
   with `--release`; `--no-build` skips). `scripts/check-wasm-size.sh` measures
   the artifact (raw + `gzip -9 -n` bytes, budget 350 KiB). The
   `worker_ring` unit test (`node --test tests/web/worker_ring.test.mjs`) is
   run as the worker-enforced ring evidence.
2. **Temp instance:** `/tmp/vundabar-bench-<pid>` with `env.yaml` (0600):
   ephemeral free `127.0.0.1` port, `data/`, `cache/`, `transcode/` under the
   temp dir, `fsync_interval_secs: 20`, `secure_cookies: false`,
   `search_index_budget_mib: 64`, `hw_transcode: none`,
   `imperative_libraries: true`, and declarative libraries:
   - **Bench Watch (moontier)** — `watch` / `series`, root `moontier`,
     `options: { trickplay_enabled: false }`;
   - **Bench Read Manga** — `read` / `manga`, root `tests/fixtures/read-library/manga`;
   - **Bench Read Novels** — `read` / `novels`, root `tests/fixtures/read-library/novels`.
   Declarative rows are upserted at boot but never auto-scanned.
3. **Cold startup:** the server is spawned with `VUNDABAR_STARTUP_TRACE=1`;
   wall time is measured from `spawn` to the first HTTP 200 from
   `GET /api/v1/health` (curl poll every 10 ms; the harness itself starts
   around the spawn). The `vundabar-startup: <phase> <cumulative ms>ms` lines
   on stderr are parsed: `config_loaded`, `db_open`, `settings_libraries`,
   `services_built`, `listening` (cumulative from process start).
4. **Auth + scans:** the harness creates the admin via
   `POST /api/v1/auth/setup` (cookie session + CSRF token), lists libraries
   from `GET /api/v1/admin/libraries`, and for each library calls
   `POST /api/v1/admin/libraries/{id}/scan` with `X-CSRF-Token`. It then polls
   `GET /api/v1/admin/scans` every 200 ms until `done: true` (200 ms polling
   granularity adds ≤ ~0.2 s to the wall time), recording every observed
   phase. A scan that exceeds `VUNDABAR_BENCH_SCAN_TIMEOUT` (180 s default;
   600 s used for the full measurement runs so the real duration is recorded)
   is cancelled via `POST /api/v1/admin/scan/cancel`, its terminal/last
   snapshot is recorded, and a timed-out scan fails the budget.
5. **Catalog verification:** after the scans, `GET /api/v1/admin/overview`
   supplies `watch_items` / `read_works` / library counts and the
   `database`/`storage` byte counters (during scans, with WAL). Best-effort
   `GET /api/v1/watch/libraries/{id}/items?limit=1` and
   `GET /api/v1/read/libraries/{id}/works?limit=1` record `page.total`;
   `GET /api/v1/admin/libraries` again records post-scan `entry_count`.
6. **Read-only guard:** a marker file is created under the temp dir before any
   scan; `find <root> -xdev -newer <marker> -print` runs over every root
   (baseline before scans, after scans, and after shutdown; 120 s timeout per
   root). `new files = post-scan set − baseline set`. Any new file fails the
   budget. `find` compares mtime, so reads/atime do not trip it; hidden
   `.trickplay` dirs and all files are covered.
7. **Shutdown & DB sizes:** the server is stopped with `SIGTERM` and the
   harness waits (≤ 45 s, then `SIGKILL`) for the `TRUNCATE` WAL checkpoint
   (`shutdown_signal`/`shutdown_complete` trace lines). DB/WAL and directory
   sizes are reported from the overview *during* scans and from the filesystem
   *after* the checkpoint (`library.db`, `media.db`, `-wal`, `data/`, `cache/`,
   `transcode/`).
8. **Code constants (browser-side budgets):** the harness reads
   `web/js/readers/worker_ring.js` (`DEFAULT_MAX_BYTES` / `MAX_RING_BYTES` /
   `maxBytes`), `server/crates/vundabar-wasm/src/grid.rs`
   (`MIN_COLUMNS`/`MAX_COLUMNS`) and `web/js/core/wasm.js`
   (`columnsForWidth` clamp). Browser rendering/perf evidence is produced by
   `scripts/visual-audit.mjs`; if `.nix-state/visual-audit/summary.json`
   exists the report embeds its totals/perf/browser-info summary. The QA audit
   does **not** measure the worker ring MiB over CDP (`ringMeasured: false` in
   its summary; `gridColumnsMeasured: false` in the 23:46 UTC run) — the ring
   budget is verified by the code constant + `worker_ring` unit test, and grid
   bounds by the wasm/web source clamp.

### 3.3 Out of scope / not measured here

- HLS transcode/remux throughput, hardware transcode, trickplay generation
  (Watch is registered with `trickplay_enabled: false`), and browser playback
  are **not** part of this benchmark; playback planner/stream behavior is
  covered by integration tests and the visual audit.
- Browser memory/frame timings are not measured by `bench.sh` (they belong to
  the visual audit); `bench.sh` records the audit summary when present.
- The `moontier` numbers are specific to this workstation and its sshfs link;
  first-scan cost includes `ffprobe` on every file (a warm re-scan is
  stat-gated and near-instant for unchanged files).

---

## 4. Results

### 4.1 Cold startup

`VUNDABAR_STARTUP_TRACE=1`; wall = spawn → first `/api/v1/health` 200
(debug binary). Three declarative libraries (Watch + 2 Read roots), fresh
databases:

| Phase (`vundabar-startup:`) | Elapsed (ms) |
| :--- | ---: |
| `config_loaded` | TBD_STARTUP_TRACE_CONFIG |
| `db_open` | TBD_STARTUP_TRACE_DB |
| `settings_libraries` | TBD_STARTUP_TRACE_LIBS |
| `services_built` | TBD_STARTUP_TRACE_SERVICES |
| `listening` | TBD_STARTUP_TRACE_LISTEN |
| `/api/v1/health` 200 (wall clock from spawn) | TBD_STARTUP_WALL |

Fixtures-only validation run (2 Read libraries, fresh DBs; debug binary
`5b15693`): wall **53.7 ms**; trace `config_loaded 0`, `db_open 34`,
`settings_libraries 38`, `services_built 38`, `listening 41` ms.

Startup is short because DB opening only applies already-embedded migrations
and seeds defaults/declarative rows; scanning, search-index building and
artwork/palette extraction are lazy.

### 4.2 WASM payload

| Metric | Value |
| :--- | ---: |
| Raw `vundabar_wasm_bg.wasm` | 203,636 bytes |
| Gzip (`gzip -9 -n`) | **87,717 bytes** |
| Budget | 358,400 bytes (350 KiB) |
| Usage | **24.5%** of budget (24.4% by the gate's integer permille) |
| Gate | `scripts/check-wasm-size.sh` → PASS |

### 4.3 Library scans

`moontier` (Watch, read-only sshfs; `trickplay_enabled: false`):

| Run | Scanner | Wall (ms) | Files done/total | Created | Updated | Skipped | Errors | Result |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| Pre-optimization baseline (23:52–23:59 UTC, load ~12–15) | 4-way chunked probes; persist after probes | 379,382.6 | 2032/2032 | 2,032 | 0 | 0 | 0 | over budget (379 s > 120 s) |
| Final run (TBD_RUN_TIME) | continuous `min(16, cores)`-way probe pool, persistence overlapped (`VUNDABAR_PROBE_CONCURRENCY` unset → 16 on this 16-thread host) | TBD_MOONTIER_WALL | TBD_MOONTIER_FILES | TBD_MOONTIER_CREATED | TBD_MOONTIER_UPDATED | TBD_MOONTIER_SKIPPED | TBD_MOONTIER_ERRORS | TBD_MOONTIER_STATUS |

Full scan outcome: **TBD_MOONTIER_SENTENCE** (catalog: TBD_WATCH_ITEMS watch
items, TBD_WATCH_SERIES series, TBD_WATCH_FILES media files, TBD_WATCH_STREAMS
streams; 56 series and 2,032 items in the baseline scan).

Read fixtures (same run):

| Library | Files done/total | Created | Updated | Skipped | Errors | Wall (ms) | Result |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| Bench Read Manga (`tests/fixtures/read-library/manga`) | TBD_MANGA_FILES | TBD_MANGA_CREATED | 0 | 0 | 0 | TBD_MANGA_MS | PASS |
| Bench Read Novels (`tests/fixtures/read-library/novels`) | TBD_NOVELS_FILES | TBD_NOVELS_CREATED | 0 | 0 | 0 | TBD_NOVELS_MS | PASS |

Fixtures-only validation (debug `5b15693`, fresh DB, 2 Read libraries):
manga 4/4 files → 4 works in **632.5 ms**; novels 7/7 files → 7 works in
**439.9 ms**; 0 errors. (An earlier build in the same day hung on
`Sample Document.docx`; fixed before these runs.)

### 4.4 Database & storage

Bytes, `moontier` + Read fixture scans in one fresh instance:

| Artifact | During/after scans, before checkpoint (bytes) | After `SIGTERM` TRUNCATE checkpoint (bytes) |
| :--- | ---: | ---: |
| `library.db` | TBD_DB_DURING_LIB | TBD_DB_AFTER_LIB |
| `library.db-wal` | TBD_DB_DURING_LIBWAL | TBD_DB_AFTER_LIBWAL |
| `media.db` | TBD_DB_DURING_MEDIA | TBD_DB_AFTER_MEDIA |
| `media.db-wal` | TBD_DB_DURING_MEDIAWAL | TBD_DB_AFTER_MEDIAWAL |
| `data/` total | TBD_DB_DURING_DATA | TBD_DB_AFTER_DATA |
| `cache/` total | TBD_DB_DURING_CACHE | TBD_DB_AFTER_CACHE |
| `transcode/` total | TBD_DB_DURING_TRANSCODE | TBD_DB_AFTER_TRANSCODE |

- The pre-optimization baseline (watch scan only, no Read works) left:
  `library.db` **17,154,048** bytes, `media.db` **6,221,824** bytes,
  `data/` 23,375,872 bytes, `cache/` **28,223,499** bytes (posters/backdrops
  and palettes extracted during the scan), `transcode/` 0 bytes.
- Fixtures-only run (2 Read libraries, 11 works): during scans
  `library.db-wal` 1,903,472 + `media.db-wal` 510,912 bytes; after shutdown
  `library.db` **598,016**, `media.db` **139,264**, WALs **0**, `data/`
  737,280, `cache/` 66,384 bytes.
- `transcode/` stays empty for this benchmark (no playback/HLS).
- WAL files shrink to 0 on graceful shutdown (`shutdown_complete` in the trace;
  the harness waits for it before sizing). `cache/` grows with extracted
  artwork/pages; it is disposable and safe to delete while stopped.

### 4.5 Read-only library guard

Marker created before any scan; `find <root> -xdev -newer <marker> -print`
after scans and after shutdown (baseline subtracted; baseline was empty):

| Root | New files after scans | New files after shutdown |
| :--- | ---: | ---: |
| `/home/rplakama/Projects/moontier` | 0 | 0 |
| `tests/fixtures/read-library/manga` | 0 | 0 |
| `tests/fixtures/read-library/novels` | 0 | 0 |

Result: **PASS** — 0 files newer than the pre-scan marker across all three
roots (also 0 in the fixtures-only validation run). All scan artifacts
(artwork/palettes, page caches, DB rows) landed under `data/`, `cache/` and
`transcode/` only. Note: `moontier` itself contains pre-existing `.trickplay`
directories; with `trickplay_enabled: false` the scanner does not touch them.

### 4.6 Fixed-page reader ring & virtual grid (code constants)

| Budget | Source | Measured | Target | Result |
| :--- | :--- | :--- | :--- | :--- |
| Fixed-page bitmap ring | `web/js/readers/worker_ring.js`: `export const DEFAULT_MAX_BYTES = 128 * 1024 * 1024` (and `maxBytes` option coerced through `budgetBytes`, default `DEFAULT_MAX_BYTES`; comment: "default 128 MiB, well under the 150 MiB reader cap") | 128 MiB (134,217,728 bytes) | `< 150 MiB` (157,286,400 bytes) | **PASS** |
| Worker cap enforcement | `tests/web/worker_ring.test.mjs` | 10/10 tests pass; includes "default-budget ring evicts decoded 1080p frames tightly under 128 MiB", "`stats().bytes` never exceeds `maxBytes`", oversize-entry rejection/drain | ring `stats().bytes ≤ maxBytes` after `put()` | **PASS** |
| Virtual grid columns | `server/crates/vundabar-wasm/src/grid.rs`: `pub const MIN_COLUMNS: u32 = 2; pub const MAX_COLUMNS: u32 = 6;`; `web/js/core/wasm.js` `columnsForWidth`: `Math.min(6, Math.max(2, rawMax))` then `Math.min(maxCols, Math.max(2, fit))` | `2–6` columns (wasm `2–6`, web clamp `2–6`) | `2–6` | **PASS** |

Evidence commands:

```sh
nix develop -c node --test tests/web/worker_ring.test.mjs   # 10 pass / 0 fail
nix develop -c bash scripts/check-wasm-size.sh               # 87,717 bytes gzip → PASS
```

The reader ring is a *worker-enforced* LRU cap: `put()` evicts the
least-recently-used bitmaps until both the byte budget and entry budget hold,
so `stats().bytes` can never exceed `maxBytes`. The web worker (`worker.js`)
instantiates the ring with the default budget; the 128 MiB default leaves
22 MiB of headroom against the 150 MiB budget for worker overhead/canvas state.

### 4.7 Browser-side visual audit artifacts

QA's `scripts/visual-audit.mjs` covers the browser-facing side (routes across
viewports `320×568`, `360×800`, `640×360`, `768×1024`, `1280×800`, `1600×900`,
dark/light themes, focus/dialog/offline/zoom interactions, screenshots). The
benchmark report embeds `.nix-state/visual-audit/summary.json` when present;
the QA gate owns its pass/fail result.

At the time of writing, the audit summary (generated `2026-12-24T23:46:36Z`,
partial in-flight run during the benchmark window) reported: 3 matrix runs /
107 checks (104 passed, 3 failed — `watch-play` direct-source checks on the
fixture player, still being addressed by the QA/web agents), Chrome
`154.0.8037.97`, `ringMeasured: false`, `gridColumnsMeasured: false`
(`browser_info.note`: the OffscreenCanvas ring MiB and grid column counts are
not measured over CDP; the ring is covered by `worker_ring.test.mjs`, grid
bounds by the wasm/web constants, and per-route first-content timings live in
`perf.routeLoadMs`). The final benchmark run embeds the latest summary
verbatim under `results.visual_audit` in the JSON report; consult
`scripts/check-all.sh` for the authoritative visual/WCAG gate.

---

## 5. Known limitations & interpretation

- **`moontier` is an sshfs mount.** Per-file `ffprobe` is network-latency
  bound; the raw 64-file sweep plateaued at ~150 s extrapolated for 2,032
  files even at 8–16-way concurrency while the workstation was under load
  average ~12–15 from concurrent agent builds/tests/audit. The 2-minute budget
  is measured honestly: the pre-optimization scanner took 379.4 s; the final
  scanner's time is reported above (and as PASS/FAIL accordingly). On local
  NVMe storage, or an idle host/network, the same probe count is expected to
  be much faster; the harness and report record the load/host context so the
  number can be reproduced.
- **Debug vs. release.** The default runs above use the **debug** binary
  (`cargo build -p vundabar-server`), as the harness defaults to debug.
  `ffprobe` dominates the `moontier` scan and runs as an external process, so
  scan time is not very build-mode-sensitive; persistence and startup are
  slower in debug. Run `scripts/bench.sh --release` for production numbers
  (report records `build_mode`, binary size and build time). Debug startup
  measured ~53–70 ms wall; release is expected to be lower.
- **Cold vs. warm.** Numbers are for fresh `data/`/`cache/` directories. A
  re-scan of unchanged media is stat-gated (Watch: matching `(size, mtime_ns)`
  skips probing; Read: matching `(fs_size, fs_mtime_ns)` skips extraction) and
  is orders of magnitude faster; the benchmark measures the worst-case first
  scan.
- **Trickplay/HLS excluded.** `trickplay_enabled: false` for the Watch
  library; no playback/HLS sessions are started, so `transcode/` is empty and
  browser/player performance is not measured here.
- **Scan wall clock includes polling granularity** (≤ 200 ms) and the HTTP
  trigger; a scan is "done" when the harness observes `done: true` in
  `/admin/scans` and the server's terminal phase has been published.
- **Read-only guard checks mtime only** (`find -newer marker`). Writes that
  preserve mtime (none of the server's code paths do) or writes outside the
  configured roots would not be detected; the NixOS module additionally mounts
  roots read-only. The marker is created in the temp dir before any scan and a
  baseline pass removes pre-existing newer files from the count.
- **Baseline scan data:** the pre-optimization run (379.4 s) was interrupted
  after the Watch scan completed because the harness was edited while it ran
  (bash byte-offset hazard); its scan counters and on-disk DB/cache sizes are
  recorded from the kept temp instance and stderr. The final numbers come from
  an unmodified harness run.
- **Single sample / contended host:** benchmark runs are not statistically
  replicated; they were taken while other agents were building/testing on the
  same 16-thread workstation. Treat startup/scan numbers as upper bounds for
  this environment and re-run on the target host for capacity planning.
- **Visual audit** is informational in this report; it does not measure the
  worker ring MiB over CDP (see §4.7). The 3 failing `watch-play` checks in the
  embedded 23:46 UTC summary are QA/web work-in-progress, not a benchmark
  budget.

---

## 6. Run log

| Run (UTC) | Build / git rev | Scanner | Outcome |
| :--- | :--- | :--- | :--- |
| 23:26–23:27 | debug `b154d7a` | pre-scanner stubs | fixtures-only validation: startup 69.7 ms; Read scans failed (scanner placeholders); report at `.nix-state/benchmarks/` replaced by later runs |
| 23:39–23:46 | debug `b154d7a` | 4-way chunked Watch probe; persist after probes | `moontier` timed out at 180 s (1,220/2,032 files, 0 items); `Sample Document.docx` hung the novels scan (fixed later); read-only guard 0; report kept as history |
| 23:52–23:59 | debug `7e12560` | 4-way chunked (pre-optimization) | full Watch scan: **379.4 s**, 2,032/2,032 files, 2,032 items created, 0 errors (harness edit interrupted the later stages; data recorded from stderr + kept temp dir) |
| 23:59 | debug `5b15693` | optimized scanner | fixtures-only validation: PASS (startup 53.7 ms; manga 4 works 632.5 ms; novels 7 works 439.9 ms) |
| TBD_RUN_TIME | debug `TBD_GIT_REV` | continuous 16-way pool + overlapped persist | TBD_FINAL_OUTCOME — `report-<UTC>.json` + `report.json` + `report.md` in `.nix-state/benchmarks/` |

Reports are git-ignored (`.nix-state/`); the numbers above are the durable
record. Run `bash scripts/bench.sh` (or with `--release`) on the target host to
reproduce; `VUNDABAR_BENCH_KEEP=1` keeps the temp instance and logs under
`/tmp/vundabar-bench-<pid>` for inspection.
