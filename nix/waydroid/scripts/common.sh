# Shared helpers for the Vundabar Waydroid runners.
#
# This file is not executable on its own: nix/waydroid/runners.nix concatenates
# it with the runner-specific script and substitutes @FALLBACK_WAYDROID@ with
# the pinned nixpkgs waydroid CLI (used only when `waydroid` is not on PATH).
# The concatenated text is wrapped by `pkgs.writeShellApplication`, which adds
# the shebang, `set -euo pipefail` and the runtimeInputs PATH.
#
# Shell conventions:
#   * Every external command is called through `timeout` where Waydroid may
#     block on the Android platform service (which can wait up to 1000 s when
#     the container is not fully booted).
#   * Waydroid 1.6.3 exits 0 for most failures (`status` on a stopped session,
#     `app install` when PackageInstaller fails, `app launch` for a missing
#     package, `prop set` when the session is gone); the runners therefore
#     verify state instead of trusting exit codes (see apk.sh / android-shell.sh).
#   * All runner output is English to match the Vundabar product language.

FALLBACK_WAYDROID=@FALLBACK_WAYDROID@

APP_TIMEOUT="${VUNDABAR_WAYDROID_APP_TIMEOUT:-240}"
BOOT_TIMEOUT="${VUNDABAR_WAYDROID_BOOT_TIMEOUT:-90}"
STATE_DIR="${VUNDABAR_WAYDROID_STATE_DIR:-${XDG_STATE_HOME:-${HOME:-/tmp}/.local/state}/vundabar/waydroid}"
SESSION_LOG="$STATE_DIR/session.log"

WAYDROID_BIN=""
WD_STATUS_OUT=""
WD_SESSION="STOPPED"
WD_CONTAINER="STOPPED"
WD_IP=""
SESSION_PID=""

log() { printf '%s\n' "$*"; }
note() { printf 'note: %s\n' "$*" >&2; }
warn() { printf 'warning: %s\n' "$*" >&2; }
err() { printf 'error: %s\n' "$*" >&2; }

# Resolve the waydroid CLI: explicit override, then PATH (the NixOS module puts
# the host's `virtualisation.waydroid.package` on PATH), then the pinned
# nixpkgs fallback baked into the runner.
resolve_waydroid() {
  local candidate=""
  if [ -n "${VUNDABAR_WAYDROID_BIN:-}" ]; then
    if [ ! -x "$VUNDABAR_WAYDROID_BIN" ]; then
      err "VUNDABAR_WAYDROID_BIN is not executable: $VUNDABAR_WAYDROID_BIN"
      return 1
    fi
    WAYDROID_BIN="$VUNDABAR_WAYDROID_BIN"
    return 0
  fi
  candidate="$(command -v waydroid 2>/dev/null || true)"
  if [ -n "$candidate" ] && [ -x "$candidate" ]; then
    WAYDROID_BIN="$candidate"
    return 0
  fi
  if [ -x "$FALLBACK_WAYDROID" ]; then
    WAYDROID_BIN="$FALLBACK_WAYDROID"
    return 0
  fi
  err "waydroid CLI not found on PATH and the pinned fallback is unavailable."
  err "Install Waydroid: on NixOS import vundabar.nixosModules.waydroid (or set virtualisation.waydroid.enable = true)."
  return 1
}

# Parse `waydroid status`. The output is tab-separated:
#   Session: RUNNING | STOPPED
#   Container: RUNNING | FROZEN | STOPPED   (only printed while a session exists)
#   IP address: 192.168.240.x               (only printed while a session exists)
# An uninitialized install prints 'Waydroid is not initialized, run "waydroid init"'.
read_status() {
  local out=""
  out="$(timeout 30 "$WAYDROID_BIN" status 2>&1 || true)"
  WD_STATUS_OUT="$out"
  WD_SESSION="STOPPED"
  WD_CONTAINER="STOPPED"
  WD_IP=""
  if [[ "$out" =~ Session:[[:space:]]+([A-Z]+) ]]; then
    WD_SESSION="${BASH_REMATCH[1]}"
  fi
  if [[ "$out" =~ Container:[[:space:]]+([A-Z]+) ]]; then
    WD_CONTAINER="${BASH_REMATCH[1]}"
  fi
  if [[ "$out" =~ IP\ address:[[:space:]]+([0-9]+\.[0-9]+\.[0-9]+\.[0-9]+) ]]; then
    WD_IP="${BASH_REMATCH[1]}"
  fi
}

