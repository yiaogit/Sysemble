#!/usr/bin/env bash
# Self-test of the PRB segment's script (tools/e2e/lib/prb_segment.sh): that
# it is wired in, the check files it makes, and what it says of canned
# answers. No virtual machine, no runtime, no network; it says nothing about
# the product.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-prbself.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

segment="$ROOT/tools/e2e/lib/prb_segment.sh"
runner="$ROOT/tools/e2e/runtime_real.sh"
# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/prb_segment.sh
. "$segment"
# What runtime_real.sh and the MP segment give it.
ID=R82x
SAID=""
OUT=""
RC=0
pass() { SAID="PASS $*"; }
fail() { SAID="FAIL $*"; }
skip() { SAID="SKIP $*"; }
jqr() { jq -r "$1" "$2" 2>/dev/null; }
mp_keep_failure_logs() { :; }
mp_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
mp_sockets() { :; }

# 1. Wired in.
missing=""
bash -n "$segment" || missing=" does-not-parse"
for n in 821 822 823 824 825 826 827 828 829; do
  grep -q "^r$n() {" "$segment" || missing="$missing r$n()"
  [ "$(grep -c "mp_check R$n \"[^\"]*\" r$n\$" "$segment")" = 1 ] || missing="$missing R$n-not-listed-once"
done
grep -q '^r820() {' "$segment" || missing="$missing r820()"
grep -qF '. "$ROOT/tools/e2e/lib/prb_segment.sh"' "$runner" || missing="$missing not-sourced"
grep -q 'then prb_segment_run; fi$' "$runner" || missing="$missing not-run"
grep -qF '",PRB,"' "$runner" || missing="$missing no---only-PRB"
[ -z "$missing" ] && good "R820 to R829 each have their function, are run once and are wired in" || bad "wiring:$missing"

PRB_DIR="$TMP"
PRB_REPO="$TMP/repo"
PRB_ENV=prb-self
SYSEMBLE_HOME="$TMP/home"
mkdir -p "$PRB_REPO/checks" "$PRB_REPO/mp" "$SYSEMBLE_HOME/runners" "$SYSEMBLE_HOME/evidence"
cp -R "$ROOT/checks/baseline" "$PRB_REPO/checks/baseline"

# 2. The shipped outside files with their defect in front.
wrong=""
for name in ssh-keys-only declared-tcp-ports; do
  made="$PRB_REPO/checks/baseline/$name/check.outside-defect.yaml"
  shipped="$ROOT/checks/baseline/$name/check.outside.yaml"
  [ "$(prb_with_defect "$name")" = 4 ] || wrong="$wrong $name"
  [ "$(prb_with_defect "$name" 'say "it"')" = 5 ] || wrong="$wrong $name-and-command"
  [ "$(diff "$shipped" "$made" | grep -c '^<')" = 0 ] || wrong="$wrong $name-changed"
  [ "$(diff "$shipped" "$made" | grep -c '^>')" = 3 ] || wrong="$wrong $name-added"
done
[ -z "$wrong" ] && good "each outside file gets its defect in front and keeps its own steps" || bad "with the defect:$wrong"

# 3. The steps that arrange the ports are one valid line of JSON-in-YAML.
printf '  - assert: {probe: {tcp: 1, expect: open}}\n' | prb_arranged | prb_check arranged
if python3 - "$PRB_REPO/mp/prb-arranged.yaml" "$PRB_ARRANGE" <<'PY'
import json, sys
lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
line = lines[5]
start = line.index("{exec: ") + len("{exec: ")
command, end = json.JSONDecoder().raw_decode(line[start:])
ok = command == sys.argv[2] and line[start + end:] == ", timeout: 60}" and lines[6].startswith("  - assert: {probe:")
sys.exit(0 if ok and len(lines) == 7 else 1)
PY
then good "the arranging command arrives in the check file as it is"; else bad "the arranged check file: $(cat "$PRB_REPO/mp/prb-arranged.yaml")"; fi
bash -n -c "$PRB_ARRANGE" && sh -n -c "$PRB_ARRANGE_SH" && [ "${PRB_ARRANGE_SH#*\'}" = "$PRB_ARRANGE_SH" ] && good "the arranging command parses" || bad "the arranging command"

# 4. Canned answers of verdicts: `verdict` and steps `probe|verdict|reason|record`.
answer() { # file verdict steps-as-json
  jq -n --arg verdict "$2" --argjson steps "$3" \
    '{data: {state: "succeeded", result: {verdict: $verdict, evidence: "e3", runs: [{steps: $steps}]}}}' >"$1"
}
tcp() { # port verdict reason-or-null seen by-or-null
  jq -nc --argjson port "$1" --arg v "$2" --argjson r "$3" --arg seen "$4" --argjson by "$5" \
    '{index: 3, kind: "assert", params: {probe: {tcp: $port}}, verdict: $v, reason: $r, detail: "d", probe: ({from: "checker", seen: $seen} + (if $by then {by: $by} else {} end))}'
}
ssh() { # verdict offered-json
  jq -nc --arg v "$1" --argjson offered "$2" \
    '{index: 3, kind: "assert", params: {probe: {ssh_password: "refused"}}, verdict: $v, reason: null, detail: "d", probe: {from: "checker", seen: "methods", offered: $offered}}'
}
ANSWER=""
run_cli_timeout() { OUT=$ANSWER; }

