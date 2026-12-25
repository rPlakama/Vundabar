#!/usr/bin/env bash
# Vundabar — W5-C3 performance & scan-throughput benchmark runner.
#
# Measures, on one throwaway server instance under /tmp/vundabar-bench-<pid>:
#   * cold startup: spawn -> first 200 from GET /api/v1/health, plus the
#     `vundabar-startup:` phase lines (VUNDABAR_STARTUP_TRACE=1)
#   * WASM payload: raw + gzip -9 bytes via scripts/check-wasm-size.sh
#     (budget: < 350 KiB gzipped)
#   * Watch scan of the read-only moontier library (budget: < 2 minutes) and
#     the Read fixture libraries (tests/fixtures/read-library/{manga,novels})
#   * read-only guard: no file under a library root may be newer than a marker
#     created before the scans (`find <root> -xdev -newer <marker>`)
#   * DB/storage sizes before and after the SIGTERM TRUNCATE checkpoint
#   * fixed-page reader ring cap (web/js/readers/worker_ring.js) and virtual
#     grid column bounds (vundabar-wasm grid.rs + web/js/core/wasm.js)
#   * visual-audit browser artifacts when `.nix-state/visual-audit/summary.json`
#     exists (browser-side measurements belong to scripts/visual-audit.mjs)
#
# Output: human/markdown summary on stdout; JSON report written to
#   .nix-state/benchmarks/report-<UTC timestamp>.json and report.json (+ .md).
# Progress logs go to stderr.
#
# Exit codes: 0 all budgets pass (or only explicitly skipped ones are absent),
#             1 a budget failed, 2 tooling/build/setup is missing or a required
#             source/artifact could not be measured.
#
# Usage:
#   bash scripts/bench.sh [--release] [--no-build] [--skip-moontier] [--keep]
#   (inside `nix develop`, or from anywhere with `nix` on PATH: the script
#    re-executes itself through `nix develop .#` when the dev shell tools are
#    missing; set VUNDABAR_BENCH_NO_NIX=1 to forbid that.)
#
# Environment:
#   VUNDABAR_BENCH_SKIP_MOONTIER=1     skip the moontier Watch scan (fixtures only; same as --fixtures-only)
#   VUNDABAR_BENCH_WATCH_ROOT=PATH     Watch root to scan (default moontier)
#   VUNDABAR_BENCH_PORT=N              bind port (default: free ephemeral port)
#   VUNDABAR_BENCH_SCAN_TIMEOUT=SECS   per-scan timeout (default 180)
#   VUNDABAR_BENCH_MOONTIER_BUDGET_MS  moontier wall budget (default 120000)
#   VUNDABAR_BENCH_LOG=FILTER          tracing filter for the server (default warn)
#   VUNDABAR_PROBE_CONCURRENCY=N       passed through to the Watch scanner (default auto: min(16, cores))
#   VUNDABAR_BENCH_REPORT_DIR=DIR      report directory (default .nix-state/benchmarks)
#   VUNDABAR_BENCH_KEEP=1              keep /tmp/vundabar-bench-<pid> + logs
#   VUNDABAR_BENCH_NO_NIX=1            never re-exec via nix develop
#   VUNDABAR_BENCH_IN_NIX=1            internal re-exec guard
set -euo pipefail
export LC_ALL=C

SCRIPT_NAME="vundabar-bench"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT" || exit 2

WATCH_ROOT="${VUNDABAR_BENCH_WATCH_ROOT:-/home/rplakama/Projects/moontier}"
FIXTURE_MANGA="$ROOT/tests/fixtures/read-library/manga"
FIXTURE_NOVELS="$ROOT/tests/fixtures/read-library/novels"
REPORT_DIR="${VUNDABAR_BENCH_REPORT_DIR:-$ROOT/.nix-state/benchmarks}"
SCAN_TIMEOUT="${VUNDABAR_BENCH_SCAN_TIMEOUT:-180}"
MOONTIER_BUDGET_MS="${VUNDABAR_BENCH_MOONTIER_BUDGET_MS:-120000}"
SKIP_MOONTIER="${VUNDABAR_BENCH_SKIP_MOONTIER:-0}"
KEEP_TMP="${VUNDABAR_BENCH_KEEP:-0}"
BUILD=1
RELEASE=0

