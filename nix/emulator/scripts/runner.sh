# Vundabar Nix-managed KVM Android / Google TV Emulator runner.
# Concatenated after `nix/android/apk-resolve.sh` by `nix/emulator/runners.nix`.
#
# Zero host setup: uses the pinned Android SDK emulator, system image, adb,
# avdmanager, and apksigner directly from the Nix store. Only `/dev/kvm` is
# needed for hardware acceleration (no root, no Waydroid, no daemon).

ANDROID_HOME=@ANDROID_SDK_ROOT@
BUILD_TOOLS_DIR=@BUILD_TOOLS_DIR@
EMU_MODE=@EMU_MODE@
AVD_NAME=@AVD_NAME@
SYSTEM_IMAGE=@SYSTEM_IMAGE@
SCREEN_WIDTH=@SCREEN_WIDTH@
SCREEN_HEIGHT=@SCREEN_HEIGHT@
SCREEN_DENSITY=@SCREEN_DENSITY@
JAVA_HOME=@JAVA_HOME@

export ANDROID_HOME
export ANDROID_SDK_ROOT="$ANDROID_HOME"
export JAVA_HOME

STATE_DIR="${VUNDABAR_EMU_STATE_DIR:-${XDG_STATE_HOME:-${HOME:-/tmp}/.local/state}/vundabar/emulator}"
export ANDROID_USER_HOME="$STATE_DIR/android-home"
export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"

ADB_BIN="${VUNDABAR_ADB_BIN:-$ANDROID_HOME/platform-tools/adb}"
EMULATOR_BIN="${VUNDABAR_EMULATOR_BIN:-$ANDROID_HOME/emulator/emulator}"
AVDMANAGER_BIN="${VUNDABAR_AVDMANAGER_BIN:-$ANDROID_HOME/cmdline-tools/8.0/bin/avdmanager}"
APKSIGNER_BIN="${VUNDABAR_APKSIGNER_BIN:-$BUILD_TOOLS_DIR/apksigner}"
BOOT_TIMEOUT="${VUNDABAR_EMU_BOOT_TIMEOUT:-180}"
SERVER_PORT="${VUNDABAR_SERVER_PORT:-8097}"
GPU_MODE="${VUNDABAR_EMU_GPU:-auto}"

APK_ARG=""
RELEASES_DIR_ARG=""
PKG_ARG=""
ACTIVITY_ARG=""
REINSTALL=0
NO_LAUNCH=0
WIPE_DATA=0
HEADLESS=0
DRY_RUN=0

TMP_DIR=""
EMU_PID=""

log() { printf '%s\n' "$*"; }
note() { printf 'note: %s\n' "$*" >&2; }
warn() { printf 'warning: %s\n' "$*" >&2; }
err() { printf 'error: %s\n' "$*" >&2; }

cleanup() {
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR"
  fi
}
trap cleanup EXIT

