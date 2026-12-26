#!/usr/bin/env bash
# Test of tools/generality/run.sh and outsider.sh with a stand-in for the
# command: what goes wrong with one system must not end the run of the others.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/repo/tools" "$work/bin"
cp -R "$here/../generality" "$work/repo/tools/"
passed=0 failed=0
expect() { # what, command...
  local what=$1
  shift
  if "$@"; then passed=$((passed + 1)); echo "PASS $what"; else failed=$((failed + 1)); echo "FAIL $what"; fi
}

# The disks: `unreadable` has no system, `broken` loses its list of findings.
cat >"$work/bin/sysemble" <<'S'
#!/usr/bin/env bash
report='{"disk":{"files":10},"took_ms":{"rules":1},"limits":[],"rules":[{"id":"no-empty-password","outcome":"fail","count":1,"exam":"noticed","planted":4,"noticed":4,"alone":0}]}'
case "$1 $2" in
  "env status") printf '{"data":{"repo":{"host":"%s"}}}\n' "$REPO" ;;
  "env exec")
    case "$*" in
      *raw.json*cat* | *cat*raw.json*) echo '{"system":"x","version":"1"}' ;;
      *spoilt.raw*mistakes.sh* | *mistakes.sh*spoilt.raw*) printf 'cp: it cannot be kept\nrm: cannot remove a\nrm: cannot remove b\n'; exit 1 ;;
      *mistakes.sh*) echo "made ${*: -2:1}.sh" ;;
    esac ;;
  "audit --rules") echo '{"data":{"rules":[{"id":"no-empty-password","title":"No account has an empty password","why":"x"}]}}' ;;
  audit\ *)
    list="" before=""
    for word in "$@"; do [ "$before" != --findings ] || list=$word; before=$word; done
    case "$*" in
      *unreadable.raw*) echo '{"data":{"result":{"report":null,"detail":"the disk was not read: no system was found"}}}'; exit 2 ;;
    esac
    case "$*" in
      *broken.raw*) ;;
      *) [ -z "$list" ] || echo '{"rule":"no-empty-password","what":"root","why":"It has none."}' >"$list" ;;
    esac
    printf '{"data":{"result":{"report":%s,"verdict":"fail"}}}\n' "$report" ;;
esac
S
chmod +x "$work/bin/sysemble"
export REPO=$work/repo PATH=$work/bin:$PATH START=no
said=$work/said rc=0
bash "$here/../generality/run.sh" w "$work/results" unreadable broken good >"$said" 2>&1 || rc=$?
says() { grep -qF -- "$1" "$said"; }
expect "the run comes to its end" [ "$rc" = 0 ]
expect "a disk without a system says why" says "the disk was not read: no system was found"
expect "and that it was not read" says "unreadable: not read"
expect "one that stops halfway is named" says "broken: stopped before its end"
expect "the one behind them has its turn" [ -s "$work/results/good/to-judge.json" ]
expect "what was not read is what went wrong" says "- unreadable: it was not read: the disk was not read"
expect "all three are in the table" [ "$(grep -cE '^\| (unreadable|broken|good) ' "$work/results/summary.md")" = 3 ]

# Mistakes: of one that nobody wrote down the others are still joined.
for system in good broken spoilt; do
  mkdir -p "$work/results/$system/mistakes"
  echo '[{"n":1,"asks_for":"x","rule":"no-empty-password","row":null}]' >"$work/results/$system/mistakes.json"
  echo 'exit 0' >"$work/results/$system/mistakes/1.sh"
done
echo '{"what":"a try","after":"nobody","where":["root"]}' >"$work/results/good/mistakes/1.json"
rc=0
bash "$here/../generality/outsider.sh" w "$work/results" broken spoilt good >"$said" 2>&1 || rc=$?
expect "one that is not whole is a failure" [ "$rc" != 0 ]
expect "and the other one is joined" says "good: 0 of 1 were seen"
expect "of one that could not be made the cause is said, not what followed it" says "FAILED 1.sh: cp: it cannot be kept"
echo
echo "SUMMARY $passed passed, $failed failed"
[ "$failed" = 0 ]
