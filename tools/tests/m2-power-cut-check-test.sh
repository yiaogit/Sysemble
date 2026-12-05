#!/usr/bin/env bash
# Tests of tools/e2e/m2_power_cut_check.py, on evidence directories made up
# here. Nothing outside a temporary directory is written; no machine is
# started. Exits non-zero if any test fails.
#
# Requires bash 3.2+ and python3.

set -u

case "$0" in
  */*) TEST_DIR=${0%/*} ;;
  *) TEST_DIR=. ;;
esac
TEST_DIR=$(cd "$TEST_DIR" && pwd -P)
CHECK="$TEST_DIR/../e2e/m2_power_cut_check.py"

TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-power-cut-test.XXXXXX") || exit 1
trap 'rm -rf "$TMP_ROOT"' EXIT

passed=0
failed=0

# evidence <dir> <run-or-empty> <serial bytes (printf format)> <stdout bytes>
evidence() {
  dir=$1 run=$2
  if [ -n "$run" ]; then
    mkdir -p "$dir/serial/$run" "$dir/steps/$run/9"
    printf "$3" > "$dir/serial/$run/boot-1.raw"
    printf "$4" > "$dir/steps/$run/9/stdout"
  else
    mkdir -p "$dir/serial" "$dir/steps/9"
    printf "$3" > "$dir/serial/boot-1.raw"
    printf "$4" > "$dir/steps/9/stdout"
  fi
}

# expect <name> <exit code> <text the output must contain> -- <arguments>
expect() {
  name=$1 want_code=$2 want_text=$3
  shift 4
  output=$(python3 "$CHECK" "$@" 2>&1)
  code=$?
  if [ "$code" -eq "$want_code" ] && printf '%s' "$output" | grep -F -q -- "$want_text"; then
    passed=$((passed + 1))
  else
    failed=$((failed + 1))
    printf 'FAIL %s: exit %s (wanted %s), output:\n%s\n' "$name" "$code" "$want_code" "$output" >&2
  fi
}

BOOT='Linux version 6.1\r\nSEQ-START\r\nSEQ-SYNCED 10\r\nSEQ-SYNCED 20\r\n'

# n equals r: holds.
evidence "$TMP_ROOT/e1" "" "${BOOT}SEQ-SYNCED 30\r\n" '27\n28\n29\n30\n'
expect "n equals r" 0 "e1: r=30 n=30 holds" -- "$TMP_ROOT/e1"

# n is r + 10, the most that can have been written: holds.
evidence "$TMP_ROOT/e2" "" "${BOOT}SEQ-SYNCED 30\r\n" '38\n39\n40\n'
expect "n is r plus ten" 0 "e2: r=30 n=40 holds" -- "$TMP_ROOT/e2"

# One short of what was reported synced: lost.
evidence "$TMP_ROOT/e3" "" "${BOOT}SEQ-SYNCED 30\r\n" '27\n28\n29\n'
expect "synced data lost" 1 "e3: r=30 n=29 DOES NOT HOLD: synced data was lost" -- "$TMP_ROOT/e3"

# More than can have been written.
evidence "$TMP_ROOT/e4" "" "${BOOT}SEQ-SYNCED 30\r\n" '39\n40\n41\n'
expect "more than written" 1 "e4: r=30 n=41 DOES NOT HOLD: more is there" -- "$TMP_ROOT/e4"

# A report cut in the middle of its line is not a report; a line of the
# file the cut left unfinished is not a line.
evidence "$TMP_ROOT/e5" "" "${BOOT}SEQ-SYNCED 3" '18\n19\n20\n21\n2'
expect "unfinished lines" 0 "e5: r=20 n=21 holds" -- "$TMP_ROOT/e5"

# The first line of the tail lost its beginning (tail -c): passed over, even
# though what is left of it looks like a number.
evidence "$TMP_ROOT/e6" "" "${BOOT}" '999\n19\n20\n'
expect "first line passed over" 0 "e6: r=20 n=20 holds" -- "$TMP_ROOT/e6"

# Nothing in the file: counts as 0, which is a loss once something was synced.
evidence "$TMP_ROOT/e7" "" "${BOOT}" ''
expect "empty file" 1 "e7: r=20 n=0 DOES NOT HOLD: synced data was lost" -- "$TMP_ROOT/e7"

# The writer never reported: cannot be judged.
evidence "$TMP_ROOT/e8" "" 'Linux version 6.1\r\nSEQ-START\r\n' '1\n2\n3\n'
expect "no report" 1 "e8: r=- n=3 DOES NOT HOLD: the writer reported nothing" -- "$TMP_ROOT/e8"

# Reports mixed with what the kernel prints, and a second boot's log that
# must not be looked at.
evidence "$TMP_ROOT/e9" "" "${BOOT}[   12.3] random: crng init done\r\nSEQ-SYNCED 30\r\n[   13.0] audit: x\r\n" '31\n32\n33\n'
printf 'SEQ-SYNCED 990\r\n' > "$TMP_ROOT/e9/serial/boot-2.raw"
expect "kernel lines between" 0 "e9: r=30 n=33 holds" -- "$TMP_ROOT/e9"

# A repeated verdict: every execution is judged, in order, and one that does
# not hold fails the lot.
evidence "$TMP_ROOT/e10" "run-1" "${BOOT}" '19\n20\n21\n'
evidence "$TMP_ROOT/e10" "run-2" "${BOOT}SEQ-SYNCED 30\r\n" '10\n11\n12\n'
evidence "$TMP_ROOT/e10" "run-10" "${BOOT}" '24\n25\n26\n'
expect "repeated, first" 1 "e10 run-1: r=20 n=21 holds" -- "$TMP_ROOT/e10"
expect "repeated, second" 1 "e10 run-2: r=30 n=12 DOES NOT HOLD" -- "$TMP_ROOT/e10"
expect "repeated, tenth after second" 1 "2 of 3 hold" -- "$TMP_ROOT/e10"

# Several directories, all holding.
expect "several" 0 "3 of 3 hold" -- "$TMP_ROOT/e1" "$TMP_ROOT/e2" "$TMP_ROOT/e5"

# Evidence of something else: no serial log, or the step is another one.
mkdir -p "$TMP_ROOT/e11/steps/3"
expect "no serial log" 1 "e11: r=- n=- DOES NOT HOLD: no serial log of the first boot" -- "$TMP_ROOT/e11"
expect "another step" 1 "the file was not read after the restart" -- --step 7 "$TMP_ROOT/e1"
expect "not a directory" 1 "not a directory" -- "$TMP_ROOT/nothing-here"

# The machine-readable form.
expect "json" 0 '"held": 1, "of": 1' -- --json "$TMP_ROOT/e1"
expect "json carries r and n" 0 '"r": 30, "n": 30, "holds": true' -- --json "$TMP_ROOT/e1"

# Usage.
expect "no directory" 2 "usage:" --
expect "bad step" 2 "--step takes a step number" -- --step x "$TMP_ROOT/e1"

printf 'm2-power-cut-check-test: %s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
