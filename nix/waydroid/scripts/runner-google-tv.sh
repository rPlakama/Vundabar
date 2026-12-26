# vundabar-waydroid-google-tv: Google TV / Leanback runner for the latest
# Vundabar Google TV release APK (`releases/vundabar-google-tv-<version>.apk`)
# under Waydroid. Concatenated after common.sh, session-stop.sh, apk.sh,
# android-shell.sh, server-hint.sh.
#
# What "TV mode" means here (Waydroid ships no official Android TV image):
#   * Display: 1920x1080 with `persist.waydroid.width`/`height`, zero padding
#     (`persist.waydroid.width_padding`/`height_padding`) and 320 dpi. Waydroid
#     1.6.3 derives `ro.sf.lcd_density` from host `getprop ro.sf.lcd_density`
#     or, when that is empty, from GRID_UNIT_PX * 20 at session start
#     (tools/actions/session_manager.py + tools/helpers/images.py). The runner
#     starts the session with GRID_UNIT_PX=$((dpi/20)) and restarts it when the
#     stored props or density differ, because `persist.waydroid.width/height`
#     only apply on session start. 1920x1080 @ 320 dpi => 960x540 dp, the
#     Android TV 1080p reference viewport.
#   * Launch: `MAIN` + `LEANBACK_LAUNCHER` intent, sent through adb (bundled
#     android-tools) or a root shell (`waydroid shell`), because
#     `waydroid app launch` only prefers Leanback when the *image* reports
#     FEATURE_LEANBACK (a phone image does not). The first attempt is implicit
#     and package-scoped, so it only succeeds when the installed APK really
#     declares a MAIN+LEANBACK_LAUNCHER activity; fallbacks are the explicit
#     Leanback component, `waydroid app launch`, monkey and a normal
#     `am start -n`.
#   * Remote: Waydroid forwards host keyboard events to Android; use the arrow
#     keys as the D-pad, Enter/Space as OK/center and Escape as Back. A real
#     Android TV image (e.g. the community WayDroid-ATV builds) can be used
#     instead; this runner stays image-agnostic. See docs/waydroid.md.

WIDTH=1920
HEIGHT=1080
DPI=320
APK_ARG=""
RELEASES_DIR_ARG=""
PKG_ARG=""
ACTIVITY_ARG=""
REINSTALL=0
NO_RESTART=0
RESTORE=0
DRY_RUN=0
PROP_VALUE=""
LEANBACK_ACTIVITY=""

