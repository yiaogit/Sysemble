#!/usr/bin/env bash
# Test of tools/audit/crosscheck.py on answers made up here. No network, no
# OpenSCAP.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-crosscheck.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

cat >"$TMP/rows.json" <<'F'
[{"rule": "one-root-account", "id": null, "upstream": ["accounts_no_uid_except_zero"]},
 {"rule": "settings", "id": "a", "upstream": ["sysctl_a"]},
 {"rule": "settings", "id": "b", "upstream": ["sysctl_b"]},
 {"rule": "settings", "id": "c", "upstream": ["sysctl_c"]},
 {"rule": "settings", "id": "d", "upstream": ["sysctl_d"]},
 {"rule": "settings", "id": "e", "upstream": ["sysctl_e"]},
 {"rule": "files", "id": "shadow", "upstream": ["file_owner_shadow", "file_permissions_shadow", "file_groupowner_shadow"]},
 {"rule": "settings", "id": "own", "upstream": []}]
F
cat >"$TMP/report.json" <<'F'
{"rules": [
  {"id": "one-root-account", "outcome": "pass", "count": 0, "findings": [], "accepted": 0, "exam": "noticed"},
  {"id": "settings", "outcome": "fail", "count": 1, "findings": [{"what": "b", "why": "w", "row": "b"}], "accepted": 0, "exam": "noticed", "held": ["a", "c", "own"], "unanswered": ["d"]},
  {"id": "files", "outcome": "fail", "count": 9, "findings": [{"what": "/etc/shadow", "why": "w", "row": "shadow"}], "accepted": 0, "exam": "noticed"}],
 "openscap": {"rules": [
  {"id": "accounts_no_uid_except_zero", "outcome": "pass"},
  {"id": "sysctl_a", "outcome": "pass"}, {"id": "sysctl_b", "outcome": "fail"}, {"id": "sysctl_c", "outcome": "fail"},
  {"id": "sysctl_d", "outcome": "pass"},
  {"id": "file_owner_shadow", "outcome": "pass"}, {"id": "file_permissions_shadow", "outcome": "fail"}, {"id": "file_groupowner_shadow", "outcome": "not_applicable"}]}}
F
ask() { python3 -I "$ROOT/tools/audit/crosscheck.py" "$@" --requirements "$TMP/rows.json"; }
is() { # what, a jq expression
  if jq -e "$2" "$TMP/answer.json" >/dev/null 2>&1; then good "$1"; else bad "$1: $(jq -c . "$TMP/answer.json" | head -c 700)"; fi
}

ask "$TMP/report.json" --json >"$TMP/answer.json"; rc=$?
[ "$rc" = 1 ] && good "a difference nobody has looked at ends with 1" || bad "rc=$rc"
is "rows that hold on both sides" '[.both_hold[].row] == ["one-root-account", "settings/a"]'
is "a row fails with any one of its rules" '[.both_fail[].row] == ["settings/b", "files/shadow"]'
is "a difference is named with both answers" '.differ == [{row: "settings/c", ours: "pass", theirs: {sysctl_c: "fail"}, known: null}]'
is "no answer, or not asked, is not agreement" '[.apart[].row] == ["settings/d", "settings/e"]'
is "findings that are not written out are told" '.not_written_out == ["files"]'
echo '{"settings/c": "ours also takes the stricter value"}' >"$TMP/known.json"
ask "$TMP/report.json" --known "$TMP/known.json" >"$TMP/text"; rc=$?
[ "$rc" = 0 ] && grep -q 'known: ours also takes the stricter value' "$TMP/text" && good "a known difference is told with its reason and ends with 0" || bad "rc=$rc $(cat "$TMP/text")"
for our in pass fail; do
  printf '{"settings/c": {"ours": "%s", "because": "ours also takes the stricter value"}}' "$our" >"$TMP/one-way.json"
  ask "$TMP/report.json" --known "$TMP/one-way.json" >"$TMP/one-way"; echo "$our $?"
done >"$TMP/ways"
[ "$(tr '\n' ' ' <"$TMP/ways")" = "pass 0 fail 1 " ] && good "a reason for one answer of ours is none for another" || bad "$(cat "$TMP/ways")"
grep -q '^5 rows compared: 4 agree (2 hold, 2 do not), 1 differ; for 2 there was nothing to compare$' "$TMP/text" && good "the counts add up" || bad "$(head -1 "$TMP/text")"

# The same from a results file, which says it in its own words.
one() { printf '<rule-result idref="xccdf_org.ssgproject.content_rule_%s"><result>%s</result></rule-result>' "$1" "$2"; }
{
  printf '<?xml version="1.0"?><TestResult xmlns="http://checklists.nist.gov/xccdf/1.2">'
  one accounts_no_uid_except_zero pass; one sysctl_a pass; one sysctl_b fail; one sysctl_c pass; one sysctl_d error
  one sysctl_e notselected; one file_permissions_shadow fail
  printf '</TestResult>'
} >"$TMP/results.xml"
jq '{data: {result: {report: del(.openscap)}}}' "$TMP/report.json" >"$TMP/deep.json"
ask "$TMP/deep.json" "$TMP/results.xml" --json >"$TMP/answer.json"; rc=$?
[ "$rc" = 0 ] && good "a results file, and a report inside an answer" || bad "rc=$rc $(head -c 400 "$TMP/answer.json")"
is "its words are read" '(.differ | length) == 0 and ([.both_hold[].row] | index("settings/c") != null) and ([.apart[] | select(.row == "settings/d") | .theirs.sysctl_d] == ["not_answered"])'
is "a rule no profile chose was not asked" '[.apart[] | select(.row == "settings/e") | .theirs] == [{}]'

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
