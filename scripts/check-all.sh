#!/usr/bin/env bash
# Vundabar — release quality gate orchestrator (W0-C3).
#
# Gates:
#   fmt         cargo fmt --all --check
#   clippy      cargo clippy --all-targets -- -D warnings
#   js          node --check on every web/js/**/*.js and scripts/*.mjs module
#   test        cargo test --workspace
#   modularity  scripts/check-modularity.sh (< 800 LOC, zero unwrap, no secret leaks)
#   wasm        scripts/check-wasm-size.sh (< 350 KiB gzipped WASM; builds it first)
#   visual      scripts/visual-audit.mjs (headless Chromium visual/WCAG 2.2 AA audit)
#
# Run inside the pinned environment:
#   nix develop -c bash scripts/check-all.sh
# or let it wrap missing cargo/nix itself.
#
# Usage:
#   scripts/check-all.sh [options]
# Options:
#   --only LIST       comma-separated gates (fmt,clippy,js,test,modularity,wasm,visual)
#   --no-tests        skip cargo test
#   --no-visual       skip the browser audit
#   --build-wasm      force a fresh WASM build before measuring
#   --strict          a SKIP counts as a failure (final release gate)
#   --fail-fast       stop at the first failing gate
#   --verbose         print captured logs for passing gates too
#   -h, --help        show this help
#
# Environment:
#   VUNDABAR_AUDIT_BASE_URL  point the visual audit at a running server
#   VUNDABAR_AUDIT_ARGS      extra args for scripts/visual-audit.mjs
#   VUNDABAR_WASM            explicit wasm artifact for the size gate
set -euo pipefail
export LC_ALL=C

readonly SCRIPT_NAME="check-all"
readonly ALL_GATES="fmt clippy js test modularity wasm visual"

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

export XDG_CACHE_HOME="${XDG_CACHE_HOME:-$root/.nix-cache}"
export XDG_STATE_HOME="${XDG_STATE_HOME:-$root/.nix-state}"
export CARGO_HOME="${CARGO_HOME:-$XDG_STATE_HOME/cargo}"

logdir="$XDG_STATE_HOME/gate-logs"
mkdir -p "$logdir" "$CARGO_HOME"
stamp=$(date +%Y%m%dT%H%M%S)-$$

strict=0
fail_fast=0
verbose=0
skip_tests=0
skip_visual=0
force_build_wasm=0
only=""

usage() {
  cat <<'EOF'
Usage: scripts/check-all.sh [options]

Gates: fmt, clippy, js, test, modularity, wasm, visual.

Options:
  --only LIST       comma-separated gates to run
  --no-tests        skip cargo test
  --no-visual       skip the headless browser audit
  --build-wasm      force a WASM build before the size check
  --strict          SKIP counts as failure (final release gate)
  --fail-fast       stop at the first failing gate
  --verbose         print captured logs for passing/skipped gates too
  -h, --help        show this help
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --only)
      [ "$#" -ge 2 ] || { printf '%s: --only needs a value\n' "$SCRIPT_NAME" >&2; exit 2; }
      only=$2
      shift 2
      ;;
    --only=*) only=${1#--only=}; shift ;;
    --no-tests) skip_tests=1; shift ;;
    --no-visual) skip_visual=1; shift ;;
    --build-wasm) force_build_wasm=1; shift ;;
    --strict) strict=1; shift ;;
    --fail-fast) fail_fast=1; shift ;;
    --verbose) verbose=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *)
      printf '%s: unknown argument: %s (try --help)\n' "$SCRIPT_NAME" "$1" >&2
      exit 2
      ;;
  esac
done

if [ -n "$only" ]; then
  for gate in ${only//,/ }; do
    case " $ALL_GATES " in
      *" $gate "*) ;;
      *) printf '%s: unknown gate for --only: %s (known: %s)\n' "$SCRIPT_NAME" "$gate" "$ALL_GATES" >&2; exit 2 ;;
    esac
  done
fi

