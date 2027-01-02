#!/usr/bin/env bash
# Test of tools/generality/changed.py on a small tree, without root's rights.
# shellcheck disable=SC2016 # $ROOT is for the script that is run
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
program=$here/../generality/changed.py
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
passed=0 failed=0
expect() { # what, command...
  local what=$1
  shift
  if "$@"; then passed=$((passed + 1)); echo "PASS $what"; else failed=$((failed + 1)); echo "FAIL $what: $(cat "$work/said")"; fi
}
mkdir -p "$work/root/etc" "$work/root/bin"
echo one >"$work/root/etc/file"
echo program >"$work/root/bin/program"
chmod 755 "$work/root/bin/program"
ln -s file "$work/root/etc/link"
run() { # script
  rc=0
  ROOT=$work/root python3 -I "$program" sh -c "$1" >"$work/said" 2>&1 || rc=$?
}
says() { grep -q -F -- "$1" "$work/said"; }
ended() { [ "$rc" = "$1" ]; }

# What the kernel does to `chmod 4755` with a `chown` behind it.
run 'chmod 4755 "$ROOT/bin/program"; chmod 755 "$ROOT/bin/program"'
expect "what is as it was is no change" ended 3
expect "and that is said" says "changed: nothing"
run 'touch -h "$ROOT/etc/link"; chmod 755 "$ROOT/bin/program"'
expect "another time alone is none either" ended 3
run 'chmod 4755 "$ROOT/bin/program"'
expect "another mode is one" ended 0
expect "with what it was" says "changed: /bin/program: mode 4755, was 0755"
run 'echo two >"$ROOT/etc/file"'
expect "other content of the same size is one" says "changed: /etc/file: other content (4 bytes, was 4)"
run 'echo x >"$ROOT/etc/new"; mkdir "$ROOT/empty"; ln -sf /tmp/x "$ROOT/etc/link"'
expect "a new file is named" says "changed: /etc/new: new, a file of 2 bytes"
expect "and an empty directory" says "changed: /empty: new, a directory"
expect "and where a link leads now" says "changed: /etc/link: link /tmp/x, was file"
run 'rm "$ROOT/etc/new"'
expect "what is gone is named" says "changed: /etc/new: gone, a file"
run 'echo three >"$ROOT/etc/file"; exit 7'
expect "a script that failed ends as it did" ended 7
rc=0
env -u ROOT python3 -I "$program" true >"$work/said" 2>&1 || rc=$?
expect "without a root nothing is run" ended 1
echo "SUMMARY $passed passed, $failed failed"
[ "$failed" = 0 ]
