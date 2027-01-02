#!/usr/bin/env bash
# Every release there is of the distributions the rules were mended by: one
# look with the exam at each, for what one release of them did not show.
#
#   bash tools/generality/breadth.sh <workspace> <results> [<name>...]
#   bash tools/generality/breadth.sh --disks <workspace> <results> [<system>...]
#   bash tools/generality/breadth.sh --list
#
# The names are those of images.linuxcontainers.org; without any, all below are
# taken. No other is: what was held back stays closed, and a name that nobody
# has looked at yet is not looked at here for the first time. These systems
# are files without a kernel, so nothing of this is a conclusion of the test.
#
# With --disks the same for whole disks: the systems of fetch.sh that were
# opened before, one of each. Those that wait for a lot and those that are held
# back are refused there as well.
#
# One at a time, inside the workspace: fetched by fetch.sh, looked at, and its
# disk taken away again. A run that was stopped goes on where it was: what has
# a result is not fetched again. What is kept:
#
#   <results>/index.txt        "name release" of all there was on that day;
#                              with --disks the names that were asked for
#   <results>/<system>/disk.json      where it came from, and its SHA-256
#   <results>/<system>/system.yaml    the declaration drafted from the disk
#   <results>/<system>/declared.json  the look held against it, with the exam
#   <results>/<system>/findings.jsonl all that it found
#   <results>/<system>/skeleton.tar.xz  only where something was missed: the
#                              system without what is in its programs
#                              (skeleton.py), and each.txt: every one that
#                              was missed, of three more exams, for a report
#                              names only the first (draws.sh)
#   <results>/breadth.md       the table (breadth.py)
#
# SYSEMBLE names the command (default: sysemble). LOOK names a static build of
# the example `look` for the workspace's processor; without it there is no
# each.txt. LOT_INDEX names a file of the workspace to read instead of the
# index on the net.
set -euo pipefail
SEEN="alpine amazonlinux debian devuan fedora gentoo kali openeuler openwrt rockylinux ubuntu"
[ "${1:-}" != --list ] || { echo "$SEEN"; exit 0; }
whole=""
[ "${1:-}" != --disks ] || { whole=yes; shift; }
[ $# -ge 2 ] || { sed -n 2,38p "$0" >&2; exit 2; }
workspace=$1 results=$2
shift 2
sysemble=${SYSEMBLE:-sysemble}
here=$(cd "$(dirname "$0")" && pwd -P)
# Those whose disks were opened, in the lines of fetch.sh that say so.
[ -z "$whole" ] || SEEN=$(bash "$here/fetch.sh" --list | sed -nE 's/^(work|tried|after|last|practice): //p' | tr '\n' ' ')
# shellcheck disable=SC2086 # a list of words
[ $# -gt 0 ] || set -- $SEEN
for name in "$@"; do
  case " $SEEN " in *" $name "*) ;; *) echo "breadth: $name is not among those that were looked at: $SEEN" >&2; exit 2 ;; esac
done
mkdir -p "$results"
results=$(cd "$results" && pwd -P)
inside=/work/out/generality

in_workspace() { # seconds command...
  local seconds=$1
  shift
  "$sysemble" env exec "$workspace" --timeout "$seconds" -- "$@"
}
repository=$("$sysemble" env status "$workspace" --json | jq -r '.data.repo.host // empty')
[ -d "$repository/tools/generality" ] || { echo "breadth: the repository of $workspace has no tools/generality" >&2; exit 2; }
mkdir -p "$repository/out/generality"
[ -z "${LOOK:-}" ] || cp "$LOOK" "$repository/out/generality/look"
in_workspace 60 mkdir -p "$inside"

# What there is changes from day to day: a run that goes on keeps its list.
if [ -n "$whole" ]; then
  for name in "$@"; do grep -qxF "$name" "$results/index.txt" 2>/dev/null || echo "$name" >>"$results/index.txt"; done
