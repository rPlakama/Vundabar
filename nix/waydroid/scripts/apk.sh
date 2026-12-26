# APK inspection, package auto-detection and install helpers.
# Concatenated after common.sh for the mobile and TV runners (see runners.nix).

# `mobile/app/build.gradle.kts` sets `applicationIdSuffix = ".debug"` on the
# debug build type, so debug APKs install as `dev.vundabar.mobile.debug`, while
# release APKs (`vundabar-<version>.apk`, `vundabar-google-tv-<version>.apk`)
# default to `dev.vundabar.mobile`. The activity class is always
# `dev.vundabar.mobile.MainActivity` (namespace), independent of the
# applicationId suffix. The values below are only fallbacks: the runners
# inspect the APK with aapt2 (`aapt2 dump badging`) first and accept
# --package / --activity overrides.
APK_PREFIX=@APK_PREFIX@
DEFAULT_RELEASES_DIR=@DEFAULT_RELEASES_DIR@
DEFAULT_PACKAGE="dev.vundabar.mobile.debug"
RELEASE_PACKAGE="dev.vundabar.mobile"
DEFAULT_ACTIVITY="dev.vundabar.mobile.MainActivity"
INSTALL_WAIT="${VUNDABAR_WAYDROID_INSTALL_WAIT:-30}"

RELEASES_DIR=""
APK_PATH=""
APK_PACKAGE=""
APK_ACTIVITY=""
APK_LEANBACK_ACTIVITY=""
APK_BADGING_OK=0
PKG=""
ACTIVITY=""
APP_LIST_OUT=""

# Resolve the releases/ directory:
#   1. explicit --releases-dir
#   2. VUNDABAR_RELEASES_DIR env var
#   3. walk upward from $PWD: pick the first existing `releases/` directory,
#      stopping at the repository root (.git or flake.nix)
#   4. baked DEFAULT_RELEASES_DIR (optional NixOS module setting)
#   5. repository root's `releases/` (or $PWD/releases) for error reporting
resolve_releases_dir() {
  local explicit="${1:-}" dir="$PWD" repo_candidate=""
  if [ -n "$explicit" ]; then
    RELEASES_DIR="$explicit"
    return 0
  fi
  if [ -n "${VUNDABAR_RELEASES_DIR:-}" ]; then
    RELEASES_DIR="$VUNDABAR_RELEASES_DIR"
    return 0
  fi
  while true; do
    if [ -d "$dir/releases" ]; then
      RELEASES_DIR="$dir/releases"
      return 0
    fi
    if [ -e "$dir/.git" ] || [ -f "$dir/flake.nix" ]; then
      repo_candidate="$dir/releases"
      break
    fi
    if [ "$dir" = "/" ] || [ -z "$dir" ]; then
      break
    fi
    dir="${dir%/*}"
    [ -n "$dir" ] || dir="/"
  done
  if [ -n "$DEFAULT_RELEASES_DIR" ]; then
    RELEASES_DIR="$DEFAULT_RELEASES_DIR"
  elif [ -n "$repo_candidate" ]; then
    RELEASES_DIR="$repo_candidate"
  else
    RELEASES_DIR="$PWD/releases"
  fi
  return 0
}

# Find the highest-version APK in $RELEASES_DIR matching
# `${APK_PREFIX}<version>.apk` where `<version>` starts with `v?[0-9]`.
# That prevents `vundabar-<version>.apk` from matching
# `vundabar-google-tv-<version>.apk` or `vundabar-mobile-*.apk`.
# Pre-release suffixes (first `-`) are mapped to `~` in the sort key so GNU
# `sort -V` ranks `1.0.0-rc1` below `1.0.0`.
find_latest_release_apk() {
  local dir="$1" f="" base="" ver="" ver_key="" pattern="" sorted="" picked="" tilde="~"
  pattern="^${APK_PREFIX}v?[0-9][0-9A-Za-z._-]*\\.apk$"
  if [ ! -d "$dir" ]; then
    err "releases directory not found: $dir"
    err "Place ${APK_PREFIX}<version>.apk in $dir, pass --apk PATH, or set --releases-dir / VUNDABAR_RELEASES_DIR."
    return 1
  fi
  sorted="$(
    for f in "$dir"/"${APK_PREFIX}"*.apk; do
      [ -f "$f" ] || continue
      base="$(basename "$f")"
      if [[ "$base" =~ $pattern ]]; then
        ver="${base#"$APK_PREFIX"}"
        ver="${ver%.apk}"
        ver="${ver#v}"
        ver_key="${ver/-/$tilde}"
        printf '%s\t%s\n' "$ver_key" "$base"
      fi
    done | LC_ALL=C sort -t $'\t' -k1,1V | tail -n 1
  )"
  if [ -z "$sorted" ]; then
    err "no release APK matching '${APK_PREFIX}<version>.apk' found in: $dir"
    err "Place ${APK_PREFIX}<version>.apk in $dir, pass --apk PATH, or set --releases-dir / VUNDABAR_RELEASES_DIR."
    return 1
  fi
  picked="${sorted#*$'\t'}"
  APK_PATH="$dir/$picked"
  return 0
}