usage() {
  cat <<'EOF'
Usage: vundabar-waydroid-google-tv [OPTIONS]

Install and launch the latest Vundabar Google TV release APK in Google TV /
Leanback mode: 1920x1080 display, 320 dpi (960x540 dp), zero padding, Leanback
intent.

Options:
  --apk PATH           APK to install (default: highest-version
                       `vundabar-google-tv-<version>.apk` in `releases/`; env:
                       VUNDABAR_WAYDROID_APK)
  --releases-dir DIR   Directory containing release APKs (default:
                       `<repo>/releases`; env: VUNDABAR_RELEASES_DIR)
  --package PKG        Android package id (default: detected from the APK with
                       aapt2; fallback dev.vundabar.mobile for release APKs,
                       dev.vundabar.mobile.debug for debug APKs)
  --activity CLASS     Main activity class (default: detected from the APK;
                       fallback dev.vundabar.mobile.MainActivity)
  --width N            TV display width in pixels (default: 1920; 1-9999)
  --height N           TV display height in pixels (default: 1080; 1-9999)
  --dpi N              TV density in dpi, a multiple of 20 (default: 320).
                       Applied as GRID_UNIT_PX=N/20 when the runner (re)starts
                       the session; 1920x1080 @ 320 dpi = 960x540 dp.
  --reinstall          Remove the installed package first (clears app data)
  --no-restart         Store the props but do not restart the running session;
                       the new size/density applies on the next session start
  --restore            Restore the default Waydroid display: unset width/height/
                       padding props and restart the session without GRID_UNIT_PX
                       (alias: --reset-size). Does not install or launch.
  --dry-run            Print the plan and exit; no Waydroid/binder needed
  -h, --help           Show this help

Launch order: implicit Leanback intent (package-scoped, proves the APK's
MAIN+LEANBACK_LAUNCHER filter resolves) -> explicit Leanback component
`<pkg>/<leanback activity>` -> `waydroid app launch <pkg>` -> monkey ->
explicit normal `am start -n`. adb is preferred (bundled, no root); a root
shell (`waydroid shell`, passwordless or interactive sudo) is used when adb
is unavailable. Without either channel only `waydroid app launch` is possible.

Remote control: arrow keys = D-pad, Enter/Space = OK, Escape = Back (Waydroid
forwards the host keyboard to Android). Text fields on TV need a keyboard/IME.

Environment:
  VUNDABAR_WAYDROID_BIN, VUNDABAR_WAYDROID_STATE_DIR, VUNDABAR_WAYDROID_APK,
  VUNDABAR_RELEASES_DIR, VUNDABAR_WAYDROID_PACKAGE, VUNDABAR_ADB_BIN,
  VUNDABAR_WAYDROID_APP_TIMEOUT, VUNDABAR_WAYDROID_INSTALL_WAIT,
  VUNDABAR_WAYDROID_BOOT_TIMEOUT.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --apk)
      [ "$#" -ge 2 ] || { err "--apk needs a path"; exit 2; }
      APK_ARG="$2"
      shift 2
      ;;
    --releases-dir)
      [ "$#" -ge 2 ] || { err "--releases-dir needs a directory path"; exit 2; }
      RELEASES_DIR_ARG="$2"
      shift 2
      ;;
    --package)
      [ "$#" -ge 2 ] || { err "--package needs a package id"; exit 2; }
      PKG_ARG="$2"
      shift 2
      ;;
    --activity)
      [ "$#" -ge 2 ] || { err "--activity needs an activity class"; exit 2; }
      ACTIVITY_ARG="$2"
      shift 2
      ;;
    --width)
      [ "$#" -ge 2 ] || { err "--width needs a pixel value"; exit 2; }
      WIDTH="$2"
      shift 2
      ;;
    --height)
      [ "$#" -ge 2 ] || { err "--height needs a pixel value"; exit 2; }
      HEIGHT="$2"
      shift 2
      ;;
    --dpi)
      [ "$#" -ge 2 ] || { err "--dpi needs a value"; exit 2; }
      DPI="$2"
      shift 2
      ;;
    --reinstall) REINSTALL=1; shift ;;
    --no-restart) NO_RESTART=1; shift ;;
    --restore|--reset-size) RESTORE=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *)
      err "unknown argument: $1"
      usage >&2
      exit 2
      ;;
  esac
done

resolve_waydroid || exit 1
resolve_adb

# Validate the display arguments before touching anything. Width/height follow
# Waydroid's documented 0-9999 range (0 is not useful for a TV target); the
# dpi value is derived from GRID_UNIT_PX (integer), so only multiples of 20
# can be applied exactly.
validate_display() {
  case "$WIDTH" in
    ''|*[!0-9]*)
      err "--width must be an integer between 1 and 9999 (got: '$WIDTH')"
      return 1
      ;;
  esac
  case "$HEIGHT" in
    ''|*[!0-9]*)
      err "--height must be an integer between 1 and 9999 (got: '$HEIGHT')"
      return 1
      ;;
  esac
  case "$DPI" in
    ''|*[!0-9]*)
      err "--dpi must be an integer multiple of 20 between 20 and 960 (got: '$DPI')"
      return 1
      ;;
  esac
  if [ "$((10#$WIDTH))" -lt 1 ] || [ "$((10#$WIDTH))" -gt 9999 ]; then
    err "--width must be between 1 and 9999 (got: '$WIDTH')"
    return 1
  fi
  if [ "$((10#$HEIGHT))" -lt 1 ] || [ "$((10#$HEIGHT))" -gt 9999 ]; then
    err "--height must be between 1 and 9999 (got: '$HEIGHT')"
    return 1
  fi
  if [ "$((10#$DPI))" -lt 20 ] || [ "$((10#$DPI))" -gt 960 ] || [ "$((10#$DPI % 20))" -ne 0 ]; then
    err "--dpi must be a multiple of 20 between 20 and 960 (got: '$DPI'); Waydroid derives the density from GRID_UNIT_PX = dpi / 20"
    return 1
  fi
  return 0
}

