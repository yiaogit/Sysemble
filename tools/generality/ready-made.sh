#!/usr/bin/env bash
# Our answers beside those of the ready-made rules (section 3, step 5 of
# docs/plan/generality-test.md), on systems the SCAP Security Guide is written
# for:
#
#   bash tools/generality/ready-made.sh <workspace> <results> <system>:<profile>[,<profile>]...
#
# The runtime has to have the reader's image with OpenSCAP
# (engine/vm/reader/build-reader.sh --with-openscap), and the disks are where
# run.sh left them. One look for each profile: none has all the rules ours come
# from. What they say of a rule is put together, and where two of them say
# different things that is written down as well.
#
#   openscap-<profile>.json   the look with that profile
#   ready-made.json           our answers, with what all of them say
#   ready-made.txt            row by row, by tools/audit/crosscheck.py; what
#                             somebody has looked at already is in
#                             tools/audit/known.json
#
# Ends with 1 when a look gave nothing, or two answers differ and nobody has
# said why. SYSEMBLE names the command (default: sysemble). REQUIREMENTS names a
# list of our rows (`look --requirements`); without it crosscheck.py makes one.
set -euo pipefail
[ $# -ge 3 ] || { sed -n 2,24p "$0" >&2; exit 2; }
workspace=$1 results=$2
shift 2
sysemble=${SYSEMBLE:-sysemble}
root=$(cd "$(dirname "$0")/../.." && pwd -P)
failed=0
for one in "$@"; do
  system=${one%%:*} profiles=${one#*:}
  keep=$results/$system
  mkdir -p "$keep"
  looks=()
  for profile in ${profiles//,/ }; do
    look=$keep/openscap-$profile.json
    # It ends with 1 when something was found, which is a result here.
    "$sysemble" audit "$workspace" "out/generality/$system.raw" --no-exam "--openscap=$profile" --json >"$look" 2>"$keep/openscap-$profile.err" || true
    if jq -e '.data.result.report.openscap.rules | length > 0' "$look" >/dev/null 2>&1; then looks+=("$look"); else
      echo "ready-made: $system, $profile: $(jq -r '(.data.result.report.limits // [] | map(select(test("OpenSCAP|openscap"))) | first) // .error.message // "no answer"' "$look" 2>/dev/null | cut -c1-300)"
      failed=1
    fi
  done
  [ ${#looks[@]} -gt 0 ] || continue
  jq -s '
    (map(.data.result.report.openscap.rules[]) | group_by(.id)
      | map({id: .[0].id, outcomes: (map(.outcome) | unique)})) as $said
    | .[0].data.result.report
    | .openscap.rules = ($said | map({id, outcome: (if (.outcomes | length) == 1 then .outcomes[0]
        elif (.outcomes - ["not_answered", "not_applicable"] | length) == 1 then (.outcomes - ["not_answered", "not_applicable"])[0]
        else "not_answered" end)}))
    | .said_differently = ($said | map(select(.outcomes | length > 1)))' "${looks[@]}" >"$keep/ready-made.json"
  python3 -I "$root/tools/audit/crosscheck.py" "$keep/ready-made.json" --known "$root/tools/audit/known.json" ${REQUIREMENTS:+--requirements "$REQUIREMENTS"} >"$keep/ready-made.txt" 2>&1 || failed=1
  echo "== $system: $(jq '.openscap.rules | length' "$keep/ready-made.json") ready-made rules, $(jq '.said_differently | length' "$keep/ready-made.json") of them not the same in all profiles"
  cat "$keep/ready-made.txt"
done
exit "$failed"
