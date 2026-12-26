#!/usr/bin/env bash
# Container-free, binder-free tests for the Vundabar Waydroid runners.
#
# The runners are exercised against fake `waydroid`, `adb`, `systemctl` and
# `sudo` CLIs under tests/waydroid/ (see fake-waydroid / fake-adb for the
# simulated behaviour and environment knobs). This validates:
#   * `--help` / `--dry-run` output and exit codes (no Waydroid invocation);
#   * status parsing and the `--status` / `--stop` exit codes;
#   * session auto-start (container service already active), UI launch, stop;
#   * APK package auto-detection fallback, --package/--apk overrides, install
#     verification through `waydroid app list`, `--reinstall` ordering,
#     `--no-launch`, and install-failure detection;
#   * mobile launch through `waydroid app launch`, process verification and
#     the monkey fallback;
#   * TV display props (1920x1080, padding 0, 320 dpi via GRID_UNIT_PX),
#     session restart when props differ, --no-restart, --restore, the implicit
#     LEANBACK_LAUNCHER resolve, explicit-component fallback, and the
#     no-shell-channel fallback to `waydroid app launch`.
#
# What it cannot validate: real binder/container startup, Android boot,
# PackageInstaller, real adb connectivity, Wayland/GPU rendering, Leanback
# layout or D-pad focus. Those require a real Waydroid host (docs/waydroid.md).
#
# Usage: run-tests.sh <vundabar-waydroid> <vundabar-waydroid-android> <vundabar-waydroid-google-tv>
set -euo pipefail

if [ "$#" -ne 3 ]; then
  printf 'usage: %s <vundabar-waydroid> <vundabar-waydroid-android> <vundabar-waydroid-google-tv>\n' "$0" >&2
  exit 2
fi

RUN_SESSION="$1"
RUN_MOBILE="$2"
RUN_TV="$3"
ROOT="$(cd -- "$(dirname -- "$0")" && pwd)"
BASH_BIN="${BASH:-$(command -v bash)}"
ORIG_PATH="$PATH"
TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/vundabar-waydroid-tests.XXXXXX")"
cleanup() { rm -rf "$TMP_ROOT"; }
trap cleanup EXIT

pass=0
fail=0
OUT=""
RC=0
CASE=""

ok() { pass=$((pass + 1)); }
fail() {
  fail=$((fail + 1))
  printf 'FAIL: %s\n' "$*" >&2
}

run() {
  OUT=""
  RC=0
  OUT="$("$@" </dev/null 2>&1)" || RC=$?
}

assert_rc() {
  local label="$1" want="$2"
  if [ "$RC" -eq "$want" ]; then
    ok
  else
    fail "$label: exit code $RC (want $want)"
    printf '%s\n' "--- output ---" "$OUT" "--------------" >&2
  fi
}

assert_rc_nonzero() {
  local label="$1"
  if [ "$RC" -ne 0 ]; then
    ok
  else
    fail "$label: expected a non-zero exit code"
    printf '%s\n' "--- output ---" "$OUT" "--------------" >&2
  fi
}

assert_out() {
  local label="$1" needle="$2"
  case "$OUT" in
    *"$needle"*) ok ;;
    *)
      fail "$label: output is missing '$needle'"
      printf '%s\n' "--- output ---" "$OUT" "--------------" >&2
      ;;
  esac
}

assert_out_not() {
  local label="$1" needle="$2"
  case "$OUT" in
    *"$needle"*)
      fail "$label: output unexpectedly contains '$needle'"
      printf '%s\n' "--- output ---" "$OUT" "--------------" >&2
      ;;
    *) ok ;;
  esac
}

assert_eq() {
  local label="$1" want="$2" got="$3"
  if [ "$got" = "$want" ]; then
    ok
  else
    fail "$label: got '$got' (want '$want')"
  fi
}

# assert_file LABEL FILE NEEDLE: FILE contains the fixed string NEEDLE.
assert_file() {
  local label="$1" file="$2" needle="$3"
  if [ -f "$file" ] && grep -Fq -- "$needle" "$file"; then
    ok
  else
    fail "$label: $file does not contain '$needle'"
    if [ -f "$file" ]; then
      printf '%s\n' "--- $file ---" >&2
      cat "$file" >&2
    fi
  fi
}

assert_file_not() {
  local label="$1" file="$2" needle="$3"
  if [ -f "$file" ] && grep -Fq -- "$needle" "$file"; then
    fail "$label: $file unexpectedly contains '$needle'"
    printf '%s\n' "--- $file ---" >&2
    cat "$file" >&2
  else
    ok
  fi
}

assert_absent() {
  local label="$1" path="$2"
  if [ -e "$path" ]; then
    fail "$label: $path should not exist"
  else
    ok
  fi
}

