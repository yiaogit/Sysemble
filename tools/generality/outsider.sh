#!/usr/bin/env bash
# Every mistake of the outsider by itself: a copy of the disk, his script, a
# look at the copy (step 6 of section 3 in docs/plan/generality-test.md).
#
#   bash tools/generality/outsider.sh <workspace> <results> <system>...
#
# Run after run.sh, in the same workspace. <results>/<system>/mistakes/ has
# <n>.sh and <n>.json; beside them come <n>.look.json and <n>.look.jsonl, the
# look at the copy with mistake <n>, and made.txt. Then outsider.py join.
set -euo pipefail
[ $# -ge 3 ] || { sed -n 2,10p "$0" >&2; exit 2; }
workspace=$1 results=$(cd "$2" && pwd -P)
shift 2
sysemble=${SYSEMBLE:-sysemble}
here=$(cd "$(dirname "$0")" && pwd -P)
inside=/work/out/generality
repository=$("$sysemble" env status "$workspace" --json | jq -r '.data.repo.host // empty')
[ -d "$repository/tools/generality" ] || { echo "outsider: the repository of $workspace has no tools/generality" >&2; exit 2; }
bad=0
for system in "$@"; do
  keep=$results/$system/mistakes
  rm -rf "$repository/out/generality/$system-mistakes"
  cp -R "$keep" "$repository/out/generality/$system-mistakes"
  : >"$keep/made.txt"
  for number in $(jq -r '.[].n' "$results/$system/mistakes.json"); do
    said=$keep/$number.said.txt
    "$sysemble" env exec "$workspace" --timeout 1200 -- sudo bash /work/tools/generality/mistakes.sh "$inside/$system.raw" "$inside/$system.disk.json" \
      "$inside/$system-mistakes" "$number" "$inside/$system.one.raw" >"$said" 2>&1 || true
    rm -f "$keep/$number.look.json" "$keep/$number.look.jsonl"
    # What went wrong first is the cause; what follows it is cleaning up.
    came=$(grep -m 1 -E "^(made|FAILED) $number\.sh" "$said" || true)
    [ -n "$came" ] || came="FAILED $number.sh: $(head -c 300 "$said" | tr '\n' ' ')"
    printf '%s\n' "$came" | tee -a "$keep/made.txt"
    if [ "${came%% *}" = made ]; then
      "$sysemble" audit "$workspace" "out/generality/$system.one.raw" --no-exam --findings "$keep/$number.look.jsonl" --json >"$keep/$number.look.json" 2>/dev/null || true
    fi
    "$sysemble" env exec "$workspace" --timeout 60 -- sudo rm -f "$inside/$system.one.raw"
  done
  # One that is not whole does not keep the others from their turn.
  python3 -I "$here/outsider.py" join "$results" "$system" || bad=1
done
exit "$bad"
