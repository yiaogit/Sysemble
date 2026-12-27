#!/usr/bin/env bash
# Test of tools/generality/everywhere.py with a stand-in for the program that
# looks: it passes by one directory, and speaks of another only as a whole.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
passed=0 failed=0
expect() { # what, command...
  local what=$1
  shift
  if "$@"; then passed=$((passed + 1)); echo "PASS $what"; else failed=$((failed + 1)); echo "FAIL $what"; fi
}
says() { grep -qF -- "$1" "$work/out"; }

mkdir -p "$work"/root/{etc,opt/a/b,proc/1,usr/blind,usr/lib}
ln -s usr/lib "$work/root/lib"
echo 'root:x:0:0::/root:/bin/sh' >"$work/root/etc/passwd"
before=$(cd "$work/root" && find . | sort)

cat >"$work/look" <<'S'
#!/usr/bin/env python3
import json, os, sys
root, findings = sys.argv[1], sys.argv[3]
found = []
for above, directories, files in os.walk(root):
    at = above[len(root):]
    if at in ("/usr/blind", "/proc") or at.startswith(("/opt", "/proc/")):
        continue
    for name in files + directories:
        mode = os.lstat(f"{above}/{name}").st_mode & 0o777
        if name.startswith("zq-") and mode in (0o666, 0o777):
            rule = "no-file-anyone-can-change" if mode == 0o666 else "shared-directories-safe"
            found.append({"rule": rule, "what": f"{at}/{name}", "why": "x"})
rules = sorted({one["rule"] for one in found})
found += [{"rule": rule, "what": "/opt/", "why": "x"} for rule in rules]
found.append({"rule": "another-rule", "what": "/usr/blind/zq-everywhere", "why": "x"})
found.append({"rule": "shared-directories-safe", "not_listed": 3})
open(findings, "w").write("".join(json.dumps(one) + "\n" for one in found))
ids = ["no-file-anyone-can-change", "shared-directories-safe", "programs-can-start"]
print(json.dumps({"rules": [{"id": one, "outcome": "fail" if one in rules else "pass"} for one in ids]}))
S
chmod 755 "$work/look"

run() { python3 -I "$here/../generality/everywhere.py" "$work/look" "$work/root" "$work/results" "$@" >"$work/out" 2>&1; }
expect "it runs" run open shared interpreter-gone
# `/`, `/etc`, `/opt` with two below it, `/usr` with two; `/lib` is a link, and
# what is in `/proc` is not on the disk.
expect "a directory that is passed by is named" says "open: no-file-anyone-can-change fail: 8 planted, 0 refused, 1 not named: /usr/blind 1"
expect "so it is for a directory, and what was not listed is said" says "shared: shared-directories-safe fail: 8 planted, 0 refused, 1 not named (and 3 findings not listed): /usr/blind 1"
expect "a rule that finds nothing names all" says "interpreter-gone: programs-can-start pass: 8 planted, 0 refused, 8 not named"
expect "every one is in the result" [ "$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["not_named"])' "$work/results/open.json")" = "['/usr/blind']" ]
expect "a few at a time say the same" env AT_ONCE=3 bash -c '
  python3 -I "$1" "$2" "$3" "$4" open | grep -qF "open: no-file-anyone-can-change fail: 8 planted, 0 refused, 1 not named: /usr/blind 1" &&
    [ -s "$4/open-3.jsonl" ]' - "$here/../generality/everywhere.py" "$work/look" "$work/root" "$work/results"
expect "nothing of it stays" [ "$(cd "$work/root" && find . | sort)" = "$before" ]
expect "an unknown kind is refused" bash -c '! python3 -I "$1" "$2" "$3" "$4" what >"$5" 2>&1 && grep -q "no such kind: what" "$5"' - "$here/../generality/everywhere.py" "$work/look" "$work/root" "$work/results" "$work/out"
echo "SUMMARY $passed passed, $failed failed"
[ "$failed" -eq 0 ]
