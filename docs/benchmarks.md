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
| `moontier` Watch scan | `< 2 minutes` (120,000 ms) | **353,331 ms** (353.3 s; 2,032/2,032 files, 2,032 created, 0 errors) | **FAIL** (over budget; see caveat below) |
| Read fixture scans | completed, `read_works ≥ 1` | manga **629.0 ms** (4 works), novels **421.9 ms** (7 works), 0 errors | **PASS** |
| Cold startup (`VUNDABAR_STARTUP_TRACE=1`) | record only (no hard budget) | **58.2 ms** wall (spawn → `/health` 200); trace `listening` **46 ms** | recorded |
| Browser visual/WCAG audit | QA gate (`scripts/check-all.sh`), informational here | full audit (`.nix-state/visual-audit/summary.json`; two independent green runs, latest at time of writing `2026-12-25T00:27:38Z`): **450 runs (284 matrix + 166 interaction) / 10,252 checks / 10,252 passed / 0 failed / 0 skipped**, 296 screenshots | informational (QA gate green; exact timestamp/timings in the artifact) |

**Honest caveat on the `moontier` budget (FAIL on this workstation):** `moontier`
is an sshfs/FUSE mount (1.5 TiB over SSH) with 2,032 MKV files; per-file
`ffprobe` latency and network round-trips dominate. Raw `ffprobe` sweeps of
random 64-file samples measured:

- sample 1 (load ~13): **P4 7.76 s** (≈246 s extrapolated for 2,032 files),
  **P8 4.75 s** (≈150 s), **P16 4.66 s** (≈147 s);
- sample 2 (load ~19): **P16 9.17 s** (≈291 s), **P24 5.69 s** (≈180 s),
  **P32 6.17 s** (≈195 s).

Three complete scans were measured end-to-end (all 2,032/2,032 files, 2,032
items created, 0 errors unless noted):

| # | Scanner | Load avg | Wall (ms) | Notes |
| :---: | :--- | :---: | ---: | :--- |
| 1 | 4-way chunked probe pool; persistence only after all probes (pre-optimization; debug `7e12560`) | 12–15 | **379,382.6** | 23:52–23:59 UTC; harness edit interrupted post-scan stages; counters/sizes from stderr + kept temp dir |
| 2 | continuous 16-way `JoinSet` pool, no chunk barrier, persistence overlapped (default; debug `5b15693` binary built 20:58 with the streaming scanner) | 17–19 | **390,810.9** | 23:59–00:06 UTC; 0 skipped, 0 errors |
| 3 | continuous **24-way** pool via `VUNDABAR_PROBE_CONCURRENCY=24` (fresh build `a38ddca` at 00:09 UTC; final source) | 17–30 | **353,330.8** | 00:09–00:15 UTC; 0 skipped, 0 errors; monitor showed ~329 s probing+overlapped persist, then ~24 s artwork/palette pass (cache grew 5→28 MB) + prune |

So the 2-minute budget is **not met on this host under concurrent load**:
the best measured complete scan is **353.3 s** (~2.9× the budget). The 16-way
pool alone did not beat the 4-way chunked run because the scan is not
probe-concurrency-bound alone: the raw probe sweep in the same load window
extrapolates to ~180–290 s at P16–P24, persistence (56k stream rows) overlaps
with probing but still competes for the same sshfs link and debug CPU, and the
per-item artwork/palette refresh reads posters/backdrops over sshfs (~24 s).
During the P24 run the load average spiked to ~27–30 from the other agents'
final builds/tests and the P24 probe pool stalled for ~60 s on a handful of
slow files (24 ffprobes busy, `files_done` flat at ~1,184→1,244 between
monitor t=164–244 s) before resuming — a quiet host would remove that stall.
`VUNDABAR_PROBE_CONCURRENCY=32` was measured only in the raw sweep (no gain
over P24: 6.17 s vs 5.69 s per 64 files); no full P32 run was attempted.
Lighter `ffprobe` flags were evaluated by the lead head-to-head on 16 moontier
files (order-balanced): `-probesize 65536 -analyzeduration 100000` averaged
0.179 s vs 0.191 s baseline (~6% only — sshfs per-file overhead dominates) and
dropped AAC profile / PGS dimensions on some files, so they are **not**
shipped; scan time is not expected to improve materially from probe flags.

