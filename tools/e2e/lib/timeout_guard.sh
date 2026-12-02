#!/usr/bin/env bash
# Shared, leak-free command timeout guard for tools/e2e/runtime_real.sh.
#
# The old implementation ran `( sleep N; kill ... ) &` and killed only the
# subshell; the sleep survived, inherited the caller's stdout pipe and kept a
# command substitution open. This guard owns its sleeper and kills it on TERM,
# redirects both streams, and tracks every watchdog so the script's EXIT/INT/TERM
# trap can stop them too.
#
# Requires bash (macOS bash 3.2 is enough). No set -e here: callers manage RC.

E2E_WATCHDOGS=()
E2E_WATCHDOG_PID=""

# start_e2e_watchdog SECONDS TARGET_PID
# Sets E2E_WATCHDOG_PID and appends it to E2E_WATCHDOGS.
start_e2e_watchdog() {
  local seconds=$1 target=$2
  (
    local sleeper=""
    trap 'kill "$sleeper" 2>/dev/null || true; exit 0' TERM INT
    sleep "$seconds" >/dev/null 2>&1 </dev/null &
    sleeper=$!
    wait "$sleeper" 2>/dev/null || exit 0
    kill -KILL "$target" 2>/dev/null || true
  ) >/dev/null 2>&1 </dev/null &
  E2E_WATCHDOG_PID=$!
  E2E_WATCHDOGS+=("$E2E_WATCHDOG_PID")
}

# stop_e2e_watchdog PID: stop TERM, let the trap kill its sleeper, reap, untrack.
stop_e2e_watchdog() {
  local wd=$1 p keep=()
  kill -TERM "$wd" 2>/dev/null || true
  wait "$wd" 2>/dev/null || true
  for p in "${E2E_WATCHDOGS[@]:-}"; do
    [ "$p" = "$wd" ] || keep+=("$p")
  done
  if [ "${#keep[@]}" -gt 0 ]; then
    E2E_WATCHDOGS=("${keep[@]}")
  else
    E2E_WATCHDOGS=()
  fi
}

stop_all_e2e_watchdogs() {
  local p
  for p in "${E2E_WATCHDOGS[@]:-}"; do
    [ -n "$p" ] || continue
    kill -TERM "$p" 2>/dev/null || true
  done
  for p in "${E2E_WATCHDOGS[@]:-}"; do
    [ -n "$p" ] || continue
    wait "$p" 2>/dev/null || true
  done
  E2E_WATCHDOGS=()
}

# wait_bounded_pid SECONDS PID
# Waits for PID, kills it after SECONDS, sets global RC and removes the guard.
wait_bounded_pid() {
  local seconds=$1 pid=$2 watchdog
  start_e2e_watchdog "$seconds" "$pid"
  watchdog=$E2E_WATCHDOG_PID
  wait "$pid"
  RC=$?
  stop_e2e_watchdog "$watchdog"
}
