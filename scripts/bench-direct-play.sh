#!/usr/bin/env bash
# Vundabar — direct-play latency, memory & syscall benchmark.
#
# Always isolates server state inside a temporary directory (`mktemp -d`) with
# its own `VUNDABAR_CONFIG`, `data/`, `cache/`, and `transcode/`. Never writes
# to repo `vundabar-data/` and treats any supplied `--media-dir` strictly
# read-only.
#
# Usage:
#   bash scripts/bench-direct-play.sh [options]
#
# Options:
#   --bin PATH              Server binary (default: server/target/release/vundabar-server)
#   --media-dir PATH        Optional read-only media root (added declaratively, never mutated)
#   --data-dir PATH         Optional seed DB dir (copies library.db/media.db into temp data/)
#   --item-id ID            Watch item id for POST /api/v1/watch/items/{id}/playback-info
#   --media-file-id ID      media_file_id for GET /api/v1/watch/stream/direct/{id}
#   --token TOKEN           Optional Bearer token for authenticated API calls
#   --cookie COOKIE         Optional Cookie header value (e.g. "vundabar_session=...")
#   --cookie-jar PATH       Optional curl cookie file (-b PATH)
#   --port N                Bind port on 127.0.0.1 (default: free ephemeral port)
#   --url BASE_URL          Benchmark an already-running server instead of spawning one
#   --pid PID               Server PID for /proc memory stats when using --url
#   --range-runs N          Repetitions per Range profile (default: 3)
#   --trace                 Set VUNDABAR_PLAYBACK_TRACE=1 on the spawned server
#   --strace                Wrap spawned server with strace -f -c syscall summary
#   --keep                  Keep temporary directory and logs after exit
#   -h, --help              Show this help
#
# Environment equivalents:
#   VUNDABAR_BENCH_BIN, VUNDABAR_BENCH_MEDIA_DIR, VUNDABAR_BENCH_SEED_DATA_DIR,
#   VUNDABAR_BENCH_ITEM_ID, VUNDABAR_BENCH_MEDIA_FILE_ID, VUNDABAR_BENCH_TOKEN,
#   VUNDABAR_BENCH_COOKIE, VUNDABAR_BENCH_COOKIE_JAR, VUNDABAR_BENCH_PORT,
#   VUNDABAR_BENCH_URL, VUNDABAR_PLAYBACK_TRACE=1
set -euo pipefail
export LC_ALL=C

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

SERVER_BIN="${VUNDABAR_BENCH_BIN:-$ROOT/server/target/release/vundabar-server}"
MEDIA_DIR="${VUNDABAR_BENCH_MEDIA_DIR:-}"
SEED_DATA_DIR="${VUNDABAR_BENCH_SEED_DATA_DIR:-}"
ITEM_ID="${VUNDABAR_BENCH_ITEM_ID:-}"
MEDIA_FILE_ID="${VUNDABAR_BENCH_MEDIA_FILE_ID:-}"
AUTH_TOKEN="${VUNDABAR_BENCH_TOKEN:-}"
AUTH_COOKIE="${VUNDABAR_BENCH_COOKIE:-}"
COOKIE_JAR="${VUNDABAR_BENCH_COOKIE_JAR:-}"
PORT="${VUNDABAR_BENCH_PORT:-}"
BASE_URL="${VUNDABAR_BENCH_URL:-}"
ATTACH_PID=""
RANGE_RUNS=3
ENABLE_TRACE="${VUNDABAR_PLAYBACK_TRACE:-0}"
ENABLE_STRACE=0
KEEP_TMP=0

TMP_DIR=""
SPAWNED_SERVER=0
SPAWNED_PID=""
STRACE_PID=""
SERVER_PID=""
STRACE_LOG=""
SERVER_LOG=""

usage() {
  sed -n '2,35p' "$0" | sed 's/^# \{0,1\}//'
}

log() { printf '[bench-direct-play] %s\n' "$*" >&2; }

