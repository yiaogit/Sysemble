#!/usr/bin/env bash
# Two checks on a system that need nobody's judgement (docs/design/0039-method.md,
# theorems 3 and 4):
#
#   sudo bash tools/generality/same-answers.sh <root> [<look>]
#
# again    looked at ten times with the exam, five of them on one processor
#          each, the same root gives the same report and the same list of all
#          findings, word for word, except how long it took (twice is not
#          enough: an order that changes with each run can come out the same
#          every other time);
# renamed  with another name, another host name and no package database, every
#          rule that does not ask the package database gives the same answer.
#
# <root> is the root of the system, mounted or unpacked; it is not changed
# (the exam and the second check work on layers in memory). <look> is the example of
# crates/sysemble-audit, target/debug/examples/look when it is left out.
# Prints one line for each check and ends with 1 when one failed.
set -euo pipefail
root=$(cd "$1" && pwd -P)
here=$(cd "$(dirname "$0")/../.." && pwd -P)
look=${2:-$here/target/debug/examples/look}
[ "$(id -u)" -eq 0 ] || { echo "same-answers: run as root" >&2; exit 2; }
[ -x "$look" ] || { echo "same-answers: no $look (cargo build -p sysemble-audit --example look)" >&2; exit 2; }
work=$(mktemp -d /tmp/same-answers.XXXXXX)
clean() {
  umount -R "$work/over/root" 2>/dev/null || true
  umount "$work/over" 2>/dev/null || true
  rm -rf "$work"
}
trap clean EXIT
failed=0

# ---- The same again.
# The report, and all findings: it has only the first fifty of each rule.
whole() { # name command...
  local name=$1
  shift
  mkdir "$work/copies$name"
  "$@" "$look" "$root" ${PARTITIONS:+--partitions "$PARTITIONS"} --exam "$work/copies$name" --findings "$work/$name.jsonl" >"$work/$name.whole" || return
  jq -S 'del(.took_ms)' "$work/$name.whole" >"$work/$name.json"
  rm -rf "$work/copies$name"
}
export look root work PARTITIONS=${PARTITIONS:-}
export -f whole
# Side by side, so that no two of them have the same company.
at_once=$(bash "$(dirname "$0")/at-once.sh")
for time in 1 2 3 4 5 6 7 8 9 10; do
  if [ $((time % 2)) -eq 0 ]; then echo "whole $time taskset -c $((time / 2 % $(nproc)))"; else echo "whole $time env"; fi
done | xargs -P "$at_once" -I LOOK bash -euo pipefail -c 'LOOK' || true
other=""
[ -e "$work/1.jsonl" ] || other="there is no list of all findings"
for time in 1 2 3 4 5 6 7 8 9 10; do
  [ -z "$other" ] || break
  [ -s "$work/$time.json" ] || { other="look $time did not come to its end"; break; }
  for file in json jsonl; do
    cmp -s "$work/1.$file" "$work/$time.$file" && continue
    other="look $time: $({ diff "$work/1.$file" "$work/$time.$file" || true; } | head -6 | tr '\n' ' ')"
    break
  done
done
if [ -z "$other" ]; then
  noticed=$(jq '[.rules[] | (.noticed // 0) + (.noticed_alone // 0)] | add' "$work/1.json")
  echo "PASS again: $(jq '.rules | length' "$work/1.json") rules, $(jq '[.rules[].count] | add' "$work/1.json") findings, $noticed planted defects noticed, the same ten times"
else
  failed=1
  echo "FAIL again: $other"
fi

# ---- The same system under another name.
mkdir "$work/over"
mount -t tmpfs -o mode=755 none "$work/over"
over=$work/over/root
mkdir "$over"
# A layer for the root and for everything that is mounted below it; what takes
# no layer (vfat) is shown as it is, and none of what is changed here is there.
number=0
findmnt -rn -o TARGET -R "$root" 2>/dev/null >"$work/mounts" || echo "$root" >"$work/mounts"
[ "$(head -n 1 "$work/mounts")" = "$root" ] || echo "$root" >"$work/mounts"
while read -r place; do
  number=$((number + 1))
  at=$over${place#"$root"}
  mkdir "$work/over/upper$number" "$work/over/work$number"
  # The top of what is laid over has the owner and the rights of its layer.
  chown --reference="$place" "$work/over/upper$number"
  chmod --reference="$place" "$work/over/upper$number"
  mount -t overlay -o "lowerdir=$place,upperdir=$work/over/upper$number,workdir=$work/over/work$number" none "$at" 2>/dev/null ||
    mount --bind "$place" "$at"
done <"$work/mounts"
# What people read when they log in stays a file with the same rights, for a
# rule asks who can change it; only the text is another one.
for name in /etc/issue /etc/issue.net /etc/motd; do
  if [ -f "$over$name" ] && [ ! -L "$over$name" ]; then echo "Another" >"$over$name"; fi
done
# What says which distribution it is. Links are replaced, not followed: they
# would lead out of the copy.
for name in /etc/os-release /usr/lib/os-release /etc/lsb-release /etc/debian_version /etc/redhat-release /etc/fedora-release /etc/centos-release /etc/system-release /etc/system-release-cpe \
  /etc/alpine-release /etc/arch-release /etc/SuSE-release /etc/openwrt_release /etc/openwrt_version /etc/void-release /etc/NIXOS; do
  if [ -e "$over$name" ] || [ -L "$over$name" ]; then rm -rf "${over:?}$name"; fi
done
mkdir -p "$over/etc"
printf 'NAME="Another"\nID=another\nVERSION_ID=1\nPRETTY_NAME="Another 1"\n' >"$over/etc/os-release"
rm -f "$over/etc/hostname"
echo another >"$over/etc/hostname"
databases="/var/lib/dpkg /var/lib/rpm /usr/lib/sysimage/rpm /usr/share/rpm /lib/apk /usr/lib/apk /var/lib/pacman /usr/lib/opkg /var/lib/opkg /var/db/xbps /nix/var/nix/db"
for name in $databases; do
  # Only a real directory: `/lib` may be a link to `/usr/lib`.
  if [ -d "$over$name" ] && [ ! -L "$over$name" ]; then rm -rf "${over:?}$name"; fi
done
# The four rules that ask the package database may answer otherwise (they are
# named in docs/design/0039-method.md, theorem 3); of the others only what
# they said about the removed files themselves is left out.
pick='[.rules[] | select(.id as $id | ["privileged-programs-accounted-for", "every-file-has-an-origin", "no-secrets-on-disk", "programs-fit-the-machine"] | index($id) | not)
  | {id, outcome, held, unanswered, findings: [.findings[] | select(.what as $w | ($gone | any(. as $g | $w | startswith($g))) | not)]}]'
gone=$(printf '%s\n' $databases | jq -R . | jq -s .)
# Both without the exam: it draws its places by the names of all files, of
# which some are gone, and what it says would be laid at the rules' door.
"$look" "$root" ${PARTITIONS:+--partitions "$PARTITIONS"} | jq -S --argjson gone "$gone" "$pick" >"$work/named.json"
"$look" "$over" ${PARTITIONS:+--partitions "$PARTITIONS"} | jq -S --argjson gone "$gone" "$pick" >"$work/renamed.json"
if cmp -s "$work/named.json" "$work/renamed.json"; then
  echo "PASS renamed: $(jq length "$work/named.json") rules answer the same under another name and without a package database"
else
  failed=1
  echo "FAIL renamed: $(diff "$work/named.json" "$work/renamed.json" | head -12 | tr '\n' ' ')"
fi
exit "$failed"
