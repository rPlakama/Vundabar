# adb / root-shell channel used by the mobile and TV runners to launch intents
# and verify that the app process actually started.
#
# Why this exists:
#   * `waydroid app launch` returns 0 even when the package is missing or has
#     no launch intent (WayDroidService logs and returns).
#   * `waydroid shell` requires root and does not propagate the remote exit
#     code (helpers/lxc.py runs `subprocess.run` without `check`).
#   * `am start` returns 0 even for "Error: Activity not started, unable to
#     resolve ..." / "Error type 3"; those go to stderr.
#   * `monkey` reports "** No activities found to run, monkey aborted." without
#     a reliable exit code.
# So we capture output and verify process state via `pidof` / resumed activity.
#
# Channel preference:
#   1. adb (bundled android-tools in runtimeInputs): `waydroid status` prints
#      the container IP; adbd is started by the Waydroid image on boot
#      (`on property:sys.boot_completed=1 start adbd`), so `adb connect
#      <ip>:5555` works without root.
#   2. `waydroid shell` as root, passwordless sudo, or interactive sudo when a
#      terminal is attached (TV runner only; mobile verification never prompts).
#   3. none: the runners fall back to `waydroid app launch` without process
#      verification.
# VUNDABAR_ADB_BIN can point at an alternative adb binary (used by the tests).

ADB_BIN=""
ADB_SERIAL=""
SHELL_CHANNEL="none"
APP_WAIT="${VUNDABAR_WAYDROID_APP_WAIT:-8}"

resolve_adb() {
  local candidate=""
  ADB_BIN=""
  if [ -n "${VUNDABAR_ADB_BIN:-}" ]; then
    if [ -x "$VUNDABAR_ADB_BIN" ]; then
      ADB_BIN="$VUNDABAR_ADB_BIN"
    else
      warn "VUNDABAR_ADB_BIN is not executable: $VUNDABAR_ADB_BIN"
    fi
    return 0
  fi
  candidate="$(command -v adb 2>/dev/null || true)"
  if [ -n "$candidate" ] && [ -x "$candidate" ]; then
    ADB_BIN="$candidate"
  fi
  return 0
}

# Detect the best shell channel. `allow_prompt` = 1 lets the TV runner use an
# interactive sudo prompt when stdin is a terminal (needed for the Leanback
# intent when adb is unavailable). Mobile runners pass 0 and never prompt.
detect_shell_channel() {
  local allow_prompt="${1:-0}" i=0 state=""
  SHELL_CHANNEL="none"
  ADB_SERIAL=""
  if [ -n "$ADB_BIN" ] && [ -n "$WD_IP" ] && [ "$WD_IP" != "UNKNOWN" ]; then
    ADB_SERIAL="$WD_IP:5555"
    while [ "$i" -lt 3 ]; do
      timeout 15 "$ADB_BIN" connect "$ADB_SERIAL" >/dev/null 2>&1 || true
      state="$(timeout 10 "$ADB_BIN" -s "$ADB_SERIAL" get-state 2>/dev/null || true)"
      if [ "$state" = "device" ]; then
        SHELL_CHANNEL="adb"
        return 0
      fi
      sleep 2
      i=$((i + 1))
    done
    note "adb could not connect to Waydroid at ${ADB_SERIAL}; trying the root shell channel next"
  fi
  if [ "$(id -u)" -eq 0 ]; then
    SHELL_CHANNEL="root"
    return 0
  fi
  if command -v sudo >/dev/null 2>&1; then
    if sudo -n true 2>/dev/null; then
      SHELL_CHANNEL="root-sudo-n"
      return 0
    fi
    if [ "$allow_prompt" -eq 1 ] && [ -t 0 ]; then
      SHELL_CHANNEL="root-sudo-prompt"
      return 0
    fi
  fi
  SHELL_CHANNEL="none"
  return 1
}

