# Stop the user session (and its Android container) and wait until `waydroid
# status` reports STOPPED. Kept outside common.sh because the mobile runner
# never stops the session (only the session runner and the TV runner do).

stop_session() {
  local i=0
  read_status
  if [ "$WD_SESSION" != "RUNNING" ] && [ "$WD_CONTAINER" != "RUNNING" ] && [ "$WD_CONTAINER" != "FROZEN" ]; then
    log "Waydroid session is already stopped."
    return 0
  fi
  timeout 60 "$WAYDROID_BIN" session stop >/dev/null 2>&1 || true
  while [ "$i" -lt 30 ]; do
    read_status
    if [ "$WD_SESSION" != "RUNNING" ] && [ "$WD_CONTAINER" != "RUNNING" ] && [ "$WD_CONTAINER" != "FROZEN" ]; then
      return 0
    fi
    sleep 1
    i=$((i + 1))
  done
  err "the Waydroid session is still running after 30s (see 'waydroid status' and 'waydroid log')"
  return 1
}