while [ "$#" -gt 0 ]; do
  case "$1" in
    --bin) SERVER_BIN="$2"; shift 2 ;;
    --media-dir) MEDIA_DIR="$2"; shift 2 ;;
    --data-dir) SEED_DATA_DIR="$2"; shift 2 ;;
    --item-id) ITEM_ID="$2"; shift 2 ;;
    --media-file-id) MEDIA_FILE_ID="$2"; shift 2 ;;
    --token) AUTH_TOKEN="$2"; shift 2 ;;
    --cookie) AUTH_COOKIE="$2"; shift 2 ;;
    --cookie-jar) COOKIE_JAR="$2"; shift 2 ;;
    --port) PORT="$2"; shift 2 ;;
    --url) BASE_URL="${2%/}"; shift 2 ;;
    --pid) ATTACH_PID="$2"; shift 2 ;;
    --range-runs) RANGE_RUNS="$2"; shift 2 ;;
    --trace) ENABLE_TRACE=1; shift ;;
    --strace) ENABLE_STRACE=1; shift ;;
    --keep) KEEP_TMP=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) printf 'bench-direct-play: unknown option: %s (try --help)\n' "$1" >&2; exit 2 ;;
  esac
done

for tool in curl python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    log "missing required tool: $tool"
    exit 2
  fi
done

if [ -n "$MEDIA_DIR" ] && [ ! -d "$MEDIA_DIR" ]; then
  log "--media-dir does not exist or is not a directory: $MEDIA_DIR"
  exit 2
fi

if [ "$ENABLE_STRACE" -eq 1 ] && ! command -v strace >/dev/null 2>&1; then
  log "warning: strace not found; continuing without syscall summary"
  ENABLE_STRACE=0
fi

find_child_pid() {
  local parent="$1"
  local children_file="/proc/$parent/task/$parent/children"
  if [ -r "$children_file" ]; then
    local child
    read -r child _ <"$children_file" || true
    if [ -n "${child:-}" ]; then
      printf '%s\n' "$child"
      return 0
    fi
  fi
  return 1
}

report_proc_memory() {
  local pid="$1"
  local label="$2"
  [ -n "$pid" ] && [ -d "/proc/$pid" ] || return 0
  printf '\n== Memory (%s, pid=%s) ==\n' "$label" "$pid"
  if [ -r "/proc/$pid/smaps_rollup" ]; then
    awk '/^(Rss|Pss|Private_Dirty):/ { printf "  %-16s %s %s\n", $1, $2, $3 }' "/proc/$pid/smaps_rollup"
  else
    log "cannot read /proc/$pid/smaps_rollup"
  fi
  if [ -r "/proc/$pid/status" ]; then
    awk '/^VmHWM:/ { printf "  %-16s %s %s\n", $1, $2, $3 }' "/proc/$pid/status"
  fi
}