r821
[[ "$SAID" == SKIP* ]] && good "without the setup a check is skipped" || bad "no setup: $SAID"
r827
[[ "$SAID" == SKIP* ]] && good "without a workspace the refusals are skipped" || bad "no workspace: $SAID"
PRB_READY=1
PRB_UP=1

boot='{"index":1,"kind":"boot","params":{},"verdict":"pass","reason":null}'
five="$(tcp 22 pass null open '"syn_ack"'),$(tcp 443 pass null open '"syn_ack"'),$(tcp 23 pass null closed '"reset"'),$(tcp 24 pass null closed '"icmp_3_3"'),$(tcp 80 pass null no_answer null)"
answer "$TMP/five" pass "[$boot,$five]"
ANSWER="$TMP/five"
r821
[[ "$SAID" == PASS* ]] && good "the three outcomes as they should be pass" || bad "$SAID"
answer "$TMP/mixed" pass "[$boot,$(printf '%s' "$five" | sed 's/no_answer/closed/')]"
ANSWER="$TMP/mixed"
r821
[[ "$SAID" == FAIL*"80 pass/- closed"* ]] && good "silence reported as a refusal is a failure" || bad "$SAID"
answer "$TMP/failed" fail "[$boot,$five]"
ANSWER="$TMP/failed"
r821
[[ "$SAID" == FAIL*"expected pass"* ]] && good "a wrong verdict is a failure" || bad "$SAID"

# R822 asks four times: an answer by the file asked for.
answer "$TMP/closed-is-open" fail "[$boot,$(tcp 23 fail null closed '"reset"')]"
answer "$TMP/open-is-closed" fail "[$boot,$(tcp 443 fail null open '"syn_ack"')]"
answer "$TMP/dropped-is-closed" inconclusive "[$boot,$(tcp 80 inconclusive '"no_access"' no_answer null)]"
cp "$TMP/dropped-is-closed" "$TMP/dropped-is-open"
run_cli_timeout() {
  local name
  for name in closed-is-open open-is-closed dropped-is-closed dropped-is-open; do
    case "$*" in *"prb-$name.yaml"*) OUT="$TMP/$name" ;; esac
  done
}
r822
[[ "$SAID" == PASS* ]] && good "four wrong expectations judged right pass" || bad "$SAID"
answer "$TMP/dropped-is-closed" pass "[$boot,$(tcp 80 pass null no_answer null)]"
r822
[[ "$SAID" == FAIL*dropped-is-closed* ]] && good "silence taken for closed is a failure" || bad "$SAID"
run_cli_timeout() { OUT=$ANSWER; }

mkdir -p "$SYSEMBLE_HOME/evidence/e3/steps/3"
printf '{"host_keys":["ssh-ed25519 SHA256:x"]}' >"$SYSEMBLE_HOME/evidence/e3/steps/3/checker.json"
answer "$TMP/keys" pass "[$boot,$(ssh pass '["publickey"]')]"
ANSWER="$TMP/keys"
r823
[[ "$SAID" == PASS* ]] && good "a service that offers keys only passes" || bad "$SAID"
r824
[[ "$SAID" == FAIL* ]] && good "a defect that is not noticed is a failure" || bad "$SAID"
answer "$TMP/password" fail "[$boot,$(ssh fail '["publickey","password"]')]"
ANSWER="$TMP/password"
r824
[[ "$SAID" == PASS* ]] && good "a defect that is noticed passes" || bad "$SAID"
answer "$TMP/planted" fail "[$boot,$(tcp 47021 fail null open '"syn_ack"')]"
ANSWER="$TMP/planted"
r826
[[ "$SAID" == PASS* ]] && good "the planted port found from outside passes" || bad "$SAID"

for backend in peer emulated; do
  jq -n --arg backend "$backend" '{error: {code: "SYSEMBLE_INVALID_ARGUMENT", next: "make it `backend: peer`", details: {backend: $backend, step: 2}}}' >"$TMP/refused-$backend"
done
run_cli_timeout() {
  case "$*" in *refused-peer*) OUT="$TMP/refused-peer" ;; *) OUT=$EMULATED ;; esac
}
EMULATED="$TMP/refused-emulated"
r827
[[ "$SAID" == PASS* ]] && good "refusals that say what to do pass" || bad "$SAID"
EMULATED="$TMP/five"
r827
[[ "$SAID" == FAIL*"an emulated target"* ]] && good "a probe that is not refused is a failure" || bad "$SAID"
r828
[[ "$SAID" == SKIP* ]] && good "without the evidence of R825 its look is skipped" || bad "$SAID"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
