#!/usr/bin/env bash
# Self-test of the NW segment's script (tools/e2e/lib/nw_segment.sh): that it
# is wired in, its page server, and what it says of canned answers. No virtual
# machine, no runtime, no network beyond 127.0.0.1; it says nothing about the
# product.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-nwself.XXXXXX)
SERVER=""
trap '[ -z "$SERVER" ] || kill "$SERVER" 2>/dev/null; rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

SEGMENT="$ROOT/tools/e2e/lib/nw_segment.sh"
RUNNER="$ROOT/tools/e2e/runtime_real.sh"
# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/nw_segment.sh
. "$SEGMENT"
ID=R85x
SAID=""
OUT="$TMP/out"
RC=0
pass() { SAID="PASS $*"; }
fail() { SAID="FAIL $*"; }
skip() { SAID="SKIP $*"; }
jqr() { jq -r "$1" "$2" 2>/dev/null; }
mp_keep_failure_logs() { :; }
if ! command -v shasum >/dev/null 2>&1; then shasum() { shift 2; sha256sum "$@"; }; fi

# 1. Wired in, and each check has its function and is run once.
wrong=""
bash -n "$SEGMENT" || wrong="$wrong does-not-parse"
for n in 850 851 852 853 854 855 856 857 858 859; do
  grep -q "^r$n() {" "$SEGMENT" || wrong="$wrong no-r$n"
  [ "$n" = 850 ] || [ "$(grep -c "nw_check R$n \"[^\"]*\" r$n\$" "$SEGMENT")" = 1 ] || wrong="$wrong R$n-not-once"
done
grep -qF '. "$ROOT/tools/e2e/lib/nw_segment.sh"' "$RUNNER" || wrong="$wrong not-sourced"
[ "$(grep -c 'then nw_segment_run; fi$' "$RUNNER")" = 1 ] || wrong="$wrong not-run"
[ -z "$wrong" ] && good "R850 to R859 each have their function, are run once and are wired in" || bad "wiring:$wrong"

# 2. When it runs.
wanted() { # only yes|no
  ONLY=$1; ONLY_SET=1; M2_ONLY=0; M3_ONLY=0; M4_ONLY=0
  local got=no
  nw_wanted && got=yes
  [ "$got" = "$2" ] && good "--only $1: $2" || bad "--only $1: $got"
}
wanted NW yes
wanted R05,R853 yes
wanted R85 no
wanted R84 no

# 3. The page server, fetched the way the checks do.
NW_DIR="$TMP"; mkdir -p "$TMP/out.d"; NW_DIR="$TMP/n"; mkdir -p "$NW_DIR/out"
port=$(nw_free_port)
nw_refused 127.0.0.1 "$port" && good "a free port is refused" || bad "a free port answers"
head -c 3000000 /dev/urandom >"$TMP/page"
perl "$ROOT/tools/e2e/fixtures/nw/serve.pl" "$port" "$TMP/page" >"$TMP/server" 2>&1 &
SERVER=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do grep -q serving "$TMP/server" && break; sleep 0.2; done
want=$(shasum -a 256 "$TMP/page" | awk '{print $1}')
[ "$(nw_fetch "$port")" = "$want" ] && [ "$(nw_fetch "$port")" = "$want" ] && good "the page comes whole, twice" || bad "the page: $(cat "$NW_DIR/out/curl.err" "$TMP/server")"
nw_refused 127.0.0.1 "$port" && bad "a port that serves counts as refused" || good "a port that serves is not refused"
kill "$SERVER"; wait "$SERVER" 2>/dev/null; SERVER=""
[ -z "$(nw_fetch "$port")" ] && good "nothing is fetched from a port that is gone" || bad "fetched from nowhere"