shell_exec() {
  case "$SHELL_CHANNEL" in
    adb) timeout 45 "$ADB_BIN" -s "$ADB_SERIAL" shell "$@" ;;
    root) timeout 45 "$WAYDROID_BIN" shell "$@" ;;
    root-sudo-n) timeout 45 sudo -n "$WAYDROID_BIN" shell "$@" ;;
    root-sudo-prompt) timeout 45 sudo "$WAYDROID_BIN" shell "$@" ;;
    *) return 1 ;;
  esac
}

# Run `am start ...` inside Android and decide success from both the exit code
# and the output. `Warning:` results (task brought to front, delivered to top)
# are treated as success; any `Error:` / `Error type` / `Exception` is failure.
am_start() {
  local out="" rc=0
  out="$(shell_exec am start "$@" 2>&1)" || rc=$?
  if [ -n "$out" ]; then
    printf '%s\n' "$out"
  fi
  if [ "$rc" -eq 124 ]; then
    err "timed out running 'am start' inside Waydroid"
    return 1
  fi
  if [ "$rc" -ne 0 ]; then
    return 1
  fi
  case "$out" in
    *"Error:"*|*"Error type"*|*"Exception"*|*"does not exist"*) return 1 ;;
  esac
  return 0
}

# Verify the app process exists. `pidof` matches the process name; fall back
# to the resumed activity in `dumpsys activity activities` (Android 13 prints
# `mResumedActivity: ActivityRecord{... u0 <pkg>/<activity> ...}`).
app_is_running() {
  local pkg="$1" out=""
  out="$(shell_exec pidof "$pkg" 2>/dev/null || true)"
  if [[ "$out" =~ [0-9] ]]; then
    return 0
  fi
  out="$(shell_exec dumpsys activity activities 2>/dev/null || true)"
  case "$out" in
    *"ResumedActivity"*"$pkg"*|*"mFocusedApp"*"$pkg"*) return 0 ;;
  esac
  return 1
}

wait_for_app_running() {
  local pkg="$1" attempts="${2:-$APP_WAIT}" i=0
  while [ "$i" -lt "$attempts" ]; do
    if app_is_running "$pkg"; then
      return 0
    fi
    sleep 1
    i=$((i + 1))
  done
  return 1
}

# `monkey -p <pkg> -c android.intent.category.LAUNCHER 1` is the classic
# fallback when the platform launch service fails; it sends one launch event
# for the package's launcher activity.
monkey_launch() {
  local pkg="$1" out="" rc=0
  out="$(shell_exec monkey -p "$pkg" -c android.intent.category.LAUNCHER 1 2>&1)" || rc=$?
  if [ -n "$out" ]; then
    printf '%s\n' "$out"
  fi
  if [ "$rc" -eq 124 ]; then
    err "timed out running 'monkey' inside Waydroid"
    return 1
  fi
  if [ "$rc" -ne 0 ]; then
    return 1
  fi
  case "$out" in
    *"No activities found"*|*"aborted"*|*"Error"*|*"Exception"*) return 1 ;;
  esac
  return 0
}

# Last-resort fallbacks shared by the mobile and TV runners (both need a shell
# channel): monkey (CATEGORY_LAUNCHER), then an explicit `am start -n`.
launch_via_shell_fallbacks() {
  local pkg="$1" activity="$2" component=""
  if [ "$SHELL_CHANNEL" = "none" ]; then
    return 1
  fi
  component="$pkg/$activity"
  log "Fallback: launching $pkg via monkey (CATEGORY_LAUNCHER)..."
  if monkey_launch "$pkg"; then
    if wait_for_app_running "$pkg"; then
      return 0
    fi
    warn "monkey reported success but no '$pkg' process was detected"
  fi
  log "Fallback: launching $component via am start -n..."
  if am_start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n "$component"; then
    if wait_for_app_running "$pkg"; then
      return 0
    fi
    warn "am start reported success but no '$pkg' process was detected"
  fi
  return 1
}