usage() {
  local prog="vundabar-${EMU_MODE}"
  cat <<EOF
Usage: ${prog} [OPTIONS]

Boot a self-contained Nix-managed KVM ${EMU_MODE} emulator (${SYSTEM_IMAGE}),
install the latest Vundabar APK, and launch it. Requires no Waydroid, no root,
and no system-wide NixOS configuration.

Options:
  --apk PATH           APK to install (default: highest-version
                       \`${APK_PREFIX}<version>.apk\` in \`releases/\`; env:
                       VUNDABAR_APK). Unsigned APKs are automatically signed
                       into a temporary copy with a local debug keystore.
  --releases-dir DIR   Directory containing release APKs (default:
                       \`<repo>/releases\`; env: VUNDABAR_RELEASES_DIR)
  --package PKG        Override Android package id (default: aapt2 auto-detect)
  --activity CLASS     Override launch activity (default: aapt2 auto-detect)
  --gpu MODE           Emulator GPU mode (default: auto; e.g. host, auto,
                       swiftshader_indirect; env: VUNDABAR_EMU_GPU)
  --reinstall          Uninstall existing package first (clears app data)
  --no-launch          Install APK only; do not start the activity
  --wipe-data          Wipe the emulator AVD data partition before booting
  --headless           Run without a GUI window (-no-window)
  --dry-run            Resolve APK/package and print the emulator plan; exit 0
  -h, --help           Show this help

Server access inside the emulator:
  * Host loopback is reachable at http://10.0.2.2:${SERVER_PORT}
  * \`adb reverse tcp:${SERVER_PORT} tcp:${SERVER_PORT}\` is configured
    automatically so http://127.0.0.1:${SERVER_PORT} also works.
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
    --gpu)
      [ "$#" -ge 2 ] || { err "--gpu needs a mode"; exit 2; }
      GPU_MODE="$2"
      shift 2
      ;;
    --reinstall) REINSTALL=1; shift ;;
    --no-launch) NO_LAUNCH=1; shift ;;
    --wipe-data) WIPE_DATA=1; shift ;;
    --headless) HEADLESS=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *)
      err "unknown argument: $1"
      usage >&2
      exit 2
      ;;
  esac
done

resolve_apk_path "$APK_ARG" "$RELEASES_DIR_ARG" || exit 1
resolve_package_and_activity "$PKG_ARG" "$ACTIVITY_ARG"

if [ -n "$ACTIVITY_ARG" ]; then
  LAUNCH_ACTIVITY="$ACTIVITY_ARG"
elif [ "$EMU_MODE" = "google-tv" ] && [ -n "$APK_LEANBACK_ACTIVITY" ]; then
  LAUNCH_ACTIVITY="$APK_LEANBACK_ACTIVITY"
else
  LAUNCH_ACTIVITY="$ACTIVITY"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  printf '[dry-run] mode: %s (AVD: %s)\n' "$EMU_MODE" "$AVD_NAME"
  printf '[dry-run] system image: %s (%sx%s @ %sdpi)\n' "$SYSTEM_IMAGE" "$SCREEN_WIDTH" "$SCREEN_HEIGHT" "$SCREEN_DENSITY"
  printf '[dry-run] APK: %s\n' "$APK_PATH"
  printf '[dry-run] package: %s (activity: %s)\n' "$PKG" "$LAUNCH_ACTIVITY"
  printf '[dry-run] state dir: %s\n' "$STATE_DIR"
  printf '[dry-run] plan:\n'
  printf '[dry-run]   create AVD %s if absent (%s)\n' "$AVD_NAME" "$SYSTEM_IMAGE"
  printf '[dry-run]   emulator -avd %s -gpu %s -no-boot-anim\n' "$AVD_NAME" "$GPU_MODE"
  printf '[dry-run]   adb wait-for-device && wait for sys.boot_completed=1\n'
  printf '[dry-run]   adb reverse tcp:%s tcp:%s\n' "$SERVER_PORT" "$SERVER_PORT"
  if [ "$REINSTALL" -eq 1 ]; then
    printf '[dry-run]   adb uninstall %s\n' "$PKG"
  fi
  printf '[dry-run]   apksigner verify (auto-sign temp copy if unsigned)\n'
  printf '[dry-run]   adb install -r -d %s\n' "$APK_PATH"
  if [ "$NO_LAUNCH" -eq 0 ]; then
    if [ "$EMU_MODE" = "google-tv" ]; then
      printf '[dry-run]   adb shell am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p %s\n' "$PKG"
      printf '[dry-run]   # fallback: am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -n %s/%s\n' "$PKG" "$LAUNCH_ACTIVITY"
    else
      printf '[dry-run]   adb shell am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n %s/%s\n' "$PKG" "$LAUNCH_ACTIVITY"
    fi
  fi
  printf '[dry-run] server URL inside emulator: http://10.0.2.2:%s (or http://127.0.0.1:%s via adb reverse)\n' "$SERVER_PORT" "$SERVER_PORT"
  exit 0
fi

if [ ! -r /dev/kvm ] || [ ! -w /dev/kvm ]; then
  warn "/dev/kvm is not read/write accessible; emulator may run slowly or fail to start (add your user to the 'kvm' group)."
fi

mkdir -p "$STATE_DIR" "$ANDROID_USER_HOME" "$ANDROID_AVD_HOME"

# If the APK is unsigned (e.g. `nix build .#mobile-release`), sign a temporary
# copy with a local ephemeral debug keystore so Android PackageInstaller accepts
# it without ever modifying the original artifact.
prepare_install_apk() {
  local src="$1" ks="$STATE_DIR/debug.keystore" signed=""
  INSTALL_APK="$src"
  if [ ! -x "$APKSIGNER_BIN" ]; then
    return 0
  fi
  if "$APKSIGNER_BIN" verify "$src" >/dev/null 2>&1; then
    return 0
  fi
  note "APK is unsigned ($src); signing a temporary copy with a local debug keystore for emulator installation."
  if [ ! -f "$ks" ]; then
    keytool -genkeypair -v \
      -keystore "$ks" \
      -storepass android \
      -alias vundabar-debug \
      -keypass android \
      -keyalg RSA \
      -keysize 2048 \
      -validity 10000 \
      -dname "CN=Vundabar Local Debug,O=Vundabar,C=US" >/dev/null 2>&1
    chmod 600 "$ks"
  fi
  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/vundabar-emu-apk.XXXXXX")"
  signed="$TMP_DIR/$(basename "$src")"
  "$APKSIGNER_BIN" sign \
    --ks "$ks" \
    --ks-pass pass:android \
    --ks-key-alias vundabar-debug \
    --key-pass pass:android \
    --out "$signed" \
    "$src"
  INSTALL_APK="$signed"
}

ensure_avd() {
  local avd_dir="$ANDROID_AVD_HOME/${AVD_NAME}.avd"
  local cfg="$avd_dir/config.ini"
  if [ -f "$cfg" ]; then
    return 0
  fi
  log "Creating Android Virtual Device: $AVD_NAME ($SYSTEM_IMAGE)..."
  yes "" | "$AVDMANAGER_BIN" create avd --force \
    -n "$AVD_NAME" \
    -k "$SYSTEM_IMAGE" \
    -p "$avd_dir" >/dev/null 2>&1 || true
  if [ ! -f "$cfg" ]; then
    err "failed to create AVD $AVD_NAME using $AVDMANAGER_BIN"
    return 1
  fi
  cat >> "$cfg" <<EOF
hw.lcd.width = ${SCREEN_WIDTH}
hw.lcd.height = ${SCREEN_HEIGHT}
hw.lcd.density = ${SCREEN_DENSITY}
hw.ramSize = 4096
hw.cpu.ncore = 4
hw.keyboard = yes
hw.dPad = yes
hw.gpu.enabled = yes
hw.gpu.mode = ${GPU_MODE}
disk.dataPartition.size = 4096M
EOF
}

find_running_avd_serial() {
  local line="" serial="" name=""
  while IFS= read -r line; do
    case "$line" in
      emulator-*)
        serial="${line%%[[:space:]]*}"
        name="$("$ADB_BIN" -s "$serial" emu avd name 2>/dev/null | head -n 1 | tr -d '\r' || true)"
        if [ "$name" = "$AVD_NAME" ]; then
          printf '%s\n' "$serial"
          return 0
        fi
        ;;
    esac
  done < <("$ADB_BIN" devices 2>/dev/null || true)
  return 1
}

pick_free_port() {
  local p=5554 devices=""
  devices="$("$ADB_BIN" devices 2>/dev/null || true)"
  while [ "$p" -le 5584 ]; do
    case "$devices" in
      *"emulator-${p}"*) ;;
      *) printf '%s\n' "$p"; return 0 ;;
    esac
    p=$((p + 2))
  done
  return 1
}