# first_index FILE NEEDLE: index of the first line containing NEEDLE, or -1.
first_index() {
  local file="$1" needle="$2" i=0 line=""
  if [ -f "$file" ]; then
    while IFS= read -r line; do
      case "$line" in
        *"$needle"*)
          printf '%s\n' "$i"
          return 0
          ;;
      esac
      i=$((i + 1))
    done < "$file"
  fi
  printf '%s\n' -1
}

copy_fake() {
  local src="$ROOT/$1" dst="$2"
  {
    printf '#!%s\n' "$BASH_BIN"
    cat "$src"
  } > "$dst"
  chmod +x "$dst"
}

# Fresh isolated state per test case. Exported env:
#   FAKE_WD_STATE                 fake waydroid/adb state + call logs
#   VUNDABAR_WAYDROID_STATE_DIR   runner state dir (session.log)
#   VUNDABAR_WAYDROID_BIN         fake waydroid CLI
#   VUNDABAR_ADB_BIN              fake adb
#   PATH                          adds fake systemctl + fake sudo
new_case() {
  CASE="$TMP_ROOT/$1"
  mkdir -p "$CASE/bin" "$CASE/state"
  export FAKE_WD_STATE="$CASE/state"
  export VUNDABAR_WAYDROID_STATE_DIR="$CASE/runner-state"
  export VUNDABAR_WAYDROID_BIN="$CASE/bin/waydroid"
  export VUNDABAR_ADB_BIN="$CASE/bin/adb"
  unset VUNDABAR_WAYDROID_APK VUNDABAR_WAYDROID_PACKAGE VUNDABAR_RELEASES_DIR
  unset FAKE_WD_UNINITIALIZED FAKE_WD_SESSION_FAIL FAKE_WD_INSTALL_FAIL FAKE_WD_INSTALL_PACKAGE
  unset FAKE_WD_LAUNCH_FAIL FAKE_WD_NO_IP FAKE_WD_DEFAULT_DENSITY
  unset FAKE_WD_LEANBACK_MISSING FAKE_WD_CLASS_MISSING FAKE_WD_AM_FAIL FAKE_WD_AM_NO_START
  unset FAKE_WD_MONKEY_FAIL FAKE_WD_MONKEY_NO_START FAKE_WD_ADB_OFFLINE FAKE_WD_SERVICE_INACTIVE
  export FAKE_WD_DEFAULT_DENSITY=240
  export VUNDABAR_WAYDROID_APP_WAIT=1
  export VUNDABAR_WAYDROID_INSTALL_WAIT=5
  export VUNDABAR_WAYDROID_BOOT_TIMEOUT=10
  export PATH="$CASE/bin:$ORIG_PATH"
  copy_fake fake-waydroid "$CASE/bin/waydroid"
  copy_fake fake-adb "$CASE/bin/adb"
  copy_fake fake-systemctl "$CASE/bin/systemctl"
  copy_fake fake-sudo "$CASE/bin/sudo"
  printf 'not a real apk\n' > "$CASE/vundabar-mobile.apk"
  printf 'not a real apk\n' > "$CASE/fake.apk"
  mkdir -p "$CASE/releases"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-0.1.0.apk"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-0.2.0-rc1.apk"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-0.2.0.apk"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-0.10.0.apk"
  printf 'checksum\n' > "$CASE/releases/vundabar-0.10.0.apk.sha256"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-mobile-v9.9.9-universal-release.apk"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-google-tv-0.1.0.apk"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-google-tv-0.10.0.apk"
  printf 'not a real apk\n' > "$CASE/releases/vundabar-google-tv-1.0.0.apk"
  printf 'checksum\n' > "$CASE/releases/vundabar-google-tv-1.0.0.apk.sha256"
}

fake_running() {
  printf 'RUNNING\n' > "$FAKE_WD_STATE/session"
  printf 'RUNNING\n' > "$FAKE_WD_STATE/container"
}

fake_stopped() {
  printf 'STOPPED\n' > "$FAKE_WD_STATE/session"
  printf 'STOPPED\n' > "$FAKE_WD_STATE/container"
}

set_prop_state() {
  mkdir -p "$FAKE_WD_STATE/props"
  printf '%s\n' "$2" > "$FAKE_WD_STATE/props/$1"
}

set_density_state() {
  printf '%s\n' "$1" > "$FAKE_WD_STATE/density"
}

# Pre-set a running session with the TV target display already active, so a TV
# test can skip the restart path.
tv_display_active() {
  fake_running
  set_prop_state persist.waydroid.width 1920
  set_prop_state persist.waydroid.height 1080
  set_prop_state persist.waydroid.width_padding 0
  set_prop_state persist.waydroid.height_padding 0
  set_density_state 320
}

