#!/usr/bin/env bash
# Self-test of the VS segment's script (tools/e2e/lib/vs_segment.sh): that it
# is wired in, and what it says of canned answers. No virtual machine, no
# runtime, no network; it says nothing about the product.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-vsself.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

SEGMENT="$ROOT/tools/e2e/lib/vs_segment.sh"
RUNNER="$ROOT/tools/e2e/runtime_real.sh"
# shellcheck source=tools/e2e/lib/vs_segment.sh
. "$SEGMENT"
ID=R70x
SAID=""
OUT="$TMP/out"
RC=0
pass() { SAID="PASS $*"; }
fail() { SAID="FAIL $*"; }
skip() { SAID="SKIP $*"; }
jqr() { jq -r "$1" "$2" 2>/dev/null; }
mp_keep_failure_logs() { :; }

# 1. Wired in, and each check has its function and is run once.
wrong=""
bash -n "$SEGMENT" || wrong="$wrong does-not-parse"
for n in 700 701 702 703 704 705 706 707 708 709; do
  grep -q "^r$n() {" "$SEGMENT" || wrong="$wrong no-r$n"
  [ "$n" = 700 ] || [ "$(grep -c "vs_check R$n \"[^\"]*\" r$n\$" "$SEGMENT")" = 1 ] || wrong="$wrong R$n-not-once"
done
grep -qF '. "$ROOT/tools/e2e/lib/vs_segment.sh"' "$RUNNER" || wrong="$wrong not-sourced"
[ "$(grep -c 'then vs_segment_run; fi$' "$RUNNER")" = 1 ] || wrong="$wrong not-run"
[ -z "$wrong" ] && good "R700 to R709 each have their function, are run once and are wired in" || bad "wiring:$wrong"

# 2. When it runs.
wanted() { # only yes|no
  ONLY=$1; ONLY_SET=1; M2_ONLY=0; M3_ONLY=0; M4_ONLY=0
  local got=no
  vs_wanted && got=yes
  [ "$got" = "$2" ] && good "--only $1: $2" || bad "--only $1: $got"
}
wanted VS yes
wanted R05,R703 yes
wanted R70 no
wanted R760 no

# 3. The judge of two looks.
said_of() { # what expected-substring-or-empty got
  if [ -z "$2" ] && [ -z "$3" ]; then good "$1"
  elif [ -n "$2" ] && [[ "$3" == *"$2"* ]]; then good "$1"
  else bad "$1: [$3]"; fi
}
look() { printf 'alive %s %s\nclock %s\nuptime %s\n' "$1" "$2" "$(date +%s)" "$3"; }
said_of "the same program further on" "" "$(vs_judge "$(look 41 5 60)" "$(look 41 9 64)")"
said_of "another program" "not the same one" "$(vs_judge "$(look 41 5 60)" "$(look 42 9 64)")"
said_of "a program that is gone" "not the same one" "$(vs_judge "$(look 41 5 60)" "gone 41
uptime 64")"
said_of "a count that began again" "the count went" "$(vs_judge "$(look 41 5 60)" "$(look 41 1 64)")"
said_of "a machine that booted" "the uptime went" "$(vs_judge "$(look 41 5 60)" "$(look 41 6 3)")"
said_of "no program at the start" "was not there" "$(vs_judge "gone 41" "$(look 41 6 3)")"
[ "$(vs_clock_off "$(look 1 1 1)")" -le 1 ] && good "a clock that is right" || bad "a clock that is right"
[ "$(vs_clock_off "clock 1000")" -gt 1000 ] && good "a clock that is far off" || bad "a clock that is far off"

# 4. The screen.
# The real answer is long, and goes on after the line that counts.
ioreg() { printf '    "IOConsoleUsers" = ({"kCGSSessionOnConsoleKey"=Yes,"CGSSessionScreenIsLocked"=Yes})\n'; seq 200000; }
vs_locked && good "a locked screen" || bad "a locked screen"
VS_READY=1
wrong=""
for n in 702 703 704 705 706 707 708 709; do
  SAID=""; VS_LOCKED=0; "r$n"
  [[ "$SAID" == SKIP*"screen of this Mac is locked"* ]] || wrong="$wrong R$n:[$SAID]"
done
[ -z "$wrong" ] && good "with the screen locked the checks are skipped and say so" || bad "locked:$wrong"
ioreg() { printf '    "IOConsoleUsers" = ({"kCGSSessionOnConsoleKey"=Yes})\n'; }
vs_locked && bad "an unlocked screen" || good "an unlocked screen"
VS_LOCKED=0; SAID=""; vs_fail "nothing came back"
[[ "$SAID" == FAIL*"nothing came back"* ]] && good "a failure with the screen unlocked" || bad "unlocked: $SAID"
ioreg() { printf '    "CGSSessionScreenIsLocked"=Yes\n'; }
VS_LOCKED=0; SAID=""; vs_fail "nothing came back"
[[ "$SAID" == SKIP*"screen of this Mac is locked"*"nothing came back"* ]] && [ "$VS_LOCKED" -eq 1 ] && good "locked in the middle: still to be run, with what was found" || bad "locked in the middle: $SAID"
ioreg() { printf '    "IOConsoleUsers" = ({"kCGSSessionOnConsoleKey"=Yes})\n'; }
VS_LOCKED=0
VS_READY=0
wrong=""
for n in 701 702 703 704 705 706 707 708 709; do
  SAID=""; "r$n"
  [[ "$SAID" == SKIP*"R700"* ]] || wrong="$wrong R$n:[$SAID]"
done
[ -z "$wrong" ] && good "without the setup every check is skipped" || bad "no setup:$wrong"

# 5. What the machines say of themselves.
VS_READY=1; VS_LOCKED=0; VS_DIR="$TMP"; mkdir -p "$TMP/out.d"; rm -f "$TMP/out"; mkdir -p "$TMP/out"
socket_call() { printf '{"result":{"suspend":%s}}' "$SUSPEND"; }
SUSPEND='{"suspended":false,"supported":true}'
r701; [[ "$SAID" == PASS* ]] && good "a machine that can be kept" || bad "$SAID"
SUSPEND='{"suspended":false,"supported":false,"reason":"sound"}'
r701; [[ "$SAID" == FAIL*"sound"* ]] && good "one that cannot, with its reason" || bad "$SAID"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
