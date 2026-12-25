#!/bin/sh
# Runs inside the machine, as root. Usage: guest.sh before|after <params>
# before: remember which boot this is.
# after:  in the next boot, every declared unit is active and none has failed.
set -u
LC_ALL=C
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL PATH
umask 077

fail() { printf 'baseline: FAIL: %s\n' "$*"; exit 1; }
ok() { printf 'baseline: ok: %s\n' "$*"; exit 0; }
need() { command -v "$1" >/dev/null 2>&1 || fail "the machine has no '$1', so this check cannot be made"; }

[ "$(id -u)" -eq 0 ] || fail "this script must run as root"
PARAMS=${2:?usage: guest.sh before|after <params>}
[ -r "$PARAMS" ] || fail "no parameters file at $PARAMS"

# Every value of a key, one a line. The file is read, never executed.
values() { sed -n "s/^$1=//p" "$PARAMS"; }

# Until the system manager has no start-up work left. A machine that is
# still starting has not reached the state this check is about.
settle() {
  need systemctl
  settle_state=$(timeout 240 systemctl is-system-running --wait 2>/dev/null)
  case "$settle_state" in
    running | degraded) ;;
    *) fail "the machine did not finish starting within 240 s (state: ${settle_state:-unknown})" ;;
  esac
}

STATE=/var/tmp/sysemble-baseline-services

case "$1" in
  before)
    settle
    mkdir -p "$STATE" || fail "cannot create $STATE"
    cat /proc/sys/kernel/random/boot_id >"$STATE/boot" || fail "cannot write $STATE/boot"
    sync
    ok "this boot is recorded"
    ;;
  after)
    [ -s "$STATE/boot" ] || fail "the record from before the reboot is gone"
    [ "$(cat "$STATE/boot")" != "$(cat /proc/sys/kernel/random/boot_id)" ] || fail "this is still the same boot"
    settle
    units=$(values SERVICE)
    [ -n "$units" ] || fail "params: no SERVICE is declared"
    wrong=""
    for unit in $units; do
      state=$(systemctl show -p ActiveState --value -- "$unit")
      [ "$state" = active ] || wrong="$wrong $unit=$state"
    done
    [ -z "$wrong" ] || fail "declared but not active after the reboot:$wrong"
    failed=$(systemctl list-units --all --state=failed --plain --no-legend --no-pager) || fail "systemctl could not list the failed units"
    failed=$(printf '%s\n' "$failed" | awk 'NF { print $1 }')
    [ -z "$failed" ] || fail "failed units after the reboot: $(echo $failed)"
    ok "active after the reboot: $(echo $units); no failed unit"
    ;;
  *) fail "unknown phase [$1]" ;;
esac
