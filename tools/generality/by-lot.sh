#!/usr/bin/env bash
# Three systems of the generality test that nobody chose (section 2 of
# docs/plan/generality-test.md): drawn from the distributions that
# images.linuxcontainers.org has for this processor, without those that are
# in the test anyway or were looked at to mend the rules.
#
#   bash tools/generality/by-lot.sh <tree the rules are fixed at> <list> [<how many>]
#   bash tools/generality/by-lot.sh --disks <tree> [<how many>]
#
# The second puts the whole disks that fetch.sh has for this into the order of
# the lot, all of them or so many of the first.
#
# The tree is what `git rev-parse HEAD^{tree}` says: it is the same in every
# repository that has these files. Prints names that fetch.sh takes. The order
# is that of SHA-256(tree and name), and among the releases of one that of
# SHA-256(tree, name and release): nobody could know it before the rules were
# fixed. What there was to draw from changes from day to day, so it is written
# to <list>, and whoever has the tree and that list draws the same: when the
# file is there already it is read instead of the index on the net. LOT_INDEX
# names a file to read instead of the net.
set -euo pipefail
[ $# -ge 2 ] || { sed -n 2,22p "$0" >&2; exit 2; }
disks=""
[ "$1" != --disks ] || { disks=yes; shift; set -- "$1" "" "${2:-99}"; }
tree=$1 list=$2 many=${3:-3}
printf '%s' "$tree" | grep -qxE '[0-9a-f]{40}' || { echo "by-lot: the whole number of the tree is needed, 40 digits" >&2; exit 2; }
number() { printf '%s%s' "$tree" "$1" | sha256sum | cut -c1-64; }
# The names that come in, in the order of the lot.
in_order() { while read -r name; do printf '%s %s\n' "$(number "$1$name")" "$name"; done | sort | cut -d' ' -f2; }
if [ -n "$disks" ]; then
  bash "$(dirname "$0")/fetch.sh" --list | sed -n 's/^draw: //p' | tr ' ' '\n' | in_order "" | head -n "$many"
  exit
fi
case "$(uname -m)" in aarch64 | arm64) processor=arm64 ;; *) processor=amd64 ;; esac
if [ ! -s "$list" ]; then
  index=$(mktemp)
  trap 'rm -f "$index"' EXIT
  if [ -n "${LOT_INDEX:-}" ]; then cat "$LOT_INDEX" >"$index"; else
    curl -fsSL --retry 3 --retry-delay 2 -m 120 -o "$index" https://images.linuxcontainers.org/streams/v1/images.json
  fi
  # "name release", of what has an archive of files.
  jq -r --arg processor "$processor" '.products | to_entries[]
    | select(any(.value.versions[].items[]; .ftype == "root.tar.xz"))
    | .key | split(":") | select(.[2] == $processor and .[3] == "default") | "\(.[0]) \(.[1])"' "$index" | sort -u >"$list"
fi
all=$(cat "$list")
in_the_test='debian|ubuntu|fedora|alpine|openwrt|rockylinux|archlinux|opensuse|voidlinux|nixos|amazonlinux|gentoo|openeuler|devuan|kali'
names=$(printf '%s\n' "$all" | cut -d' ' -f1 | sort -u | grep -vxE "$in_the_test" | in_order "" | head -n "$many")
[ "$(printf '%s\n' "$names" | grep -c .)" -eq "$many" ] || { echo "by-lot: the index has fewer than $many" >&2; exit 1; }
for name in $names; do
  release=$(printf '%s\n' "$all" | awk -v name="$name" '$1 == name { print $2 }' | in_order "$name" | head -n 1)
  echo "lot-$name-$release"
done
