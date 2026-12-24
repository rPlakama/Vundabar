#!/usr/bin/env bash
# Vundabar — WASM payload size gate (W0-C3 / W1-S2).
#
# Locates the shipped `vundabar_wasm` artifact, builds it through
# scripts/build-wasm.sh when missing (or with --build), and asserts the
# gzip-compressed size is strictly under 350 KiB (358 400 bytes).
#
# Exit status: 0 PASS, 1 FAIL (over budget/corrupt), 2 SKIP (toolchain absent
# and no artifact to measure). check-all treats 2 as SKIP.
#
# Usage:
#   scripts/check-wasm-size.sh [--build] [--no-build] [--wasm PATH]
#                              [--budget-kib N] [--quiet]
set -euo pipefail
export LC_ALL=C

readonly SCRIPT_NAME="check-wasm-size"
readonly DEFAULT_BUDGET_KIB=350
readonly WASM_MAGIC="0061736d"

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

budget_kib=${VUNDABAR_WASM_BUDGET_KIB:-$DEFAULT_BUDGET_KIB}
explicit_wasm=${VUNDABAR_WASM:-}
build_mode=auto
quiet=0

usage() {
  cat <<'EOF'
Usage: scripts/check-wasm-size.sh [options]

Options:
  --wasm PATH        audit this .wasm file (same as VUNDABAR_WASM)
  --build            force a fresh build via scripts/build-wasm.sh
  --no-build         never build; audit the located artifact or SKIP (exit 2)
  --budget-kib N     gzip budget in KiB (default 350)
  --quiet            only print the final status line
  -h, --help         show this help
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --wasm)
      [ "$#" -ge 2 ] || { printf '%s: --wasm needs a value\n' "$SCRIPT_NAME" >&2; exit 1; }
      explicit_wasm=$2
      shift 2
      ;;
    --wasm=*) explicit_wasm=${1#--wasm=}; shift ;;
    --build) build_mode=force; shift ;;
    --no-build) build_mode=never; shift ;;
    --budget-kib)
      [ "$#" -ge 2 ] || { printf '%s: --budget-kib needs a value\n' "$SCRIPT_NAME" >&2; exit 1; }
      budget_kib=$2
      shift 2
      ;;
    --budget-kib=*) budget_kib=${1#--budget-kib=}; shift ;;
    --quiet) quiet=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) printf '%s: unknown argument: %s\n' "$SCRIPT_NAME" "$1" >&2; exit 1 ;;
  esac
done

say() { [ "$quiet" -eq 1 ] && return 0; printf '%s\n' "$*"; }
fail() { printf '%s: FAIL: %s\n' "$SCRIPT_NAME" "$*" >&2; exit 1; }
skip() { printf '%s: SKIP: %s\n' "$SCRIPT_NAME" "$*" >&2; exit 2; }

budget_bytes=$((budget_kib * 1024))

if [ "$build_mode" = "force" ]; then
  bash "$root/scripts/build-wasm.sh" >/dev/null
fi

candidates=()
[ -n "$explicit_wasm" ] && candidates+=("$explicit_wasm")
if [ -n "${WASM_PKG_DIR:-}" ]; then
  candidates+=("$WASM_PKG_DIR/vundabar_wasm_bg.wasm")
fi
candidates+=(
  "$root/server/crates/vundabar-wasm/pkg/vundabar_wasm_bg.wasm"
  "$root/web/assets/wasm/vundabar_wasm_bg.wasm"
  "$root/web/pkg/vundabar_wasm_bg.wasm"
)

wasm=""
for candidate in "${candidates[@]}"; do
  if [ -f "$candidate" ]; then
    wasm=$candidate
    break
  fi
done

if [ -z "$wasm" ] && [ "$build_mode" = "auto" ]; then
  if command -v cargo >/dev/null 2>&1 && command -v wasm-bindgen >/dev/null 2>&1 && command -v wasm-opt >/dev/null 2>&1; then
    if bash "$root/scripts/build-wasm.sh" >/dev/null 2>&1; then
      wasm="$root/server/crates/vundabar-wasm/pkg/vundabar_wasm_bg.wasm"
    fi
  fi
fi

if [ -z "$wasm" ] || [ ! -f "$wasm" ]; then
  skip "no vundabar_wasm artifact found (run scripts/build-wasm.sh inside nix develop)"
fi

# Validate magic bytes (wasm binary header).
magic=$(od -An -tx1 -N4 "$wasm" | tr -d ' \n')
[ "$magic" = "$WASM_MAGIC" ] || fail "artifact $wasm is not a wasm binary (magic $magic)"

raw_bytes=$(wc -c <"$wasm" | tr -d ' ')
if command -v gzip >/dev/null 2>&1; then
  gzip_bytes=$(gzip -9 -n -c "$wasm" | wc -c | tr -d ' ')
elif command -v python3 >/dev/null 2>&1; then
  gzip_bytes=$(python3 -c 'import gzip,sys; print(len(gzip.compress(open(sys.argv[1],"rb").read(),9,mtime=0)))' "$wasm")
else
  fail "neither gzip nor python3 available to measure the gzip size"
fi

permille=$((gzip_bytes * 1000 / budget_bytes))
printf -v pct '%d.%d' $((permille / 10)) $((permille % 10))
say "wasm artifact: $wasm"
say "raw:  $raw_bytes bytes"
say "gzip: $gzip_bytes bytes (${pct}% of ${budget_kib} KiB budget = $budget_bytes bytes)"

if [ "$gzip_bytes" -ge "$budget_bytes" ]; then
  fail "gzipped wasm $gzip_bytes bytes >= ${budget_kib} KiB budget ($budget_bytes bytes)"
fi
say "PASS: gzipped wasm under ${budget_kib} KiB budget"
printf 'WASM_RAW_BYTES=%s\nWASM_GZIP_BYTES=%s\n' "$raw_bytes" "$gzip_bytes"
exit 0