validate_display || exit 2
GRID_UNIT_PX="$((10#$DPI / 20))"

# Read a Waydroid property into PROP_VALUE. `waydroid prop get` prints nothing
# for unset properties and logs errors to Waydroid's log file; the exit status
# is not meaningful, so only a timeout is treated as an error.
prop_get() {
  local key="$1" rc=0 raw=""
  raw="$(timeout "$APP_TIMEOUT" "$WAYDROID_BIN" prop get "$key" 2>/dev/null)" || rc=$?
  if [ "$rc" -eq 124 ]; then
    err "timed out after ${APP_TIMEOUT}s running 'waydroid prop get $key'"
    return 124
  fi
  PROP_VALUE="$(printf '%s' "$raw" | tr -d '[:space:]')"
  return 0
}

# Set a property and verify it by reading it back. `prop set` exits 0 even
# when the session is gone, so the read-back is the actual success check.
set_prop() {
  local key="$1" value="$2" rc=0
  timeout "$APP_TIMEOUT" "$WAYDROID_BIN" prop set "$key" "$value" >/dev/null 2>&1 || rc=$?
  if [ "$rc" -eq 124 ]; then
    err "timed out after ${APP_TIMEOUT}s running 'waydroid prop set $key $value'"
    return 1
  fi
  prop_get "$key" || return 1
  if [ "$PROP_VALUE" != "$value" ]; then
    err "failed to set Waydroid property '$key' to '$value' (read back: '${PROP_VALUE:-<unset>}')"
    return 1
  fi
  return 0
}

# Unset the TV display props (waydroid docs: `waydroid prop set <prop> ""`).
restore_display_props() {
  local key="" rc=0
  for key in persist.waydroid.width persist.waydroid.height persist.waydroid.width_padding persist.waydroid.height_padding; do
    rc=0
    timeout "$APP_TIMEOUT" "$WAYDROID_BIN" prop set "$key" "" >/dev/null 2>&1 || rc=$?
    if [ "$rc" -eq 124 ]; then
      err "timed out after ${APP_TIMEOUT}s unsetting '$key'"
      return 1
    fi
    prop_get "$key" || return 1
    if [ -n "$PROP_VALUE" ]; then
      err "failed to unset '$key' (still '$PROP_VALUE'); try: sudo waydroid shell setprop $key \"\""
      return 1
    fi
  done
  return 0
}

