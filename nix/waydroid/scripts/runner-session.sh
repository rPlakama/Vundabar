# vundabar-waydroid: start / inspect / stop Waydroid and show its full UI.
# Concatenated after common.sh (see nix/waydroid/runners.nix).

MODE="start"
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: vundabar-waydroid [--status | --stop] [--dry-run] [--help]

Start Waydroid (container + session) and open the Android UI, or inspect/stop it.

  (default)      Ensure the container service and user session are running,
                 then run `waydroid show-full-ui`.
  --status       Print `waydroid status`; exit 0 when the session is RUNNING,
                 1 otherwise (including "not initialized").
  --stop         Stop the user session and its Android container
                 (`waydroid session stop`).
  --dry-run      Print the commands that would run and exit; no Waydroid CLI
                 invocation, binder, or container is needed.
  -h, --help     Show this help.

Environment:
  VUNDABAR_WAYDROID_BIN          waydroid CLI to use (default: `waydroid` on
                                 PATH, then the pinned nixpkgs waydroid fallback)
  VUNDABAR_WAYDROID_STATE_DIR    state/log directory
                                 (default: $XDG_STATE_HOME/vundabar/waydroid)
  VUNDABAR_WAYDROID_BOOT_TIMEOUT seconds to wait for Session: RUNNING (default: 90)
  VUNDABAR_WAYDROID_APP_TIMEOUT  timeout for show-full-ui (default: 240)

The user session is started in the background; its output goes to
$STATE_DIR/session.log. On NixOS with vundabar.nixosModules.waydroid, the
waydroid-container systemd unit is enabled at boot and starts automatically.

Related runners:
  vundabar-waydroid-android    install + launch the latest Vundabar Android release APK
  vundabar-waydroid-google-tv  install + launch the latest Vundabar Google TV release APK
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --status) MODE="status"; shift ;;
    --stop) MODE="stop"; shift ;;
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

if [ "$MODE" = "status" ]; then
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '[dry-run] would run: waydroid status\n'
    exit 0
  fi
  read_status
  printf '%s\n' "$WD_STATUS_OUT"
  if [ "$WD_SESSION" = "RUNNING" ]; then
    exit 0
  fi
  exit 1
fi

if [ "$MODE" = "stop" ]; then
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '[dry-run] would run: waydroid session stop\n'
    printf '[dry-run] would wait until waydroid status reports Session: STOPPED\n'
    exit 0
  fi
  log "Stopping the Waydroid session (and its Android container)..."
  if stop_session; then
    log "Waydroid session stopped."
    exit 0
  fi
  exit 1
fi

if [ "$DRY_RUN" -eq 1 ]; then
  printf '[dry-run] waydroid CLI: %s\n' "$WAYDROID_BIN"
  printf '[dry-run] state dir: %s\n' "$STATE_DIR"
  printf '[dry-run] plan:\n'
  printf '[dry-run]   waydroid status\n'
  printf '[dry-run]   # only if the session is not RUNNING:\n'
  printf '[dry-run]   sudo systemctl start waydroid-container   # root; skipped when the unit is active or systemctl is absent\n'
  printf '[dry-run]   nohup waydroid session start >> %s 2>&1 &\n' "$SESSION_LOG"
  printf '[dry-run]   # wait until waydroid status reports Session: RUNNING\n'
  printf '[dry-run]   waydroid show-full-ui\n'
  exit 0
fi

ensure_session || exit 1
read_status
log "Waydroid session: $WD_SESSION (container: $WD_CONTAINER, ip: ${WD_IP:-unknown})"
log "Opening the Waydroid full UI..."
rc=0
timeout "$APP_TIMEOUT" "$WAYDROID_BIN" show-full-ui || rc=$?
if [ "$rc" -eq 124 ]; then
  err "timed out after ${APP_TIMEOUT}s running 'waydroid show-full-ui' (Android platform service not ready? see 'waydroid log')"
  print_session_log
  exit 1
fi
if [ "$rc" -ne 0 ]; then
  err "'waydroid show-full-ui' exited with status $rc"
  print_session_log
  exit 1
fi
read_status
log "Waydroid UI requested (session: $WD_SESSION, container: $WD_CONTAINER, ip: ${WD_IP:-unknown})."
log "Status: vundabar-waydroid --status   |   Stop: vundabar-waydroid --stop"