wait_for_boot() {
  local serial="$1" i=0 completed=""
  log "Waiting for emulator ($serial) to boot..."
  timeout "$BOOT_TIMEOUT" "$ADB_BIN" -s "$serial" wait-for-device || return 1
  while [ "$i" -lt "$BOOT_TIMEOUT" ]; do
    completed="$("$ADB_BIN" -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '[:space:]' || true)"
    if [ "$completed" = "1" ]; then
      return 0
    fi
    if [ -n "$EMU_PID" ] && ! kill -0 "$EMU_PID" 2>/dev/null; then
      err "emulator exited before completing boot (see $STATE_DIR/${AVD_NAME}.log)"
      tail -n 25 "$STATE_DIR/${AVD_NAME}.log" >&2 || true
      return 1
    fi
    sleep 2
    i=$((i + 2))
  done
  err "timed out after ${BOOT_TIMEOUT}s waiting for emulator boot"
  return 1
}

launch_app() {
  local serial="$1" out=""
  if [ "$EMU_MODE" = "google-tv" ]; then
    log "Launching $PKG via LEANBACK_LAUNCHER intent..."
    out="$("$ADB_BIN" -s "$serial" shell am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p "$PKG" 2>&1 || true)"
    printf '%s\n' "$out"
    case "$out" in
      *"Error:"*|*"Error type"*|*"Exception"*)
        warn "implicit Leanback intent did not resolve; falling back to explicit component $PKG/$LAUNCH_ACTIVITY"
        "$ADB_BIN" -s "$serial" shell am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -n "$PKG/$LAUNCH_ACTIVITY"
        ;;
    esac
  else
    log "Launching $PKG/$LAUNCH_ACTIVITY..."
    out="$("$ADB_BIN" -s "$serial" shell am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n "$PKG/$LAUNCH_ACTIVITY" 2>&1 || true)"
    printf '%s\n' "$out"
    case "$out" in
      *"Error:"*|*"Error type"*|*"Exception"*)
        warn "explicit launch failed; falling back to monkey"
        "$ADB_BIN" -s "$serial" shell monkey -p "$PKG" -c android.intent.category.LAUNCHER 1
        ;;
    esac
  fi
}

