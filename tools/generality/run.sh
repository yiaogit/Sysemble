#!/usr/bin/env bash
# The generality test (docs/plan/generality-test.md) on some systems.
#
#   bash tools/generality/run.sh <workspace> <results> <system>...
#
# The workspace is a ready one whose repository has this directory in it
# (`/work/tools/generality`); the disks are fetched and kept inside it, under
# `/work/out/generality`, and nothing is downloaded on this computer. The
# results go to <results>/<system>/ and a table to <results>/summary.md.
#
#   first.json     a look without a declaration: what somebody sees who has
#                  only the disk; every finding of it is in findings.jsonl
#   again.json     the same once more
#   system.yaml    the declaration drafted from the disk, unchanged
#   declared.json  a look held against it, so that every rule has to speak
#   renamed.txt    the two checks that need no judgement (same-answers.sh)
#   draws.txt      the exam twenty times more, with other places each time
#                  (draws.sh)
#   to-judge.json  the findings that are judged, drawn by lot (judging.py)
#   evidence.txt   of each of them, what other programs say about the place
#   others/        what people get who have no disk: files, settings, starts
#   outside/ inside/ compared.txt
#                  the system read from its disk and looked at while it runs
#                  (from-inside.sh), and what is not the same (compare.py)
#
# What people have to add is said in judging.py and summary.py.
#
# SYSEMBLE names the command (default: sysemble). LOOK names a static build
# of the example `look` for the workspace's processor; without it the check
# under another name and the last comparison are left out and said to be.
# START=no leaves out starting the systems: those by lot have no kernel.
# DRAWS is how many more exams there are (default: 20).
set -euo pipefail
[ $# -ge 3 ] || { sed -n 2,34p "$0" >&2; exit 2; }
workspace=$1 results=$2
shift 2
sysemble=${SYSEMBLE:-sysemble}
here=$(cd "$(dirname "$0")" && pwd -P)
mkdir -p "$results"
results=$(cd "$results" && pwd -P)
inside=/work/out/generality

in_workspace() { # seconds command...
  local seconds=$1
  shift
  "$sysemble" env exec "$workspace" --timeout "$seconds" -- "$@"
}
report() { jq -S '.data.result.report // empty | del(.took_ms)' "$1"; }

# The repository as the host sees it: the draft goes there to be read back.
repository=$("$sysemble" env status "$workspace" --json | jq -r '.data.repo.host // empty')
[ -d "$repository/tools/generality" ] || { echo "run: the repository of $workspace has no tools/generality" >&2; exit 2; }
mkdir -p "$repository/out/generality"
[ -z "${LOOK:-}" ] || cp "$LOOK" "$repository/out/generality/look"

# All there is to do on one system.
one_system() {
  local system=$1
  keep=$results/$system
  mkdir -p "$keep"
  echo "== $system"
  in_workspace 60 mkdir -p "$inside"
  if ! in_workspace 30 test -e "$inside/$system.raw.json"; then
    in_workspace 3500 bash /work/tools/generality/fetch.sh "$system" "$inside/$system.raw" >"$keep/fetch.txt" 2>&1 || { tail -5 "$keep/fetch.txt"; echo "$system: not fetched"; return 0; }
  fi
  in_workspace 30 cat "$inside/$system.raw.json" >"$keep/disk.json"
  disk=out/generality/$system.raw
  # A look ends with 1 when something was found and with 2 without a
  # conclusion; both are results here.
  "$sysemble" audit "$workspace" "$disk" --findings "$keep/findings.jsonl" --json >"$keep/first.json" 2>"$keep/first.err" || true
  # The whole machine once more; the ten looks are same-answers.sh's.
  "$sysemble" audit "$workspace" "$disk" --json >"$keep/again.json" 2>/dev/null || true
  if cmp -s <(report "$keep/first.json") <(report "$keep/again.json"); then echo same >"$keep/again.txt"; else
    { diff <(report "$keep/first.json") <(report "$keep/again.json") || true; } | head -40 >"$keep/again.txt"
  fi
  # Without a report there is nothing more to ask; summary.py says why.
  if [ -z "$(report "$keep/first.json" 2>/dev/null)" ]; then
    jq -r '.data.result.detail // .error.message // "no answer"' "$keep/first.json" 2>/dev/null | cut -c1-400
    echo "$system: not read"
    return 0
  fi
  rm -f "$keep/system.yaml"
  "$sysemble" audit "$workspace" "$disk" --no-exam --draft "$keep/system.yaml" --json >"$keep/draft.json" 2>/dev/null || true
  if [ -s "$keep/system.yaml" ]; then
    cp "$keep/system.yaml" "$repository/out/generality/$system.yaml"
    "$sysemble" audit "$workspace" "$disk" --system "out/generality/$system.yaml" --json >"$keep/declared.json" 2>"$keep/declared.err" || true
  fi
  # What needs the system itself: mounted for one command at a time.
  jq '.data.result.report.disk' "$keep/first.json" >"$repository/out/generality/$system.disk.json"
  on_system() { # seconds command...
    local seconds=$1
    shift
    in_workspace "$seconds" sudo bash /work/tools/generality/mounted.sh "$inside/$system.raw" "$inside/$system.disk.json" "$@"
  }
  if [ -n "${LOOK:-}" ]; then
    # Ten looks with the exam, some of them on one processor, and then so many.
    on_system 5400 bash -c 'bash /work/tools/generality/same-answers.sh "$ROOT" "$1" || true' - "$inside/look" >"$keep/renamed.txt" 2>&1 || true
    on_system 10800 bash /work/tools/generality/draws.sh "$inside/look" "${DRAWS:-20}" >"$keep/draws.txt" 2>&1 || true
    tail -n 1 "$keep/draws.txt"
  else
    echo "nothing to look with, so neither the same again nor under another name was checked" >"$keep/renamed.txt"
  fi
  on_system 300 bash /work/tools/generality/some-files.sh >"$keep/files.txt" 2>/dev/null || true
  # Directories come back by way of the repository.
  bring() { # directory of the workspace, name here
    rm -rf "${keep:?}/$2"
    [ ! -d "$repository/out/generality/$1" ] || cp -R "$repository/out/generality/$1" "$keep/$2"
  }
  on_system 300 bash /work/tools/generality/for-others.sh "$inside/$system-others" >/dev/null 2>&1 || true
  bring "$system-others" others
  python3 -I "$here/judging.py" draw "$keep" "$results/rules.json"
  cp "$keep/to-judge.json" "$repository/out/generality/$system.to-judge.json"
  on_system 900 bash -c 'bash /work/tools/generality/other-programs.sh "$ROOT" "$1"' - "$inside/$system.to-judge.json" >"$keep/evidence.txt" 2>"$keep/evidence.err" || true
  if [ -n "${LOOK:-}" ] && [ "${START:-yes}" = yes ]; then
    on_system 600 bash /work/tools/generality/outside.sh "$inside/$system-outside" "$inside/look" >"$keep/outside.txt" 2>&1 || true
    bring "$system-outside" outside
    in_workspace 1500 sudo env LOOK="$inside/look" bash /work/tools/generality/from-inside.sh "$system" "$inside/$system.raw" "$inside/$system.disk.json" "$inside/$system-inside" 900 >"$keep/inside.txt" 2>&1 || true
    bring "$system-inside" inside
    python3 -I "$here/compare.py" "$keep" >"$keep/compared.txt" 2>&1 || true
  else
    echo "not started, so not compared" >"$keep/compared.txt"
  fi
  tail -n 1 "$keep/compared.txt"
}
if [ -n "${ONE_SYSTEM:-}" ]; then
  one_system "$1"
  exit 0
fi

"$sysemble" audit --rules --json >"$results/rules.json"
for system in "$@"; do
  # In a shell of its own: what goes wrong with one of them ends there, and
  # the others have their turn.
  ONE_SYSTEM=1 bash "$here/run.sh" "$workspace" "$results" "$system" || echo "$system: stopped before its end"
done
python3 -I "$here/summary.py" "$results" >"$results/summary.md"
cat "$results/summary.md"
