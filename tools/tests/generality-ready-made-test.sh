#!/usr/bin/env bash
# Test of tools/generality/ready-made.sh with looks made up here: what several
# profiles say is put together, and a profile without an answer is told.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-ready-made.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

look() { # what the ready-made rules say
  printf '{"data":{"result":{"report":{"rules":[{"id":"a","outcome":"pass","count":0,"findings":[]}],"openscap":{"rules":%s}}}}}' "$1"
}
look '[{"id":"x","outcome":"pass"},{"id":"y","outcome":"pass"},{"id":"z","outcome":"not_answered"}]' >"$TMP/one"
look '[{"id":"x","outcome":"fail"},{"id":"z","outcome":"pass"},{"id":"w","outcome":"fail"}]' >"$TMP/two"
cat >"$TMP/sysemble" <<'F'
#!/usr/bin/env bash
here=$(cd "$(dirname "$0")" && pwd -P)
for word in "$@"; do
  case "$word" in --openscap=none) echo '{"error":{"message":"it has no profile `none`"}}'; exit 2 ;; --openscap=*) cat "$here/${word#*=}"; exit 1 ;; esac
done
F
chmod +x "$TMP/sysemble"
ask() { # rows, system:profiles...
  echo "$1" >"$TMP/rows.json"
  shift
  SYSEMBLE="$TMP/sysemble" REQUIREMENTS="$TMP/rows.json" bash "$ROOT/tools/generality/ready-made.sh" gen "$TMP/results" "$@" 2>&1
}
rows() { printf '[{"rule":"a","id":null,"upstream":["%s"]}]' "$1"; }

said=$(ask "$(rows y)" sys:one,two); rc=$?
[ "$rc" = 0 ] && good "answers that agree end with 0" || bad "rc=$rc: $said"
all=$(jq -c '[.openscap.rules[] | "\(.id) \(.outcome)"]' "$TMP/results/sys/ready-made.json")
[ "$all" = '["w fail","x not_answered","y pass","z pass"]' ] && good "all profiles are put together, and what they do not agree on is no answer" || bad "$all"
other=$(jq -c '[.said_differently[].id]' "$TMP/results/sys/ready-made.json")
[ "$other" = '["x","z"]' ] && good "where they say different things is written down" || bad "$other"
said=$(ask "$(rows w)" sys:one,two); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q 'ours pass, theirs w fail' && good "a difference nobody has said why ends with 1" || bad "rc=$rc: $said"
said=$(ask "$(rows y)" sys:one,none); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q 'sys, none: it has no profile' && good "a profile without an answer is told, and ends with 1" || bad "rc=$rc: $said"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
