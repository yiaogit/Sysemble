#!/usr/bin/env bash
# Test of tools/generality/breadth.sh, breadth.py and skeleton.py with a
# stand-in for the command: only the distributions that were looked at are
# taken, one disk at a time is there, and what was missed is said first.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/repo/tools" "$work/bin" "$work/inside"
cp -R "$here/../generality" "$work/repo/tools/"
passed=0 failed=0
expect() { # what, command...
  local what=$1
  shift
  if "$@"; then passed=$((passed + 1)); echo "PASS $what"; else failed=$((failed + 1)); echo "FAIL $what"; fi
}
python3 -I - "$work/index" <<'P'
import json, sys
products = {}
files = {"versions": {"1": {"items": {"r": {"ftype": "root.tar.xz"}}}}}
for arch in ("arm64", "amd64"):
    for name, release in (("debian", "12"), ("debian", "13"), ("fedora", "43"), ("archlinux", "current"),
                          ("nixos", "26.05"), ("unknown", "1"), ("alpine", "3.23")):
        products["%s:%s:%s:default" % (name, release, arch)] = files
    products["debian:13:%s:cloud" % arch] = files
json.dump({"products": products}, open(sys.argv[1], "w"))
P

# debian 12 misses something, fedora cannot be fetched, alpine is not read.
cat >"$work/bin/sysemble" <<'STAND_IN'
#!/usr/bin/env bash
echo "$*" >>"$CALLS"
rules() { # outcome exam noticed missed name
  printf '{"data":{"result":{"report":{"disk":{"files":10,"root":1},"took_ms":{"rules":1500,"exam":500},"limits":[],"rules":[{"id":"no-empty-password","outcome":"%s","count":1,"exam":"%s","planted":4,"noticed":%s,"planted_alone":2,"noticed_alone":2,"note":"It did not notice %s of 6: `/etc/%s`."},{"id":"library-paths-safe","outcome":"not_applicable","count":0,"exam":"noticed"}]}}}}\n' "$@"
}
case "$1 $2" in
  "env status") printf '{"data":{"repo":{"host":"%s"}}}\n' "$REPO" ;;
  "env exec")
    shift 6
    case "$*" in
      *images.json*) "$@" ;;
      *"fetch.sh lot-fedora"*) echo "fetch: the net is gone"; exit 1 ;;
      *fetch.sh*)
        [ -z "$(ls "$INSIDE")" ] || echo "$(ls "$INSIDE") was still there" >>"$CALLS.two"
        touch "$INSIDE/$(basename "$4")" ;;
      cat*raw.json) echo '{"system":"x","version":"1"}' ;;
      *skeleton.py*) echo bones >"$REPO/out/generality/$(basename "${!#}")" ;;
      "sudo rm"*) for one in "$@"; do case "$one" in *.raw) rm -f "$INSIDE/$(basename "$one")" ;; esac; done ;;
    esac ;;
  audit\ *)
    draft="" before=""
    for word in "$@"; do [ "$before" != --draft ] || draft=$word; before=$word; done
    case "$*" in
      *lot-alpine*) echo '{"data":{"result":{"report":null,"detail":"the disk was not read: no system was found"}}}'; exit 2 ;;
    esac
    if [ -n "$draft" ]; then echo "system: x" >"$draft"; rules pass not_examined 0 0 x; exit 0; fi
    case "$*" in
      *lot-debian-12*) rules not_answered missed 3 1 shadow ;;
      *) rules pass noticed 4 0 passwd ;;
    esac
    exit 1 ;;
esac
STAND_IN
chmod +x "$work/bin/sysemble"
export REPO=$work/repo INSIDE=$work/inside CALLS=$work/calls PATH=$work/bin:$PATH LOT_INDEX=$work/index
breadth=$here/../generality/breadth.sh
said=$work/said rc=0
says() { grep -qF -- "$1" "$said"; }
bash "$breadth" w "$work/results" archlinux >"$said" 2>&1 || rc=$?
expect "a name that was held back is refused" [ "$rc" = 2 ]
expect "and nothing was asked of the workspace" [ ! -e "$CALLS" ]
rc=0
bash "$breadth" w "$work/results" >"$said" 2>&1 || rc=$?
expect "the run comes to its end" [ "$rc" = 0 ]
expect "only what was looked at before is in the list" [ "$(cat "$work/results/index.txt")" = "$(printf 'alpine 3.23\ndebian 12\ndebian 13\nfedora 43')" ]
expect "no other was asked for" [ "$(grep -cE 'lot-(archlinux|nixos|unknown)' "$CALLS" || true)" = 0 ]
expect "one disk at a time" [ ! -e "$CALLS.two" ]
expect "and none is left" [ -z "$(ls "$INSIDE")" ]
expect "one that cannot be fetched does not stop the others" says "| lot-debian-13 | 1 of 1 | 0 of 6 | 1 | 10 | 2.0 s |"
expect "and is named" says "| lot-fedora-43 | not fetched |"
expect "one that is not read says why" says "| lot-alpine-3.23 | not read: the disk was not read: no system was found |"
expect "what was missed is counted" says "| lot-debian-12 | 0 of 1 | 1 of 6 |"
expect "and is said first, with its words" [ "$(sed -n '/^What was missed/,/^What was tried/p' "$said" | grep -c '^- \*\*no-empty-password\*\*, on 1: lot-debian-12$')" = 1 ]
expect "the skeleton of that one is kept" [ -s "$work/results/lot-debian-12/skeleton.tar.xz" ]
expect "and of no other" [ "$(find "$work/results" -name 'skeleton.tar.xz' | wc -l)" -eq 1 ]
before=$(grep -c fetch.sh "$CALLS")
bash "$breadth" w "$work/results" >"$said" 2>&1
expect "a second run fetches only what has no result" [ "$(($(grep -c fetch.sh "$CALLS") - before))" = 1 ]

