#!/bin/sh
# Runs inside the machine, as root. Usage: guest.sh <params>
# Every setuid or setgid file and every file with capabilities, on every
# mounted file system that has storage behind it, against the declared list.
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

need find
need getcap
work=$(mktemp -d /run/sysemble-baseline.XXXXXX) || fail "cannot create a directory in /run"
values ALLOW | sort -u >"$work/allowed"
[ -s "$work/allowed" ] || fail "params: no ALLOW line"

# Kernel interfaces hold no programs; everything else is looked into, tmpfs
# included.
awk '$3 !~ /^(proc|sysfs|cgroup|cgroup2|devpts|securityfs|debugfs|tracefs|configfs|fusectl|pstore|bpf|mqueue|hugetlbfs|efivarfs|binfmt_misc|autofs|rpc_pipefs|nsfs|ramfs)$/ { print $2 }' \
  /proc/self/mounts | sort -u >"$work/mounts"
[ -s "$work/mounts" ] || fail "no mounted file system was found"

problem() { fail "$1: $(tail -n 1 "$work/errors")"; }
: >"$work/found"
while read -r mount; do
  mount=$(printf '%b' "$mount")
  find "$mount" -xdev -type f -perm -4000 -printf 'setuid %p\n' >>"$work/found" 2>"$work/errors" || problem "find on $mount"
  find "$mount" -xdev -type f -perm -2000 -printf 'setgid %p\n' >>"$work/found" 2>"$work/errors" || problem "find on $mount"
  find "$mount" -xdev -type f -exec getcap {} + >"$work/caps" 2>"$work/errors" || problem "getcap on $mount"
  # "<path> <capabilities>"; older versions write "<path> = <capabilities>".
  sed -n 's/^\(.*[^ =]\) \(= \)\{0,1\}\([^ ]*\)$/capability \1 \3/p' "$work/caps" >>"$work/found"
done <"$work/mounts"
sort -u "$work/found" >"$work/sorted"

# A search that finds nothing at all has more likely not worked.
[ -s "$work/sorted" ] || [ "$(values EXPECT_SOME | tail -n 1)" = no ] \
  || fail "no privileged program was found at all; set EXPECT_SOME=no if that is meant"
extra=$(grep -vxF -f "$work/allowed" "$work/sorted")
if [ -n "$extra" ]; then
  printf 'baseline: FAIL: not on the declared list:\n'
  printf '%s\n' "$extra" | head -n 200
  exit 1
fi
ok "$(grep -c . "$work/sorted") privileged programs, all declared"