# Read the current display props, set the requested ones, and restart the
# session (with GRID_UNIT_PX) when anything changed. A session that was just
# started by ensure_session() with GRID_UNIT_PX already has the requested
# density, so only the width/height/padding changes force the restart; a
# previously running session with a different density is restarted too.
apply_tv_display() {
  local cur_width="" cur_height="" cur_wpad="" cur_hpad="" cur_dpi="" need_restart=0 got_w="" got_h="" got_dpi=""
  prop_get persist.waydroid.width || return 1
  cur_width="$PROP_VALUE"
  prop_get persist.waydroid.height || return 1
  cur_height="$PROP_VALUE"
  prop_get persist.waydroid.width_padding || return 1
  cur_wpad="$PROP_VALUE"
  prop_get persist.waydroid.height_padding || return 1
  cur_hpad="$PROP_VALUE"
  prop_get ro.sf.lcd_density || return 1
  cur_dpi="$PROP_VALUE"
  log "Current display: width=${cur_width:-<unset>} height=${cur_height:-<unset>} width_padding=${cur_wpad:-<unset>} height_padding=${cur_hpad:-<unset>} ro.sf.lcd_density=${cur_dpi:-<unset>}"
  if [ "$cur_width" != "$WIDTH" ]; then
    set_prop persist.waydroid.width "$WIDTH" || return 1
    need_restart=1
  fi
  if [ "$cur_height" != "$HEIGHT" ]; then
    set_prop persist.waydroid.height "$HEIGHT" || return 1
    need_restart=1
  fi
  if [ "$cur_wpad" != "0" ]; then
    set_prop persist.waydroid.width_padding "0" || return 1
    need_restart=1
  fi
  if [ "$cur_hpad" != "0" ]; then
    set_prop persist.waydroid.height_padding "0" || return 1
    need_restart=1
  fi
  if [ "$cur_dpi" != "$DPI" ]; then
    need_restart=1
    log "Density: current '${cur_dpi:-<unset>}' differs from the requested ${DPI} dpi; restarting the session with GRID_UNIT_PX=${GRID_UNIT_PX} is required."
  fi
  if [ "$need_restart" -eq 0 ]; then
    log "Display already active: ${WIDTH}x${HEIGHT} @ ${DPI} dpi, padding 0/0."
    return 0
  fi
  if [ "$NO_RESTART" -eq 1 ]; then
    warn "--no-restart: the display props were stored, but the running session keeps its current size/density until the next restart."
    warn "Run 'vundabar-waydroid --stop' and then re-run 'vundabar-waydroid-google-tv' to apply them."
    return 0
  fi
  log "Restarting the Waydroid session to apply ${WIDTH}x${HEIGHT} @ ${DPI} dpi (GRID_UNIT_PX=${GRID_UNIT_PX})..."
  stop_session || return 1
  sleep 1
  start_session "$GRID_UNIT_PX"
  if ! wait_for_session_running "$SESSION_PID"; then
    hint_session
    return 1
  fi
  read_status
  prop_get persist.waydroid.width || return 1
  got_w="$PROP_VALUE"
  prop_get persist.waydroid.height || return 1
  got_h="$PROP_VALUE"
  prop_get ro.sf.lcd_density || return 1
  got_dpi="$PROP_VALUE"
  if [ "$got_w" != "$WIDTH" ] || [ "$got_h" != "$HEIGHT" ]; then
    err "display props did not stick after the restart: width=${got_w:-<unset>} height=${got_h:-<unset>} (wanted ${WIDTH}x${HEIGHT})"
    return 1
  fi
  if [ "$got_dpi" != "$DPI" ]; then
    warn "requested ${DPI} dpi, but ro.sf.lcd_density is '${got_dpi:-<unset>}' after the restart."
    warn "A host ro.sf.lcd_density (if set) takes precedence over GRID_UNIT_PX in Waydroid; ${WIDTH}x${HEIGHT} is still active."
  else
    log "Applied display: ${WIDTH}x${HEIGHT} @ ${DPI} dpi (ro.sf.lcd_density=${got_dpi}), padding 0/0."
  fi
  return 0
}

