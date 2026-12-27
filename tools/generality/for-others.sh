#!/usr/bin/env bash
# What people need who judge findings or make mistakes on a system without
# having its disk: a list of its files, its settings and what starts it. Run
# by mounted.sh, which puts the system at $ROOT:
#
#   mounted.sh <disk.raw> <disk.json> bash for-others.sh <directory>
set -euo pipefail
keep=$1
mkdir -p "$keep"
cd "$ROOT"
{
  { grep -hsE '^(PRETTY_NAME|VERSION)=' etc/os-release usr/lib/os-release || true; } | sort -u
  for first in sbin/init init usr/sbin/init lib/systemd/systemd etc/preinit; do
    [ ! -e "$first" ] && [ ! -L "$first" ] || echo "/$first -> $(readlink "$first" || echo "a file")"
  done
  { findmnt -rn -o TARGET,FSTYPE,SOURCE -R "$ROOT" || true; } | sed "s#$ROOT#/#; s#^//#/#"
} >"$keep/about.txt"
find . -type l -printf '%M %n %U:%G %s /%P -> %l\n' -o -printf '%M %n %U:%G %s /%P\n' >"$keep/tree.txt"
# Hashes of passwords and private keys stay on the disk.
pack() { # name path...
  local name=$1
  shift
  local there=()
  for path in "$@"; do [ ! -e "$path" ] || there+=("$path"); done
  [ ${#there[@]} -eq 0 ] || tar -czf "$keep/$name.tgz" --exclude='*_key' --exclude='shadow*' --exclude='gshadow*' "${there[@]}" 2>/dev/null || true
}
pack etc etc
pack start usr/lib/systemd/system lib/systemd/system usr/lib/tmpfiles.d usr/lib/sysctl.d usr/lib/udev/rules.d lib/rc lib/functions.sh usr/share/openrc
[ ! -e etc/shadow ] ||
  # A hash has 13 letters or more: with less nobody gets in.
  awk -F: '{ print $1 ": " ($2 == "" ? "no password is asked for" : ($2 ~ /^[!*]/ || length($2) < 13 ? "locked" : "a password is set")) }' etc/shadow >"$keep/passwords.txt"
ls -la "$keep"
