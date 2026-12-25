#!/usr/bin/env bash
# Self-test of the MV segment's script (tools/e2e/lib/mv_segment.sh): the
# real runtime_real.sh with a stand-in runtime, command line, guest and
# person (fixtures/mv/fake_runtime.py). No virtual machine, no window, no
# network; it says that the script asks, waits, judges and counts as it
# should, and nothing about the product.
#
# It works in a copy of tools/ in a temporary directory, so nothing of the
# repository's target/ (the image cache) is touched.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-mvself.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
pass(){ PASS=$((PASS+1)); printf 'PASS %s\n' "$*"; }
fail(){ FAIL=$((FAIL+1)); printf 'FAIL %s\n' "$*"; }

mkdir -p "$TMP/tree/apps" "$TMP/bin" "$TMP/image"
cp -R "$ROOT/tools" "$TMP/tree/tools"
FAKE="$TMP/tree/tools/e2e/fixtures/mv/fake_runtime.py"
printf '{"ref":"sysemble-vm:0.0.0","disk":{"sha256":"0"}}\n' >"$TMP/image/sysemble-vm.json"
program() { # name; the script on standard input
  cat >"$TMP/bin/$1"
  chmod +x "$TMP/bin/$1"
}
program uname <<'SH'
#!/bin/sh
case "$1" in -m) echo arm64 ;; *) echo Darwin ;; esac
SH
program sysctl <<'SH'
#!/bin/sh
echo 17179869184
SH
# The host's own helpers do not count; the fake runtime lists its machines.
program pgrep <<'SH'
#!/bin/sh
[ "$1" = -fl ] && grep -E -- "$2" "$SYSEMBLE_HOME/run/helpers" 2>/dev/null
SH
program pbcopy <<'SH'
#!/bin/sh
cat >"$MV_FAKE_CLIPBOARD"
SH
program ssh <<SH
#!/bin/sh
exec python3 "$FAKE" ssh "\$@"
SH
program fake-cli <<SH
#!/bin/sh
exec python3 "$FAKE" cli "\$@"
SH
program fake-host <<SH
#!/bin/sh
exec python3 "$FAKE" host "\$@"
SH
program fake-helper <<'SH'
#!/bin/sh
exit 1
SH

run() { # name args...; the output in $TMP/<name>.log, the exit code in RUN_RC
  local name=$1
  shift
  PATH="$TMP/bin:$PATH" E2E_CLI="$TMP/bin/fake-cli" E2E_TESTHOST="$TMP/bin/fake-host" E2E_HELPER="$TMP/bin/fake-helper" \
    MV_FAKE_CLIPBOARD="$TMP/clipboard" SYSEMBLE_E2E_PERSON_WAIT="${PERSON_WAIT:-10}" \
    bash "$TMP/tree/tools/e2e/runtime_real.sh" --tmp "$TMP/$name" --image-dir "$TMP/image" "$@" 2>"$TMP/$name.err" \
    | python3 "$FAKE" person "$TMP/$name" >"$TMP/$name.log"
  RUN_RC=$?
}
line() { grep -E "^$2 $3 " "$TMP/$1.log" >/dev/null; } # run result check
summary_is_count() { # run
  local p f s
  p=$(grep -c '^PASS ' "$TMP/$1.log"); f=$(grep -c '^FAIL ' "$TMP/$1.log"); s=$(grep -c '^SKIP ' "$TMP/$1.log")
  grep -qx "SUMMARY $p passed, $f failed, $s skipped" "$TMP/$1.log"
}
show() { grep -E '^(FAIL|SKIP) R6' "$TMP/$1.log" | head -5; tail -n 3 "$TMP/$1.err"; }

# 1. An ordinary run: acceptance 18 judged, acceptance 19 skipped and counted.
run plain --only MV
wrong=""
for n in $(seq 600 609); do line plain PASS "R$n" || wrong="$wrong R$n"; done
[ -z "$wrong" ] && pass "without the switch R600 to R609 run and pass" || fail "without the switch, not passed:$wrong: $(show plain)"
wrong=""
for n in $(seq 610 621); do
  grep -Eq "^SKIP R$n .*only with --on-screen$" "$TMP/plain.log" || wrong="$wrong R$n"
  [ "$(grep -cE "^(PASS|FAIL|SKIP) R$n " "$TMP/plain.log")" = 1 ] || wrong="$wrong R$n-not-once"
done
[ -z "$wrong" ] && pass "without the switch R610 to R621 are skipped, once each, with the reason" || fail "skips:$wrong"
grep -Eq '^     (DO|ASK)' "$TMP/plain.log" && fail "a person was asked without the switch" || pass "without the switch nobody is asked for anything"
summary_is_count plain && pass "the summary counts these skips" || fail "summary: $(grep SUMMARY "$TMP/plain.log")"
grep -q '^MV segment took [0-9]* s$' "$TMP/plain.log" && pass "the segment says how long it took" || fail "no time line"

# 2. With the switch and a person who does as told.
run screen --only MV --on-screen
wrong=""
for n in $(seq 600 621); do line screen PASS "R$n" || wrong="$wrong R$n"; done
[ -z "$wrong" ] && pass "with --on-screen every check passes" || fail "with --on-screen, not passed:$wrong: $(show screen)"
summary_is_count screen && pass "the summary of that run is its count" || fail "summary: $(grep SUMMARY "$TMP/screen.log")"

# 3. One step alone.
run one --only R613 --on-screen
{ line one PASS R613 && ! grep -Eq '^(PASS|FAIL|SKIP) R6(0[1-9]|1[0-24-9]|2)' "$TMP/one.log"; } \
  && pass "--on-screen --only R613 runs the setup and that check" || fail "one step: $(show one)"

# 4. No graphical session: skipped, not failed.
MV_FAKE_NO_SCREEN=1 run dark --only R610,R613 --on-screen
{ grep -q '^SKIP R610 .*no graphical session' "$TMP/dark.log" && grep -q '^SKIP R613 .*no graphical session' "$TMP/dark.log"; } \
  && pass "a host without a graphical session skips the step" || fail "no session: $(show dark)"

# 5. What each check is for: a runtime that gets it wrong fails it.
fault() { # fault checks...
  local name=$1 list n wrong=""
  shift
  list=$(printf '%s,' "$@")
  MV_FAKE_FAULT=$name PERSON_WAIT=4 run "$name" --only "${list%,}" --on-screen
  for n in "$@"; do line "$name" FAIL "$n" || wrong="$wrong $n"; done
  [ -z "$wrong" ] && pass "$name: $* fail" || fail "$name was not noticed by$wrong"
}
fault shown R607 R609
fault socket R603
fault resized R612
fault lost-character R614 R616
fault letter R615
fault window-stays R620 R621

# 6. Nobody there although the switch was given: the step fails in time.
sed 's/act == "close":/act == "never":/' "$FAKE" >"$FAKE.new" && mv "$FAKE.new" "$FAKE"
PERSON_WAIT=2 run absent --only R613 --on-screen
grep -q '^FAIL R613 .*within 2 s the window was not closed' "$TMP/absent.log" \
  && pass "a step that nobody does fails after its time" || fail "absent person: $(show absent)"

printf '\nSUMMARY %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