run_restore() {
  local rc=0
  ensure_session || return 1
  read_status
  log "Waydroid session: $WD_SESSION (container: $WD_CONTAINER, ip: ${WD_IP:-unknown})"
  log "Restoring the default Waydroid display (unsetting TV width/height/padding props)..."
  restore_display_props || return 1
  if [ "$NO_RESTART" -eq 1 ]; then
    warn "--no-restart: display props are unset, but the running session keeps its current size/density until the next restart."
    return 0
  fi
  log "Restarting the Waydroid session with the default density (no GRID_UNIT_PX)..."
  stop_session || return 1
  sleep 1
  start_session ""
  if ! wait_for_session_running "$SESSION_PID"; then
    hint_session
    return 1
  fi
  read_status
  prop_get ro.sf.lcd_density || true
  log "Waydroid session restarted (session: $WD_SESSION, container: $WD_CONTAINER, ip: ${WD_IP:-unknown})."
  log "Default display restored; current ro.sf.lcd_density: ${PROP_VALUE:-<image default>}."
  # Best-effort: undo the TV-mode immersive setting when a shell channel is
  # available (adb or a root shell). Without one the bars stay hidden until
  # `waydroid show-full-ui` / `waydroid app launch` updates policy_control.
  resolve_adb
  if detect_shell_channel 0; then
    if tv_set_policy_control "null*"; then
      log "Android system bars restored (policy_control=null*)."
    fi
  fi
  return 0
}

# Best-effort system-bar control for TV mode. The standard Waydroid image is a
# phone image and draws status/navigation bars; the mobile client is
# edge-to-edge, so hiding the bars gives the Leanback surface the full
# 1920x1080. `settings put global policy_control immersive.full=*` hides both
# bars; `null*` restores the normal behaviour (as `waydroid show-full-ui` does).
# Failures are ignored: the intents still launch, only the bars may remain.
tv_set_policy_control() {
  local mode="$1" rc=0
  shell_exec settings put global policy_control "$mode" >/dev/null 2>&1 || rc=$?
  return "$rc"
}

# Launch the app in TV mode. See the header comment for the ordering and why
# the implicit Leanback intent is the primary probe.
launch_tv_app() {
  local pkg="$1" activity="$2" leanback_activity="$3" component=""
  component="$pkg/$leanback_activity"
  if [ "$SHELL_CHANNEL" != "none" ]; then
    if tv_set_policy_control "immersive.full=*"; then
      log "Android system bars hidden (policy_control=immersive.full=*) for TV full-screen."
    else
      note "could not set policy_control=immersive.full=*; Android status/navigation bars may remain visible"
    fi
    log "Launching $pkg with the Leanback intent (implicit, package-scoped; validates the MAIN+LEANBACK_LAUNCHER filter)..."
    if am_start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p "$pkg"; then
      if wait_for_app_running "$pkg"; then
        log "App is running (LEANBACK_LAUNCHER intent resolved): $pkg"
        return 0
      fi
      warn "the Leanback intent was accepted but no '$pkg' process was detected"
    else
      warn "the implicit LEANBACK_LAUNCHER intent did not resolve for package '$pkg'"
      warn "the installed APK may not declare a MAIN+LEANBACK_LAUNCHER activity (or is a pre-TV build); trying the explicit component"
    fi
    log "Fallback 1: explicit Leanback component $component ..."
    if am_start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -n "$component"; then
      if wait_for_app_running "$pkg"; then
        log "App is running (explicit Leanback component): $component"
        return 0
      fi
      warn "the explicit Leanback component started but no '$pkg' process was detected"
    fi
  else
    note "no adb/root shell channel is available; cannot send the Leanback intent directly, falling back to 'waydroid app launch'"
  fi
  log "Fallback 2: launching $pkg via 'waydroid app launch'..."
  if platform_launch "$pkg"; then
    if [ "$SHELL_CHANNEL" = "none" ]; then
      log "Launch requested via 'waydroid app launch'. No adb/root shell channel is available to verify the app process."
      return 0
    fi
    if wait_for_app_running "$pkg"; then
      log "App is running: $pkg"
      return 0
    fi
    warn "'waydroid app launch' returned success but no '$pkg' process was detected"
  fi
  if [ "$SHELL_CHANNEL" != "none" ]; then
    if launch_via_shell_fallbacks "$pkg" "$activity"; then
      log "App is running: $pkg"
      return 0
    fi
  fi
  err "could not launch $pkg through any channel (Leanback intent, waydroid app launch, monkey, am start -n)"
  err "Check 'waydroid log' / 'waydroid logcat' for crashes; if the applicationId differs use --package."
  return 1
}

