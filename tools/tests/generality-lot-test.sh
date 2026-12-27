#!/usr/bin/env bash
# Test of tools/generality/by-lot.sh on a made-up index.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
lot=$here/../generality/by-lot.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
expect() { # what condition...
  local what=$1
  shift
  if "$@"; then echo "PASS $what"; else echo "FAIL $what"; failed=1; fi
}
python3 -I - "$work/index" <<'P'
import json, sys
products = {}
def add(name, release, arch="arm64", variant="default", kinds=("root.tar.xz", "squashfs")):
    items = {kind: {"ftype": kind, "path": "images/%s" % name, "sha256": "0" * 64} for kind in kinds}
    products["%s:%s:%s:%s" % (name, release, arch, variant)] = {"versions": {"20261226_00:00": {"items": items}}}
for arch in ("arm64", "amd64"):
    for name in ("debian", "ubuntu", "archlinux", "voidlinux", "nixos", "opensuse", "alpine", "fedora", "openwrt"):
        add(name, "1", arch)
    for name in ("one", "two", "three", "four", "five"):
        for release in ("1", "2", "3"):
            add(name, release, arch)
add("other", "1", "riscv64")
add("cloudy", "1", variant="cloud"); add("cloudy", "1", "amd64", "cloud")
add("machine", "1", kinds=("disk-kvm.img",)); add("machine", "1", "amd64", kinds=("disk-kvm.img",))
json.dump({"products": products}, open(sys.argv[1], "w"))
P
draw() { # commit [how many]
  local commit=$1
  shift
  LOT_INDEX=$work/index bash "$lot" "$commit" "$work/list" "$@"
}
commit() { printf '%040d' "$1"; }
first=$(draw "$(commit 1)")
expect "three are drawn" test "$(printf '%s\n' "$first" | sort -u | wc -l)" -eq 3
expect "the same commit draws the same" test "$first" = "$(draw "$(commit 1)")"
expect "what there was to draw from is kept" grep -qx 'five 3' "$work/list"
expect "and it is enough to draw the same again" test "$first" = "$(LOT_INDEX=/nowhere bash "$lot" "$(commit 1)" "$work/list")"
drawn=$(for n in $(seq 1 40); do draw "$(commit "$n")"; done | sort -u)
expect "none is one of the ten, of another processor, or without files" test -z "$(printf '%s\n' "$drawn" | grep -vE '^lot-(one|two|three|four|five)-[123]$')"
expect "each can come, and each release of it" test "$(printf '%s\n' "$drawn" | wc -l)" -eq 15
expect "more can be asked for" test "$(draw "$(commit 1)" 5 | wc -l)" -eq 5
expect "too few are said to be" bash -c "! LOT_INDEX='$work/index' bash '$lot' '$(commit 1)' '$work/list' 6 2>/dev/null"
expect "half a number is none" bash -c "! LOT_INDEX='$work/index' bash '$lot' 0123abc '$work/list' 2>/dev/null"
# The whole disks that fetch.sh has for this.
known=$(bash "$here/../generality/fetch.sh" --list | sed -n 's/^draw: //p' | tr ' ' '\n' | sort)
disks() { bash "$lot" --disks "$@"; }
expect "all disks are put into an order" test "$(disks "$(commit 1)" | sort)" = "$known"
expect "the same tree has the same order" test "$(disks "$(commit 1)")" = "$(disks "$(commit 1)")"
expect "so many of the first" test "$(disks "$(commit 1)" 2)" = "$(disks "$(commit 1)" | head -n 2)"
expect "each of them can be the first" test "$(for n in $(seq 1 60); do disks "$(commit "$n")" 1; done | sort -u)" = "$known"
expect "half a number is none here either" bash -c "! bash '$lot' --disks 0123abc 2>/dev/null"
exit "$failed"
