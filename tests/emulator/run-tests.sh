#!/usr/bin/env bash
# KVM-free, container-free tests for the Nix Android & Google TV emulator runners.
# Usage: run-tests.sh <vundabar-android> <vundabar-google-tv>
set -euo pipefail

if [ "$#" -ne 2 ]; then
  printf 'usage: %s <vundabar-android> <vundabar-google-tv>\n' "$0" >&2
  exit 2
fi

RUN_ANDROID="$1"
RUN_TV="$2"
TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/vundabar-emu-tests.XXXXXX")"
cleanup() { rm -rf "$TMP_ROOT"; }
trap cleanup EXIT

pass=0
fail=0
OUT=""
RC=0

ok() { pass=$((pass + 1)); }
bad() {
  fail=$((fail + 1))
  printf 'FAIL: %s\n' "$*" >&2
}

run() {
  OUT=""
  RC=0
  OUT="$("$@" </dev/null 2>&1)" || RC=$?
}

assert_rc() {
  if [ "$RC" -eq "$2" ]; then ok; else
    bad "$1: rc=$RC want=$2"
    printf '%s\n' "$OUT" >&2
  fi
}

assert_out() {
  case "$OUT" in
    *"$2"*) ok ;;
    *)
      bad "$1: output missing '$2'"
      printf '%s\n' "$OUT" >&2
      ;;
  esac
}

assert_file() {
  if [ -f "$2" ] && grep -Fq -- "$3" "$2"; then ok; else
    bad "$1: $2 missing '$3'"
    [ -f "$2" ] && cat "$2" >&2
  fi
}

# Setup mock releases + fake adb/emulator/avdmanager/apksigner.
mkdir -p "$TMP_ROOT/releases" "$TMP_ROOT/bin" "$TMP_ROOT/state"
printf 'apk\n' > "$TMP_ROOT/releases/vundabar-0.1.0.apk"
printf 'apk\n' > "$TMP_ROOT/releases/vundabar-0.2.0-rc1.apk"
printf 'apk\n' > "$TMP_ROOT/releases/vundabar-0.2.0.apk"
printf 'apk\n' > "$TMP_ROOT/releases/vundabar-google-tv-0.1.0.apk"
printf 'apk\n' > "$TMP_ROOT/releases/vundabar-google-tv-0.10.0.apk"
printf 'apk\n' > "$TMP_ROOT/unsigned.apk"

LOG="$TMP_ROOT/calls.log"
export FAKE_LOG="$LOG"
BASH_BIN="${BASH:-$(command -v bash)}"

{
  printf '#!%s\n' "$BASH_BIN"
  cat <<'EOF'
set -euo pipefail
printf 'avdmanager %s\n' "$*" >> "$FAKE_LOG"
path=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -p) path="$2"; shift 2 ;;
    *) shift ;;
  esac
done
mkdir -p "$path"
printf 'avd.ini.encoding=UTF-8\n' > "$path/config.ini"
EOF
} > "$TMP_ROOT/bin/avdmanager"

{
  printf '#!%s\n' "$BASH_BIN"
  cat <<'EOF'
set -euo pipefail
printf 'emulator %s\n' "$*" >> "$FAKE_LOG"
sleep 1
EOF
} > "$TMP_ROOT/bin/emulator"

{
  printf '#!%s\n' "$BASH_BIN"
  cat <<'EOF'
set -euo pipefail
printf 'adb %s\n' "$*" >> "$FAKE_LOG"
case "$*" in
  devices)
    printf 'List of devices attached\n\n'
    ;;
  *"shell getprop sys.boot_completed"*)
    printf '1\n'
    ;;
  *"shell am start"*)
    printf 'Starting: Intent { ok }\n'
    ;;
esac
EOF
} > "$TMP_ROOT/bin/adb"

