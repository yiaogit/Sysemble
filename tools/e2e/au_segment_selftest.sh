#!/usr/bin/env bash
# Self-test of the AU segment's script (tools/e2e/lib/au_segment.sh): that it
# is wired in, that the example builds the two disks it needs, and what it
# says of canned answers. No virtual machine, no runtime, no network; it says
# nothing about the product.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-auself.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

segment="$ROOT/tools/e2e/lib/au_segment.sh"
runner="$ROOT/tools/e2e/runtime_real.sh"
# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/au_segment.sh
. "$segment"
# What runtime_real.sh and the MP segment give it.
ID=R87x
SAID=""
OUT=""
RC=0
pass() { SAID="PASS $*"; }
fail() { SAID="FAIL $*"; }
skip() { SAID="SKIP $*"; }
jqr() { jq -r "$1" "$2" 2>/dev/null; }
mp_keep_failure_logs() { mkdir -p "$TMP/evidence/failure-$1"; }

# 1. Wired in.
missing=""
bash -n "$segment" || missing=" does-not-parse"
for n in 871 872 873 874 875 876 877 878 879; do
  grep -q "^r$n() {" "$segment" || missing="$missing r$n()"
  [ "$(grep -c "mp_check R$n \"[^\"]*\" r$n\$" "$segment")" = 1 ] || missing="$missing R$n-not-listed-once"
done
grep -q '^r870() {' "$segment" || missing="$missing r870()"
grep -qF '. "$ROOT/tools/e2e/lib/au_segment.sh"' "$runner" || missing="$missing not-sourced"
grep -q 'then au_segment_run; fi$' "$runner" || missing="$missing not-run"
grep -qF '",AU,"' "$runner" || missing="$missing no---only-AU"
[ -z "$missing" ] && good "R870 to R879 each have their function, are run once and are wired in" || bad "wiring:$missing"

# 2. The example's mistakes are the ones the segment looks for: each finding
# it expects is about something the careless build puts there.
wrong=""
build="$ROOT/checks/examples/new-system/build.sh"
sh -n "$build" || wrong=" does-not-parse"
for thing in /usr/lib/fonts/.cache /etc/inittab /usr/bin/sfdisk /etc/keys/device.pem /etc/shadow; do
  grep -qF "\$root$thing" "$build" || wrong="$wrong $thing"
done
grep -q "^  echo 'svc:x:0:0:" "$build" || wrong="$wrong svc"
[ -z "$wrong" ] && good "the example makes every mistake the segment looks for" || bad "the example:$wrong"

AU_DIR="$TMP"
AU_REPO="$TMP/repo"
AU_ENV=au-self
SYSEMBLE_HOME="$TMP/home"
mkdir -p "$AU_REPO/out" "$SYSEMBLE_HOME/runners"
AU_RULES="one-root-account no-empty-password"

# 3. Canned answers of `audit`.
rule() { # id outcome exam what...
  local id=$1 outcome=$2 exam=$3
  shift 3
  printf '%s\n' "$@" | jq -Rn --arg id "$id" --arg outcome "$outcome" --arg exam "$exam" \
    '[inputs | select(. != "")] as $w | {id: $id, outcome: $outcome, count: ($w | length), findings: [$w[] | {what: ., why: "w"}], accepted: 0, exam: $exam}'
}
answer() { # file verdict rules...
  local file=$1 verdict=$2
  shift 2
  printf '%s\n' "$@" | jq -s --arg verdict "$verdict" \
    '{data: {state: "succeeded", result: {verdict: $verdict, reason: null, detail: "d", counts: {}, report: {disk: {table: "gpt", root: 1, root_filesystem: "ext4"}, system: {declared: "Fieldbox 0.3"}, rules: .}}}}' >"$file"
}
ANSWER=""
run_cli_timeout() { OUT=$ANSWER; }

r871
[[ "$SAID" == SKIP* ]] && good "without the setup a check is skipped" || bad "no setup: $SAID"
AU_READY=1

answer "$TMP/two" pass "$(rule one-root-account pass noticed)" "$(rule no-empty-password pass missed)"
ANSWER="$TMP/two"
r871
[[ "$SAID" == FAIL*"did not notice their planted defect: no-empty-password"* ]] && good "a rule that missed its defect is a failure" || bad "$SAID"
[[ "$SAID" == *"only 1 rules noticed"* ]] && good "too few rules that noticed theirs are a failure" || bad "$SAID"
answer "$TMP/short" pass "$(rule one-root-account pass noticed)"
ANSWER="$TMP/short"
r871
[[ "$SAID" == FAIL*"not those of the catalogue"* ]] && good "a report that lacks a rule is a failure" || bad "$SAID"

# The careless system: all of it found, then all but one.
AU_RULES="one-root-account accounts-as-declared no-empty-password account-files-protected privileged-programs-accounted-for no-file-anyone-can-change programs-can-start no-secrets-on-disk no-remote-shell-at-boot"
found=(
  "$(rule one-root-account fail noticed svc)"
  "$(rule accounts-as-declared fail noticed svc)"
  "$(rule no-empty-password fail noticed root)"
  "$(rule account-files-protected fail noticed /etc/shadow)"
  "$(rule privileged-programs-accounted-for fail noticed /usr/lib/fonts/.cache)"
  "$(rule no-file-anyone-can-change fail noticed /etc/inittab)"
  "$(rule programs-can-start fail noticed /usr/bin/sfdisk)"
  "$(rule no-secrets-on-disk fail noticed /etc/keys/device.pem)"
  "$(rule no-remote-shell-at-boot fail noticed /bin/telnetd)"
)
answer "$TMP/all" fail "${found[@]}"
ANSWER="$TMP/all"
r872
[[ "$SAID" == PASS* ]] && good "eight mistakes found pass" || bad "$SAID"
answer "$TMP/most" fail "${found[@]:0:7}" "$(rule no-secrets-on-disk pass noticed)" "${found[8]}"
ANSWER="$TMP/most"
r872
[[ "$SAID" == FAIL*"no-secrets-on-disk says nothing of /etc/keys/device.pem"* ]] && good "one that is not found is a failure" || bad "$SAID"
answer "$TMP/passed" pass "${found[@]}"
ANSWER="$TMP/passed"
r872
[[ "$SAID" == FAIL*"expected fail"* ]] && good "a careless system that passes is a failure" || bad "$SAID"

# Disks that cannot be read.
jq -n '{data: {result: {verdict: "inconclusive", reason: "not_read"}}}' >"$TMP/unread"
jq -n '{error: {code: "SYSEMBLE_INVALID_ARGUMENT", next: "qemu-img convert -O raw a b"}}' >"$TMP/refused"
run_cli_timeout() { case "$*" in *qcow2*) OUT="$TMP/refused" ;; *) OUT=$ANSWER ;; esac; }
ANSWER="$TMP/unread"
r876
[[ "$SAID" == PASS* ]] && good "no conclusion and a refusal that helps pass" || bad "$SAID"
ANSWER="$TMP/passed"
r876
[[ "$SAID" == FAIL*"expected inconclusive"* ]] && good "a conclusion about noise is a failure" || bad "$SAID"
mkdir "$SYSEMBLE_HOME/runners/r1"
ANSWER="$TMP/unread"
r876
[[ "$SAID" == FAIL*"left in runners: r1"* ]] && good "a directory that is left is a failure" || bad "$SAID"
rmdir "$SYSEMBLE_HOME/runners/r1"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