# Resolve the APK path: --apk, then VUNDABAR_WAYDROID_APK, then the highest
# version `${APK_PREFIX}<version>.apk` in the local releases/ directory.
resolve_apk_path() {
  local explicit="${1:-}" releases_arg="${2:-}"
  if [ -n "$explicit" ]; then
    APK_PATH="$explicit"
  elif [ -n "${VUNDABAR_WAYDROID_APK:-}" ]; then
    APK_PATH="$VUNDABAR_WAYDROID_APK"
  else
    resolve_releases_dir "$releases_arg"
    find_latest_release_apk "$RELEASES_DIR" || return 1
  fi
  if [ ! -f "$APK_PATH" ]; then
    if [ -d "$APK_PATH" ]; then
      err "APK path is a directory, not an APK file: $APK_PATH"
    else
      err "APK not found: $APK_PATH"
    fi
    err "Pass --apk PATH, or place ${APK_PREFIX}<version>.apk in releases/."
    return 1
  fi
  if [ ! -r "$APK_PATH" ]; then
    err "APK is not readable: $APK_PATH"
    return 1
  fi
  return 0
}

# Parse `aapt2 dump badging` for the applicationId, the launcher activity and
# the Leanback activity (if the manifest declares MAIN+LEANBACK_LAUNCHER; aapt2
# then prints a `leanback-launchable-activity:` line). aapt2 comes from
# `pkgs.aapt`, which is in the mobile/TV runtimeInputs.
inspect_apk() {
  local apk="$1" out="" line="" re_pkg="" re_launch="" re_lean=""
  APK_PACKAGE=""
  APK_ACTIVITY=""
  APK_LEANBACK_ACTIVITY=""
  APK_BADGING_OK=0
  if ! command -v aapt2 >/dev/null 2>&1; then
    return 0
  fi
  out="$(aapt2 dump badging "$apk" 2>/dev/null || true)"
  if [ -z "$out" ]; then
    return 0
  fi
  APK_BADGING_OK=1
  re_pkg="^package: name='([^']+)'"
  re_launch="^launchable-activity: name='([^']+)'"
  re_lean="^leanback-launchable-activity: name='([^']+)'"
  while IFS= read -r line; do
    if [[ "$line" =~ $re_pkg ]]; then
      APK_PACKAGE="${BASH_REMATCH[1]}"
    elif [[ "$line" =~ $re_lean ]]; then
      APK_LEANBACK_ACTIVITY="${BASH_REMATCH[1]}"
    elif [[ "$line" =~ $re_launch ]]; then
      APK_ACTIVITY="${BASH_REMATCH[1]}"
    fi
  done <<< "$out"
}

# Resolve the package id + normal activity:
#   PKG       applicationId (component prefix)
#   ACTIVITY  activity used for normal / monkey / explicit launches
# The TV runner derives LEANBACK_ACTIVITY from --activity, APK_LEANBACK_ACTIVITY
# or ACTIVITY itself (see runner-tv.sh).
# Precedence: explicit --package/--activity > aapt2 APK manifest > filename
# heuristic (vundabar-mobile.apk/*debug* -> .debug, *release* -> release).
resolve_package_and_activity() {
  local explicit_pkg="${1:-}" explicit_activity="${2:-}" base="" heuristic_pkg=""
  inspect_apk "$APK_PATH"
  base="$(basename "$APK_PATH")"
  case "$base" in
    *debug*|vundabar-mobile.apk) heuristic_pkg="$DEFAULT_PACKAGE" ;;
    *release*) heuristic_pkg="$RELEASE_PACKAGE" ;;
    *) heuristic_pkg="$RELEASE_PACKAGE" ;;
  esac
  if [ -n "$explicit_pkg" ]; then
    PKG="$explicit_pkg"
  elif [ -n "${VUNDABAR_WAYDROID_PACKAGE:-}" ]; then
    PKG="$VUNDABAR_WAYDROID_PACKAGE"
  elif [ -n "$APK_PACKAGE" ]; then
    PKG="$APK_PACKAGE"
  else
    PKG="$heuristic_pkg"
    if [ "$APK_BADGING_OK" -eq 1 ]; then
      warn "aapt2 could not determine the package id of $APK_PATH; assuming '$PKG' from the filename (override with --package)"
    else
      warn "aapt2 is unavailable or could not inspect $APK_PATH; assuming package '$PKG' from the filename (override with --package)"
    fi
  fi
  if [ -n "$explicit_activity" ]; then
    ACTIVITY="$explicit_activity"
  elif [ -n "$APK_ACTIVITY" ]; then
    ACTIVITY="$APK_ACTIVITY"
  elif [ -n "$APK_LEANBACK_ACTIVITY" ]; then
    ACTIVITY="$APK_LEANBACK_ACTIVITY"
  else
    ACTIVITY="$DEFAULT_ACTIVITY"
  fi
  return 0
}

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