# Run a command as root: directly when already root, with `sudo -n` when
# passwordless sudo is configured, or with an interactive `sudo` prompt only
# when attached to a terminal. Never blocks on a password in non-interactive
# use (CI, tests, piped output).
run_privileged() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
    return
  fi
  if ! command -v sudo >/dev/null 2>&1; then
    err "root privileges are required, but sudo is not available"
    return 1
  fi
  if sudo -n true 2>/dev/null; then
    sudo -n "$@"
    return
  fi
  if [ -t 0 ]; then
    note "root privileges are required; sudo may prompt for your password"
    sudo "$@"
    return
  fi
  err "root privileges are required, but passwordless sudo is unavailable in this non-interactive shell"
  return 1
}

# Best-effort start of the systemd container unit that nixpkgs'
# virtualisation.waydroid (and distro packages) install. When the unit is not
# active and cannot be started we still try `waydroid session start`: a
# container started manually (`sudo waydroid container start`) is also valid.
ensure_container_service() {
  local i=0
  if ! command -v systemctl >/dev/null 2>&1; then
    return 0
  fi
  if systemctl is-active --quiet waydroid-container 2>/dev/null; then
    return 0
  fi
  note "waydroid-container.service is not active; trying to start it (root required)"
  if run_privileged systemctl start waydroid-container; then
    while [ "$i" -lt 20 ]; do
      if systemctl is-active --quiet waydroid-container 2>/dev/null; then
        return 0
      fi
      sleep 1
      i=$((i + 1))
    done
  fi
  note "could not start waydroid-container.service automatically"
  return 1
}

print_session_log() {
  if [ -s "$SESSION_LOG" ]; then
    printf '%s\n' "--- $SESSION_LOG (tail) ---" >&2
    tail -n 25 "$SESSION_LOG" >&2 || true
  fi
}

hint_session() {
  cat >&2 <<'EOF'
hint: check the Waydroid container service and initialization:
  * NixOS (vundabar.nixosModules.waydroid) or distro service:
      sudo systemctl start waydroid-container
  * manual foreground container manager (run in another terminal):
      sudo waydroid container start
  * never initialized (downloads the Android images):
      sudo waydroid init          (add -s GAPPS for Google apps / Play Store)
  * kernel support: CONFIG_ANDROID_BINDER_IPC, CONFIG_ANDROID_BINDERFS,
    CONFIG_MEMFD_CREATE and the psi=1 boot parameter; inspect `waydroid log`
    and `sudo dmesg | grep -i binder`.
EOF
}

# Start the user session in the background. `waydroid session start` is a
# foreground daemon (it stays alive for the whole session), so the runners
# detach it with `nohup` and redirect its output to $SESSION_LOG. `grid` is an
# optional GRID_UNIT_PX value: Waydroid 1.6.3 derives `ro.sf.lcd_density` from
# host getprop ro.sf.lcd_density, else GRID_UNIT_PX * 20 (see session_manager.py
# and helpers/images.py in waydroid 1.6.3); the TV runner uses 16 -> 320 dpi.
start_session() {
  local grid="${1:-}"
  mkdir -p "$STATE_DIR"
  : > "$SESSION_LOG"
  if [ -n "$grid" ]; then
    nohup env GRID_UNIT_PX="$grid" "$WAYDROID_BIN" session start </dev/null >>"$SESSION_LOG" 2>&1 &
  else
    nohup "$WAYDROID_BIN" session start </dev/null >>"$SESSION_LOG" 2>&1 &
  fi
  SESSION_PID=$!
  printf '%s\n' "$SESSION_PID" > "$STATE_DIR/session.pid"
}

wait_for_session_running() {
  local pid="${1:-}" limit="${2:-$BOOT_TIMEOUT}" i=0
  while [ "$i" -lt "$limit" ]; do
    read_status
    if [ "$WD_SESSION" = "RUNNING" ]; then
      return 0
    fi
    if [ -n "$pid" ] && ! kill -0 "$pid" 2>/dev/null; then
      err "waydroid session start exited before the session became RUNNING"
      print_session_log
      return 1
    fi
    sleep 1
    i=$((i + 1))
  done
  err "timed out after ${limit}s waiting for the Waydroid session to start"
  print_session_log
  return 1
}

# Make sure a session is RUNNING. If it is not, start the container service
# when needed and then the session in the background. `grid` is forwarded to
# start_session when a fresh session is started (ignored if one is already up;
# the TV runner restarts the session itself when the density differs).
ensure_session() {
  local grid="${1:-}"
  read_status
  if [ "$WD_SESSION" = "RUNNING" ]; then
    return 0
  fi
  case "$WD_STATUS_OUT" in
    *"not initialized"*)
      err "Waydroid is not initialized. Run 'sudo waydroid init' first (or 'sudo waydroid init -s GAPPS' for Google apps); this downloads the Android images."
      return 1
      ;;
  esac
  ensure_container_service || true
  note "starting the Waydroid session in the background (log: $SESSION_LOG)"
  start_session "$grid"
  if ! wait_for_session_running "$SESSION_PID"; then
    hint_session
    return 1
  fi
  return 0
}
