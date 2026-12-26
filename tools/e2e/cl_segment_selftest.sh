#!/usr/bin/env bash
# Self-test of the CL segment's script (tools/e2e/lib/cl_segment.sh): it
# parses, it is wired in, every check is run once, its judges tell right
# answers from wrong ones, and the files it writes are what the runtime
# reads. No virtual machine; it says nothing about the product.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-clself.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
pass(){ PASS=$((PASS+1)); printf 'PASS %s\n' "$*"; }
fail(){ FAIL=$((FAIL+1)); printf 'FAIL %s\n' "$*"; }
seg="$ROOT/tools/e2e/lib/cl_segment.sh"
main="$ROOT/tools/e2e/runtime_real.sh"

if /bin/bash -n "$seg" && /bin/bash -n "$main"; then pass "the segment parses"; else fail "the segment does not parse"; fi
missing=""
grep -q '^r760() {' "$seg" || missing=" r760"
for n in $(seq 761 772); do
  grep -q "^r$n() {" "$seg" || missing="$missing r$n()"
  [ "$(grep -c "cl_check_one R$n \"[^\"]*\" r$n\$" "$seg")" = 1 ] || missing="$missing R$n-not-listed-once"
done
if [ -z "$missing" ]; then pass "R760 to R772 each have their function and are run once"; else fail "missing:$missing"; fi
if grep -qF '. "$ROOT/tools/e2e/lib/cl_segment.sh"' "$main" && [ "$(grep -c 'then cl_segment_run; fi$' "$main")" = 1 ]; then
  pass "the segment is wired into runtime_real.sh"; else fail "the segment is not wired in"; fi

# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/cl_segment.sh
. "$seg"
judge() { # what expected-part said ('' for nothing to complain about)
  if { [ -z "$2" ] && [ -z "$3" ]; } || { [ -n "$2" ] && case "$3" in *"$2"*) true ;; *) false ;; esac; }; then
    pass "judge: $1"
  else
    fail "judge: $1: said [$3], expected [$2]"
  fi
}
printf '{"data":{"result":{"base":{"result":"fail","evidence":"e1"},"head":{"result":"pass","evidence":"e2"},"effect":"caused"}}}\n' >"$TMP/pair"
printf '{"error":{"code":"SYSEMBLE_BUSY"}}\n' >"$TMP/error"
printf 'not json\n' >"$TMP/none"
judge "a pair as expected" "" "$(cl_judge_pair "$TMP/pair" fail pass caused)"
judge "another effect" "effect=caused, expected regressed" "$(cl_judge_pair "$TMP/pair" fail pass regressed)"
judge "another side" "before=fail, expected pass" "$(cl_judge_pair "$TMP/pair" pass pass caused)"
judge "an error where a pair belongs" "before=null" "$(cl_judge_pair "$TMP/error" fail pass caused)"
judge "no JSON where a pair belongs" "not a comparison" "$(cl_judge_pair "$TMP/none" fail pass caused)"
for value in true false null; do
  printf '{"data":{"result":{"sensitive":%s,"control":{"result":"pass"},"result":"fail","why":"w"}}}\n' "$value" >"$TMP/probe-$value"
  judge "a probe that says $value" "" "$(cl_judge_probe "$TMP/probe-$value" "$value")"
done
judge "a probe that says the opposite" "sensitive=false, expected true" "$(cl_judge_probe "$TMP/probe-false" true)"
judge "an error where a probe belongs" "sensitive=null, expected null" "$(cl_judge_probe "$TMP/error" null)"
judge "both sides judged now" "" "$(cl_judge_before "$TMP/pair" now e0)"
judge "judged once more, against what is expected" "judged once more" "$(cl_judge_before "$TMP/pair" again e1)"
printf '{"data":{"result":{"base":{"result":"fail","evidence":"e1","judged_at":"T"},"head":{"result":"pass","evidence":"e2"},"effect":"caused"}}}\n' >"$TMP/used"
judge "the earlier verdict used again" "" "$(cl_judge_before "$TMP/used" again e1)"
judge "another earlier verdict" "evidence e1, expected e7" "$(cl_judge_before "$TMP/used" again e7)"
judge "an earlier one where a new one belongs" "an earlier verdict was used" "$(cl_judge_before "$TMP/used" now e1)"
judge "an error where a pair belongs, again" "judged once more" "$(cl_judge_before "$TMP/error" again e1)"
printf '{"data":{"claims":[{"id":"k1","effect":"caused"}]}}\n' >"$TMP/claims"
judge "a claim as expected" "" "$(cl_judge_claim "$TMP/claims" k1 caused)"
judge "a claim with another effect" "k1: caused, expected refuted" "$(cl_judge_claim "$TMP/claims" k1 refuted)"
judge "a claim that is not there" "listed 0 times" "$(cl_judge_claim "$TMP/claims" k2 caused)"

CL_REPO="$TMP/repo"; mkdir -p "$CL_REPO"
cl_material
# A JSON-quoted command keeps each step on one line.
if [ "$(grep -c '^  - ' "$CL_REPO/firewall.yaml")" = 5 ] && grep -q "tcp dport 8099 drop" "$CL_REPO/firewall.yaml"; then
  pass "the firewall check has its five steps"; else fail "the firewall check: $(cat "$CL_REPO/firewall.yaml")"; fi
if sh -n "$CL_REPO/firewall.defect.sh" && grep -q '^# defect: firewall-not-loaded$' "$CL_REPO/firewall.defect.sh"; then
  pass "the defect script parses and names itself"; else fail "the defect script"; fi
if sh -n -c "$CL_WORK"; then pass "the agent's work parses"; else fail "the agent's work does not parse"; fi
printf 'SUMMARY %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