if [ "$RESTORE" -eq 1 ]; then
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '[dry-run] waydroid CLI: %s\n' "$WAYDROID_BIN"
    printf '[dry-run] restore mode: unset TV display props and restart the session without GRID_UNIT_PX\n'
    printf '[dry-run] plan:\n'
    printf '[dry-run]   waydroid status\n'
    printf '[dry-run]   waydroid prop set persist.waydroid.width ""\n'
    printf '[dry-run]   waydroid prop set persist.waydroid.height ""\n'
    printf '[dry-run]   waydroid prop set persist.waydroid.width_padding ""\n'
    printf '[dry-run]   waydroid prop set persist.waydroid.height_padding ""\n'
    printf '[dry-run]   waydroid session stop\n'
    printf '[dry-run]   nohup waydroid session start >> %s 2>&1 &   # no GRID_UNIT_PX: image default density\n' "$SESSION_LOG"
    printf '[dry-run]   # wait until waydroid status reports Session: RUNNING\n'
    printf '[dry-run]   # best-effort (adb/root shell): settings put global policy_control null*   # show phone bars again\n'
    exit 0
  fi
  run_restore || exit 1
  exit 0
fi

resolve_apk_path "$APK_ARG" "$RELEASES_DIR_ARG" || exit 1
resolve_package_and_activity "$PKG_ARG" "$ACTIVITY_ARG"
# The Leanback launch uses the activity from the APK's LEANBACK_LAUNCHER
# filter when aapt2 reports one; --activity overrides both; otherwise the
# normal activity is used as the explicit-component fallback.
if [ -n "$ACTIVITY_ARG" ]; then
  LEANBACK_ACTIVITY="$ACTIVITY_ARG"
elif [ -n "$APK_LEANBACK_ACTIVITY" ]; then
  LEANBACK_ACTIVITY="$APK_LEANBACK_ACTIVITY"