# ---------------------------------------------------------------------------
# Tests
# ---------------------------------------------------------------------------

test_help() {
  new_case help
  local r=""
  for r in "$RUN_SESSION" "$RUN_MOBILE" "$RUN_TV"; do
    run "$r" --help
    assert_rc "help $(basename "$r")" 0
    assert_out "help $(basename "$r")" "Usage:"
  done
}

test_session_dry_run() {
  new_case session-dry-run
  run "$RUN_SESSION" --dry-run
  assert_rc "session --dry-run" 0
  assert_out "session --dry-run" "waydroid status"
  assert_out "session --dry-run" "waydroid session start"
  assert_out "session --dry-run" "waydroid show-full-ui"
  assert_out "session --dry-run" "sudo systemctl start waydroid-container"
  assert_absent "session --dry-run must not invoke waydroid" "$FAKE_WD_STATE/calls.log"

  run "$RUN_SESSION" --status --dry-run
  assert_rc "session --status --dry-run" 0
  assert_out "session --status --dry-run" "waydroid status"
  assert_absent "session --status --dry-run must not invoke waydroid" "$FAKE_WD_STATE/calls.log"

  run "$RUN_SESSION" --stop --dry-run
  assert_rc "session --stop --dry-run" 0
  assert_out "session --stop --dry-run" "waydroid session stop"
  assert_absent "session --stop --dry-run must not invoke waydroid" "$FAKE_WD_STATE/calls.log"
}

test_session_status() {
  new_case session-status
  fake_stopped
  run "$RUN_SESSION" --status
  assert_rc "session --status stopped" 1
  assert_out "session --status stopped" $'Session:\tSTOPPED'

  fake_running
  run "$RUN_SESSION" --status
  assert_rc "session --status running" 0
  assert_out "session --status running" $'Session:\tRUNNING'
  assert_out "session --status running" $'IP address:\t192.168.240.42'

  run env FAKE_WD_UNINITIALIZED=1 "$RUN_SESSION" --status
  assert_rc "session --status uninitialized" 1
  assert_out "session --status uninitialized" "not initialized"

  run env FAKE_WD_UNINITIALIZED=1 "$RUN_SESSION"
  assert_rc "session start uninitialized" 1
  assert_out "session start uninitialized" "Waydroid is not initialized"

  run "$RUN_SESSION" --bogus
  assert_rc "session unknown argument" 2
  assert_out "session unknown argument" "unknown argument: --bogus"
}

test_session_lifecycle() {
  new_case session-lifecycle
  fake_stopped
  run "$RUN_SESSION"
  assert_rc "session start" 0
  assert_out "session start" "Waydroid UI requested"
  assert_eq "session state after start" RUNNING "$(cat "$FAKE_WD_STATE/session")"
  assert_file "session start calls" "$FAKE_WD_STATE/calls.log" "waydroid session start"
  assert_file "session start calls" "$FAKE_WD_STATE/calls.log" "waydroid show-full-ui"

  run "$RUN_SESSION" --stop
  assert_rc "session stop" 0
  assert_out "session stop" "Waydroid session stopped"
  assert_eq "session state after stop" STOPPED "$(cat "$FAKE_WD_STATE/session")"
  assert_file "session stop calls" "$FAKE_WD_STATE/calls.log" "waydroid session stop"

  run "$RUN_SESSION" --stop
  assert_rc "session stop when already stopped" 0
  assert_out "session stop when already stopped" "already stopped"
}

test_session_start_failure() {
  new_case session-start-failure
  fake_stopped
  run env FAKE_WD_SESSION_FAIL=1 "$RUN_SESSION"
  assert_rc "session start failure" 1
  assert_out "session start failure" "exited before the session became RUNNING"
  assert_out "session start failure" "hint: check the Waydroid container service"
}