elif [ ! -s "$results/index.txt" ]; then
  in_workspace 300 bash -c '
    set -euo pipefail
    case "$(uname -m)" in aarch64 | arm64) processor=arm64 ;; *) processor=amd64 ;; esac
    index=$1
    [ -n "$index" ] || { index=$(mktemp); curl -fsSL --retry 3 --retry-delay 2 -m 120 -o "$index" https://images.linuxcontainers.org/streams/v1/images.json; }
    jq -r --arg processor "$processor" --arg names "$2" ".products | to_entries[]
      | select(any(.value.versions[].items[]; .ftype == \"root.tar.xz\"))
      | .key | split(\":\") | select(.[2] == \$processor and .[3] == \"default\")
      | select(.[0] as \$name | \$names | split(\" \") | index(\$name)) | \"\(.[0]) \(.[1])\"" "$index" | sort -uV
  ' - "${LOT_INDEX:-}" "$SEEN" >"$results/index.part"
  [ -s "$results/index.part" ] || { echo "breadth: the index has none of them" >&2; exit 1; }
  mv "$results/index.part" "$results/index.txt"
fi

report() { jq '.data.result.report // empty' "$1" 2>/dev/null; }
# A defect that was put there and not noticed, or a rule that was not tried.
missed() {
  report "$1" | jq -e '[.rules[] | select((.noticed // 0) < (.planted // 0) or (.noticed_alone // 0) < (.planted_alone // 0)
    or .exam == "missed" or .exam == "not_examined")] | length > 0' >/dev/null
}

one_system() {
  local system=$1 keep=$results/$1 disk=$inside/$1.raw rc=0
  echo "== $system"
  mkdir -p "$keep"
  # What a run that was stopped has left.
  in_workspace 60 sudo rm -f "$disk" "$disk.json"
  in_workspace 3500 bash /work/tools/generality/fetch.sh "$system" "$disk" >"$keep/fetch.txt" 2>&1 || rc=$?
  if [ "$rc" -ne 0 ]; then
    tail -n 3 "$keep/fetch.txt"
    echo "$system: not fetched"
    in_workspace 60 sudo rm -f "$disk" "$disk.json"
    return 0
  fi
  in_workspace 30 cat "$disk.json" >"$keep/disk.json"
  # Without a declaration some rules do not speak, so the one that is drafted
  # from the disk is held against it, as it is. A look ends with 1 when
  # something was found and with 2 without a conclusion: both are results.
  rm -f "$keep/system.yaml"
  "$sysemble" audit "$workspace" "out/generality/$system.raw" --no-exam --draft "$keep/system.yaml" --json >"$keep/draft.json" 2>"$keep/draft.err" || true
  if [ -s "$keep/system.yaml" ]; then
    cp "$keep/system.yaml" "$repository/out/generality/$system.yaml"
    "$sysemble" audit "$workspace" "out/generality/$system.raw" --system "out/generality/$system.yaml" \
      --findings "$keep/findings.jsonl" --json >"$keep/declared.part" 2>"$keep/declared.err" || true
    rm -f "$repository/out/generality/$system.yaml"
  else
    # Not read: why is said there.
    cp "$keep/draft.json" "$keep/declared.part"
  fi
  if missed "$keep/declared.part"; then
    report "$keep/declared.part" | jq .disk >"$repository/out/generality/$system.disk.json"
    if [ -n "${LOOK:-}" ]; then
      in_workspace 1800 sudo bash /work/tools/generality/mounted.sh "$disk" "$inside/$system.disk.json" \
        bash /work/tools/generality/draws.sh "$inside/look" 3 >"$keep/each.txt" 2>&1 || true
    fi
    in_workspace 900 sudo bash /work/tools/generality/mounted.sh "$disk" "$inside/$system.disk.json" \
      bash -c 'python3 -I /work/tools/generality/skeleton.py "$ROOT" "$1"' - "$inside/$system.skeleton.tar.xz" >"$keep/skeleton.txt" 2>&1 || echo "$system: no skeleton was made: $(tail -n 1 "$keep/skeleton.txt")"
    [ ! -s "$repository/out/generality/$system.skeleton.tar.xz" ] || cp "$repository/out/generality/$system.skeleton.tar.xz" "$keep/skeleton.tar.xz"
    in_workspace 60 sudo rm -f "$inside/$system.skeleton.tar.xz" "$inside/$system.disk.json"
  fi
  in_workspace 60 sudo rm -f "$disk" "$disk.json"
  # Only now: a system that has this file is done.
  mv "$keep/declared.part" "$keep/declared.json"
  python3 -I "$here/breadth.py" "$results" "$system"
}
if [ -n "${ONE_SYSTEM:-}" ]; then
  one_system "$ONE_SYSTEM"
  exit 0
fi

while read -r name release; do
  case " $* " in *" $name "*) ;; *) continue ;; esac
  system=$name
  [ -n "$whole" ] || system=lot-$name-$release
  [ ! -s "$results/$system/declared.json" ] || continue
  # In a shell of its own: what goes wrong with one of them ends there.
  ONE_SYSTEM=$system bash "$here/breadth.sh" ${whole:+--disks} "$workspace" "$results" </dev/null || echo "$system: stopped before its end"
done <"$results/index.txt"
python3 -I "$here/breadth.py" "$results" >"$results/breadth.md"
cat "$results/breadth.md"