usage() {
  cat <<'EOF'
Usage: bash scripts/bench.sh [options]

  --release         build/use the release server (default: debug)
  --no-build        reuse the existing target/<profile>/vundabar-server binary
  --skip-moontier   scan only the Read fixtures (same as --fixtures-only / VUNDABAR_BENCH_SKIP_MOONTIER=1)
  --fixtures-only   alias for --skip-moontier (explicit fixtures-only validation)
  --keep            keep /tmp/vundabar-bench-<pid> (server logs, cookies, reports)
  -h, --help        show this help

Exit codes: 0 all budgets pass, 1 budget failure, 2 tooling/build/setup missing.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --release) RELEASE=1; shift ;;
    --no-build) BUILD=0; shift ;;
    --skip-moontier | --fixtures-only) SKIP_MOONTIER=1; shift ;;
    --keep) KEEP_TMP=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) printf '%s: unknown argument: %s (try --help)\n' "$SCRIPT_NAME" "$1" >&2; exit 2 ;;
  esac
done

log() { printf '[bench] %s\n' "$*" >&2; }

missing_tools() {
  local tool
  for tool in cargo rustc curl python3 gzip sha256sum timeout nproc; do
    command -v "$tool" >/dev/null 2>&1 || printf '%s ' "$tool"
  done
}

# --- Re-exec through `nix develop` when invoked outside the dev shell --------
missing="$(missing_tools)"
if [ -n "$missing" ]; then
  if [ "${VUNDABAR_BENCH_IN_NIX:-0}" = "1" ] || [ "${VUNDABAR_BENCH_NO_NIX:-0}" = "1" ]; then
    printf '%s: missing required tools: %s (run inside `nix develop`)\n' "$SCRIPT_NAME" "$missing" >&2
    exit 2
  fi
  if command -v nix >/dev/null 2>&1; then
    log "dev-shell tools missing ($missing); re-executing via nix develop .#"
    exec env \
      VUNDABAR_BENCH_IN_NIX=1 \
      XDG_CACHE_HOME="${XDG_CACHE_HOME:-$ROOT/.nix-cache}" \
      XDG_STATE_HOME="${XDG_STATE_HOME:-$ROOT/.nix-state}" \
      CARGO_HOME="${CARGO_HOME:-$ROOT/.nix-state/cargo}" \
      NIX_CONFIG="${NIX_CONFIG:-eval-cache = false}" \
      nix develop "$ROOT" --command bash "$ROOT/scripts/bench.sh" "$@"
  fi
  printf '%s: missing required tools: %s (run inside `nix develop`)\n' "$SCRIPT_NAME" "$missing" >&2
  exit 2
fi

export CARGO_HOME="${CARGO_HOME:-$ROOT/.nix-state/cargo}"
export XDG_STATE_HOME="${XDG_STATE_HOME:-$ROOT/.nix-state}"
mkdir -p "$CARGO_HOME" "$XDG_STATE_HOME" 2>/dev/null || true

TMP_DIR="/tmp/vundabar-bench-$$"
mkdir -p "$TMP_DIR/data" "$TMP_DIR/cache" "$TMP_DIR/transcode" "$TMP_DIR/logs"
chmod 700 "$TMP_DIR" 2>/dev/null || true
SERVER_PID=""
FATAL_WRITTEN=0

fact() {
  # Store one scalar fact for the report builder. Newlines are flattened so the
  # facts file stays one KEY=VALUE per line.
  local value="${2//$'\n'/ }"
  printf '%s=%s\n' "$1" "$value" >>"$TMP_DIR/facts.env"
}

write_helpers() {
  # Python helpers live next to the benchmark tests; they run from the repo so
  # the report builder can inspect web/ + server/ sources directly.
  local helper
  for helper in scan_runner.py report.py probe.py markdown.py; do
    [ -f "$ROOT/tests/bench/$helper" ] || {
      printf '%s: missing helper tests/bench/%s\n' "$SCRIPT_NAME" "$helper" >&2
      exit 2
    }
  done
}

# --- Cleanup / fatal / server lifecycle ------------------------------------
cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  if [ -n "${SERVER_PID:-}" ] && kill -0 "$SERVER_PID" 2>/dev/null; then
    kill -TERM "$SERVER_PID" 2>/dev/null || true
    local i
    for i in $(seq 1 60); do
      kill -0 "$SERVER_PID" 2>/dev/null || break
      sleep 0.05
    done
    kill -KILL "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  if [ "${KEEP_TMP:-0}" = "1" ]; then
    printf '[bench] kept temp dir: %s\n' "$TMP_DIR" >&2
  else
    rm -rf "$TMP_DIR"
  fi
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