test_mobile_dry_run() {
  new_case mobile-dry-run
  run "$RUN_MOBILE" --dry-run --apk "$CASE/vundabar-mobile.apk"
  assert_rc "mobile --dry-run" 0
  assert_out "mobile --dry-run" "package: dev.vundabar.mobile.debug"
  assert_out "mobile --dry-run" "activity: dev.vundabar.mobile.MainActivity"
  assert_out "mobile --dry-run" "waydroid app install $CASE/vundabar-mobile.apk"
  assert_out "mobile --dry-run" "waydroid app launch dev.vundabar.mobile.debug"
  assert_out "mobile --dry-run" "monkey -p dev.vundabar.mobile.debug -c android.intent.category.LAUNCHER 1"
  assert_out "mobile --dry-run" "am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n dev.vundabar.mobile.debug/dev.vundabar.mobile.MainActivity"
  assert_out "mobile --dry-run" "http://192.168.240.1:8097"
  assert_absent "mobile --dry-run must not invoke waydroid" "$FAKE_WD_STATE/calls.log"

  run "$RUN_MOBILE" --dry-run --apk "$CASE/fake.apk" --package com.example.demo --reinstall --no-launch
  assert_rc "mobile --dry-run overrides" 0
  assert_out "mobile --dry-run overrides" "package: com.example.demo"
  assert_out "mobile --dry-run overrides" "waydroid app remove com.example.demo"
  assert_out "mobile --dry-run overrides" "waydroid app install $CASE/fake.apk"
  assert_out_not "mobile --no-launch dry-run must not plan a launch" "waydroid app launch"

  run "$RUN_MOBILE" --dry-run --releases-dir "$CASE/releases"
  assert_rc "android --dry-run latest release APK" 0
  assert_out "android --dry-run latest release APK" "$CASE/releases/vundabar-0.10.0.apk"
  assert_out "android --dry-run latest release APK" "package: dev.vundabar.mobile"

  run "$RUN_MOBILE" --dry-run --apk "$CASE/missing.apk"
  assert_rc "mobile missing APK" 1
  assert_out "mobile missing APK" "APK not found"

  run "$RUN_MOBILE" --dry-run --apk "$CASE/fake.apk" --package dev.vundabar.mobile.debug --activity .MainActivity
  assert_rc "mobile --activity override" 0
  assert_out "mobile --activity override" "activity: .MainActivity"
}

test_mobile_install_launch() {
  new_case mobile-install-launch
  fake_running
  run "$RUN_MOBILE" --apk "$CASE/vundabar-mobile.apk"
  assert_rc "mobile install+launch" 0
  assert_out "mobile install+launch" "Package: dev.vundabar.mobile.debug"
  assert_out "mobile install+launch" "Installed package: dev.vundabar.mobile.debug"
  assert_out "mobile install+launch" "App is running: dev.vundabar.mobile.debug"
  assert_file "mobile install calls" "$FAKE_WD_STATE/calls.log" "waydroid app install $CASE/vundabar-mobile.apk"
  assert_file "mobile launch calls" "$FAKE_WD_STATE/calls.log" "waydroid app launch dev.vundabar.mobile.debug"
  assert_file "mobile verification" "$FAKE_WD_STATE/adb.log" "adb -s 192.168.240.42:5555 shell pidof dev.vundabar.mobile.debug"
}

test_mobile_launch_fallback() {
  new_case mobile-launch-fallback
  fake_running
  export FAKE_WD_LAUNCH_FAIL=1
  run "$RUN_MOBILE" --apk "$CASE/fake.apk" --package dev.vundabar.mobile.debug
  assert_rc "mobile monkey fallback" 0
  assert_out "mobile monkey fallback" "Fallback: launching dev.vundabar.mobile.debug via monkey"
  assert_out "mobile monkey fallback" "App is running: dev.vundabar.mobile.debug"
  assert_file "mobile monkey fallback" "$FAKE_WD_STATE/adb.log" "shell monkey -p dev.vundabar.mobile.debug -c android.intent.category.LAUNCHER 1"

  # monkey and am start both fail -> the runner must report an error.
  new_case mobile-launch-failure
  fake_running
  export FAKE_WD_LAUNCH_FAIL=1 FAKE_WD_MONKEY_FAIL=1 FAKE_WD_AM_FAIL=1
  run "$RUN_MOBILE" --apk "$CASE/fake.apk" --package dev.vundabar.mobile.debug
  assert_rc_nonzero "mobile total launch failure"
  assert_out "mobile total launch failure" "could not launch dev.vundabar.mobile.debug through any channel"
}

test_mobile_install_failure() {
  new_case mobile-install-failure
  fake_running
  export FAKE_WD_INSTALL_FAIL=1
  export VUNDABAR_WAYDROID_INSTALL_WAIT=2
  run "$RUN_MOBILE" --apk "$CASE/fake.apk" --package dev.vundabar.mobile.debug
  assert_rc "mobile install failure" 1
  assert_out "mobile install failure" "did not appear in 'waydroid app list'"
  assert_out "mobile install failure" "Installed packages: (none)"
  assert_out_not "mobile install failure must not launch" "Launching dev.vundabar.mobile.debug"
}