cleanup() {
  local status=$?
  set +e
  if [ -n "$SERVER_PID" ] && kill -0 "$SERVER_PID" 2>/dev/null; then
    log "sending SIGTERM to vundabar-server (pid=$SERVER_PID)"
    kill -TERM "$SERVER_PID" 2>/dev/null || true
    for _ in $(seq 1 100); do
      kill -0 "$SERVER_PID" 2>/dev/null || break
      sleep 0.1
    done
    if kill -0 "$SERVER_PID" 2>/dev/null; then
      log "server did not exit after 10s; sending SIGKILL"
      kill -KILL "$SERVER_PID" 2>/dev/null || true
    fi
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  if [ -n "$STRACE_PID" ] && kill -0 "$STRACE_PID" 2>/dev/null; then
    wait "$STRACE_PID" 2>/dev/null || true
  fi
  if [ -n "$SPAWNED_PID" ] && [ "$SPAWNED_PID" != "$SERVER_PID" ] && kill -0 "$SPAWNED_PID" 2>/dev/null; then
    kill -TERM "$SPAWNED_PID" 2>/dev/null || true
    wait "$SPAWNED_PID" 2>/dev/null || true
  fi
  if [ -n "$STRACE_LOG" ] && [ -s "$STRACE_LOG" ]; then
    printf '\n== Syscall summary (strace -f -c) ==\n'
    cat "$STRACE_LOG"
  fi
  if [ "$SPAWNED_SERVER" -eq 1 ] && [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR/data" ]; then
    printf '\n== Post-SIGTERM SQLite WAL files ==\n'
    for db in library.db media.db; do
      local f="$TMP_DIR/data/$db"
      local wal="$TMP_DIR/data/${db}-wal"
      if [ -f "$f" ]; then
        printf '  %s: %s bytes\n' "$db" "$(stat -c '%s' "$f")"
      fi
      if [ -f "$wal" ]; then
        printf '  %s-wal: %s bytes\n' "$db" "$(stat -c '%s' "$wal")"
      fi
    done
  fi
  if [ -n "$TMP_DIR" ]; then
    if [ "$KEEP_TMP" -eq 1 ]; then
      log "keeping temp dir: $TMP_DIR"
    else
      rm -rf "$TMP_DIR"
    fi
  fi
  exit "$status"
}
trap cleanup EXIT INT TERM

pick_free_port() {
  python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()'
}

auth_args=()
if [ -n "$AUTH_TOKEN" ]; then
  auth_args+=(-H "Authorization: Bearer $AUTH_TOKEN")
fi
if [ -n "$AUTH_COOKIE" ]; then
  auth_args+=(-H "Cookie: $AUTH_COOKIE")
fi
if [ -n "$COOKIE_JAR" ]; then
  auth_args+=(-b "$COOKIE_JAR")
fi

if [ -z "$BASE_URL" ]; then
  if [ ! -x "$SERVER_BIN" ]; then
    log "server binary not executable: $SERVER_BIN"
    exit 2
  fi
  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/vundabar-bench-direct-play.XXXXXX")"
  DATA_DIR="$TMP_DIR/data"
  CACHE_DIR="$TMP_DIR/cache"
  TRANSCODE_DIR="$TMP_DIR/transcode"
  CONFIG_PATH="$TMP_DIR/env.yaml"
  SERVER_LOG="$TMP_DIR/server.log"
  STRACE_LOG="$TMP_DIR/strace.log"
  mkdir -p "$DATA_DIR" "$CACHE_DIR" "$TRANSCODE_DIR"

  if [ -n "$SEED_DATA_DIR" ]; then
    for name in library.db library.db-wal library.db-shm media.db media.db-wal media.db-shm ao3.key; do
      if [ -f "$SEED_DATA_DIR/$name" ]; then
        cp -p "$SEED_DATA_DIR/$name" "$DATA_DIR/$name"
      fi
    done
  fi

  if [ -z "$PORT" ]; then
    PORT="$(pick_free_port)"
  fi
  BASE_URL="http://127.0.0.1:$PORT"
  SPAWNED_SERVER=1

  {
    printf 'server:\n'
    printf '  bind_addr: "127.0.0.1:%s"\n' "$PORT"
    printf 'storage:\n'
    printf '  data_dir: "%s"\n' "$DATA_DIR"
    printf '  cache_dir: "%s"\n' "$CACHE_DIR"
    printf '  transcode_dir: "%s"\n' "$TRANSCODE_DIR"
    printf '  fsync_interval_secs: 20\n'
    printf 'security:\n'
    printf '  secure_cookies: false\n'
    printf 'imperative_libraries: true\n'
    if [ -n "$MEDIA_DIR" ]; then
      MEDIA_DIR_ABS="$(cd "$MEDIA_DIR" && pwd)"
      printf 'declarative_libraries:\n'
      printf '  - name: "Bench Read-Only Library"\n'
      printf '    space: watch\n'
      printf '    kind: series\n'
      printf '    root_path: "%s"\n' "$MEDIA_DIR_ABS"
      printf '    options: {}\n'
    else
      printf 'declarative_libraries: []\n'
    fi
  } >"$CONFIG_PATH"
  chmod 0600 "$CONFIG_PATH"

  export VUNDABAR_CONFIG="$CONFIG_PATH"
  if [ "$ENABLE_TRACE" = "1" ]; then
    export VUNDABAR_PLAYBACK_TRACE=1
  fi

  if [ "$ENABLE_STRACE" -eq 1 ]; then
    log "starting server under strace on $BASE_URL (temp=$TMP_DIR)"
    strace -f -c \
      -e trace=openat,stat,newfstatat,lseek,pread64,preadv2,read,readlink \
      -o "$STRACE_LOG" \
      -- "$SERVER_BIN" >"$SERVER_LOG" 2>&1 &
    STRACE_PID=$!
    SPAWNED_PID="$STRACE_PID"
    for _ in $(seq 1 50); do
      if SERVER_PID="$(find_child_pid "$STRACE_PID")"; then
        break
      fi
      sleep 0.05
    done
    [ -n "$SERVER_PID" ] || SERVER_PID="$STRACE_PID"
  else
    log "starting server on $BASE_URL (temp=$TMP_DIR)"
    "$SERVER_BIN" >"$SERVER_LOG" 2>&1 &
    SPAWNED_PID=$!
    SERVER_PID="$SPAWNED_PID"
  fi

  ready=0
  for _ in $(seq 1 100); do
    if curl -sf -o /dev/null "$BASE_URL/api/v1/health"; then
      ready=1
      break
    fi
    if ! kill -0 "$SERVER_PID" 2>/dev/null; then
      log "server exited prematurely; log follows:"
      cat "$SERVER_LOG" >&2 || true
      exit 1
    fi
    sleep 0.1
  done
  if [ "$ready" -ne 1 ]; then
    log "server failed health check within 10s; log follows:"
    cat "$SERVER_LOG" >&2 || true
    exit 1
  fi
  report_proc_memory "$SERVER_PID" "after startup"
else
  SERVER_PID="$ATTACH_PID"
  log "using running server at $BASE_URL"
  report_proc_memory "$SERVER_PID" "baseline"
fi

if [ -z "$ITEM_ID" ] && [ -z "$MEDIA_FILE_ID" ]; then
  printf '\nNo --item-id or --media-file-id supplied; startup & memory check complete.\n'
  printf 'Pass --item-id <id> and/or --media-file-id <id> (plus --token/--cookie/--data-dir) to run playback & Range benchmarks.\n'
  exit 0
fi

if [ -n "$ITEM_ID" ]; then
  PB_BODY="${TMP_DIR:-/tmp}/vundabar-playback-info.$$.json"
  printf '\n== playback-info (POST /api/v1/watch/items/%s/playback-info) ==\n' "$ITEM_ID"
  for phase in cold warm-1 warm-2; do
    metrics="$(curl -sS -o "$PB_BODY" \
      -w 'status=%{http_code} bytes=%{size_download} ttfb=%{time_starttransfer}s total=%{time_total}s' \
      -X POST \
      -H 'Content-Type: application/json' \
      "${auth_args[@]}" \
      -d '{}' \
      "$BASE_URL/api/v1/watch/items/$ITEM_ID/playback-info")"
    printf '  %-7s %s\n' "$phase" "$metrics"
  done
  if [ -z "$MEDIA_FILE_ID" ] && [ -s "$PB_BODY" ]; then
    MEDIA_FILE_ID="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d.get("media_file_id","") or "")' "$PB_BODY" 2>/dev/null || true)"
    if [ -n "$MEDIA_FILE_ID" ]; then
      log "resolved media_file_id=$MEDIA_FILE_ID from playback-info"
    fi
  fi
  [ -n "$TMP_DIR" ] || rm -f "$PB_BODY"
fi

if [ -n "$MEDIA_FILE_ID" ]; then
  STREAM_URL="$BASE_URL/api/v1/watch/stream/direct/$MEDIA_FILE_ID"
  TOTAL_SIZE="$(curl -sS -D - -o /dev/null -H 'Range: bytes=0-0' "${auth_args[@]}" "$STREAM_URL" \
    | awk -F'/' 'tolower($1) ~ /^content-range:/ { gsub(/\r/, "", $2); print $2; exit }')"

  printf '\n== Direct-play Range latency (%s, size=%s bytes) ==\n' "$STREAM_URL" "${TOTAL_SIZE:-unknown}"

  bench_range() {
    local label="$1"
    local range="$2"
    for run in $(seq 1 "$RANGE_RUNS"); do
      local metrics
      metrics="$(curl -sS -o /dev/null \
        -w 'status=%{http_code} bytes=%{size_download} ttfb=%{time_starttransfer}s total=%{time_total}s' \
        -H "Range: $range" \
        "${auth_args[@]}" \
        "$STREAM_URL")"
      printf '  %-14s run=%d range=%-18s %s\n' "$label" "$run" "$range" "$metrics"
    done
  }

  bench_range "probe-64KiB" "bytes=0-65535"

  if [[ "${TOTAL_SIZE:-}" =~ ^[0-9]+$ ]] && [ "$TOTAL_SIZE" -gt 0 ]; then
    TAIL_START=0
    if [ "$TOTAL_SIZE" -gt 65536 ]; then
      TAIL_START=$((TOTAL_SIZE - 65536))
    fi
    TAIL_END=$((TOTAL_SIZE - 1))
    bench_range "tail-64KiB" "bytes=${TAIL_START}-${TAIL_END}"
  else
    log "skipping tail-64KiB (could not determine Content-Range total size)"
  fi

  bench_range "first-4MiB" "bytes=0-4194303"
fi

report_proc_memory "$SERVER_PID" "after benchmark"
