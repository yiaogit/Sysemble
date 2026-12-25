#!/usr/bin/env bash
# Self-test of the SB segment's script (tools/e2e/lib/sb_segment.sh): that it
# is wired in, the check files it makes, and what it says of canned answers.
# No virtual machine, no runtime, no network; it says nothing about the
# product.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-sbself.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

SEGMENT="$ROOT/tools/e2e/lib/sb_segment.sh"
# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/sb_segment.sh
. "$SEGMENT"
# What runtime_real.sh and the MP segment give it.
ID=R83x
SAID=""
OUT="$TMP/out"
RC=0
SYSEMBLE_HOME="$TMP/home"
pass() { SAID="PASS $*"; }
fail() { SAID="FAIL $*"; }
skip() { SAID="SKIP $*"; }
jqr() { jq -r "$1" "$2" 2>/dev/null; }
mp_keep_failure_logs() { :; }
mp_clear_targets() { :; }

# 1. Wired in, and each check has its function and is run once.
wrong=""
bash -n "$SEGMENT" || wrong="$wrong does-not-parse"
for n in 830 831 832 833 834 835 836 837 838 839; do
  grep -q "^r$n() {" "$SEGMENT" || wrong="$wrong no-r$n"
  [ "$n" = 830 ] || [ "$(grep -c "sb_check R$n \"[^\"]*\" r$n\$" "$SEGMENT")" = 1 ] || wrong="$wrong R$n-not-once"
done
grep -qF '. "$ROOT/tools/e2e/lib/sb_segment.sh"' "$ROOT/tools/e2e/runtime_real.sh" || wrong="$wrong not-sourced"
[ "$(grep -c 'then sb_segment_run; fi$' "$ROOT/tools/e2e/runtime_real.sh")" = 1 ] || wrong="$wrong not-run"
[ -z "$wrong" ] && good "R830 to R839 each have their function, are run once and are wired in" || bad "wiring:$wrong"

# 2. When it runs.
wanted() { # only yes|no
  ONLY=$1; ONLY_SET=1; M2_ONLY=0; M3_ONLY=0; M4_ONLY=0
  local got=no
  sb_wanted && got=yes
  [ "$got" = "$2" ] && good "--only $1: $2" || bad "--only $1: $got"
}
wanted SB yes
wanted R05,R834 yes
wanted R79 no

# 3. The check files.
SB_REPO="$TMP/repo"
mkdir -p "$SB_REPO/mp"
sb_check_file one after <<'STEPS'
  - sbom: {expect: {absent: [a], present: [b]}}
STEPS
[ "$(cat "$SB_REPO/mp/one.yaml")" = 'apiVersion: sysemble.dev/check/v1
target: mp/sb-after.yaml
steps:
  - boot: {}
  - wait: {stage: login, timeout: 180}
  - sbom: {expect: {absent: [a], present: [b]}}' ] && good "a check file on the image it is asked for" || bad "check file: $(cat "$SB_REPO/mp/one.yaml")"

# 4. The judges.
said_of() { # what expected-substring-or-empty got
  if [ -z "$2" ] && [ -z "$3" ]; then good "$1"
  elif [ -n "$2" ] && [[ "$3" == *"$2"* ]]; then good "$1"
  else bad "$1: [$3]"; fi
}
sha=$(printf '%064d' 7)
answer() { # filter on the step's record
  jq -n --arg sha "$sha" '{data: {state: "succeeded", result: {verdict: "pass", reason: null, evidence: "e1", runs: [{steps: [
    {index: 1, kind: "boot", verdict: "pass"}, {index: 2, kind: "wait", verdict: "pass"},
    {index: 3, kind: "sbom", verdict: "pass", detail: "words", sbom: {file: "sbom.cdx.json", sha256: $sha, components: 400,
      os: "Debian", via: "checker", statement: "Files copied in by hand are not in it.",
      sources: [{name: "dpkg", packages: 400, left_out: 2}]}}]}]}}}' | jq ".data.result.runs[0].steps[2] |= ($1)"
}
answer . >"$TMP/good"
said_of "a good record" "" "$(sb_judge "$TMP/good" checker kept)"
said_of "the other way in" "expected guest" "$(sb_judge "$TMP/good" guest kept)"
said_of "a self-test that kept a file" "a self-test kept" "$(sb_judge "$TMP/good" checker not-kept)"
answer '.sbom.components = 3' >"$TMP/few"
said_of "too few packages" "only 3" "$(sb_judge "$TMP/few" checker kept)"
answer 'del(.sbom)' >"$TMP/none"
said_of "no record" "no inventory on record" "$(sb_judge "$TMP/none" checker kept)"
printf 'no json' >"$TMP/nonsense"
said_of "no answer at all" "not a result" "$(sb_judge "$TMP/nonsense" checker kept)"