test_mobile_reinstall_and_no_launch() {
  new_case mobile-reinstall
  fake_running
  printf 'dev.vundabar.mobile.debug\n' > "$FAKE_WD_STATE/installed"
  run "$RUN_MOBILE" --apk "$CASE/fake.apk" --package dev.vundabar.mobile.debug --reinstall --no-launch
  assert_rc "mobile reinstall --no-launch" 0
  assert_out "mobile reinstall --no-launch" "Removing existing package dev.vundabar.mobile.debug"
  assert_out "mobile reinstall --no-launch" "Skipping launch (--no-launch)"
  assert_out "mobile reinstall --no-launch" "Installed package: dev.vundabar.mobile.debug"
  assert_out_not "mobile --no-launch must not report a launch" "Launching dev.vundabar.mobile.debug"
  assert_file_not "mobile --no-launch must not call app launch" "$FAKE_WD_STATE/calls.log" "waydroid app launch"
  local ri="" ii=""
  ri="$(first_index "$FAKE_WD_STATE/calls.log" 'waydroid app remove dev.vundabar.mobile.debug')"
  ii="$(first_index "$FAKE_WD_STATE/calls.log" 'waydroid app install ')"
  if [ "$ri" -ge 0 ] && [ "$ii" -gt "$ri" ]; then
    ok
  else
    fail "reinstall: 'app remove' ($ri) must precede 'app install' ($ii)"
  fi
}

test_mobile_package_override() {
  new_case mobile-package-override
  fake_running
  export FAKE_WD_INSTALL_PACKAGE=com.example.custom
  run "$RUN_MOBILE" --apk "$CASE/fake.apk" --package com.example.custom
  assert_rc "mobile custom package" 0
  assert_out "mobile custom package" "Installed package: com.example.custom"
  assert_out "mobile custom package" "App is running: com.example.custom"
  assert_file "mobile custom package" "$FAKE_WD_STATE/calls.log" "waydroid app launch com.example.custom"
  assert_file "mobile custom package" "$FAKE_WD_STATE/adb.log" "shell pidof com.example.custom"
}

test_mobile_no_shell_channel() {
  new_case mobile-no-shell
  fake_running
  export FAKE_WD_NO_IP=1
  run "$RUN_MOBILE" --apk "$CASE/fake.apk" --package dev.vundabar.mobile.debug
  assert_rc "mobile no shell channel" 0
  assert_out "mobile no shell channel" "No adb/root shell channel is available to verify the app process"
  assert_file "mobile no shell channel" "$FAKE_WD_STATE/calls.log" "waydroid app launch dev.vundabar.mobile.debug"
  assert_out_not "mobile no shell channel must not claim verification" "App is running:"
}

test_tv_dry_run() {
  new_case tv-dry-run
  run "$RUN_TV" --dry-run --apk "$CASE/vundabar-mobile.apk"
  assert_rc "tv --dry-run" 0
  assert_out "tv --dry-run" "persist.waydroid.width 1920"
  assert_out "tv --dry-run" "persist.waydroid.height 1080"
  assert_out "tv --dry-run" "persist.waydroid.width_padding 0"
  assert_out "tv --dry-run" "persist.waydroid.height_padding 0"
  assert_out "tv --dry-run" "GRID_UNIT_PX=16"
  assert_out "tv --dry-run" "logical viewport 960x540 dp"
  assert_out "tv --dry-run" "LEANBACK_LAUNCHER -p dev.vundabar.mobile.debug"
  assert_out "tv --dry-run" "LEANBACK_LAUNCHER -n dev.vundabar.mobile.debug/dev.vundabar.mobile.MainActivity"
  assert_out "tv --dry-run" "waydroid app install $CASE/vundabar-mobile.apk"
  assert_out "tv --dry-run" "waydroid app launch dev.vundabar.mobile.debug"
  assert_absent "tv --dry-run must not invoke waydroid" "$FAKE_WD_STATE/calls.log"

  run "$RUN_TV" --dry-run --apk "$CASE/fake.apk" --dpi 240 --width 1920 --height 1080 --package com.example.demo
  assert_rc "tv --dry-run custom display" 0
  assert_out "tv --dry-run custom display" "1920x1080 @ 240 dpi (GRID_UNIT_PX=12)"
  assert_out "tv --dry-run custom display" "logical viewport 1280x720 dp"
  assert_out "tv --dry-run custom display" "LEANBACK_LAUNCHER -p com.example.demo"
  assert_out "tv --dry-run custom display" "LEANBACK_LAUNCHER -n com.example.demo/dev.vundabar.mobile.MainActivity"

  run "$RUN_TV" --dry-run --apk "$CASE/vundabar-mobile.apk" --restore
  assert_rc "tv --dry-run --restore" 0
  assert_out "tv --dry-run --restore" 'waydroid prop set persist.waydroid.width ""'
  assert_out "tv --dry-run --restore" 'waydroid prop set persist.waydroid.height ""'
  assert_out "tv --dry-run --restore" 'waydroid prop set persist.waydroid.width_padding ""'
  assert_out "tv --dry-run --restore" 'waydroid prop set persist.waydroid.height_padding ""'
  assert_out "tv --dry-run --restore" "waydroid session stop"

  run "$RUN_TV" --dry-run --reset-size
  assert_rc "tv --dry-run --reset-size" 0
  assert_out "tv --dry-run --reset-size" 'waydroid prop set persist.waydroid.width ""'
  assert_absent "tv --dry-run restore must not invoke waydroid" "$FAKE_WD_STATE/calls.log"

  run "$RUN_TV" --dry-run --apk "$CASE/vundabar-mobile.apk" --width abc
  assert_rc "tv bad --width" 2
  assert_out "tv bad --width" "--width must be an integer"
  run "$RUN_TV" --dry-run --apk "$CASE/vundabar-mobile.apk" --height 10000
  assert_rc "tv bad --height" 2
  assert_out "tv bad --height" "--height must be between 1 and 9999"
  run "$RUN_TV" --dry-run --apk "$CASE/vundabar-mobile.apk" --dpi 310
  assert_rc "tv bad --dpi" 2
  assert_out "tv bad --dpi" "multiple of 20"
  run "$RUN_TV" --dry-run --apk "$CASE/vundabar-mobile.apk" --dpi 0
  assert_rc "tv zero --dpi" 2
  run "$RUN_TV" --dry-run --apk "$CASE/vundabar-mobile.apk" --width 0
  assert_rc "tv zero --width" 2
}