stop_server() {
  [ -n "${SERVER_PID:-}" ] || return 0
  local t0 rc=0 waited=0
  t0=$(date +%s%N)
  if kill -0 "$SERVER_PID" 2>/dev/null; then
    kill -TERM "$SERVER_PID" 2>/dev/null || true
    while kill -0 "$SERVER_PID" 2>/dev/null; do
      sleep 0.05
      waited=$((waited + 50))
      if [ "$waited" -ge 45000 ]; then
        kill -KILL "$SERVER_PID" 2>/dev/null || true
        break
      fi
    done
  fi
  wait "$SERVER_PID" 2>/dev/null || rc=$?
  fact SERVER_STOPPED 1
  fact SHUTDOWN_RC "$rc"
  fact SHUTDOWN_MS "$((($(date +%s%N) - t0) / 1000000))"
  SERVER_PID=""
}

fatal() {
  local msg="$1"
  log "FATAL: $msg"
  if [ "$FATAL_WRITTEN" -eq 0 ]; then
    FATAL_WRITTEN=1
    fact FATAL 1
    fact FATAL_MSG "$msg"
  fi
  stop_server || true
  if [ -f "$ROOT/tests/bench/report.py" ] && [ -f "$TMP_DIR/facts.env" ]; then
    python3 "$ROOT/tests/bench/report.py" "$TMP_DIR/facts.env" || true
  fi
  exit 2
}

write_helpers
: >"$TMP_DIR/facts.env"
fact ROOT "$ROOT"
fact TMP_DIR "$TMP_DIR"
fact REPORT_DIR "$REPORT_DIR"
fact KEEP_TMP "$KEEP_TMP"

log "repo: $ROOT"
log "workdir: $TMP_DIR"

# --- Environment facts -----------------------------------------------------
BUILD_MODE="debug"
CARGO_PROFILE_FLAGS=()
if [ "$RELEASE" -eq 1 ]; then
  BUILD_MODE="release"
  CARGO_PROFILE_FLAGS=(--release)
fi
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/server/target}"
BIN="$TARGET_DIR/$BUILD_MODE/vundabar-server"

fact DATE_ISO "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
fact RUSTC "$(rustc --version 2>/dev/null || echo unknown)"
fact CARGO "$(cargo --version 2>/dev/null || echo unknown)"
fact GIT_REV "$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo dev)"
fact GIT_DIRTY "$(git -C "$ROOT" status --porcelain 2>/dev/null | wc -l | tr -d ' ')"
fact BUILD_MODE "$BUILD_MODE"
fact BIN "$BIN"

# --- WASM build if the package is missing ----------------------------------
WASM_WASM="$ROOT/server/crates/vundabar-wasm/pkg/vundabar_wasm_bg.wasm"
if [ ! -f "$WASM_WASM" ]; then
  log "WASM package missing; running scripts/build-wasm.sh ..."
  t0=$(date +%s%N)
  if bash "$ROOT/scripts/build-wasm.sh" >"$TMP_DIR/logs/build-wasm.log" 2>&1; then
    fact BUILD_WASM_MS "$((($(date +%s%N) - t0) / 1000000))"
  else
    log "WARNING: scripts/build-wasm.sh failed (see $TMP_DIR/logs/build-wasm.log)"
    fact BUILD_WASM_FAILED 1
    fact BUILD_WASM_MS "$((($(date +%s%N) - t0) / 1000000))"
  fi
else
  fact BUILD_WASM_MS 0
fi

# --- Server build ----------------------------------------------------------
if [ "$BUILD" -eq 1 ]; then
  log "building vundabar-server ($BUILD_MODE) ..."
  t0=$(date +%s%N)
  if ! cargo build --manifest-path "$ROOT/server/Cargo.toml" -p vundabar-server "${CARGO_PROFILE_FLAGS[@]}" >"$TMP_DIR/logs/build-server.log" 2>&1; then
    log "cargo build failed; last 25 lines of the build log:"
    tail -n 25 "$TMP_DIR/logs/build-server.log" >&2 || true
    fatal "cargo build -p vundabar-server failed ($BUILD_MODE)"
  fi
  fact BUILD_MS "$((($(date +%s%N) - t0) / 1000000))"
  fact BUILD_SKIPPED 0
else
  fact BUILD_SKIPPED 1