# 4. The judge of a target that reaches out.
said_of() { # what expected-substring-or-empty got
  if [ -z "$2" ] && [ -z "$3" ]; then good "$1"
  elif [ -n "$2" ] && [[ "$3" == *"$2"* ]]; then good "$1"
  else bad "$1: [$3]"; fi
}
look='card 02:33:00:00:00:02
card 02:34:aa:bb:cc:dd
route default via 192.168.64.1 dev enp0s2 proto dhcp'
said_of "two cards, out by the second" "" "$(nw_judge_out "$look")"
said_of "the way out is the first card" "the runtime's card" "$(nw_judge_out "${look/192.168.64.1/192.168.127.1}")"
said_of "only the first card" "no card that reaches out" "$(nw_judge_out "$(printf '%s\n' "$look" | grep -v 02:34)")"
said_of "a third card" "cards: " "$(nw_judge_out "card 52:54:00:00:00:01
$look")"
said_of "two ways out" "default routes: " "$(nw_judge_out "$look
route default via 192.168.127.1 dev enp0s1")"
said_of "no way out" "default routes: " "$(nw_judge_out "$(printf '%s\n' "$look" | grep -v '^route')")"

# 5. A request that waits.
NW_SESSION=nw
socket_call() { printf '%s %s %s\n' "$1" "$2" "$4" >>"$TMP/asked"; }
# As the real one: every call says what it has to say in a file of its own.
run_cli_timeout() { OUT="$TMP/job-answer"; printf '{"data":{"state":"succeeded","result":{"forward":{"host_port":4242}}}}' >"$OUT"; RC=$JOB_RC; }
JOB_RC=0
held() { printf '{"error":{"code":"%s","details":{"gate":"%s","job":"j1"}}}' "$1" "$2" >"$OUT"; }
held SYSEMBLE_APPROVAL_REQUIRED forward
said_of "held, approved, done" "" "$(nw_approve forward)"
[ "$(jq -r '.data.result.forward.host_port' "$NW_DIR/out/approved.json")" = 4242 ] && good "what the job said is there afterwards" || bad "no answer of the job's"
grep -qxF 'approval.decide {"job":"j1","decision":"approve"} user' "$TMP/asked" && good "the yes is the user's" || bad "asked: $(cat "$TMP/asked")"
held SYSEMBLE_APPROVAL_REQUIRED network
said_of "held by another gate" "gate network" "$(nw_approve forward)"
printf '{"data":{"changed":true}}' >"$OUT"
said_of "not held at all" "not held" "$(nw_approve forward)"
held SYSEMBLE_APPROVAL_REQUIRED forward; JOB_RC=1
said_of "the job fails" "the approved job" "$(nw_approve forward)"

# 6. Without the setup nothing is claimed.
wrong=""
for n in 851 852 853 854 855 856 857 858 859; do
  SAID=""; "r$n"
  [[ "$SAID" == SKIP* ]] || wrong="$wrong R$n:[$SAID]"
done
[ -z "$wrong" ] && good "without the setup every check is skipped" || bad "no setup:$wrong"
NW_READY=1
for n in 852 855 856 858; do
  SAID=""; "r$n"
  [[ "$SAID" == SKIP*"image of R850"* ]] || wrong="$wrong R$n:[$SAID]"
done
[ -z "$wrong" ] && good "without the target's image its checks are skipped" || bad "no image:$wrong"

# 7. The history's words.
rows() { jq -n --arg last "$1" '{data: {ok: true, records: [
  {method: "env.forward", summary: "forward: add 127.0.0.1:1 -> 8000 (approved)"},
  {method: "env.forward", summary: "forward: closed 127.0.0.1:1 -> 8000 (the machine is stopped)"},
  {method: "env.forward", summary: "forward: closed 127.0.0.1:1 -> 8000 (the workspace is handed back)"},
  {method: "target.forward", summary: $last}]}}'; }
run_cli_timeout() { cp "$TMP/rows" "$OUT"; RC=0; }
rows "forward: add nt 127.0.0.1:2 -> 8000" >"$TMP/rows"
r859; [[ "$SAID" == PASS* ]] && good "a history that says it all" || bad "$SAID"
rows "GET / HTTP/1.0" >"$TMP/rows"
r859; [[ "$SAID" == FAIL*"what was carried"* ]] && good "a history with what was carried" || bad "$SAID"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