else
  LEANBACK_ACTIVITY="$ACTIVITY"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  printf '[dry-run] waydroid CLI: %s\n' "$WAYDROID_BIN"
  printf '[dry-run] APK: %s\n' "$APK_PATH"
  printf '[dry-run] package: %s\n' "$PKG"
  printf '[dry-run] activity: %s (leanback: %s; component: %s/%s)\n' "$ACTIVITY" "$LEANBACK_ACTIVITY" "$PKG" "$LEANBACK_ACTIVITY"
  printf '[dry-run] target display: %sx%s @ %s dpi (GRID_UNIT_PX=%s), padding 0/0 -> logical viewport %sx%s dp\n' \
    "$WIDTH" "$HEIGHT" "$DPI" "$GRID_UNIT_PX" "$((10#$WIDTH * 160 / 10#$DPI))" "$((10#$HEIGHT * 160 / 10#$DPI))"
  if [ -n "$APK_LEANBACK_ACTIVITY" ]; then
    printf '[dry-run] APK manifest: leanback-launchable-activity declared (%s)\n' "$APK_LEANBACK_ACTIVITY"
  elif [ -n "$ACTIVITY_ARG" ]; then
    printf '[dry-run] APK manifest: --activity given explicitly; aapt2 leanback detection skipped\n'
  else
    printf '[dry-run] APK manifest: no leanback-launchable-activity reported by aapt2; the implicit Leanback intent will fail and the explicit component will be used\n'
  fi
  printf '[dry-run] plan:\n'
  printf '[dry-run]   waydroid status\n'
  printf '[dry-run]   # only if the session is not RUNNING: start the container service when needed, then\n'
  printf '[dry-run]   # nohup env GRID_UNIT_PX=%s waydroid session start >> %s 2>&1 &\n' "$GRID_UNIT_PX" "$SESSION_LOG"
  printf '[dry-run]   # read current props: waydroid prop get persist.waydroid.width | height | width_padding | height_padding | ro.sf.lcd_density\n'
  printf '[dry-run]   waydroid prop set persist.waydroid.width %s\n' "$WIDTH"
  printf '[dry-run]   waydroid prop set persist.waydroid.height %s\n' "$HEIGHT"
  printf '[dry-run]   waydroid prop set persist.waydroid.width_padding 0\n'
  printf '[dry-run]   waydroid prop set persist.waydroid.height_padding 0\n'
  printf '[dry-run]   # only if props or ro.sf.lcd_density differed (and --no-restart was not given):\n'
  printf '[dry-run]   waydroid session stop\n'
  printf '[dry-run]   nohup env GRID_UNIT_PX=%s waydroid session start >> %s 2>&1 &\n' "$GRID_UNIT_PX" "$SESSION_LOG"
  printf '[dry-run]   # wait for Session: RUNNING; verify width/height/ro.sf.lcd_density via waydroid prop get\n'
  if [ "$REINSTALL" -eq 1 ]; then
    printf '[dry-run]   waydroid app remove %s   # --reinstall: wait until absent from waydroid app list\n' "$PKG"
  fi
  printf '[dry-run]   waydroid app install %s\n' "$APK_PATH"
  printf '[dry-run]   waydroid app list   # wait for packageName: %s\n' "$PKG"
  printf '[dry-run]   # launch channel: adb (preferred, bundled): adb connect <ip>:5555; adb -s <ip>:5555 shell ...\n'
  printf '[dry-run]   # or root shell: sudo waydroid shell ...\n'
  printf '[dry-run]   settings put global policy_control immersive.full=*   # best-effort: hide phone status/nav bars\n'
  printf '[dry-run]   am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p %s\n' "$PKG"
  printf '[dry-run]   # fallback 1 (explicit Leanback component): am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -n %s/%s\n' "$PKG" "$LEANBACK_ACTIVITY"
  printf '[dry-run]   # fallback 2 (normal launch): waydroid app launch %s\n' "$PKG"
  printf '[dry-run]   # fallback 3: monkey -p %s -c android.intent.category.LAUNCHER 1; then am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n %s/%s\n' "$PKG" "$PKG" "$ACTIVITY"
  print_server_hint
  exit 0
fi

ensure_session "$GRID_UNIT_PX" || exit 1
read_status
log "Waydroid session: $WD_SESSION (container: $WD_CONTAINER, ip: ${WD_IP:-unknown})"
log "APK: $APK_PATH"
log "Package: $PKG (activity: $ACTIVITY; leanback activity: $LEANBACK_ACTIVITY)"
if [ -n "$ACTIVITY_ARG" ]; then
  :
elif [ -z "$APK_LEANBACK_ACTIVITY" ]; then
  warn "aapt2 did not report a leanback-launchable-activity in $APK_PATH; the APK may predate the LEANBACK_LAUNCHER intent-filter (the runner will fall back to an explicit component / normal launch)"
fi
apply_tv_display || exit 1
install_apk "$REINSTALL" "$PKG" "$APK_PATH" || exit 1
read_status
detect_shell_channel 1 || true
case "$SHELL_CHANNEL" in
  adb) log "Launch channel: adb ($ADB_SERIAL)" ;;
  root) log "Launch channel: root shell (waydroid shell)" ;;
  root-sudo-n) log "Launch channel: passwordless sudo waydroid shell" ;;
  root-sudo-prompt) log "Launch channel: sudo waydroid shell (may prompt for a password)" ;;
  *) note "no adb/root shell channel available; the Leanback intent cannot be sent directly and 'waydroid app launch' will be used" ;;
esac
launch_tv_app "$PKG" "$ACTIVITY" "$LEANBACK_ACTIVITY" || exit 1
log "TV mode ready: target display ${WIDTH}x${HEIGHT} @ ${DPI} dpi (padding 0/0); arrows = D-pad, Enter = OK, Escape = Back."
log "Restore the default Waydroid display with: vundabar-waydroid-google-tv --restore"
print_server_hint
