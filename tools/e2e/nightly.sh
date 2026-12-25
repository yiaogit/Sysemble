#!/usr/bin/env bash
# Run the full real-machine suite on the commit that is checked out and record
# its pass for the pre-push hook. Meant to be run every night; nothing installs
# or schedules it. Takes 65-110 minutes and is the only user of virtual
# machines while it runs.
#
#   bash tools/e2e/nightly.sh
#
# Recorded only when the suite passed whole: no failure, and nothing skipped
# but the checks that ask for --long or --on-screen, and those of the VS segment
# that need the screen unlocked, as it seldom is at night: these are named, and
# are to be run by themselves (runtime_real.sh --only VS) when what they check
# has changed. The full suite holds the smoke tier's checks, so its pass is
# recorded for that tier too.
# The output is kept in <git dir>/sysemble/nightly.log.
# Exit: 0 passed and recorded, 1 not passed or not recorded, 2 not started.
#
# For the tests: SYSEMBLE_E2E_FULL_CMD and SYSEMBLE_E2E_BUILD_CMD replace the
# suite and the build.
set -u
set -o pipefail

PREFIX="sysemble nightly:"
[ "$#" -eq 0 ] || { printf '%s takes no arguments\n' "$PREFIX" >&2; exit 2; }
REPO=$(cd "$(dirname "$0")/../.." && pwd -P) || exit 2
# shellcheck source=tools/hooks/e2e_common.sh
. "$REPO/tools/hooks/e2e_common.sh"

reason=$(host_unsuitable)
[ -z "$reason" ] || { log "not started: $reason."; exit 2; }
COMMIT=$(git -C "$REPO" rev-parse HEAD) || exit 2
FP=$(fingerprint "$COMMIT") || exit 2
if inputs_dirty; then
  log "not started: the tested paths have uncommitted changes, so a pass could not be recorded for a commit."
  exit 2
fi
mkdir -p "$STATE_DIR" || { log "not started: cannot create $STATE_DIR"; exit 2; }
LOG_FILE="$STATE_DIR/nightly.log"

trap stop_awake EXIT
keep_awake

log "building $(printf '%.12s' "$COMMIT")"
if ! build_inputs "$LOG_FILE"; then
  log "ERROR: build failed; nothing recorded. Last lines:"
  tail -n 40 "$LOG_FILE" | prefix_lines
  exit 1
fi

if [ -n "${SYSEMBLE_E2E_FULL_CMD:-}" ]; then
  ( cd "$REPO" && bash -c "$SYSEMBLE_E2E_FULL_CMD" ) 2>&1 | tee "$LOG_FILE"
else
  ( cd "$REPO" && bash tools/e2e/runtime_real.sh ) 2>&1 | tee "$LOG_FILE"
fi
RC=${PIPESTATUS[0]}

refuse() {
  log "NOT recorded: $* (output: $LOG_FILE)"
  exit 1
}
[ "$RC" -eq 0 ] || refuse "the suite ended with exit $RC"
# A run that could not start (another machine running, no image) says SKIP and
# ends with 0, without a summary.
grep -Eq '^SUMMARY [1-9][0-9]* passed, 0 failed, [0-9]+ skipped$' "$LOG_FILE" || refuse "no summary of a passed suite"
grep -q '^SMOKE ' "$LOG_FILE" && refuse "that was the smoke tier, not the full suite"
locked='^SKIP R70[1-9] +the screen of this Mac is locked: '
skipped=$(grep '^SKIP ' "$LOG_FILE" | grep -Ev 'only with --(long|on-screen)$' | grep -Ev "$locked")
[ -z "$skipped" ] || refuse "checks were skipped that the full suite needs: $(printf '%s' "$skipped" | tr '\n' ';')"
{ [ "$(git -C "$REPO" rev-parse HEAD)" = "$COMMIT" ] && [ "$(fingerprint HEAD)" = "$FP" ] && ! inputs_dirty; } \
  || refuse "the checkout or the image changed while the suite ran"

write_full_pass "$COMMIT" || refuse "cannot write $FULL_PASS_FILE"
write_smoke_pass "$FP" || log "WARNING: the smoke tier's record could not be written: $PASS_FILE"
waiting=$(grep -E "$locked" "$LOG_FILE" | awk '{print $2}' | tr '\n' ' ')
[ -z "$waiting" ] || log "WARNING: not run, the screen was locked: ${waiting}(run them with the screen unlocked: runtime_real.sh --only VS)"
log "the full suite passed on $(printf '%.12s' "$COMMIT"); recorded, good for $(full_max_hours) h."
