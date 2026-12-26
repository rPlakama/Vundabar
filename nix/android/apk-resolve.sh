# Shared APK resolution, releases/ highest-version discovery, and aapt2
# package/activity/Leanback inspection.
#
# Reused by both the KVM Android Emulator runners (`nix/emulator/`) and the
# Waydroid runners (`nix/waydroid/`). Expects `err` and `warn` helpers plus
# `@APK_PREFIX@` and `@DEFAULT_RELEASES_DIR@` substitutions.

APK_PREFIX=@APK_PREFIX@
DEFAULT_RELEASES_DIR=@DEFAULT_RELEASES_DIR@
DEFAULT_PACKAGE="dev.vundabar.mobile.debug"
RELEASE_PACKAGE="dev.vundabar.mobile"
DEFAULT_ACTIVITY="dev.vundabar.mobile.MainActivity"

RELEASES_DIR=""
APK_PATH=""
APK_PACKAGE=""
APK_ACTIVITY=""
APK_LEANBACK_ACTIVITY=""
APK_BADGING_OK=0
PKG=""
ACTIVITY=""

# Resolve the releases/ directory:
#   1. explicit --releases-dir
#   2. VUNDABAR_RELEASES_DIR env var
#   3. walk upward from $PWD: pick the first existing `releases/` directory,
#      stopping at the repository root (.git or flake.nix)
#   4. baked DEFAULT_RELEASES_DIR (optional)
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

# Resolve the APK path: --apk, then VUNDABAR_APK / VUNDABAR_WAYDROID_APK, then
# the highest-version `${APK_PREFIX}<version>.apk` in the local releases/ dir.
resolve_apk_path() {
  local explicit="${1:-}" releases_arg="${2:-}"
  if [ -n "$explicit" ]; then
    APK_PATH="$explicit"
  elif [ -n "${VUNDABAR_APK:-}" ]; then
    APK_PATH="$VUNDABAR_APK"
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

# Parse `aapt2 dump badging` for the applicationId, launcher activity, and
# Leanback activity.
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

# Resolve PKG and ACTIVITY from explicit overrides -> env -> aapt2 -> filename heuristic.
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
  elif [ -n "${VUNDABAR_PACKAGE:-}" ]; then
    PKG="$VUNDABAR_PACKAGE"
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