results_file=$(mktemp "${TMPDIR:-/tmp}/vundabar-gates.XXXXXX")
trap 'rm -f "$results_file"' EXIT INT TERM

failed=0
skipped=0
passed=0

in_only() {
  [ -z "$only" ] && return 0
  case ",$only," in *",$1,"*) return 0 ;; *) return 1 ;; esac
}

run_gate() {
  gate=$1
  shift
  in_only "$gate" || return 0

  log="$logdir/${stamp}-${gate}.log"
  printf '\n-> %s\n' "$gate"
  printf '   $ %s\n' "$*"

  started=$(date +%s)
  set +e
  "$@" >"$log" 2>&1
  rc=$?
  set -e
  ended=$(date +%s)
  duration=$((ended - started))

  case "$rc" in
    0) status=PASS ;;
    2)
      case "$gate" in
        wasm | visual) status=SKIP ;;
        *)
          status=FAIL
          printf '   note: exit 2 from a non-skippable gate is treated as FAIL\n'
          ;;
      esac
      ;;
    *) status=FAIL ;;
  esac

  printf '   %-4s %-10s %3ss   log: %s\n' "$status" "$gate" "$duration" "${log#"$root"/}"
  if [ "$status" = "FAIL" ]; then
    printf '   --- last 40 lines of %s ---\n' "${log#"$root"/}"
    tail -n 40 "$log" | sed 's/^/   | /' || true
  fi
  if [ "$verbose" -eq 1 ] && [ "$status" != "FAIL" ]; then
    sed 's/^/   | /' "$log" || true
  fi

  printf '%s\t%s\t%s\t%s\n' "$gate" "$status" "$duration" "${log#"$root"/}" >>"$results_file"
  case "$status" in
    PASS) passed=$((passed + 1)) ;;
    SKIP) skipped=$((skipped + 1)) ;;
    FAIL)
      failed=$((failed + 1))
      if [ "$fail_fast" -eq 1 ]; then
        summarize
        exit 1
      fi
      ;;
  esac
  return 0
}

record_skip() {
  gate=$1
  reason=$2
  in_only "$gate" || return 0
  log="$logdir/${stamp}-${gate}.log"
  printf '%s\n' "$reason" >"$log"
  printf '\n-> %s\n   SKIP %-10s        %s\n' "$gate" "$gate" "$reason"
  printf '%s\t%s\t%s\t%s\n' "$gate" "SKIP" "0" "${log#"$root"/}" >>"$results_file"
  skipped=$((skipped + 1))
}

rust() {
  if command -v cargo >/dev/null 2>&1; then
    "$@"
    return $?
  fi
  if command -v nix >/dev/null 2>&1; then
    XDG_CACHE_HOME="$root/.nix-cache" nix develop -c "$@"
    return $?
  fi
  printf '%s: neither cargo nor nix found in PATH; run inside `nix develop`\n' "$SCRIPT_NAME" >&2
  return 127
}

node_run() {
  if command -v node >/dev/null 2>&1; then
    node "$@"
    return $?
  fi
  if command -v nix >/dev/null 2>&1; then
    XDG_CACHE_HOME="$root/.nix-cache" nix develop -c node "$@"
    return $?
  fi
  printf '%s: node not found in PATH; run inside `nix develop`\n' "$SCRIPT_NAME" >&2
  return 127
}

summarize() {
  printf '\n== vundabar check-all\n'
  if [ -s "$results_file" ]; then
    printf '   %-4s %-11s %5s  %s\n' STATUS GATE TIME LOG
    while IFS=$'\t' read -r gate status duration log; do
      printf '   %-4s %-11s %4ss  %s\n' "$status" "$gate" "$duration" "$log"
    done <"$results_file"
  fi
  total=$((passed + failed + skipped))
  printf '   %d gate(s): %d passed, %d failed, %d skipped\n' "$total" "$passed" "$failed" "$skipped"
  if [ "$strict" -eq 1 ] && [ "$skipped" -gt 0 ]; then
    printf '   --strict: SKIP counts as failure for the release gate\n'
  fi
  printf '   logs: %s\n' "${logdir#"$root"/}"
}

