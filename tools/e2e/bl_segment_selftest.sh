#!/usr/bin/env bash
# Self-test of the BL segment's script (tools/e2e/lib/bl_segment.sh): the
# check files it makes and what it says of canned answers. No virtual
# machine, no runtime, no network; it says nothing about the product.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-blself.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/bl_segment.sh
. "$ROOT/tools/e2e/lib/bl_segment.sh"
# What runtime_real.sh and the MP segment give it.
ID=R79x
SAID=""
OUT=""
RC=0
pass() { SAID="PASS $*"; }
fail() { SAID="FAIL $*"; }
skip() { SAID="SKIP $*"; }
jqr() { jq -r "$1" "$2" 2>/dev/null; }
jqb() { jq -e "$1" "${2:-$OUT}" >/dev/null 2>&1; }
mp_keep_failure_logs() { :; }
mp_clear_targets() { :; }

BL_REPO="$TMP/repo"
mkdir -p "$BL_REPO/checks"
cp -R "$BL_SHIPPED" "$BL_REPO/checks/baseline"

# 1. The check with its defect: the shipped steps, with the defect in front.
wrong=""
for check in "$BL_SHIPPED"/*/; do
  name=$(basename "$check")
  made="$BL_REPO/checks/baseline/$name/check.with-defect.yaml"
  live=$(bl_with_defect "$name" live) || wrong="$wrong $name-live"
  [ "$live" = 4 ] || wrong="$wrong $name-live:$live"
  cut=$(bl_with_defect "$name" cut) || wrong="$wrong $name-cut"
  [ "$cut" = 7 ] || wrong="$wrong $name-cut:$cut"
  [ "$(diff "$check/check.yaml" "$made" | grep -c '^<')" = 0 ] || wrong="$wrong $name-changed"
  [ "$(diff "$check/check.yaml" "$made" | grep -c '^>')" = 5 ] || wrong="$wrong $name-added"
done
[ -z "$wrong" ] && good "each check gets its defect in front and keeps its own steps" || bad "with the defect:$wrong"

# 2. The judge.
answer() { # file verdict failing-step detail
  jq -n --arg verdict "$2" --argjson at "$3" --arg detail "$4" '
    {data: {state: "succeeded", result: {verdict: $verdict, reason: null, runs: [{steps:
      [range(1; 13) | {index: ., kind: "assert",
        verdict: (if . < $at then "pass" elif . == $at then "fail" else "inconclusive" end),
        reason: (if . > $at then "not_run" else null end),
        detail: (if . == $at then $detail else "" end)}]}]}}}' >"$1"
}
judged() { # what expected-substring-or-empty args...
  local what=$1 expected=$2 got
  shift 2
  got=$(bl_judge "$@")
  if [ -z "$expected" ] && [ -z "$got" ]; then good "$what"
  elif [ -n "$expected" ] && [[ "$got" == *"$expected"* ]]; then good "$what"
  else bad "$what: [$got]"; fi
}
answer "$TMP/pass" pass 99 ""
answer "$TMP/right" fail 9 'the output "baseline: FAIL: words" does not contain "baseline: ok"'
answer "$TMP/early" fail 4 "exit 1, expected 0"
answer "$TMP/other" fail 9 "something else"
judged "a pass where a pass is wanted" "" "$TMP/pass" pass 0 ""
judged "a failure where a pass is wanted" "expected pass" "$TMP/right" pass 0 ""
judged "the failure that the defect causes" "" "$TMP/right" fail 7 "FAIL: words"
judged "a pass in spite of the defect" "expected fail" "$TMP/pass" fail 7 "FAIL: words"
judged "a defect that could not be planted" "which plants the defect" "$TMP/early" fail 7 "FAIL: words"
judged "a failure for another reason" "expected [FAIL: words]" "$TMP/other" fail 7 "FAIL: words"
printf 'no json' >"$TMP/none"
judged "no answer at all" "not a self-test result" "$TMP/none" pass 0 ""

# 3. Both ways together.
run_cli_timeout() {
  case "$*" in
    *with-defect*) OUT=$WITH ;;
    *) OUT=$WITHOUT ;;
  esac
}
bl_both R792 declared-tcp-ports cut "FAIL: words"
[[ "$SAID" == SKIP* ]] && good "without the setup a check is skipped" || bad "no setup: $SAID"
BL_READY=1
WITHOUT="$TMP/pass"; WITH="$TMP/right"
bl_both R792 declared-tcp-ports cut "FAIL: words"
[[ "$SAID" == PASS* ]] && good "a check that notices its defect passes" || bad "$SAID"
WITH="$TMP/pass"
bl_both R792 declared-tcp-ports cut "FAIL: words"
[[ "$SAID" == FAIL*"with its defect"* ]] && good "a check that does not notice fails" || bad "$SAID"
printf '{"error":{"code":"SYSEMBLE_HOST_UNSUPPORTED","message":"no checker image"}}' >"$TMP/noimage"
WITHOUT="$TMP/noimage"
for one in r797 r798 r799; do
  "$one"
  [[ "$SAID" == SKIP*"no checker image"* ]] && good "$one, a sealed verdict, is skipped without the checker image" || bad "$one: $SAID"
done
printf '{"error":{"code":"SYSEMBLE_INTERNAL"}}' >"$TMP/broken"
WITHOUT="$TMP/broken"
r799
[[ "$SAID" == FAIL* ]] && good "any other refusal of it is a failure" || bad "$SAID"
printf '{"data":{"state":"succeeded","result":{"verdict":"pass","evidence":"e7"}}}' >"$TMP/sealed"
WITHOUT="$TMP/sealed"
r797
[[ "$SAID" == PASS*"declared-tcp-ports/check.outside.yaml"*e7* ]] && good "a passing view from outside passes" || bad "$SAID"

# 4. The checks on a workspace itself.
pair() { jq -n --arg e "$1" --arg h "$2" '{data: {result: {effect: $e, base: {result: "fail"}, head: {result: $h, evidence: "e2"}}}}'; }
probe() { jq -n --argjson s "$1" '{data: {result: {sensitive: $s, control: {result: "pass", evidence: "e3"}, result: "fail", evidence: "e4"}}}'; }
pair caused pass >"$TMP/caused"; pair refuted fail >"$TMP/refuted"; pair already_true pass >"$TMP/true"
probe true >"$TMP/sensitive"; probe false >"$TMP/blind"
for case in "caused:caused:" "true:caused already_true:" "true:caused:effect already_true" "refuted:caused:after the work" "none:caused:not a comparison"; do
  wanted=${case#*:}; expected=${wanted#*:}; wanted=${wanted%%:*}
  # shellcheck disable=SC2086 # a list of effects
  got=$(blw_judge_pair "$TMP/${case%%:*}" $wanted)
  if [ -z "$expected" ] && [ -z "$got" ]; then good "a comparison that is ${case%%:*}, wanted $wanted"
  elif [ -n "$expected" ] && [[ "$got" == *"$expected"* ]]; then good "a comparison that is ${case%%:*}, wanted $wanted: refused"
  else bad "comparison $case: [$got]"; fi
done
[ -z "$(blw_judge_probe "$TMP/sensitive")" ] && good "a probe that noticed" || bad "$(blw_judge_probe "$TMP/sensitive")"
[[ "$(blw_judge_probe "$TMP/blind")" == *"sensitive=false"* ]] && good "a probe that did not notice" || bad "blind probe"
jq -n '{data: {manifest: {runs: [{steps: [{verdict: "pass"}, {verdict: "fail", reason: null, detail: "FAIL: words"}]}]}}}' >"$TMP/shown"
run_cli_timeout() { case "$*" in *compare*) OUT=$PAIR ;; *) OUT=$PROBE ;; esac; }
run_cli() { OUT="$TMP/shown"; }
PAIR="$TMP/caused"; PROBE="$TMP/sensitive"
blw_both R841 packet-filter-power-cut "FAIL: words" caused
[[ "$SAID" == SKIP* ]] && good "without its setup a check on the workspace is skipped" || bad "$SAID"
BLW_READY=1
blw_both R841 packet-filter-power-cut "FAIL: words" caused
[[ "$SAID" == PASS* ]] && good "compared and sensitive passes" || bad "$SAID"
blw_both R841 packet-filter-power-cut "other words" caused
[[ "$SAID" == FAIL*"expected [other words]"* ]] && good "a failure for another reason does not count" || bad "$SAID"
PROBE="$TMP/blind"
blw_both R841 packet-filter-power-cut "FAIL: words" caused
[[ "$SAID" == FAIL*"sensitive=false"* ]] && good "a check that does not notice fails" || bad "$SAID"
[ "$(grep -c 'then blw_segment_run; fi$' "$ROOT/tools/e2e/runtime_real.sh")" = 1 ] && good "the segment is wired in" || bad "not wired in"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