document() { # filter
  jq -n '{bomFormat: "CycloneDX", specVersion: "1.5", serialNumber: "urn:uuid:01234567-89ab-8cde-8f01-23456789abcd", version: 1,
    metadata: {component: {type: "operating-system", name: "debian", version: "12"}},
    components: [{name: "adduser", version: "3.134", purl: "pkg:deb/debian/adduser@3.134?arch=all"},
      {name: "libstdc++6", version: "12.2.0-14+deb12u1", purl: "pkg:deb/debian/libstdc%2B%2B6@12.2.0-14%2Bdeb12u1?arch=arm64"},
      {name: "vim", version: "2:9.0", purl: "pkg:deb/debian/vim@2:9.0?arch=arm64"}]}' | jq "$1"
}
document . >"$TMP/doc"
said_of "a good file" "" "$(sb_judge_file "$TMP/doc" 3)"
said_of "another number of packages" "the record says 4" "$(sb_judge_file "$TMP/doc" 4)"
document '.metadata.timestamp = "2026"' >"$TMP/doc"
said_of "a time in it" "a time in it" "$(sb_judge_file "$TMP/doc" 3)"
document '.components |= reverse' >"$TMP/doc"
said_of "not sorted" "not sorted" "$(sb_judge_file "$TMP/doc" 3)"
document '.components[0].purl = "pkg:deb/debian/a b"' >"$TMP/doc"
said_of "a purl that is none" "a purl that is none" "$(sb_judge_file "$TMP/doc" 3)"

difference() { # filter
  jq -n '{data: {base: {components: 402}, head: {components: 402}, same: 400,
    added: [{name: "sb-new"}], removed: [{name: "sb-gone"}], changed: [{name: "sb-changed", from: "1.0", to: "2.0"}]}}' | jq "$1"
}
difference . >"$TMP/diff"
said_of "the difference that was made" "" "$(sb_judge_diff "$TMP/diff")"
difference '.data.added += [{name: "x"}]' >"$TMP/diff"
said_of "one more than was made" "added" "$(sb_judge_diff "$TMP/diff")"
difference '.data.same = 7' >"$TMP/diff"
said_of "not the rest the same" "same 7" "$(sb_judge_diff "$TMP/diff")"

# 5. The checks themselves, against canned answers.
run_cli_timeout() { cp "$ANSWER" "$OUT"; RC=$ANSWER_RC; }
ANSWER_RC=0
r833
[[ "$SAID" == SKIP* ]] && good "without the setup a check is skipped" || bad "no setup: $SAID"
SB_READY=1
r836
[[ "$SAID" == SKIP*"R831"* ]] && good "without the verdicts a comparison is skipped" || bad "no verdicts: $SAID"
printf '{"error":{"code":"SYSEMBLE_HOST_UNSUPPORTED","message":"no checker image"}}' >"$TMP/noimage"
ANSWER="$TMP/noimage"; ANSWER_RC=71
r831
[[ "$SAID" == SKIP*"no checker image"* ]] && good "sealed verdicts are skipped without the checker's image" || bad "$SAID"
jq -n '{data: {result: {verdict: "fail", runs: [{steps: [{kind: "boot"}, {kind: "wait"},
  {kind: "sbom", verdict: "fail", detail: "sb-gone is installed (1.0); sb-not-there is not installed; 402 packages"}]}]}}}' >"$TMP/expect"
ANSWER="$TMP/expect"; ANSWER_RC=1
r833
[[ "$SAID" == PASS* ]] && good "the two names of R833" || bad "$SAID"
ANSWER="$TMP/good"; ANSWER_RC=0
r833
[[ "$SAID" == FAIL* ]] && good "a pass where a fail is wanted" || bad "$SAID"
none='{verdict: "inconclusive", reason: "no_inventory"}'
jq -n "{data: {result: ($none + {runs: [{steps: [{}, {}, {}, $none, {verdict: \"pass\"}]}]})}}" >"$TMP/empty"
ANSWER="$TMP/empty"; ANSWER_RC=2
r837
[[ "$SAID" == PASS* ]] && good "no conclusion where there is no database" || bad "$SAID"
ANSWER="$TMP/good"
r837
[[ "$SAID" == FAIL* ]] && good "an inventory where there is no database is a failure" || bad "$SAID"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