fi
if [ ! -x "$BIN" ]; then
  fatal "server binary not found/executable at $BIN (run without --no-build)"
fi
fact BIN_BYTES "$(wc -c <"$BIN" | tr -d ' ')"
fact BIN_MTIME_UTC "$(date -u -r "$BIN" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || echo unknown)"
fact BIN_SHA256 "$(sha256sum "$BIN" 2>/dev/null | cut -d' ' -f1 || echo unknown)"

# --- WASM size gate --------------------------------------------------------
WASM_CHECK_OUT="$TMP_DIR/logs/wasm-size.log"
if bash "$ROOT/scripts/check-wasm-size.sh" >"$WASM_CHECK_OUT" 2>&1; then
  WASM_CHECK_RC=0
else
  WASM_CHECK_RC=$?
fi
fact WASM_CHECK_RC "$WASM_CHECK_RC"
fact WASM_CHECK_LOG "$WASM_CHECK_OUT"
log "WASM size gate: $(tail -n 1 "$WASM_CHECK_OUT" 2>/dev/null || echo "rc=$WASM_CHECK_RC")"

# --- Fixed-page reader ring unit test (worker-enforced cap) -----------------
# The ring constant is a code budget; the Node test proves the worker-enforced
# LRU never exceeds it (`stats().bytes <= maxBytes` after put()).
RING_TEST_LOG="$TMP_DIR/logs/ring-test.log"
RING_TEST_RC=127
if command -v node >/dev/null 2>&1 && [ -f "$ROOT/tests/web/worker_ring.test.mjs" ]; then
  if (cd "$ROOT" && timeout 60 node --test tests/web/worker_ring.test.mjs) >"$RING_TEST_LOG" 2>&1; then
    RING_TEST_RC=0
  else
    RING_TEST_RC=$?
  fi
fi
fact RING_TEST_RC "$RING_TEST_RC"
fact RING_TEST_LOG "$RING_TEST_LOG"
log "reader ring unit test: rc=$RING_TEST_RC ($(grep -E 'pass|fail' "$RING_TEST_LOG" 2>/dev/null | tr '\n' ' ' || true))"

# --- Temp instance config --------------------------------------------------
if [ -n "${VUNDABAR_BENCH_PORT:-}" ]; then
  PORT="$VUNDABAR_BENCH_PORT"
else
  PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')"
fi
BIND="127.0.0.1:$PORT"
BASE="http://$BIND"
fact BIND_ADDR "$BIND"

if [ "$SKIP_MOONTIER" = "1" ]; then
  MOONTIER_MODE="skipped"
  MOONTIER_REASON="skipped by --skip-moontier / VUNDABAR_BENCH_SKIP_MOONTIER=1"
elif [ -d "$WATCH_ROOT" ] && [ -r "$WATCH_ROOT" ]; then
  MOONTIER_MODE="run"
  MOONTIER_REASON=""
else
  MOONTIER_MODE="missing"
  MOONTIER_REASON="watch root $WATCH_ROOT is not a readable directory (set VUNDABAR_BENCH_WATCH_ROOT or VUNDABAR_BENCH_SKIP_MOONTIER=1)"
fi
fact WATCH_ROOT "$WATCH_ROOT"
fact MOONTIER_MODE "$MOONTIER_MODE"
fact MOONTIER_REASON "$MOONTIER_REASON"
fact SCAN_TIMEOUT "$SCAN_TIMEOUT"
fact MOONTIER_BUDGET_MS "$MOONTIER_BUDGET_MS"
fact PROBE_CONCURRENCY "${VUNDABAR_PROBE_CONCURRENCY:-auto}"

if [ ! -d "$FIXTURE_MANGA" ] || [ ! -d "$FIXTURE_NOVELS" ]; then
  fatal "Read fixtures missing: expected $FIXTURE_MANGA and $FIXTURE_NOVELS"
fi
fact FIXTURE_MANGA "$FIXTURE_MANGA"
fact FIXTURE_NOVELS "$FIXTURE_NOVELS"

python3 - "$TMP_DIR/env.yaml" "$BIND" "$TMP_DIR" "$MOONTIER_MODE" "$WATCH_ROOT" "$FIXTURE_MANGA" "$FIXTURE_NOVELS" <<'PY'
import json
import sys