# Whole disks, by the names that fetch.sh has for them.
for name in arch nixos anolis cirros talos; do
  rc=0
  bash "$breadth" --disks w "$work/whole" "$name" >"$said" 2>&1 || rc=$?
  expect "the whole disk of $name is refused" [ "$rc" = 2 ]
done
bash "$breadth" --disks w "$work/whole" amazon kali >"$said" 2>&1
expect "one that was opened is looked at" says "| amazon | 1 of 1 | 0 of 6 | 1 | 10 | 2.0 s |"
expect "and the next one" says "| kali | 1 of 1 | 0 of 6 | 1 | 10 | 2.0 s |"
expect "no other disk was asked for" [ "$(grep -oE 'fetch.sh [a-z]+ ' "$CALLS" | sort -u | tr -d '\n')" = "fetch.sh amazon fetch.sh kali " ]

# The same rule and words on two systems are one line.
mkdir -p "$work/two/lot-a-1" "$work/two/lot-a-2"
printf 'a 1\na 2\n' >"$work/two/index.txt"
sed 's/shadow/group/' "$work/results/lot-debian-12/declared.json" >"$work/two/lot-a-1/declared.json"
cp "$work/results/lot-debian-12/declared.json" "$work/two/lot-a-2/"
python3 -I "$here/../generality/breadth.py" "$work/two" >"$said"
expect "what is the same but for names is one line" says "- **no-empty-password**, on 2: lot-a-1, lot-a-2"

# The skeleton, of what Linux calls a program.
if [ "$(uname)" != Linux ]; then
  echo "SKIP the skeleton: this is no Linux"
  echo "SUMMARY $passed passed, $failed failed"
  [ "$failed" = 0 ]
  exit
fi
root=$work/root back=$work/back
mkdir -p "$root/etc/ssl" "$root/usr/bin" "$back"
# shellcheck disable=SC2016 # a hash, not a variable
printf 'root:$6$abcdefgh$0123456789012345678901234567890123:1::::::\ndaemon:*:1::::::\nold:abcdefghijklm:1::::::\n' >"$root/etc/shadow"
printf -- '-----BEGIN PRIVATE KEY-----\nSECRETSECRET\n-----END PRIVATE KEY-----\n' >"$root/etc/ssl/key"
cp "$(type -P true)" "$root/usr/bin/tool"
printf 'PK\003\004%0200d' 7 >"$root/usr/bin/packed"
printf '#!/bin/sh\necho hello\n' >"$root/usr/bin/script"
chmod 4755 "$root/usr/bin/tool"
ln -s tool "$root/usr/bin/link"
ln "$root/usr/bin/script" "$root/usr/bin/again"
python3 -I "$here/../generality/skeleton.py" "$root" "$work/bones.tar.xz" >"$said"
tar -xJpf "$work/bones.tar.xz" -C "$back"
all() { (cd "$1" && find . -printf '%M %n %P %l\n' | sort); }
expect "names, links and rights are kept" [ "$(all "$back")" = "$(all "$root")" ]
expect "of what is packed only its beginning" [ "$(wc -c <"$back/usr/bin/packed")" -eq 64 ]
expect "a program keeps its length" [ "$(wc -c <"$back/usr/bin/tool")" -eq "$(wc -c <"$root/usr/bin/tool")" ]
loads() { readelf --wide --file-header --segments --dynamic --dyn-syms "$1" 2>&1 | sed 1d; }
expect "and all that says how it is loaded" [ "$(loads "$back/usr/bin/tool")" = "$(loads "$root/usr/bin/tool")" ]
expect "and nothing of what it does" bash -c '! "$1" 2>/dev/null' - "$back/usr/bin/tool"
expect "a script is whole" cmp -s "$root/usr/bin/script" "$back/usr/bin/script"
expect "no hash of a password leaves the disk" [ "$(grep -cE 'abcdefgh|0123456' "$back/etc/shadow" || true)" = 0 ]
expect "an account that is locked stays so" grep -qxF 'daemon:*:1::::::' "$back/etc/shadow"
expect "and no private key" [ "$(grep -c SECRET "$back/etc/ssl/key" || true)" = 0 ]
echo
echo "SUMMARY $passed passed, $failed failed"
[ "$failed" = 0 ]
