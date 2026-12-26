# Waydroid-specific app install/list/launch helpers.
# Concatenated after `common.sh` and `nix/android/apk-resolve.sh` (see runners.nix).

INSTALL_WAIT="${VUNDABAR_WAYDROID_INSTALL_WAIT:-30}"
APP_LIST_OUT=""

# `waydroid app list` blocks until the Android platform service is up; wrap it
# in the app timeout. Output format (waydroid 1.6.3 app_manager.py):
#   Name: <label>
#   packageName: <applicationId>
#   categories:
#   	...
app_list() {
  local rc=0
  APP_LIST_OUT="$(timeout "$APP_TIMEOUT" "$WAYDROID_BIN" app list 2>/dev/null)" || rc=$?
  if [ "$rc" -eq 124 ]; then
    err "timed out after ${APP_TIMEOUT}s waiting for 'waydroid app list' (is the Android platform service up? see 'waydroid log')"
    return 124
  fi
  return "$rc"
}

# 0 = installed, 1 = not installed, >1 = listing failed / timed out.
app_is_installed() {
  local pkg="$1" line="" rc=0
  APP_LIST_OUT=""
  app_list || rc=$?
  if [ "$rc" -ne 0 ]; then
    return "$rc"
  fi
  while IFS= read -r line; do
    case "$line" in
      "packageName: "*)
        if [ "${line#packageName: }" = "$pkg" ]; then
          return 0
        fi
        ;;
    esac
  done <<< "$APP_LIST_OUT"
  return 1
}

# Wait for `$pkg` to appear in `waydroid app list`.
# 0 = present, 1 = still absent after N attempts, 2 = listing failed.
# Needed because `waydroid app install` only commits a PackageInstaller session
# and returns 0 even when the install fails or is still pending.
wait_until_installed() {
  local pkg="$1" attempts="${2:-$INSTALL_WAIT}" i=0 rc=0
  while [ "$i" -lt "$attempts" ]; do
    rc=0
    app_is_installed "$pkg" || rc=$?
    if [ "$rc" -eq 0 ]; then
      return 0
    fi
    if [ "$rc" -ne 1 ]; then
      return 2
    fi
    sleep 1
    i=$((i + 1))
  done
  return 1
}

# Wait for `$pkg` to disappear from `waydroid app list` (used by --reinstall;
# `waydroid app remove` starts an asynchronous PackageInstaller uninstall).
wait_until_absent() {
  local pkg="$1" attempts="${2:-20}" i=0 rc=0
  while [ "$i" -lt "$attempts" ]; do
    rc=0
    app_is_installed "$pkg" || rc=$?
    if [ "$rc" -eq 1 ]; then
      return 0
    fi
    if [ "$rc" -ne 0 ]; then
      return 2
    fi
    sleep 1
    i=$((i + 1))
  done
  return 1
}

installed_packages_summary() {
  local line="" first=1 rc=0
  APP_LIST_OUT=""
  app_list || rc=$?
  if [ "$rc" -ne 0 ]; then
    printf '%s\n' "(could not list installed packages)"
    return 0
  fi
  while IFS= read -r line; do
    case "$line" in
      "packageName: "*)
        if [ "$first" -eq 1 ]; then
          first=0
        else
          printf ', '
        fi
        printf '%s' "${line#packageName: }"
        ;;
    esac
  done <<< "$APP_LIST_OUT"
  if [ "$first" -eq 1 ]; then
    printf '%s' "(none)"
  fi
  printf '\n'
}

# Install the APK and verify it through `waydroid app list`.
# Default install replaces an existing package in place (PackageInstaller
# sessions from a system-uid caller set INSTALL_REPLACE_EXISTING and allow
# downgrades; `waydroid app install` itself never reports failure through its
# exit status). --reinstall removes the package first, which also clears app
# data (stored server credentials, offline cache and preferences).
install_apk() {
  local reinstall="$1" pkg="$2" apk="$3" rc=0 wait_rc=0
  if [ "$reinstall" -eq 1 ]; then
    rc=0
    app_is_installed "$pkg" || rc=$?
    if [ "$rc" -eq 0 ]; then
      log "Removing existing package $pkg (--reinstall; clears app data)..."
      timeout 60 "$WAYDROID_BIN" app remove "$pkg" >/dev/null 2>&1 || true
      wait_rc=0
      wait_until_absent "$pkg" 20 || wait_rc=$?
      if [ "$wait_rc" -ne 0 ]; then
        warn "package $pkg is still listed in 'waydroid app list' after removal; continuing with a replace install"
      fi
    fi
  fi
  log "Installing APK: $apk"
  rc=0
  timeout "$APP_TIMEOUT" "$WAYDROID_BIN" app install "$apk" || rc=$?
  if [ "$rc" -eq 124 ]; then
    err "timed out after ${APP_TIMEOUT}s running 'waydroid app install' (Android platform service not ready? see 'waydroid log')"
    return 1
  fi
  if [ "$rc" -ne 0 ]; then
    err "'waydroid app install' exited with status $rc (see 'waydroid log')"
    return 1
  fi
  log "Waiting for package $pkg to appear in 'waydroid app list'..."
  wait_rc=0
  wait_until_installed "$pkg" "$INSTALL_WAIT" || wait_rc=$?
  if [ "$wait_rc" -eq 0 ]; then
    log "Installed package: $pkg"
    return 0
  fi
  if [ "$wait_rc" -eq 2 ]; then
    return 1
  fi
  err "package '$pkg' did not appear in 'waydroid app list' after ${INSTALL_WAIT}s."
  err "Installed packages: $(installed_packages_summary)"
  err "If the APK's applicationId differs, pass --package <id> (aapt2 dump packagename <apk>)."
  err "Waydroid's 'app install' exits 0 even when the install fails; check 'waydroid log' and 'waydroid logcat'."
  return 1
}

# `waydroid app launch <pkg>` goes through WayDroidService.launchApp: it looks
# up the launch intent (Leanback first when the image reports FEATURE_LEANBACK,
# otherwise CATEGORY_LAUNCHER) and calls startActivity; a missing package or
# missing launch intent is only logged, so the command returns 0. Callers must
# verify the process when a shell channel is available.
platform_launch() {
  local pkg="$1" rc=0
  timeout "$APP_TIMEOUT" "$WAYDROID_BIN" app launch "$pkg" || rc=$?
  if [ "$rc" -eq 124 ]; then
    err "timed out after ${APP_TIMEOUT}s running 'waydroid app launch $pkg'"
    return 1
  fi
  if [ "$rc" -ne 0 ]; then
    err "'waydroid app launch $pkg' exited with status $rc"
    return 1
  fi
  return 0
}