# --- gates -----------------------------------------------------------------
printf '== vundabar check-all (%s)\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
printf '   repo:  %s\n' "$root"
printf '   cwd:   %s\n' "$PWD"

# Build the WASM package first: the server embeds it at compile time and the
# size gate measures the same artifact the browser audit will load.
wasm_args=()
[ "$force_build_wasm" -eq 1 ] && wasm_args+=(--build)
run_gate wasm bash scripts/check-wasm-size.sh "${wasm_args[@]}"

run_gate fmt rust cargo fmt --manifest-path server/Cargo.toml --all --check
run_gate clippy rust cargo clippy --manifest-path server/Cargo.toml --all-targets -- -D warnings

if in_only js; then
  if command -v node >/dev/null 2>&1; then
    run_gate js bash -c '
      set -euo pipefail
      count=0
      while IFS= read -r -d "" f; do
        node --check "$f"
        count=$((count + 1))
      done < <(find web/js -type f -name "*.js" -print0 | sort -z)
      while IFS= read -r -d "" f; do
        node --check "$f"
        count=$((count + 1))
      done < <(find scripts -maxdepth 2 -type f -name "*.mjs" -print0 | sort -z)
      echo "node --check: $count module(s) OK"
      # Pure-JS unit tests (edge-pull state machine, bitmap ring, ...).
      # NOTE: Nixpkgs bash is built without programmable completion, so
      # `compgen` is unavailable here; expand the glob with `set --` instead.
      set -- tests/web/*.test.mjs
      if [ -e "$1" ]; then
        node --test "$@"
      else
        echo "node --test: no tests/web/*.test.mjs yet"
      fi
    '
  else
    record_skip js "node not found in PATH"
  fi
fi

if [ "$skip_tests" -eq 1 ]; then
  record_skip test "disabled by --no-tests"
else
  run_gate test rust cargo test --manifest-path server/Cargo.toml --workspace
fi

modularity_args=()
[ "$strict" -eq 1 ] && modularity_args+=(--strict)
run_gate modularity bash scripts/check-modularity.sh "${modularity_args[@]}"

if [ "$skip_visual" -eq 1 ]; then
  record_skip visual "disabled by --no-visual"
elif ! command -v node >/dev/null 2>&1 && ! command -v nix >/dev/null 2>&1; then
  record_skip visual "node not found in PATH (run inside nix develop)"
else
  visual_args=()
  if [ -n "${VUNDABAR_AUDIT_BASE_URL:-}" ]; then
    visual_args+=(--base-url "$VUNDABAR_AUDIT_BASE_URL")
  fi
  if [ -n "${VUNDABAR_AUDIT_ARGS:-}" ]; then
    read -r -a extra_visual_args <<<"${VUNDABAR_AUDIT_ARGS}"
    visual_args+=("${extra_visual_args[@]}")
  fi
  # The audit needs Chromium + cargo + the dev-shell toolchain. When invoked
  # from the pinned dev shell use node directly; otherwise transparently wrap
  # through `nix develop` so the browser gate still runs.
  if [ -n "${CHROME_BIN:-}" ] || command -v chromium >/dev/null 2>&1; then
    run_gate visual node_run scripts/visual-audit.mjs "${visual_args[@]}"
  elif command -v nix >/dev/null 2>&1; then
    run_gate visual env XDG_CACHE_HOME="$root/.nix-cache" XDG_STATE_HOME="$root/.nix-state" \
      NIX_CONFIG='eval-cache = false' nix develop "$root" -c node scripts/visual-audit.mjs "${visual_args[@]}"
  else
    record_skip visual "neither chromium nor nix available (run inside nix develop)"
  fi
fi

# --- summary ---------------------------------------------------------------
summarize
if [ "$failed" -gt 0 ]; then exit 1; fi
if [ "$strict" -eq 1 ] && [ "$skipped" -gt 0 ]; then exit 1; fi
exit 0