INSTALL_APK=""
prepare_install_apk "$APK_PATH" || exit 1
ensure_avd || exit 1

SERIAL="$(find_running_avd_serial || true)"
STARTED_HERE=0
if [ -n "$SERIAL" ] && [ "$WIPE_DATA" -eq 0 ]; then
  log "Reusing running emulator: $SERIAL ($AVD_NAME)"
else
  if [ -n "$SERIAL" ] && [ "$WIPE_DATA" -eq 1 ]; then
    log "Stopping running $SERIAL for --wipe-data..."
    "$ADB_BIN" -s "$SERIAL" emu kill >/dev/null 2>&1 || true
    sleep 2
  fi
  PORT="$(pick_free_port)" || { err "no free emulator port in 5554-5584"; exit 1; }
  SERIAL="emulator-${PORT}"
  emu_args=(
    -avd "$AVD_NAME"
    -port "$PORT"
    -gpu "$GPU_MODE"
    -no-boot-anim
    -no-audio
  )
  [ "$WIPE_DATA" -eq 1 ] && emu_args+=(-wipe-data)
  [ "$HEADLESS" -eq 1 ] && emu_args+=(-no-window)

  # Android Emulator ships a bundled Qt5 without a native Wayland plugin;
  # default to XWayland (xcb) on Wayland desktops unless overridden.
  if [ -n "${WAYLAND_DISPLAY:-}" ] && [ -z "${QT_QPA_PLATFORM:-}" ]; then
    export QT_QPA_PLATFORM=xcb
  fi

  log "Starting $EMU_MODE emulator ($SERIAL, log: $STATE_DIR/${AVD_NAME}.log)..."
  "$EMULATOR_BIN" "${emu_args[@]}" >"$STATE_DIR/${AVD_NAME}.log" 2>&1 &
  EMU_PID=$!
  STARTED_HERE=1
  wait_for_boot "$SERIAL" || exit 1
fi

"$ADB_BIN" -s "$SERIAL" reverse "tcp:${SERVER_PORT}" "tcp:${SERVER_PORT}" >/dev/null 2>&1 || true

if [ "$REINSTALL" -eq 1 ]; then
  log "Removing existing package $PKG (--reinstall)..."
  "$ADB_BIN" -s "$SERIAL" uninstall "$PKG" >/dev/null 2>&1 || true
fi

log "Installing APK: $APK_PATH (package: $PKG)..."
"$ADB_BIN" -s "$SERIAL" install -r -d "$INSTALL_APK"

if [ "$NO_LAUNCH" -eq 0 ]; then
  launch_app "$SERIAL"
fi

log ""
log "Ready ($SERIAL · $PKG)."
log "Connect to your host Vundabar server at: http://10.0.2.2:${SERVER_PORT} (or http://127.0.0.1:${SERVER_PORT})"
if [ "$EMU_MODE" = "google-tv" ]; then
  log "TV remote keys: arrow keys = D-pad, Enter = OK, Escape/Backspace = Back."
fi

if [ "$STARTED_HERE" -eq 1 ] && [ -n "$EMU_PID" ]; then
  log "Emulator window is open (close the window or press Ctrl+C to stop)."
  wait "$EMU_PID" || true
fi
