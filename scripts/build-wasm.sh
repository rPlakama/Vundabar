#!/usr/bin/env bash
# Vundabar zero-bundler WASM pipeline (W1-S2).
#
#   cargo build --target wasm32-unknown-unknown --release
#     -> wasm-bindgen --target web --no-typescript
#     -> wasm-opt -Oz
#     -> gzip size gate (< 350 KiB) + deterministic manifest.json
#
# Outputs (all served by vundabar-server from /wasm/):
#   server/crates/vundabar-wasm/pkg/vundabar_wasm.js
#   server/crates/vundabar-wasm/pkg/vundabar_wasm_bg.wasm
#   server/crates/vundabar-wasm/pkg/manifest.json
#
# Reproducible: no timestamps, gzip -n, opt-level=z, workspace release profile
# (fat LTO, codegen-units=1). Build with `nix develop -c bash scripts/build-wasm.sh`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORKSPACE="$ROOT/server"
PKG_DIR="${WASM_PKG_DIR:-$WORKSPACE/crates/vundabar-wasm/pkg}"
TARGET_DIR="${CARGO_TARGET_DIR:-$WORKSPACE/target}"
TARGET="wasm32-unknown-unknown"
PROFILE="release"
CRATE="vundabar-wasm"
WASM_NAME="vundabar_wasm"
SIZE_LIMIT=$((350 * 1024))

log() { printf 'build-wasm: %s\n' "$*" >&2; }
fail() {
  printf 'build-wasm: error: %s\n' "$*" >&2
  exit 1
}
need() { command -v "$1" >/dev/null 2>&1 || fail "$2"; }

# --- Toolchain checks -------------------------------------------------------
need cargo "cargo not found (run inside 'nix develop')"
need rustc "rustc not found (run inside 'nix develop')"
need wasm-bindgen "wasm-bindgen CLI not found (nix develop provides wasm-bindgen-cli)"
need wasm-opt "wasm-opt not found (nix develop provides binaryen)"
need gzip "gzip not found"
need sha256sum "sha256sum not found"

if ! rustc --print target-list | grep -qx "$TARGET"; then
  fail "rustc has no $TARGET target (the pinned devShell includes its std)"
fi
if ! command -v wasm-ld >/dev/null 2>&1 && ! command -v lld >/dev/null 2>&1; then
  fail "wasm linker not found: rustc needs 'wasm-ld'/'lld' to link $TARGET (nix develop provides llvmPackages.lld)"
fi