test_tv_runtime() {
  new_case tv-runtime
  fake_stopped
  run "$RUN_TV" --apk "$CASE/vundabar-mobile.apk"
  assert_rc "tv runtime" 0
  assert_out "tv runtime" "Applied display: 1920x1080 @ 320 dpi"
  assert_out "tv runtime" "Launching dev.vundabar.mobile.debug with the Leanback intent"
  assert_out "tv runtime" "LEANBACK_LAUNCHER intent resolved"
  assert_out "tv runtime" "App is running (LEANBACK_LAUNCHER intent resolved): dev.vundabar.mobile.debug"
  assert_eq "tv width prop" 1920 "$(cat "$FAKE_WD_STATE/props/persist.waydroid.width")"
  assert_eq "tv height prop" 1080 "$(cat "$FAKE_WD_STATE/props/persist.waydroid.height")"
  assert_eq "tv width_padding" 0 "$(cat "$FAKE_WD_STATE/props/persist.waydroid.width_padding")"
  assert_eq "tv height_padding" 0 "$(cat "$FAKE_WD_STATE/props/persist.waydroid.height_padding")"
  assert_eq "tv density" 320 "$(cat "$FAKE_WD_STATE/density")"
  assert_file "tv calls: width prop" "$FAKE_WD_STATE/calls.log" "waydroid prop set persist.waydroid.width 1920"
  assert_file "tv calls: height prop" "$FAKE_WD_STATE/calls.log" "waydroid prop set persist.waydroid.height 1080"
  assert_file "tv calls: session restart" "$FAKE_WD_STATE/calls.log" "waydroid session stop"
  assert_file "tv calls: install" "$FAKE_WD_STATE/calls.log" "waydroid app install $CASE/vundabar-mobile.apk"
  assert_file "tv adb: leanback intent" "$FAKE_WD_STATE/adb.log" "shell am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p dev.vundabar.mobile.debug"
  assert_file_not "tv: implicit leanback must avoid the platform fallback" "$FAKE_WD_STATE/calls.log" "waydroid app launch"
}

test_tv_leanback_fallback() {
  new_case tv-leanback-fallback
  tv_display_active
  export FAKE_WD_LEANBACK_MISSING=1
  run "$RUN_TV" --apk "$CASE/vundabar-mobile.apk"
  assert_rc "tv leanback fallback" 0
  assert_out "tv leanback fallback" "Display already active: 1920x1080 @ 320 dpi"
  assert_out "tv leanback fallback" "implicit LEANBACK_LAUNCHER intent did not resolve"
  assert_out "tv leanback fallback" "explicit Leanback component"
  assert_out "tv leanback fallback" "App is running (explicit Leanback component)"
  assert_file "tv leanback fallback" "$FAKE_WD_STATE/adb.log" "shell am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -n dev.vundabar.mobile.debug/dev.vundabar.mobile.MainActivity"
  assert_file_not "tv leanback fallback must not restart the session" "$FAKE_WD_STATE/calls.log" "waydroid session stop"
  assert_file_not "tv leanback fallback must not use the normal launcher" "$FAKE_WD_STATE/calls.log" "waydroid app launch"
}

