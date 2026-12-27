#!/usr/bin/env bash
# Test of tools/generality/same-answers.sh: does it notice a rule that depends
# on the distribution, and a report that is not the same twice? With programs
# made up here in the place of the rules. Needs root (it mounts an overlay).
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
if [ "$(id -u)" -ne 0 ]; then echo "SKIP needs root"; exit 0; fi
TMP=$(mktemp -d /tmp/sysemble-same.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

mkdir -p "$TMP/root/etc" "$TMP/root/usr/lib" "$TMP/root/var/lib/dpkg"
printf 'ID=debian\n' >"$TMP/root/usr/lib/os-release"
ln -s ../usr/lib/os-release "$TMP/root/etc/os-release"
echo box >"$TMP/root/etc/hostname"
echo 'Welcome to Debian' >"$TMP/root/etc/motd"
chmod 640 "$TMP/root/etc/motd"
echo 'Package: a' >"$TMP/root/var/lib/dpkg/status"
rule() { printf '{"id":"%s","outcome":"%s","count":%s,"findings":[%s]}' "$1" "$2" "$3" "$4"; }
# A program that prints a report and writes a list of all findings; what it is
# given is a line of shell that sets `extra`, a rule that depends on something
# it should not, or `list`.
program() { # name, line
  {
    printf '#!/bin/sh\nroot=$1\nextra=pass\nlist=\n%s\n' "$2"
    printf 'while [ $# -gt 0 ]; do [ "$1" != --findings ] || echo "$list" >"$2"; shift; done\n'
    printf 'printf '"'"'{"rules":[%s,{"id":"b","outcome":"%%s","count":0,"findings":[]},%s],"took_ms":{"rules":%%s}}\\n'"'"' "$extra" "$(date +%%N)"\n' \
      "$(rule a fail 2 '{"what":"/etc/x","why":"w"},{"what":"/var/lib/dpkg/status","why":"w"}')" "$(rule every-file-has-an-origin pass 0 '')"
  } >"$TMP/$1"
  chmod +x "$TMP/$1"
}
ask() { bash "$ROOT/tools/generality/same-answers.sh" "$TMP/root" "$TMP/$1" 2>&1; }

program fair ':'
said=$(ask fair); rc=$?
[ "$rc" = 0 ] && [ "$(printf '%s\n' "$said" | grep -c '^PASS')" = 2 ] && good "rules that depend on neither pass both" || bad "fair rc=$rc: $said"
program named 'grep -q debian "$root/etc/os-release" || extra=fail'
said=$(ask named); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL renamed' && printf '%s' "$said" | grep -q '^PASS again' && good "a rule that knows its distribution is noticed" || bad "named rc=$rc: $said"
program hosted '[ "$(cat "$root/etc/hostname")" = box ] || extra=fail'
said=$(ask hosted); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL renamed' && good "one that knows the host's name is noticed" || bad "hosted rc=$rc: $said"
program packaged '[ -e "$root/var/lib/dpkg/status" ] || extra=fail'
said=$(ask packaged); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL renamed' && good "one that needs the package database is noticed" || bad "packaged rc=$rc: $said"
program examined 'case "$*" in *--exam*) extra=not_answered;; esac'
said=$(ask examined); rc=$?
[ "$rc" = 0 ] && good "what only the exam says is no answer of a rule" || bad "examined rc=$rc: $said"
program rights '[ "$(stat -c %a "$root/etc/motd")" = 640 ] || extra=fail'
said=$(ask rights); rc=$?
[ "$rc" = 0 ] && good "the greeting is there with its rights, for whoever asks for them" || bad "rights rc=$rc: $said"
program greeted 'grep -q Debian "$root/etc/motd" || extra=fail'
said=$(ask greeted); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL renamed' && good "one that reads the greeting is noticed" || bad "greeted rc=$rc: $said"
program unsteady 'extra=$(date +%N)'
said=$(ask unsteady); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL again' && good "a report that is another each time is noticed" || bad "unsteady rc=$rc: $said"
# The looks run side by side: which of them is the sixth is another matter each time.
program seldom 'exec 9>>"'"$TMP"'/looks"; flock 9; echo x >&9; [ "$(wc -l <"'"$TMP"'/looks")" != 6 ] || extra=fail; exec 9>&-'
said=$(ask seldom); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL again: look [0-9]' && good "one that is another only once in a while is noticed" || bad "seldom rc=$rc: $said"
program longer 'list=$(date +%N)'
said=$(ask longer); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL again' && good "findings that are only in the list count as well" || bad "longer rc=$rc: $said"
program many '[ "$(nproc)" -eq '"$(nproc)"' ] || extra=fail'
said=$(ask many); rc=$?
if [ "$(nproc)" -eq 1 ]; then
  good "SKIP one that goes by the number of processors: there is only one here"
else
  [ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL again: look 2' && good "one that goes by the number of processors is noticed" || bad "many rc=$rc: $said"
fi
program without 'set --'
said=$(ask without); rc=$?
[ "$rc" = 1 ] && printf '%s' "$said" | grep -q '^FAIL again: .*no list' && good "a look without a list of findings is no answer" || bad "without rc=$rc: $said"
[ -L "$TMP/root/etc/os-release" ] && [ "$(cat "$TMP/root/usr/lib/os-release")" = "ID=debian" ] && [ -e "$TMP/root/var/lib/dpkg/status" ] && good "the system itself is not changed" || bad "the system was changed"
[ -z "$(mount | grep same-answers)" ] && good "nothing stays mounted" || bad "left: $(mount | grep same-answers)"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