EXPECTED_WASM_BINDGEN="$(sed -n 's/^wasm-bindgen = "=\([^"]*\)"$/\1/p' "$WORKSPACE/crates/$CRATE/Cargo.toml" | head -n1)"
[[ -n "$EXPECTED_WASM_BINDGEN" ]] || fail "could not parse wasm-bindgen pin from $WORKSPACE/crates/$CRATE/Cargo.toml"
ACTUAL_BINDGEN="$(wasm-bindgen --version | awk '{print $2}')"
if [[ "$ACTUAL_BINDGEN" != "$EXPECTED_WASM_BINDGEN" ]]; then
  fail "wasm-bindgen CLI $ACTUAL_BINDGEN does not match the crate pin =$EXPECTED_WASM_BINDGEN"
fi
WASM_OPT_VERSION="$(wasm-opt --version | awk '{print $3}')"

log "root=$ROOT"
log "cargo=$(cargo --version)"
log "rustc=$(rustc --version)"
log "wasm-bindgen=$ACTUAL_BINDGEN wasm-opt=$WASM_OPT_VERSION"
log "profile=$PROFILE target=$TARGET opt-level=z"

# --- Build the cdylib -------------------------------------------------------
CARGO_PROFILE_RELEASE_OPT_LEVEL="${CARGO_PROFILE_RELEASE_OPT_LEVEL:-z}" \
  cargo build --manifest-path "$WORKSPACE/Cargo.toml" -p "$CRATE" --target "$TARGET" --release --quiet

RAW_WASM="$TARGET_DIR/$TARGET/$PROFILE/$WASM_NAME.wasm"
[[ -f "$RAW_WASM" ]] || fail "cargo did not produce $RAW_WASM"

# --- wasm-bindgen + wasm-opt ------------------------------------------------
rm -rf "$PKG_DIR"
mkdir -p "$PKG_DIR"
wasm-bindgen \
  --target web \
  --no-typescript \
  --out-dir "$PKG_DIR" \
  --out-name "$WASM_NAME" \
  "$RAW_WASM"

WASM_FILE="$PKG_DIR/${WASM_NAME}_bg.wasm"
JS_FILE="$PKG_DIR/${WASM_NAME}.js"
[[ -f "$WASM_FILE" ]] || fail "wasm-bindgen did not produce $WASM_FILE"
[[ -f "$JS_FILE" ]] || fail "wasm-bindgen did not produce $JS_FILE"

WASM_OPT_FLAGS=(
  -Oz
  --strip-debug
  --strip-dwarf
  --strip-producers
  --enable-reference-types
  --enable-bulk-memory
  --enable-multivalue
  --enable-sign-ext
  --enable-nontrapping-float-to-int
  --enable-mutable-globals
  --enable-gc
  --enable-typed-function-references
  --enable-stringrefs
)
# Enable only the feature flags this binaryen understands: rustc emits a
# small post-MVP feature set that varies with the toolchain; passing an
# unsupported `--enable-*` is fatal, so probe the feature list once.
mapfile -t SUPPORTED < <(wasm-opt --help 2>&1 | grep -oE -- '--enable-[a-z0-9-]+' | sort -u)
EFFECTIVE_FLAGS=(-Oz --strip-debug --strip-dwarf --strip-producers)
for flag in "${WASM_OPT_FLAGS[@]:1}"; do
  for sup in "${SUPPORTED[@]}"; do
    if [[ "$sup" == "$flag" ]]; then
      EFFECTIVE_FLAGS+=("$flag")
      break
    fi
  done
done
OPT_TMP="$PKG_DIR/.${WASM_NAME}_bg.wasm.opt"
wasm-opt "${EFFECTIVE_FLAGS[@]}" -o "$OPT_TMP" "$WASM_FILE"
mv "$OPT_TMP" "$WASM_FILE"

# --- Size gate + hashes -----------------------------------------------------
RAW_BYTES="$(wc -c <"$WASM_FILE" | tr -d ' ')"
GZIP_BYTES="$(gzip -9 -n -c "$WASM_FILE" | wc -c | tr -d ' ')"
WASM_SHA256="$(sha256sum "$WASM_FILE" | awk '{print $1}')"
JS_BYTES="$(wc -c <"$JS_FILE" | tr -d ' ')"
JS_SHA256="$(sha256sum "$JS_FILE" | awk '{print $1}')"

if ((GZIP_BYTES >= SIZE_LIMIT)); then
  fail "gzipped wasm is $GZIP_BYTES bytes >= the $SIZE_LIMIT-byte (350 KiB) gate"
fi

PERMILLE=$((GZIP_BYTES * 1000 / SIZE_LIMIT))
printf -v PCT '%d.%d' $((PERMILLE / 10)) $((PERMILLE % 10))

VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$WORKSPACE/Cargo.toml" | head -n1)"
if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$WORKSPACE/crates/$CRATE/Cargo.toml" | head -n1)"
fi
[[ -n "$VERSION" ]] || fail "could not determine workspace version for manifest.json"
MANIFEST="$PKG_DIR/manifest.json"
{
  printf '{\n'
  printf '  "crate": "%s",\n' "$CRATE"
  printf '  "version": "%s",\n' "$VERSION"
  printf '  "target": "%s",\n' "$TARGET"
  printf '  "profile": "%s",\n' "$PROFILE"
  printf '  "opt_level": "z",\n'
  printf '  "wasm_bindgen": "%s",\n' "$ACTUAL_BINDGEN"
  printf '  "wasm_opt": "%s",\n' "$WASM_OPT_VERSION"
  printf '  "size_gate_bytes": %d,\n' "$SIZE_LIMIT"
  printf '  "files": [\n'
  printf '    {"path": "%s.js", "bytes": %s, "sha256": "%s"},\n' "$WASM_NAME" "$JS_BYTES" "$JS_SHA256"
  printf '    {"path": "%s_bg.wasm", "bytes": %s, "gzip_bytes": %s, "sha256": "%s"}\n' \
    "$WASM_NAME" "$RAW_BYTES" "$GZIP_BYTES" "$WASM_SHA256"
  printf '  ]\n'
  printf '}\n'
} >"$MANIFEST"

log "wasm raw:  $RAW_BYTES bytes"
log "wasm gzip: $GZIP_BYTES bytes (${PCT}% of the $SIZE_LIMIT-byte / 350 KiB gate) — PASS"
log "wasm sha256: $WASM_SHA256"
log "js sha256:   $JS_SHA256"
log "pkg dir: $PKG_DIR"

printf 'WASM_RAW_BYTES=%s\n' "$RAW_BYTES"
printf 'WASM_GZIP_BYTES=%s\n' "$GZIP_BYTES"
printf 'WASM_SHA256=%s\n' "$WASM_SHA256"
printf 'WASM_JS_SHA256=%s\n' "$JS_SHA256"
printf 'PKG_DIR=%s\n' "$PKG_DIR"