test_tv_no_restart() {
  new_case tv-no-restart
  fake_running
  set_prop_state persist.waydroid.width 1920
  set_prop_state persist.waydroid.height 1080
  set_prop_state persist.waydroid.width_padding 0
  set_prop_state persist.waydroid.height_padding 0
  set_density_state 240
  run "$RUN_TV" --apk "$CASE/vundabar-mobile.apk" --no-restart
  assert_rc "tv --no-restart" 0
  assert_out "tv --no-restart" "--no-restart: the display props were stored"
  assert_out "tv --no-restart" "Density: current '240' differs from the requested 320 dpi"
  assert_file_not "tv --no-restart must not stop the session" "$FAKE_WD_STATE/calls.log" "waydroid session stop"
  assert_out "tv --no-restart" "App is running (LEANBACK_LAUNCHER intent resolved)"
}

test_tv_restore() {
  new_case tv-restore
  tv_display_active
  run "$RUN_TV" --restore
  assert_rc "tv --restore" 0
  assert_out "tv --restore" "Default display restored"
  assert_out "tv --restore" "current ro.sf.lcd_density: 240"
  assert_absent "restore: width prop unset" "$FAKE_WD_STATE/props/persist.waydroid.width"
  assert_absent "restore: height prop unset" "$FAKE_WD_STATE/props/persist.waydroid.height"
  assert_absent "restore: width_padding unset" "$FAKE_WD_STATE/props/persist.waydroid.width_padding"
  assert_absent "restore: height_padding unset" "$FAKE_WD_STATE/props/persist.waydroid.height_padding"
  assert_absent "restore: density override reset" "$FAKE_WD_STATE/density"
  assert_file "restore: unset width call" "$FAKE_WD_STATE/calls.log" "waydroid prop set persist.waydroid.width "
  assert_file "restore: session stop" "$FAKE_WD_STATE/calls.log" "waydroid session stop"
  assert_file "restore: session start" "$FAKE_WD_STATE/calls.log" "waydroid session start"
  assert_file_not "restore must not install the APK" "$FAKE_WD_STATE/calls.log" "waydroid app install"
}

test_tv_no_shell_channel() {
  new_case tv-no-shell
  tv_display_active
  export FAKE_WD_NO_IP=1
  run "$RUN_TV" --apk "$CASE/vundabar-mobile.apk"
  assert_rc "tv no shell channel" 0
  assert_out "tv no shell channel" "no adb/root shell channel available"
  assert_out "tv no shell channel" "Launch requested via 'waydroid app launch'. No adb/root shell channel is available to verify the app process."
  assert_file "tv no shell channel" "$FAKE_WD_STATE/calls.log" "waydroid app launch dev.vundabar.mobile.debug"
  assert_absent "tv no shell channel must not touch adb" "$FAKE_WD_STATE/adb.log"
  assert_out_not "tv no shell channel must not claim the leanback intent" "LEANBACK_LAUNCHER intent resolved"
}

test_tv_total_launch_failure() {
  new_case tv-launch-failure
  tv_display_active
  export FAKE_WD_AM_FAIL=1 FAKE_WD_LAUNCH_FAIL=1 FAKE_WD_MONKEY_FAIL=1
  run "$RUN_TV" --apk "$CASE/vundabar-mobile.apk"
  assert_rc "tv total launch failure" 1
  assert_out "tv total launch failure" "could not launch dev.vundabar.mobile.debug through any channel"
  assert_file "tv total launch failure tries monkey" "$FAKE_WD_STATE/adb.log" "shell monkey -p dev.vundabar.mobile.debug"
}

