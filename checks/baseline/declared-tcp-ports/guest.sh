#!/bin/sh
# Runs inside the machine, as root. Usage: guest.sh <params>
# The TCP ports listened on beyond the loopback address, against the declared
# ones. This is what the machine says itself: check.outside.yaml has the
# view from outside.
set -u
LC_ALL=C
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL PATH
umask 077

fail() { printf 'baseline: FAIL: %s\n' "$*"; exit 1; }
ok() { printf 'baseline: ok: %s\n' "$*"; exit 0; }
need() { command -v "$1" >/dev/null 2>&1 || fail "the machine has no '$1', so this check cannot be made"; }

[ "$(id -u)" -eq 0 ] || fail "this script must run as root"
PARAMS=${1:?usage: guest.sh <params>}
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

need ss
settle
declared=$(values PORT | sort -u)
[ -n "$declared" ] || fail "params: no PORT is declared"
for port in $declared; do
  case "$port" in *[!0-9]*) fail "params: PORT=$port is not a port" ;; esac
done

sockets=$(ss -Hltn) || fail "ss could not list the listening sockets"
listening=$(printf '%s\n' "$sockets" | awk 'NF {
  address = $4; port = $4
  sub(/.*:/, "", port); sub(/:[^:]*$/, "", address)
  gsub(/[][]/, "", address); sub(/%.*/, "", address)
  if (address ~ /^127\./ || address == "::1" || address ~ /^::ffff:127\./) next
  print port }' | sort -un)

extra=""
for port in $listening; do
  printf '%s\n' "$declared" | grep -qx "$port" || extra="$extra $port"
done
[ -z "$extra" ] || fail "listening without being declared:$extra"
if [ "$(values REQUIRE_DECLARED | tail -n 1)" != no ]; then
  missing=""
  for port in $declared; do
    printf '%s\n' "$listening" | grep -qx "$port" || missing="$missing $port"
  done
  [ -z "$missing" ] || fail "declared but nobody listens:$missing"
fi
ok "listening beyond loopback: $(echo $listening)"