{
  printf '#!%s\n' "$BASH_BIN"
  cat <<'EOF'
set -euo pipefail
printf 'apksigner %s\n' "$*" >> "$FAKE_LOG"
case "${1:-}" in
  verify)
    if [ "${FAKE_UNSIGNED:-0}" = "1" ]; then exit 1; fi
    exit 0
    ;;
  sign)
    out=""
    src=""
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --out) out="$2"; shift 2 ;;
        *) src="$1"; shift ;;
      esac
    done
    cp "$src" "$out"
    ;;
esac
EOF
} > "$TMP_ROOT/bin/apksigner"
chmod +x "$TMP_ROOT/bin/"*

export VUNDABAR_EMU_STATE_DIR="$TMP_ROOT/state"
export VUNDABAR_ADB_BIN="$TMP_ROOT/bin/adb"
export VUNDABAR_EMULATOR_BIN="$TMP_ROOT/bin/emulator"
export VUNDABAR_AVDMANAGER_BIN="$TMP_ROOT/bin/avdmanager"
export VUNDABAR_APKSIGNER_BIN="$TMP_ROOT/bin/apksigner"

# 1. --help
run "$RUN_ANDROID" --help
assert_rc "android --help" 0
assert_out "android --help" "Usage: vundabar-android"

run "$RUN_TV" --help
assert_rc "google-tv --help" 0
assert_out "google-tv --help" "Usage: vundabar-google-tv"

# 2. --dry-run picks highest release APK for each target independently
run "$RUN_ANDROID" --dry-run --releases-dir "$TMP_ROOT/releases"
assert_rc "android --dry-run" 0
assert_out "android --dry-run" "APK: $TMP_ROOT/releases/vundabar-0.2.0.apk"
assert_out "android --dry-run" "system-images;android-36;google_apis;x86_64"
assert_out "android --dry-run" "http://10.0.2.2:8097"

run "$RUN_TV" --dry-run --releases-dir "$TMP_ROOT/releases"
assert_rc "google-tv --dry-run" 0
assert_out "google-tv --dry-run" "APK: $TMP_ROOT/releases/vundabar-google-tv-0.10.0.apk"
assert_out "google-tv --dry-run" "system-images;android-36;android-tv;x86_64"
assert_out "google-tv --dry-run" "LEANBACK_LAUNCHER -p dev.vundabar.mobile"

# 3. Runtime android flow with unsigned APK auto-signing
: > "$LOG"
run env FAKE_UNSIGNED=1 "$RUN_ANDROID" --apk "$TMP_ROOT/unsigned.apk" --headless
assert_rc "android unsigned auto-sign" 0
assert_out "android unsigned auto-sign" "APK is unsigned"
assert_file "avd created" "$LOG" "avdmanager create avd"
assert_file "emulator launched" "$LOG" "emulator -avd vundabar-android-api36"
assert_file "adb reverse" "$LOG" "adb -s emulator-5554 reverse tcp:8097 tcp:8097"
assert_file "apksigner signed" "$LOG" "apksigner sign"
assert_file "adb install" "$LOG" "adb -s emulator-5554 install -r -d"
assert_file "normal launch" "$LOG" "android.intent.category.LAUNCHER -n dev.vundabar.mobile/dev.vundabar.mobile.MainActivity"

# 4. Runtime google-tv flow with releases/ discovery + Leanback launch
: > "$LOG"
run env FAKE_UNSIGNED=0 "$RUN_TV" --releases-dir "$TMP_ROOT/releases" --headless
assert_rc "google-tv runtime" 0
assert_file "tv avd created" "$LOG" "system-images;android-36;android-tv;x86_64"
assert_file "tv emulator launched" "$LOG" "emulator -avd vundabar-google-tv-api36"
assert_file "tv install latest" "$LOG" "install -r -d $TMP_ROOT/releases/vundabar-google-tv-0.10.0.apk"
assert_file "tv leanback launch" "$LOG" "android.intent.category.LEANBACK_LAUNCHER -p dev.vundabar.mobile"

printf 'emulator runner tests: %s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
