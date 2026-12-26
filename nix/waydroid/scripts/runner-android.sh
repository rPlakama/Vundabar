# vundabar-waydroid-android: install + launch the latest Vundabar Android
# release APK (`releases/vundabar-<version>.apk`) inside Waydroid.
# Concatenated after common.sh, apk.sh, android-shell.sh, server-hint.sh.

APK_ARG=""
RELEASES_DIR_ARG=""
PKG_ARG=""
ACTIVITY_ARG=""
REINSTALL=0
NO_LAUNCH=0
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: vundabar-waydroid-android [OPTIONS]

Install and launch the latest Vundabar Android release APK inside Waydroid.

Options:
  --apk PATH           APK to install (default: highest-version
                       `vundabar-<version>.apk` in `releases/`; env:
                       VUNDABAR_WAYDROID_APK)
  --releases-dir DIR   Directory containing release APKs (default:
                       `<repo>/releases`; env: VUNDABAR_RELEASES_DIR)
  --package PKG        Android package id (default: detected from the APK with
                       aapt2; fallback dev.vundabar.mobile for release APKs,
                       dev.vundabar.mobile.debug for debug APKs; env:
                       VUNDABAR_WAYDROID_PACKAGE)
  --activity CLASS     Main activity class (default: detected from the APK;
                       fallback dev.vundabar.mobile.MainActivity)
  --reinstall          Remove the installed package first (clears app data),
                       wait for it to disappear, then install
  --no-launch          Install only; do not launch the app
  --dry-run            Print the plan and exit; no Waydroid/binder needed
  -h, --help           Show this help

Flow: find the highest-version `vundabar-<version>.apk` in `releases/` ->
ensure the Waydroid container/session is running (start it in the background
when needed) -> `waydroid app install` -> verify the package in `waydroid app
list` -> `waydroid app launch`. If adb or a root shell is available, the app
process is verified and the launch falls back to `monkey` and `am start -n`;
neither adb nor root is required for the normal path.

Environment:
  VUNDABAR_WAYDROID_BIN, VUNDABAR_WAYDROID_STATE_DIR, VUNDABAR_WAYDROID_APK,
  VUNDABAR_RELEASES_DIR, VUNDABAR_WAYDROID_PACKAGE, VUNDABAR_ADB_BIN,
  VUNDABAR_WAYDROID_APP_TIMEOUT, VUNDABAR_WAYDROID_INSTALL_WAIT,
  VUNDABAR_WAYDROID_BOOT_TIMEOUT.

Server connection: see the hint printed after launch (Waydroid's NAT bridge is
usually 192.168.240.1; bind Vundabar to 0.0.0.0:8097 and disable secure_cookies
for plain HTTP). See docs/waydroid.md.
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
    --reinstall) REINSTALL=1; shift ;;
    --no-launch) NO_LAUNCH=1; shift ;;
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
resolve_apk_path "$APK_ARG" "$RELEASES_DIR_ARG" || exit 1
resolve_package_and_activity "$PKG_ARG" "$ACTIVITY_ARG"

if [ "$DRY_RUN" -eq 1 ]; then
  printf '[dry-run] waydroid CLI: %s\n' "$WAYDROID_BIN"
  printf '[dry-run] APK: %s\n' "$APK_PATH"
  printf '[dry-run] package: %s (activity: %s)\n' "$PKG" "$ACTIVITY"
  if [ -n "$APK_LEANBACK_ACTIVITY" ]; then
    printf '[dry-run] APK manifest: LAUNCHER + LEANBACK_LAUNCHER activities detected (%s)\n' "$APK_ACTIVITY"
  fi
  printf '[dry-run] plan:\n'
  printf '[dry-run]   waydroid status\n'
  printf '[dry-run]   # only if the session is not RUNNING: start waydroid-container.service when needed,\n'
  printf '[dry-run]   # then start the session in the background and wait for Session: RUNNING\n'
  if [ "$REINSTALL" -eq 1 ]; then
    printf '[dry-run]   waydroid app remove %s   # --reinstall: wait until absent from waydroid app list\n' "$PKG"
  fi
  printf '[dry-run]   waydroid app install %s\n' "$APK_PATH"
  printf '[dry-run]   waydroid app list   # wait for packageName: %s\n' "$PKG"
  if [ "$NO_LAUNCH" -eq 0 ]; then
    printf '[dry-run]   waydroid app launch %s\n' "$PKG"
    printf '[dry-run]   # verify the process (adb/root shell: pidof %s; dumpsys activity activities); on failure fall back to:\n' "$PKG"
    printf '[dry-run]   #   monkey -p %s -c android.intent.category.LAUNCHER 1\n' "$PKG"
    printf '[dry-run]   #   am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n %s/%s\n' "$PKG" "$ACTIVITY"
  fi
  print_server_hint
  exit 0
fi

ensure_session || exit 1
read_status
log "Waydroid session: $WD_SESSION (container: $WD_CONTAINER, ip: ${WD_IP:-unknown})"
log "APK: $APK_PATH"
log "Package: $PKG (activity: $ACTIVITY)"
install_apk "$REINSTALL" "$PKG" "$APK_PATH" || exit 1

if [ "$NO_LAUNCH" -eq 1 ]; then
  log "Skipping launch (--no-launch)."
  log "Launch later with: vundabar-waydroid-android   (or: waydroid app launch $PKG)"
  print_server_hint
  exit 0
fi

read_status
detect_shell_channel 0 || true
log "Launching $PKG..."
if platform_launch "$PKG"; then
  if [ "$SHELL_CHANNEL" = "none" ]; then
    log "Launch requested via 'waydroid app launch'. No adb/root shell channel is available to verify the app process."
    print_server_hint
    exit 0
  fi
  if wait_for_app_running "$PKG"; then
    log "App is running: $PKG"
    print_server_hint
    exit 0
  fi
  warn "'waydroid app launch' returned success but no '$PKG' process was detected"
else
  warn "'waydroid app launch' did not succeed"
fi

if [ "$SHELL_CHANNEL" = "none" ]; then
  err "could not launch $PKG and no adb/root shell channel is available for fallbacks"
  exit 1
fi
if launch_via_shell_fallbacks "$PKG" "$ACTIVITY"; then
  log "App is running: $PKG"
  print_server_hint
  exit 0
fi
err "could not launch $PKG through any channel (waydroid app launch, monkey, am start -n)"
err "Check 'waydroid log' / 'waydroid logcat' for crashes; if the applicationId differs use --package."
exit 1
