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
    add("freebsd", "1", arch); add("netbsd", "1", arch); add("alt", "1", arch)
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
expect "none is one of the ten, no Linux, of another processor, or without files" test -z "$(printf '%s\n' "$drawn" | grep -vE '^lot-(one|two|three|four|five)-[123]$')"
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
# What is shipped as a product is a lot of its own.
known=$(bash "$here/../generality/fetch.sh" --list | sed -n 's/^products: //p' | tr ' ' '\n' | sort)
expect "there are products" test "$(printf '%s\n' "$known" | wc -l)" -ge 3
expect "they are put into an order" test "$(bash "$lot" --products "$(commit 1)" | sort)" = "$known"
expect "and are none of the others" test -z "$(comm -12 <(printf '%s\n' "$known") <(disks "$(commit 1)" | sort))"
expect "each of them can be the first" test "$(for n in $(seq 1 60); do bash "$lot" --products "$(commit "$n")" 1; done | sort -u)" = "$known"
# Of what somebody builds a system.
made() { bash "$lot" --make "$(commit "$1")" "$2"; }
expect "five things are said of what it is made of" test "$(made 1 a | cut -d: -f1 | paste -sd ' ' -)" = "base init libc root boot"
expect "the same tree says the same" test "$(made 1 a)" = "$(made 1 a)"
expect "the other one is made of something else" test "$(made 1 a)" != "$(made 1 b)"
expect "all there is to choose from is there" test "$(made 1 a | sed -n 's/^libc: //p' | tr ' ' '\n' | sort | paste -sd ' ' -)" = "glibc musl uclibc"
expect "each first program can come" test "$(for n in $(seq 1 90); do made "$n" a | sed -n 's/^init: //p' | cut -d' ' -f1; done | sort -u | wc -l)" -eq 8
expect "there are two that are made, no more" bash -c "! bash '$lot' --make '$(commit 1)' c 2>/dev/null"
# Nothing of the held back is on any other list.
lists=$(bash "$here/../generality/fetch.sh" --list)
held=$(printf '%s\n' "$lists" | sed -n 's/^held: //p' | tr ' ' '\n' | sort)
others=$(printf '%s\n' "$lists" | grep -v '^held: ' | cut -d: -f2 | tr ' ' '\n' | grep . | sort)
expect "what is held back is on no other list" test -z "$(comm -12 <(printf '%s\n' "$held") <(printf '%s\n' "$others"))"
expect "and no name is there twice" test -z "$(printf '%s\n%s\n' "$held" "$others" | sort | uniq -d)"
exit "$failed"