path, bind, tmp, moontier_mode, watch, manga, novels = sys.argv[1:8]
q = json.dumps
libs = []
if moontier_mode == "run":
    libs.append({
        "name": "Bench Watch (moontier)",
        "space": "watch",
        "kind": "series",
        "root_path": watch,
        "options": {"trickplay_enabled": False},
    })
libs += [
    {"name": "Bench Read Manga", "space": "read", "kind": "manga", "root_path": manga, "options": {}},
    {"name": "Bench Read Novels", "space": "read", "kind": "novels", "root_path": novels, "options": {}},
]
lines = [
    "server:",
    f"  bind_addr: {q(bind)}",
    "storage:",
    f"  data_dir: {q(tmp + '/data')}",
    f"  cache_dir: {q(tmp + '/cache')}",
    f"  transcode_dir: {q(tmp + '/transcode')}",
    "  fsync_interval_secs: 20",
    "security:",
    "  secure_cookies: false",
    "search_index_budget_mib: 64",
    "hw_transcode: none",
    "imperative_libraries: true",
    "declarative_libraries:",
]
for lib in libs:
    lines += [
        f"  - name: {q(lib['name'])}",
        f"    space: {lib['space']}",
        f"    kind: {lib['kind']}",
        f"    root_path: {q(lib['root_path'])}",
        "    options: " + json.dumps(lib["options"]),
    ]
with open(path, "w", encoding="utf-8") as fh:
    fh.write("\n".join(lines) + "\n")
PY
chmod 600 "$TMP_DIR/env.yaml"

# --- Start server + cold-start measurement ---------------------------------
log "starting server on $BIND ..."
fact SERVER_ERR "$TMP_DIR/server.err"
START_NS="$(date +%s%N)"
env \
  VUNDABAR_CONFIG="$TMP_DIR/env.yaml" \
  VUNDABAR_STARTUP_TRACE=1 \
  VUNDABAR_LOG="${VUNDABAR_BENCH_LOG:-warn}" \
  "$BIN" >"$TMP_DIR/server.out" 2>"$TMP_DIR/server.err" &
SERVER_PID=$!
HEALTH_OK=0
HEALTH_NS=0
DEADLINE=$((START_NS + 120 * 1000 * 1000 * 1000))
while :; do
  NOW_NS="$(date +%s%N)"
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then
    break
  fi
  if curl -fsS -m 1 -o "$TMP_DIR/health.json" "$BASE/api/v1/health" 2>/dev/null; then
    HEALTH_OK=1
    HEALTH_NS="$(date +%s%N)"
    break
  fi
  if [ "$NOW_NS" -ge "$DEADLINE" ]; then
    break
  fi
  sleep 0.01
done
fact START_NS "$START_NS"
fact HEALTH_NS "$HEALTH_NS"
fact HEALTH_OK "$HEALTH_OK"
fact HEALTH_JSON "$TMP_DIR/health.json"
if [ "$HEALTH_OK" -ne 1 ]; then
  log "server did not become healthy within 120s; stderr tail:"
  tail -n 25 "$TMP_DIR/server.err" >&2 || true
  fatal "server did not answer GET /api/v1/health within 120s"
fi
sleep 0.05
log "startup: $(awk '{print $2" "$3}' "$TMP_DIR/server.err" 2>/dev/null | tr '\n' ' ' || true)"

# --- Admin setup (cookie session + CSRF token) -----------------------------
SETUP_BODY='{"username":"benchadmin","password":"VundabarBench!2026"}'
SETUP_CODE="$(curl -sS -m 15 -c "$TMP_DIR/cookies.txt" -H 'Content-Type: application/json' -d "$SETUP_BODY" -o "$TMP_DIR/setup.json" -w '%{http_code}' "$BASE/api/v1/auth/setup" || echo 000)"
fact SETUP_JSON "$TMP_DIR/setup.json"
fact SETUP_HTTP "$SETUP_CODE"
if [ "$SETUP_CODE" != "200" ]; then
  log "setup failed (HTTP $SETUP_CODE): $(cat "$TMP_DIR/setup.json" 2>/dev/null || true)"
  fatal "POST /api/v1/auth/setup returned HTTP $SETUP_CODE"
fi
CSRF="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["csrf_token"])' "$TMP_DIR/setup.json")"