The harness reports the true number as **FAIL** (it never fudges, skips or
relaxes the budget; `--fixtures-only`/`--skip-moontier` is an explicit fixtures-only mode that
records `SKIPPED`). Meeting `< 2 min` is expected to require local NVMe media,
a quieter host/link, or further scanner work (probe-flag reduction, artwork
pass batching/parallelism); treat the numbers here as the measured baseline on
this workstation, not a claim that the budget passed.

---

## 2. Environment

| Item | Value |
| :--- | :--- |
| Host | `Arthoplerau` (`x86_64-linux`, NixOS, kernel `7.3.9`) |
| CPU | AMD Ryzen AI 7 350 w/ Radeon 860M, 16 threads |
| Load during runs | ~12–30 (other agents' `cargo` builds/tests + headless audit on the same workstation; 12–15 for the P4 baseline, 17–19 for the P16 streaming run, 17–30 for the final P24 run) |
| Toolchain | `rustc 1.98.1`, `cargo 1.98.0`; nixpkgs pinned `151fa4e8ddfdd8dd25d945ad94ed54a13de9f6e4`; `ffmpeg` 9.0.1 (`ffmpeg-headless`), `ffprobe` from the same package |
| Server build | **debug** (`cargo build -p vundabar-server` in the harness): final run binary **270,319,096 bytes**, built `2026-12-25T00:09:29Z`, `sha256 84840beebc2a…`, server/worktree rev **`a38ddca`** (37 dirty files at run start); earlier runs used 20:58 build (`5b15693` embedded, worktree `808db38`, 270,735,440 bytes) and 21:03 build. `--release` is supported (`scripts/bench.sh --release`) for production numbers but was **not** run here (noted in §5) |
| `moontier` | `/home/rplakama/Projects/moontier` — sshfs (`rplakama@moontier:/media/series`), 1.5 TiB, 6,551 files, 2,032 MKVs, 1,648 NFOs, posters/backdrops, `.trickplay` dirs; **strictly read-only** |
| Read fixtures | `tests/fixtures/read-library/manga` (4 works), `tests/fixtures/read-library/novels` (7 works) |
| Date | 2026-12-24/25 UTC (runs 23:26–00:15 UTC; local evening 20:26–21:15) |

---

## 3. Methodology

### 3.1 Harness

```sh
# inside the dev shell:
bash scripts/bench.sh                # full run: WASM, startup, moontier + read scans, guards, report
bash scripts/bench.sh --release      # build/use the release server
bash scripts/bench.sh --fixtures-only   # explicit fixtures-only validation (alias --skip-moontier; or VUNDABAR_BENCH_SKIP_MOONTIER=1)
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
default `min(16, cores)` — the final run used `VUNDABAR_PROBE_CONCURRENCY=24
VUNDABAR_BENCH_SCAN_TIMEOUT=600 bash scripts/bench.sh`).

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
| `config_loaded` | 1 |
| `db_open` | 33 |
| `settings_libraries` | 39 |
| `services_built` | 40 |
| `listening` | 45 |
| `/api/v1/health` 200 (wall clock from spawn) | **54.9** |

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
| Pre-optimization (23:52–23:59 UTC, load ~12–15; debug `7e12560`) | 4-way chunked probes; persist after probes | 379,382.6 | 2032/2032 | 2,032 | 0 | 0 | 0 | over budget (379 s > 120 s) |
| Streaming P16 (23:59–00:06 UTC, load ~17–19; debug `5b15693` built 20:58, streaming scanner on disk since 20:54) | continuous 16-way `JoinSet` pool, persistence overlapped (`VUNDABAR_PROBE_CONCURRENCY` unset → 16) | 390,810.9 | 2032/2032 | 2,032 | 0 | 0 | 0 | **FAIL** (390.8 s > 120 s; scan itself completed cleanly) |
| **Final run** (00:09–00:15 UTC, load ~17–30; fresh debug build `a38ddca` at 00:09) | continuous **24-way** pool + overlapped persist (`VUNDABAR_PROBE_CONCURRENCY=24`) | **353,330.8** | 2032/2032 | 2,032 | 0 | 0 | 0 | **FAIL** (353.3 s > 120 s; scan itself completed cleanly) |

Full scan outcome (all three complete scans): **2,032/2,032 files probed,
2,032 items created, 0 updated, 0 skipped, 0 errors**; phases seen
`discovering → probing → persisting → completed`. Catalog after the run: `watch_items`
**2,032** (Watch library `entry_count` 2,032; `GET /watch/libraries/1/items?limit=1`
total 2,032), **56** series, **2,032** media files, **56,491** stream rows;
`read_works` **11** (4 manga + 7 novels; Read library `entry_count` 4 and 7).
The budget is a hard **FAIL** solely because the wall time exceeds 120 s; the
catalog itself is complete and error-free.

Read fixtures (same run):

| Library | Files done/total | Created | Updated | Skipped | Errors | Wall (ms) | Result |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| Bench Read Manga (`tests/fixtures/read-library/manga`) | 4/4 | 4 | 0 | 0 | 0 | 629.0 | PASS |
| Bench Read Novels (`tests/fixtures/read-library/novels`) | 7/7 | 7 | 0 | 0 | 0 | 421.9 | PASS |

Fixtures-only validation (debug `5b15693`, fresh DB, 2 Read libraries):
manga 4/4 files → 4 works in **632.5 ms**; novels 7/7 files → 7 works in
**439.9 ms**; 0 errors. Earlier streaming run (debug `5b15693`, 23:59): manga
428.8 ms, novels 425.5 ms. (An earlier build in the same day hung on
`Sample Document.docx`; fixed before these runs.)

### 4.4 Database & storage

Bytes, `moontier` + Read fixture scans in one fresh instance:

| Artifact | During/after scans, before checkpoint (bytes) | After `SIGTERM` TRUNCATE checkpoint (bytes) |
| :--- | ---: | ---: |
| `library.db` | 17,154,048 | 17,154,048 |
| `library.db-wal` | 4,371,352 | 0 |
| `media.db` | 6,074,368 | 6,266,880 |
| `media.db-wal` | 4,128,272 | 0 |
| `data/` total | 31,793,576 | 23,420,928 |
| `cache/` total | 28,289,883 | 28,289,883 |
| `transcode/` total | 0 | 0 |

- The pre-optimization baseline (watch scan only, no Read works) left:
  `library.db` **17,154,048** bytes, `media.db` **6,221,824** bytes,
  `data/` 23,375,872 bytes, `cache/` **28,223,499** bytes (posters/backdrops
  and palettes extracted during the scan), `transcode/` 0 bytes.
- Earlier streaming P16 run (same library) was within ~0.5% of the above:
  during `library.db-wal` 4,231,272 + `media.db-wal` 4,140,632 bytes; after
  shutdown `media.db` 6,266,880; `library.db` 17,154,048; `data/` 23,420,928.
- `cache/` is ~28.3 MB after a full `moontier` scan (posters/backdrops copied
  and HCT palettes computed; the watch artwork pass grew it 5→28 MB in ~24 s).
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

QA's `scripts/visual-audit.mjs` covers the browser-facing side across routes,
viewports (`320×568`, `360×800`, `640×360`, `768×1024`, `1280×800`,
`1600×900`), dark/light themes, focus/dialog/theme/player/reader/AO3/admin/
offline/zoom/reduced-motion/member interactions, with screenshots. QA owns the
gate (`scripts/check-all.sh`); the benchmark harness only embeds the summary
it finds when it runs.

**Stable invariants of the full audit (identical across QA's two independent
full green runs):**

| Metric | Value |
| :--- | :--- |
| Totals | **450 runs** (`284` matrix + `166` interaction runs), **10,252 checks, 10,252 passed, 0 failed, 0 skipped** (`failures: []`) |
| Matrix | 39 routes × 6 viewports × dark/light plan = 284 runs (+119 dark/light pairs; 142 route/viewport/theme matrix equivalents) |
| Interactions | 166 checks: auth, shortcut, dialog, theme, player, reader, AO3, admin, offline (15 incl. reader offline chip hide + ledger replay + server progress), zoom (72: 8 routes × 3 viewports × 200% text zoom overflow), reduced-motion (7), members (11: admin redirect + ACL isolation) |
| Screenshots | **296 PNGs** (≈20.26 MB; `perf.screenshots {count: 296, bytes: 20,260,698}` in the latest run) |
| Engine | Chrome `154.0.8037.97` (headless Chromium) |
| Ring / grid over CDP | `browser_info.ringMeasured: false`, `gridColumnsMeasured: false` — the OffscreenCanvas ring (<150 MiB) and virtual-grid column math are **not** measured over CDP; the audit contributes DOM-observed canvas checks (`read-open-cbz` reader canvases) and first-content/route-load timings. Ring is verified by `tests/web/worker_ring.test.mjs` + the code constant; grid bounds by the wasm/web constants (§4.6). |

**Timings vary slightly per run with host load; counts/checks/screenshots do
not.** QA's two independent full green runs on the final tree:

| Run | `generated_at` | `git_rev` | Total | setup / launch / matrix / interactions | Route load avg (min–max) | Screenshots |
| :--- | :--- | :--- | ---: | :--- | :--- | ---: |
| First full run | `2026-12-25T00:22:52Z` | — | 204,522 ms (~3 m 25 s) | 179 / 376 / 116,707 / 62,585 ms | 745 ms (607–2,435) | 296 / 20,257,526 B |
| Second full run (fresh binary, `server_version 0.1.0`) | `2026-12-25T00:27:38Z` | `db1c535` | 225,178 ms (~3 m 45 s) | 183 / 387 / 137,228 / 72,198 ms | 826 ms (608–2,589) | 296 / 20,260,698 B |

The authoritative artifact is `.nix-state/visual-audit/summary.json` (+ 296
PNGs, `server.log`, `browser.log`): it is **overwritten on every audit run**,
including the lead's final `check-all.sh` run, so read `generated_at`,
`git_rev`, `perf.timings` and `perf.screenshots` from the file for exact
figures; the counts above are the stable invariants to cite. The benchmark
report `report-20261225T001528Z.json` embeds the audit summary that existed at
the end of that run (`2026-12-25T00:13:27Z`, an in-flight matrix pass: 39 runs
/ 1,307 checks / 0 failed); the full runs at `00:22:52Z` / `00:27:38Z`
supersede that snapshot. Earlier in-flight snapshots during the benchmark
window (`23:46Z`: 3 runs / 3 failed; `00:03Z`: 14 runs / 2 failed) are also
superseded.

---

## 5. Known limitations & interpretation

- **`moontier` is an sshfs mount.** Per-file `ffprobe` is network-latency
  bound; raw 64-file sweeps extrapolated to ~147–150 s at 8–16-way under load
  ~13, and ~180 s at 24-way under load ~19. Complete scans measured 379.4 s
  (4-way chunked), 390.8 s (16-way streaming) and **353.3 s** (24-way
  streaming, fresh final build) while the workstation sat at load 12–30 from
  concurrent agent builds/tests/audit; the P24 run also stalled ~60 s on a
  handful of slow files when load spiked to ~27–30. The 2-minute budget is
  measured honestly as **FAIL** on this host. On local NVMe storage, or an
  idle host/network (load < ~5), the same probe count is expected to be much
  faster; the harness records load/host context so the number can be
  reproduced and compared.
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
  recorded from the kept temp instance and stderr. The two streaming runs
  (390.8 s P16 and 353.3 s P24) come from unmodified harness runs with full
  JSON reports; the P24 run is the final report (`report.json`).
- **Single sample / contended host:** benchmark runs are not statistically
  replicated; they were taken while other agents were building/testing on the
  same 16-thread workstation (load 12–30). Treat startup/scan numbers as upper
  bounds for this environment and re-run on the target host for capacity
  planning; a quiet-host scan was not measured.
- **Visual audit** is informational in this report; it does not measure the
  worker ring MiB over CDP (see §4.7). QA's full audit is green on the final
  tree (two independent runs): invariants **450 runs / 10,252 checks /
  0 failed / 296 screenshots**; timings/route-load vary with host load (see
  §4.7 and `.nix-state/visual-audit/summary.json`, which each audit run
  overwrites). The report's embedded summary is the earlier `00:13:27Z`
  snapshot (39 runs / 1,307 checks / 0 failed) taken during the benchmark
  run. QA still owns the authoritative gate (`scripts/check-all.sh`).

---

## 6. Run log

| Run (UTC) | Build / git rev | Scanner | Outcome |
| :--- | :--- | :--- | :--- |
| 23:26–23:27 | debug `b154d7a` | pre-scanner stubs | fixtures-only validation: startup 69.7 ms; Read scans failed (scanner placeholders); report at `.nix-state/benchmarks/` replaced by later runs |
| 23:39–23:46 | debug `b154d7a` | 4-way chunked Watch probe; persist after probes | `moontier` timed out at 180 s (1,220/2,032 files, 0 items); `Sample Document.docx` hung the novels scan (fixed later); read-only guard 0; report kept as history |
| 23:52–23:59 | debug `7e12560` (4-way chunked, pre-optimization) | 4-way chunked; persist after probes | full Watch scan: **379.4 s**, 2,032/2,032 files, 2,032 items created, 0 errors (harness edit interrupted the later stages; data recorded from stderr + kept temp dir) |
| 23:59 | debug `5b15693` | optimized scanner | fixtures-only validation: PASS (startup 53.7 ms; manga 4 works 632.5 ms; novels 7 works 439.9 ms) |
| 00:09 | debug `a38ddca` (final build) | optimized scanner, P24 | full run above — **final report** |
| 00:22:52 | final tree | — | QA full audit green (run 1): 450 runs / 10,252 checks / 0 failed, 296 screenshots, total 204.5 s, route-load avg 745 ms (max 2,435) |
| 00:27:38 | final tree (`db1c535`) | — | QA independent full audit green (run 2, fresh binary): same 450 / 10,252 / 0 / 296 invariants, total 225.2 s, route-load avg 826 ms (max 2,589); overwrote `.nix-state/visual-audit/summary.json` |
| after 00:27:38 | final tree | — | lead's final `check-all.sh` reruns the audit and overwrites `summary.json` again; counts/checks/screenshots stable, timestamp/timings vary — cite `.nix-state/visual-audit/summary.json` for exactness |
| 23:59–00:06 | debug (`5b15693` binary built 20:58 with streaming scanner; worktree `808db38`), 270,735,440 bytes | continuous 16-way probe pool + overlapped persist (default) | full: Watch **390.8 s** (2032/2032, 2032 created, 0 errors), read scans 428.8/425.5 ms, guard 0/0; **FAIL** (only the 120 s `moontier` budget); report `report-20261225T000551Z.json` |
| 00:09–00:15 | debug (`a38ddca`, fresh build by harness 00:09:29 UTC), 270,319,096 bytes | continuous **24-way** probe pool + overlapped persist (`VUNDABAR_PROBE_CONCURRENCY=24`, timeout 600 s) | full: Watch **353.3 s** (2032/2032, 2032 created, 0 errors, phases `discovering→probing→persisting→completed`), read scans 629.0/421.9 ms, `watch_items` 2,032 / `read_works` 11, guard 0/0, DB/cache sizes in §4.4, audit 39/1307/0; **FAIL** (only the 120 s `moontier` budget); **final report** `report-20261225T001528Z.json` + `report.json` + `report.md` |

Reports are git-ignored (`.nix-state/`); the numbers above are the durable
record. Run `bash scripts/bench.sh` (or with `--release`) on the target host to
reproduce; `VUNDABAR_BENCH_KEEP=1` keeps the temp instance and logs under
`/tmp/vundabar-bench-<pid>` for inspection.
