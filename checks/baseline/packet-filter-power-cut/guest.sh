#!/bin/sh
# Runs inside the machine, as root. Usage: guest.sh before|after <params>
# before: record the packet filter that is in force, and which boot this is.
# after:  in the next boot, the filter must be the one that was recorded.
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

STATE=/var/tmp/sysemble-baseline-packet-filter

# The rules without counters, one table after another in the order of their
# names (the order they were loaded in says nothing).
rules() {
  nft list tables | sort | while read -r _ family name; do
    values IGNORE_TABLE | grep -qxF "$family $name" && continue
    nft -s list table "$family" "$name" </dev/null || exit 1
  done
}

need nft
settle
if [ -s /proc/net/ip_tables_names ] || [ -s /proc/net/ip6_tables_names ]; then
  fail "rules of the older iptables interface are loaded; this check reads nftables only"
fi
now=$(rules) || fail "the rules could not be read"
hook=$(values REQUIRE_HOOK | tail -n 1)

case "$1" in
  before)
    [ -n "$now" ] || fail "no packet filter is in force before the power cut"
    if [ -n "$hook" ]; then
      printf '%s\n' "$now" | grep -q "hook $hook " || fail "no chain is attached to '$hook' before the power cut"
    fi
    mkdir -p "$STATE" || fail "cannot create $STATE"
    printf '%s\n' "$now" >"$STATE/rules" || fail "cannot write $STATE/rules"
    cat /proc/sys/kernel/random/boot_id >"$STATE/boot" || fail "cannot write $STATE/boot"
    sync
    ok "recorded $(printf '%s\n' "$now" | grep -c .) lines of rules"
    ;;
  after)
    [ -s "$STATE/rules" ] && [ -s "$STATE/boot" ] || fail "the record from before the power cut is gone"
    [ "$(cat "$STATE/boot")" != "$(cat /proc/sys/kernel/random/boot_id)" ] || fail "this is still the same boot; the power was not cut"
    if [ "$now" != "$(cat "$STATE/rules")" ]; then
      printf 'baseline: FAIL: the packet filter after the power cut is not the one before it\n'
      printf '%s\n' "$now" | diff "$STATE/rules" - | head -n 200
      exit 1
    fi
    ok "the same rules after the power cut"
    ;;
  *) fail "unknown phase [$1]" ;;
esac
