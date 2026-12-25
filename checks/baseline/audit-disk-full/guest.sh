#!/bin/sh
# Runs inside the machine, as root. Usage: guest.sh <params>
# Fills the file system of FILL_DIR to its last block, root reserve included,
# keeps it full, and sends numbered records through the audit system. Each
# must be in the audit log on disk.
#
# It puts nothing back: the disk stays full. Run it only in a copy of a
# machine that is thrown away afterwards, which is what a check gets.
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
number() { # key
  case "$(values "$1" | tail -n 1)" in '' | *[!0-9]*) fail "params: $1 must be a number" ;; esac
}

need auditctl
need fallocate
settle
number ROUNDS
number MAX_LOST
rounds=$(values ROUNDS | tail -n 1)
max_lost=$(values MAX_LOST | tail -n 1)
[ "$rounds" -gt "$max_lost" ] || fail "params: ROUNDS must be more than MAX_LOST"
fill_dir=$(values FILL_DIR | tail -n 1)
[ -d "$fill_dir" ] || fail "params: FILL_DIR=$fill_dir is not a directory"

log=$(sed -n 's/^[[:space:]]*log_file[[:space:]]*=[[:space:]]*//p' /etc/audit/auditd.conf 2>/dev/null | tail -n 1)
log=${log:-/var/log/audit/audit.log}
mark="sysemble-baseline-$$-$(date +%s)"
# Records long enough that a few of them need a new block: short ones could
# still fit into the last block the log already has.
pad=$(printf '%0800d' 0)

send() { auditctl -m "$mark-$1-end-$pad" >/dev/null 2>&1; }
# In the log now, or in one it was rotated into.
written() { cat "$log" "$log".[0-9]* 2>/dev/null | grep -qF -- "$mark-$1-end"; }
wait_written() { # name seconds
  wait_left=$2
  while ! written "$1"; do
    wait_left=$((wait_left - 1))
    [ "$wait_left" -gt 0 ] || return 1
    sleep 1
  done
}

systemctl is-active --quiet auditd || fail "auditd is not running"
send control || fail "a record could not be sent to the audit system"
wait_written control 10 || fail "audit records are not written to $log even with room on the disk"

spool=$(mktemp -d "$fill_dir/sysemble-baseline-fill.XXXXXX") || fail "cannot create a directory in $fill_dir"
file=0
fill() {
  # Free blocks as root sees them: large files first, then single blocks.
  # An attempt that did not fit leaves an empty file, which takes no block.
  set -- $(stat -f -c '%f %S' "$spool")
  size=$(($1 * $2))
  while [ "$size" -ge 4096 ]; do
    file=$((file + 1))
    fallocate -l "$size" "$spool/$file" 2>/dev/null || size=$((size / 2))
  done
  dd if=/dev/zero of="$spool/rest" bs=4096 oflag=append conv=notrunc 2>/dev/null
}
is_full() { ! dd if=/dev/zero of="$spool/probe" bs=4096 count=1 oflag=append conv=notrunc,fsync 2>/dev/null; }

fill
is_full || { fill; is_full; } || fail "$fill_dir could not be filled, so nothing was tested"

round=0
while [ "$round" -lt "$rounds" ]; do
  round=$((round + 1))
  fill # whatever was freed meanwhile is taken again
  send "$round"
  sleep 1
done
# The last one gets a moment to be written.
wait_written "$rounds" 10
is_full || { fill; is_full; } || fail "$fill_dir did not stay full"
lost=""
count=0
round=0
while [ "$round" -lt "$rounds" ]; do
  round=$((round + 1))
  written "$round" || { lost="$lost $round"; count=$((count + 1)); }
done
[ "$count" -le "$max_lost" ] || fail "with $fill_dir full, $count of $rounds audit records are not in $log (at most $max_lost may be missing):$lost"
systemctl is-active --quiet auditd || fail "auditd stopped while the disk was full"
ok "$((rounds - count)) of $rounds audit records written to $log with $fill_dir full"