http_get() { # path outfile -> prints HTTP status
  local code
  code="$(curl -sS -m 30 -b "$TMP_DIR/cookies.txt" -o "$2" -w '%{http_code}' "$BASE$1" 2>/dev/null || echo 000)"
  printf '%s' "$code"
}
http_post() { # path outfile body -> prints HTTP status
  local code
  code="$(curl -sS -m 30 -b "$TMP_DIR/cookies.txt" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' -d "$3" -o "$2" -w '%{http_code}' "$BASE$1" 2>/dev/null || echo 000)"
  printf '%s' "$code"
}

# --- Libraries -------------------------------------------------------------
LIBS_CODE="$(http_get /api/v1/admin/libraries "$TMP_DIR/libraries.json")"
fact LIBS_HTTP "$LIBS_CODE"
fact LIBS_JSON "$TMP_DIR/libraries.json"
if [ "$LIBS_CODE" != "200" ]; then
  log "GET /api/v1/admin/libraries failed (HTTP $LIBS_CODE): $(head -c 300 "$TMP_DIR/libraries.json" 2>/dev/null || true)"
  fatal "GET /api/v1/admin/libraries returned HTTP $LIBS_CODE (admin routes not available?)"
fi
python3 - "$TMP_DIR/libraries.json" "$TMP_DIR/libs.env" <<'PY'
import json
import sys

libs = json.load(open(sys.argv[1], encoding="utf-8"))
lines = []
watch = [lib for lib in libs if lib.get("space") == "watch"]
manga = [lib for lib in libs if lib.get("space") == "read" and lib.get("kind") == "manga"]
novels = [lib for lib in libs if lib.get("space") == "read" and lib.get("kind") == "novels"]
if watch:
    lines.append("LIB_WATCH=" + str(watch[0]["id"]))
if manga:
    lines.append("LIB_READ_MANGA=" + str(manga[0]["id"]))
if novels:
    lines.append("LIB_READ_NOVELS=" + str(novels[0]["id"]))
with open(sys.argv[2], "w", encoding="utf-8") as fh:
    fh.write("\n".join(lines) + "\n")
PY
# shellcheck disable=SC1091
source "$TMP_DIR/libs.env" 2>/dev/null || true
LIB_WATCH="${LIB_WATCH:-}"
LIB_READ_MANGA="${LIB_READ_MANGA:-}"
LIB_READ_NOVELS="${LIB_READ_NOVELS:-}"
if [ -z "$LIB_READ_MANGA" ] || [ -z "$LIB_READ_NOVELS" ]; then
  fatal "declarative Read libraries were not upserted at boot (manga='$LIB_READ_MANGA' novels='$LIB_READ_NOVELS')"
fi
if [ "$MOONTIER_MODE" = "run" ] && [ -z "$LIB_WATCH" ]; then
  fatal "declarative Watch library was not upserted at boot"
fi
log "libraries: watch=${LIB_WATCH:-none} manga=$LIB_READ_MANGA novels=$LIB_READ_NOVELS"

# --- Read-only guard baseline ----------------------------------------------
MARKER="$TMP_DIR/readonly-marker"
: >"$MARKER"
touch "$MARKER"
fact WRITES_MARKER "$MARKER"
ROOTS=("$FIXTURE_MANGA" "$FIXTURE_NOVELS")
if [ "$MOONTIER_MODE" = "run" ]; then
  ROOTS=("$WATCH_ROOT" "${ROOTS[@]}")
fi
WRITE_ROOTS_JOINED="$(IFS='|'; echo "${ROOTS[*]}")"
fact WRITE_ROOTS "$WRITE_ROOTS_JOINED"

find_newer() { # outfile
  local out="$1"
  shift
  : >"$out"
  local root rc
  for root in "$@"; do
    rc=0
    timeout 120 find "$root" -xdev -newer "$MARKER" -print >>"$out" 2>>"$TMP_DIR/find.err" || rc=$?
    if [ "$rc" -eq 124 ]; then
      printf '__FIND_TIMEOUT__ %s\n' "$root" >>"$out"
    fi
  done
}
log "read-only guard: taking baseline (find newer than marker) ..."
find_newer "$TMP_DIR/writes-baseline.txt" "${ROOTS[@]}"
fact WRITES_BASELINE "$TMP_DIR/writes-baseline.txt"