test_release_discovery() {
  new_case release-discovery

  # android picks highest vundabar-<version>.apk and ignores google-tv/mobile/sha256.
  run "$RUN_MOBILE" --dry-run --releases-dir "$CASE/releases"
  assert_rc "release discovery android" 0
  assert_out "release discovery android" "APK: $CASE/releases/vundabar-0.10.0.apk"
  assert_out "release discovery android" "package: dev.vundabar.mobile"

  # google-tv picks highest vundabar-google-tv-<version>.apk.
  run "$RUN_TV" --dry-run --releases-dir "$CASE/releases"
  assert_rc "release discovery google-tv" 0
  assert_out "release discovery google-tv" "APK: $CASE/releases/vundabar-google-tv-1.0.0.apk"
  assert_out "release discovery google-tv" "package: dev.vundabar.mobile"

  # Pre-release sorts below final release (1.0.0 > 1.0.0-rc1), and next prerelease wins over older final.
  mkdir -p "$CASE/rel-pre"
  printf 'apk\n' > "$CASE/rel-pre/vundabar-1.0.0-rc1.apk"
  printf 'apk\n' > "$CASE/rel-pre/vundabar-1.0.0.apk"
  run "$RUN_MOBILE" --dry-run --releases-dir "$CASE/rel-pre"
  assert_rc "release pre vs final" 0
  assert_out "release pre vs final" "APK: $CASE/rel-pre/vundabar-1.0.0.apk"

  printf 'apk\n' > "$CASE/rel-pre/vundabar-1.1.0-rc1.apk"
  run "$RUN_MOBILE" --dry-run --releases-dir "$CASE/rel-pre"
  assert_rc "release newer prerelease" 0
  assert_out "release newer prerelease" "APK: $CASE/rel-pre/vundabar-1.1.0-rc1.apk"

  # Leading v prefix compares cleanly against bare versions.
  mkdir -p "$CASE/rel-v"
  printf 'apk\n' > "$CASE/rel-v/vundabar-google-tv-0.2.0.apk"
  printf 'apk\n' > "$CASE/rel-v/vundabar-google-tv-v0.3.0.apk"
  run "$RUN_TV" --dry-run --releases-dir "$CASE/rel-v"
  assert_rc "release v-prefix" 0
  assert_out "release v-prefix" "APK: $CASE/rel-v/vundabar-google-tv-v0.3.0.apk"

  # VUNDABAR_RELEASES_DIR override and auto-discovery walking up from a subdir.
  run env VUNDABAR_RELEASES_DIR="$CASE/releases" "$RUN_TV" --dry-run
  assert_rc "release env override" 0
  assert_out "release env override" "APK: $CASE/releases/vundabar-google-tv-1.0.0.apk"

  mkdir -p "$CASE/repo/releases" "$CASE/repo/sub/dir"
  printf '# flake\n' > "$CASE/repo/flake.nix"
  printf 'apk\n' > "$CASE/repo/releases/vundabar-2.0.0.apk"
  printf 'apk\n' > "$CASE/repo/releases/vundabar-google-tv-2.1.0.apk"
  OUT=""
  RC=0
  OUT="$(cd "$CASE/repo/sub/dir" && "$RUN_MOBILE" --dry-run </dev/null 2>&1)" || RC=$?
  assert_rc "release subdir autodiscover android" 0
  assert_out "release subdir autodiscover android" "APK: $CASE/repo/releases/vundabar-2.0.0.apk"
  OUT=""
  RC=0
  OUT="$(cd "$CASE/repo/sub/dir" && "$RUN_TV" --dry-run </dev/null 2>&1)" || RC=$?
  assert_rc "release subdir autodiscover google-tv" 0
  assert_out "release subdir autodiscover google-tv" "APK: $CASE/repo/releases/vundabar-google-tv-2.1.0.apk"

  # Missing directory and mismatched-only directory fail cleanly.
  run "$RUN_MOBILE" --dry-run --releases-dir "$CASE/does-not-exist"
  assert_rc "release missing dir" 1
  assert_out "release missing dir" "releases directory not found"

  mkdir -p "$CASE/tv-only"
  printf 'apk\n' > "$CASE/tv-only/vundabar-google-tv-3.0.0.apk"
  run "$RUN_MOBILE" --dry-run --releases-dir "$CASE/tv-only"
  assert_rc "release android rejects tv-only dir" 1
  assert_out "release android rejects tv-only dir" "no release APK matching 'vundabar-<version>.apk'"

  # Runtime install via releases/ uses the latest release APK and dev.vundabar.mobile.
  fake_running
  export FAKE_WD_INSTALL_PACKAGE=dev.vundabar.mobile
  run "$RUN_MOBILE" --releases-dir "$CASE/releases"
  assert_rc "release runtime android" 0
  assert_file "release runtime android install" "$FAKE_WD_STATE/calls.log" "waydroid app install $CASE/releases/vundabar-0.10.0.apk"
  assert_out "release runtime android running" "App is running: dev.vundabar.mobile"
}

# ---------------------------------------------------------------------------
# Run
# ---------------------------------------------------------------------------

test_help
test_session_dry_run
test_session_status
test_session_lifecycle
test_session_start_failure
test_release_discovery
test_mobile_dry_run
test_mobile_install_launch
test_mobile_launch_fallback
test_mobile_install_failure
test_mobile_reinstall_and_no_launch
test_mobile_package_override
test_mobile_no_shell_channel
test_tv_dry_run
test_tv_runtime
test_tv_leanback_fallback
test_tv_no_restart
test_tv_restore
test_tv_no_shell_channel
test_tv_total_launch_failure

printf 'waydroid runner tests: %s passed, %s failed\n' "$pass" "$fail"
if [ "$fail" -ne 0 ]; then
  exit 1
fi
