# Shared Android `am start` / `monkey` output-error detection and
# LEANBACK_LAUNCHER / LAUNCHER / monkey launch-fallback helpers.
#
# Reused by both the KVM Android Emulator runners (`nix/emulator/`) and the
# Waydroid runners (`nix/waydroid/`). Expects `warn` and `err` helpers.
# Callers pass a callback function (e.g. `shell_exec` or `emu_shell`) whose
# arguments are executed inside Android via `am` / `monkey`.

# Return 0 when `am start` output indicates a failure even if exit status was 0.
# `Warning:` messages (task brought to front / delivered to top) are success.
am_start_output_failed() {
  local out="$1"
  case "$out" in
    *"Error:"*|*"Error type"*|*"Exception"*|*"does not exist"*) return 0 ;;
  esac
  return 1
}

# Return 0 when `monkey` output indicates a failure even if exit status was 0.
monkey_output_failed() {
  local out="$1"
  case "$out" in
    *"No activities found"*|*"aborted"*|*"Error"*|*"Exception"*) return 0 ;;
  esac
  return 1
}

# Execute an Android shell command via callback `$1`, print non-empty output,
# treat timeout exit code 124 as failure, and check output with validator `$3`.
# Usage: _run_android_launch_cmd <exec_fn> <label> <fail_fn> <cmd-args...>
_run_android_launch_cmd() {
  local exec_fn="$1" label="$2" fail_fn="$3" out="" rc=0
  shift 3
  out="$("$exec_fn" "$@" 2>&1)" || rc=$?
  if [ -n "$out" ]; then
    printf '%s\n' "$out"
  fi
  if [ "$rc" -eq 124 ]; then
    err "timed out running '$label' inside Android"
    return 1
  fi
  if [ "$rc" -ne 0 ]; then
    return 1
  fi
  if "$fail_fn" "$out"; then
    return 1
  fi
  return 0
}

# Execute `am start <args...>` via callback `$1` and decide success from both
# the exit code and the captured output.
# Usage: run_am_start <exec_fn> <am-start-args...>
run_am_start() {
  local exec_fn="$1"
  shift
  _run_android_launch_cmd "$exec_fn" "am start" am_start_output_failed am start "$@"
}

# Execute `monkey -p <pkg> -c android.intent.category.LAUNCHER 1` via callback `$1`
# and decide success from both the exit code and the captured output.
# Usage: run_monkey_launch <exec_fn> <pkg>
run_monkey_launch() {
  local exec_fn="$1" pkg="$2"
  _run_android_launch_cmd "$exec_fn" "monkey" monkey_output_failed monkey -p "$pkg" -c android.intent.category.LAUNCHER 1
}

# Launch a Leanback (Android TV / Google TV) app via implicit package-scoped
# LEANBACK_LAUNCHER intent, falling back to the explicit component on failure.
# Usage: launch_leanback_with_fallback <exec_fn> <pkg> <component>
launch_leanback_with_fallback() {
  local exec_fn="$1" pkg="$2" component="$3"
  if run_am_start "$exec_fn" -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p "$pkg"; then
    return 0
  fi
  warn "implicit Leanback intent did not resolve; falling back to explicit component $component"
  run_am_start "$exec_fn" -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -n "$component"
}

# Launch a phone/tablet app via explicit LAUNCHER component, falling back to
# `monkey` (CATEGORY_LAUNCHER) on failure.
# Usage: launch_activity_with_monkey_fallback <exec_fn> <pkg> <component>
launch_activity_with_monkey_fallback() {
  local exec_fn="$1" pkg="$2" component="$3"
  if run_am_start "$exec_fn" -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n "$component"; then
    return 0
  fi
  warn "explicit launch failed; falling back to monkey"
  run_monkey_launch "$exec_fn" "$pkg"
}