# --- Scans -----------------------------------------------------------------
run_scan() { # key library_id label
  local key="$1" lib="$2" label="$3"
  log "scan: $label (library $lib, timeout ${SCAN_TIMEOUT}s) ..."
  fact "SCAN_${key}" 1
  fact "SCAN_${key}_FILE" "$TMP_DIR/scan-$key.json"
  python3 "$ROOT/tests/bench/scan_runner.py" "$BASE" "$TMP_DIR/cookies.txt" "$CSRF" "$lib" "$label" "$SCAN_TIMEOUT" "$TMP_DIR/scan-$key.json" || true
  python3 - "$TMP_DIR/scan-$key.json" "$key" <<'PY' >&2 || true
import json
import sys

try:
    data = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception as exc:  # noqa: BLE001
    print(f"[bench] scan {sys.argv[2]}: no result ({exc})")
    sys.exit(0)
snap = data.get("snapshot") or {}
line = (
    f"[bench] scan {sys.argv[2]}: {snap.get('phase', '?')} in {data.get('wall_ms')} ms; "
    f"files {snap.get('files_done', '?')}/{snap.get('files_total', '?')} "
    f"created {snap.get('items_created', '?')} updated {snap.get('items_updated', '?')} "
    f"skipped {snap.get('items_skipped', '?')} errors {snap.get('errors', '?')}"
)
if data.get("timed_out"):
    line += f" [TIMEOUT after {data.get('wall_ms')} ms]"
detail = data.get("trigger_error") or data.get("error")
if detail:
    line += f" [{detail}]"
print(line)
PY
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then
    fatal "server process exited during scan of '$label' (see server.err)"
  fi
}

if [ "$MOONTIER_MODE" = "run" ]; then
  run_scan watch "$LIB_WATCH" "Bench Watch (moontier)"
fi
run_scan read_manga "$LIB_READ_MANGA" "Bench Read Manga"
run_scan read_novels "$LIB_READ_NOVELS" "Bench Read Novels"

# --- Catalog/overview + best-effort pages + library counts -----------------
OVERVIEW_CODE="$(http_get /api/v1/admin/overview "$TMP_DIR/overview.json")"
fact OVERVIEW_HTTP "$OVERVIEW_CODE"
fact OVERVIEW_JSON "$TMP_DIR/overview.json"
log "overview: HTTP $OVERVIEW_CODE"

if [ "$MOONTIER_MODE" = "run" ]; then
  WATCH_ITEMS_CODE="$(http_get "/api/v1/watch/libraries/$LIB_WATCH/items?limit=1" "$TMP_DIR/watch-items.json")"
  fact WATCH_ITEMS_HTTP "$WATCH_ITEMS_CODE"
  fact WATCH_ITEMS_JSON "$TMP_DIR/watch-items.json"
fi
READ_MANGA_CODE="$(http_get "/api/v1/read/libraries/$LIB_READ_MANGA/works?limit=1" "$TMP_DIR/read-manga.json")"
fact READ_MANGA_HTTP "$READ_MANGA_CODE"
fact READ_MANGA_JSON "$TMP_DIR/read-manga.json"
READ_NOVELS_CODE="$(http_get "/api/v1/read/libraries/$LIB_READ_NOVELS/works?limit=1" "$TMP_DIR/read-novels.json")"
fact READ_NOVELS_HTTP "$READ_NOVELS_CODE"
fact READ_NOVELS_JSON "$TMP_DIR/read-novels.json"

LIBS_AFTER_CODE="$(http_get /api/v1/admin/libraries "$TMP_DIR/libraries-after.json")"
fact LIBS_AFTER_HTTP "$LIBS_AFTER_CODE"
fact LIBS_AFTER_JSON "$TMP_DIR/libraries-after.json"

# --- Read-only guard after scans -------------------------------------------
log "read-only guard: checking after scans ..."
find_newer "$TMP_DIR/writes-post-scan.txt" "${ROOTS[@]}"
fact WRITES_POST_SCAN "$TMP_DIR/writes-post-scan.txt"

# --- Graceful shutdown (TRUNCATE checkpoint) -------------------------------
log "stopping server (SIGTERM, waiting for TRUNCATE checkpoint) ..."
stop_server

# --- Read-only guard after shutdown ---------------------------------------
log "read-only guard: checking after shutdown ..."
find_newer "$TMP_DIR/writes-post-shutdown.txt" "${ROOTS[@]}"
fact WRITES_POST_SHUTDOWN "$TMP_DIR/writes-post-shutdown.txt"

# --- Report ----------------------------------------------------------------
log "writing report ..."
rc=0
python3 "$ROOT/tests/bench/report.py" "$TMP_DIR/facts.env" || rc=$?
exit "$rc"
