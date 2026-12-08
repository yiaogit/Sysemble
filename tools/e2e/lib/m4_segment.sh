# The M4 segment of runtime_real.sh: checks R300-R322.
#
# Sourced by runtime_real.sh.  Which of contract Q15's M4a items are checked
# here, on real workspaces, and which only by the other layers of Q15's table:
#
#   1  refusals from the socket   R310 (credential.add/rm); the rest in
#                                 crates/sysemble-runtime/tests/m4_*_acceptance.rs
#   2  network and rm gates       R301, R303, R304
#   3  takeover while waiting     R305; deletion while waiting only in
#                                 m4_approval_acceptance.rs
#   4  rules changed outside      R302
#   5  device-owner verification  not here: the App's tests
#   6  review request and decide  R306 (decision, tree, summary), R316 (the
#                                 decided node outlives env rm)
#   7  the eight review rules     not here: m4_review_pack_acceptance.rs and
#                                 the rules' unit tests (they read evidence
#                                 and files on the host; no machine is involved)
#   8  credentials                R310-R317, R320, R321
#   9  baselines                  R322 (the shipped minimal on the test image,
#                                 --long only); waivers and the overall result
#                                 in m4_baseline_acceptance.rs
#  10  interface                  not here: ui-tests and the screenshots
#  11  no regression              the M1-M3 segments of runtime_real.sh
#
# R320 and R321 need the M3 segment's materials; when those are absent they
# say so and skip.
#
# The segment has its own home and shared directory, and starts its own test
# host.  A failing check says what it saw; no expectation is relaxed to what
# the runtime happens to do.

M4_ENV=m4e2e
M4_NET=m4net
M4_DIR=""
M4_REPO=""
M4_READY=0
M4_FIX="$ROOT/tools/e2e/fixtures/m4"
M4_SECONDS=0
M4_JOB=""
M4_GATE_JOB=""
M4_TOKEN=""
M4_KEY_PUB=""
M4_KEY_SHA=""
M4_HTTPS_PID=""
M4_SESSION=m4
M4_T_ENV=m4t
M4_T_NAME=t
M4_T_READY=0
M4_T_UP=0
M4_T_ADDR=
M4_TOK2=""

m4_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
m4_code() { jqr '.error.code // empty' "$OUT"; }
m4_jq() { jq -r "$@" 2>/dev/null; }
m4_add() { M4_PROBLEMS="$M4_PROBLEMS $*;"; }
m4_done() { if [ -z "$M4_PROBLEMS" ]; then pass "$1"; else fail "$M4_PROBLEMS"; fi; }
m4_q() { jq -e "$@" "$OUT" >/dev/null 2>&1; }
m4_need() {
  [ "$M4_READY" -eq 1 ] && return 0
  skip "the M4 setup (R300) did not go through"
  return 1
}
m4_long() {
  [ "$LONG" -eq 1 ] && return 0
  skip "$1: only with --long"
  return 1
}
m4_raw() { # method params session actor
  python3 "$M4_FIX/raw_socket.py" "$SOCKET" "$1" "$2" "$3" "$4"
}
m4_user() { # method params
  socket_call "$1" "$2" "$M4_SESSION" user
}
m4_job_from() { jqr '.error.details.job // empty' "$OUT"; }
m4_gate_from() { jqr '.error.details.gate // empty' "$OUT"; }
m4_next_ok() { jqr '.error.next // empty' "$OUT" | grep -q '^sysemble job wait '; }
m4_value() { # value from a raw frame in $1 and jq filter
  printf '%s' "$1" | jq -r "$2" 2>/dev/null
}
m4_problem_code() { # frame expected-code text
  local code
  code=$(m4_value "$1" '.error.code // empty')
  [ "$code" = "$2" ] || m4_add "$3: code=$code, expected $2: $(m4_show /dev/stdin 2>/dev/null)"
}
m4_contains() { # file text
  grep -qF -- "$2" "$1" 2>/dev/null
}
m4_files_with() { # bytes text
  local needle=$1 root=$2
  find "$root" -type f -size -200M -print0 2>/dev/null \
    | xargs -0 grep -lF -- "$needle" 2>/dev/null | head -20
}

# ------------------------------------------------------------------ setup

m4_begin() {
  host_stop
  M4_DIR="$TMP/m4"
  M4_REPO="$M4_DIR/repo"
  mkdir -p "$M4_DIR/home/images" "$M4_REPO/m4" "$M4_DIR/keys" "$M4_DIR/out" || return 1
  cp -a "$M4_FIX/." "$M4_REPO/m4/" || return 1
  export SYSEMBLE_HOME="$M4_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1
}

m4_end() {
  host_stop
  [ -n "$M4_DIR" ] && chmod -R u+w "$M4_DIR/home/evidence" "$M4_DIR/home/artifacts" 2>/dev/null
  return 0
}

# Read the last gate.set line of the operation record.
m4_last_gate_line() {
  local file
  file=$(find "$SYSEMBLE_HOME/oplog" -type f -name '*.jsonl' 2>/dev/null | sort | tail -1)
  [ -n "$file" ] && jq -c 'select(.method == "gate.set")' "$file" 2>/dev/null | tail -1
}

# A random token: e2e_ and 32 hex characters.
m4_new_token() { python3 -c 'import secrets; print("e2e_" + secrets.token_hex(16))'; }

# ---------------------------------------------------------------- default

r300() {
  M4_PROBLEMS=""
  if ! m4_begin; then
    fail "M4 setup: a runtime for the M4 segment did not start: $(m4_show "$HOST_LOG" 300)"
    return 0
  fi
  run_cli_timeout 30 gate get --json
  [ "$RC" -eq 0 ] || m4_add "gate.get rc=$RC $(m4_show "$OUT")"
  [ "$(jqr '.data.source' "$OUT")" = defaults ] || m4_add "gate.get source=$(jqr '.data.source' "$OUT")"
  m4_q '.data.gates.credential == true and .data.gates.network == false and .data.gates.rm == false' \
    || m4_add "gate defaults are not the three expected ones"
  local tight='{"gates":{"rm":true,"network":true,"credential":true},"approval_timeout_s":3600}'
  local set; set=$(m4_user gate.set "$tight")
  [ "$(m4_value "$set" '.result.gates.network // empty')" = true ] || m4_add "gate.set did not tighten: $(m4_show /dev/stdin)" 
  if [ -e "$SYSEMBLE_HOME/policy.json" ]; then
    local ph last
    ph=$(shasum -a 256 "$SYSEMBLE_HOME/policy.json" | awk '{print $1}')
    last=$(m4_last_gate_line | jq -r '.params_sha256 // empty')
    [ "$ph" = "$last" ] || m4_add "policy sha256=$ph, last gate.set params_sha256=$last"
  else
    m4_add "policy.json is missing after gate.set"
  fi
  run_cli_timeout 30 gate get --json
  [ "$(jqr '.data.source' "$OUT")" = ok ] || m4_add "gate.get after save source=$(jqr '.data.source' "$OUT")"
  if [ -z "$M4_PROBLEMS" ]; then
    M4_READY=1
    pass "R300 setup, default rules, user tightening, policy file hash equals the gate.set line"
  else
    fail "$M4_PROBLEMS"
  fi
}

r301() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 120 env up --name "$M4_NET" --repo "$M4_REPO" --network on --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "env.up network on: rc=$RC code=$(m4_code) $(m4_show "$OUT")"
  M4_JOB=$(m4_job_from)
  [ -n "$M4_JOB" ] || { fail "env.up approval has no details.job: $(m4_show "$OUT")"; return 0; }
  [ "$(m4_gate_from)" = network ] || m4_add "env.up details.gate=$(m4_gate_from), expected network"
  m4_next_ok || m4_add "env.up approval next does not start with 'sysemble job wait '"
  run_cli_timeout 30 approval list --json
  local exp gate
  exp=$(m4_jq --arg job "$M4_JOB" '.data.approvals[] | select(.job == $job) | .expires_at' "$OUT")
  gate=$(m4_jq --arg job "$M4_JOB" '.data.approvals[] | select(.job == $job) | .gate' "$OUT")
  [ -n "$exp" ] || m4_add "approval list has no expires_at for $M4_JOB"
  [ "$gate" = network ] || m4_add "approval list gate=$gate, expected network"
  host_stop
  host_start 1 || m4_add "test host did not restart"
  run_cli_timeout 30 job status "$M4_JOB" --json
  [ "$(jqr '.data.state' "$OUT")" = awaiting_approval ] || m4_add "after restart job state=$(jqr '.data.state' "$OUT")"
  run_cli_timeout 30 approval list --json
  [ "$(m4_jq --arg job "$M4_JOB" '.data.approvals[] | select(.job == $job) | .expires_at' "$OUT")" = "$exp" ] || m4_add "expires_at changed across restart"
  run_cli_timeout 20 job wait --timeout 5 "$M4_JOB" --json
  [ "$RC" -eq 70 ] || m4_add "job wait timeout rc=$RC $(m4_show "$OUT")"
  [ "$(jqr '.error.details.state // empty' "$OUT")" = awaiting_approval ] \
    || m4_add "job.wait timeout details.state=$(jqr '.error.details.state // empty' "$OUT")"
  jqr '.error.next // empty' "$OUT" | grep -q 'approval list' || m4_add "job.wait timeout next does not mention approval list"
  m4_done "R301 network request waits, survives restart, expires_at stable, job.wait timeout says awaiting_approval"
}

r302() {
  m4_need || return 0
  M4_PROBLEMS=""
  local mode
  for mode in append delete bad; do
    host_stop
    case "$mode" in
      append) printf x >>"$SYSEMBLE_HOME/policy.json" ;;
      delete) rm -f "$SYSEMBLE_HOME/policy.json" ;;
      bad) printf 'not json\n' >"$SYSEMBLE_HOME/policy.json" ;;
    esac
    host_start 1 || { m4_add "$mode: host did not restart"; continue; }
    run_cli_timeout 30 gate get --json
    [ "$(jqr '.data.source' "$OUT")" = changed_outside ] || m4_add "$mode: source=$(jqr '.data.source' "$OUT")"
    m4_q '.data.gates.rm == true and .data.gates.network == true and .data.gates.credential == true' \
      || m4_add "$mode: not all three gates are on"
    local set; set=$(m4_user gate.set '{"gates":{"rm":true,"network":true,"credential":true},"approval_timeout_s":3600}')
    [ "$(m4_value "$set" '.result.source // empty')" = ok ] || m4_add "$mode: save source=$(m4_value "$set" '.result.source // empty')"
  done
  m4_done "R302 policy changed outside: three shapes, all gates on/changed_outside, user save makes source ok"
}

r303() {
  m4_need || return 0
  M4_PROBLEMS=""
  local d; d=$(m4_user approval.decide "{\"job\":\"$M4_JOB\",\"decision\":\"approve\"}")
  [ "$(m4_value "$d" '.result.state // empty')" = queued ] || m4_add "approval.decide state=$(m4_value "$d" '.result.state // empty')"
  run_cli_timeout 330 job wait --timeout 300 "$M4_JOB" --json
  [ "$RC" -eq 0 ] || m4_add "job wait rc=$RC $(m4_show "$OUT")"
  [ "$(jqr '.data.result.name' "$OUT")" = "$M4_NET" ] || m4_add "job result name=$(jqr '.data.result.name' "$OUT")"
  run_cli_timeout 30 env status "$M4_NET" --json
  [ "$(jqr '.data.channels.network' "$OUT")" = on ] || m4_add "env status network=$(jqr '.data.channels.network' "$OUT")"
  run_cli_timeout 30 job list --json
  [ "$(jqr '.data.jobs | length' "$OUT")" = 1 ] || m4_add "job list has $(jqr '.data.jobs | length' "$OUT") jobs, expected 1"
  [ "$(m4_jq --arg job "$M4_JOB" '.data.jobs[0].job == $job' "$OUT")" = true ] || m4_add "job list does not contain $M4_JOB first"
  m4_done "R303 approval runs the same job; m4net is up with network on and only one job exists"
}

r304() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 120 env rm "$M4_NET" --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "env.rm: rc=$RC code=$(m4_code) $(m4_show "$OUT")"
  local k; k=$(m4_job_from)
  [ -n "$k" ] || { fail "env.rm approval has no details.job: $(m4_show "$OUT")"; return 0; }
  [ "$(m4_gate_from)" = rm ] || m4_add "env.rm details.gate=$(m4_gate_from), expected rm"
  m4_next_ok || m4_add "env.rm approval next does not start with 'sysemble job wait '"
  local d; d=$(m4_user approval.decide "{\"job\":\"$k\",\"decision\":\"deny\",\"note\":\"not now\"}")
  [ "$(m4_value "$d" '.result.state // empty')" = failed ] || m4_add "deny state=$(m4_value "$d" '.result.state // empty')"
  run_cli_timeout 30 job status "$k" --json
  [ "$(jqr '.data.error.code' "$OUT")" = SYSEMBLE_APPROVAL_DENIED ] || m4_add "denied job error=$(jqr '.data.error.code' "$OUT")"
  printf '%s' "$(jqr '.data.error.message' "$OUT")" | grep -q 'not now' || m4_add "denied job message lacks the user's note"
  run_cli_timeout 30 env list --json
  [ "$(m4_jq --arg env "$M4_NET" '[.data.envs[] | select(.name == $env)] | length' "$OUT")" = 1 ] || m4_add "m4net disappeared after a denied rm"
  run_cli_timeout 120 env rm "$M4_NET" --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "second env.rm code=$(m4_code)"
  local l; l=$(m4_job_from)
  [ -n "$l" ] || { fail "second env.rm approval has no details.job"; return 0; }
  [ "$(m4_gate_from)" = rm ] || m4_add "second env.rm details.gate=$(m4_gate_from), expected rm"
  m4_next_ok || m4_add "second env.rm next does not start with 'sysemble job wait '"
  d=$(m4_user approval.decide "{\"job\":\"$l\",\"decision\":\"approve\"}")
  run_cli_timeout 330 job wait --timeout 300 "$l" --json
  [ "$RC" -eq 0 ] || m4_add "approved rm wait rc=$RC $(m4_show "$OUT")"
  [ "$(jqr '.data.result.archived' "$OUT")" = false ] || m4_add "approved rm result archived=$(jqr '.data.result.archived' "$OUT")"
  run_cli_timeout 30 env list --all --json
  [ "$(m4_jq --arg env "$M4_NET" '[.data.envs[] | select(.name == $env)] | length' "$OUT")" = 0 ] || m4_add "m4net still listed after approved rm"
  m4_done "R304 rm waits, denial keeps the workspace and carries the note, approval removes m4net"
}

r305() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 330 env up --name "$M4_ENV" --repo "$M4_REPO" --network off --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "env.up $M4_ENV rc=$RC $(m4_show "$OUT")"; return 0; }
  run_cli_timeout 120 env rm "$M4_ENV" --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "env.rm m4e2e code=$(m4_code)"
  local m; m=$(m4_job_from)
  [ -n "$m" ] || { fail "m4e2e rm approval has no details.job"; return 0; }
  [ "$(m4_gate_from)" = rm ] || m4_add "m4e2e rm details.gate=$(m4_gate_from), expected rm"
  m4_next_ok || m4_add "m4e2e rm next does not start with 'sysemble job wait '"
  local t; t=$(m4_user env.takeover "{\"env\":\"$M4_ENV\"}")
  [ "$(m4_value "$t" '.error.code // empty')" = "" ] || m4_add "takeover failed: $(m4_show /dev/stdin)"
  m4_user approval.decide "{\"job\":\"$m\",\"decision\":\"approve\"}" >/dev/null
  run_cli_timeout 60 job wait --timeout 60 "$m" --json
  [ "$(jqr '.data.error.code // .error.code' "$OUT")" = SYSEMBLE_USER_IN_CONTROL ] || m4_add "approved takeover job error=$(jqr '.data.error.code // .error.code' "$OUT")"
  m4_user env.handback "{\"env\":\"$M4_ENV\"}" >/dev/null
  run_cli_timeout 30 env status "$M4_ENV" --json
  [ "$(jqr '.data.state' "$OUT")" = ready ] || m4_add "m4e2e not reading after handback: $(jqr '.data.state' "$OUT")"
  m4_done "R305 takeover wins over an approved rm; the job fails USER_IN_CONTROL; handback leaves m4e2e"
}

r306() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 120 env checkpoint "$M4_ENV" --json
  [ "$RC" -eq 0 ] || { fail "checkpoint rc=$RC $(m4_show "$OUT")"; return 0; }
  local node; node=$(jqr '.data.checkpoint' "$OUT")
  [ -n "$node" ] || { fail "checkpoint has no checkpoint field"; return 0; }
  run_cli_timeout 30 review request "$M4_ENV" --node "$node" --note "agent asks" --json
  [ "$RC" -eq 0 ] || { fail "review request rc=$RC $(m4_show "$OUT")"; return 0; }
  local review; review=$(jqr '.data.review' "$OUT")
  [ -n "$review" ] || { fail "review request has no review"; return 0; }
  local d; d=$(m4_user review.decide "{\"review\":\"$review\",\"decision\":\"confirm\",\"note\":\"user says yes\"}")
  [ "$(m4_value "$d" '.result.state // empty')" = confirmed ] || m4_add "review.decide state=$(m4_value "$d" '.result.state // empty')"
  run_cli_timeout 30 env tree "$M4_ENV" --json
  [ "$(m4_jq --arg node "$node" '.data.nodes[] | select(.checkpoint == $node) | .review.state' "$OUT")" = confirmed ] \
    || m4_add "env tree does not show the confirmation"
  [ "$(m4_jq --arg node "$node" '.data.nodes[] | select(.checkpoint == $node) | .review.note' "$OUT")" = "user says yes" ] \
    || m4_add "env tree does not show the user's note"
  run_cli_timeout 30 summary >/dev/null 2>&1
  grep -q 'user says yes' "$OUT" || m4_add "summary does not show the confirmation"
  m4_done "R306 checkpoint, review request/decision, env tree and summary carry the confirmed note"
}

# ---------------------------------------------------------------- credentials

r310() {
  m4_need || return 0
  M4_PROBLEMS=""
  M4_TOKEN=$(m4_new_token)
  ssh-keygen -q -t ed25519 -N '' -C m4-e2e-key -f "$M4_DIR/keys/id_ed25519"
  M4_KEY_SHA=$(shasum -a 256 "$M4_DIR/keys/id_ed25519" | awk '{print $1}')
  M4_KEY_PUB="$M4_DIR/keys/id_ed25519.pub"
  M4_KEY_LINE=$(sed -n '4p' "$M4_DIR/keys/id_ed25519")
  local key_value; key_value=$(cat "$M4_DIR/keys/id_ed25519")
  local tok='{"name":"tok","kind":"token","hosts":["127.0.0.1:8443"],"value":"'"$M4_TOKEN"'","auth":"device_owner"}'
  local frame; frame=$(m4_user credential.add "$tok")
  [ "$(m4_value "$frame" '.result.name // empty')" = "tok" ] || m4_add "credential.add tok failed: $(m4_show /dev/stdin)"
  local key_json; key_json=$(python3 - "$M4_DIR/keys/id_ed25519" <<'PY'
import json,sys
value=open(sys.argv[1],encoding="utf-8").read()
print(json.dumps({"name":"key","kind":"ssh","hosts":["git.example.test"],"value":value,"auth":"device_owner"}))
PY
)
  frame=$(m4_user credential.add "$key_json")
  [ "$(m4_value "$frame" '.result.name // empty')" = "key" ] || m4_add "credential.add key failed"
  local bad
  bad=$(m4_raw credential.add "$tok" "$M4_SESSION" agent)
  [ "$(m4_value "$bad" '.error.code // empty')" = SYSEMBLE_USER_IN_CONTROL ] || m4_add "socket agent credential.add was not USER_IN_CONTROL"
  bad=$(m4_raw credential.add "$tok" "$M4_SESSION" user)
  [ "$(m4_value "$bad" '.error.code // empty')" = SYSEMBLE_USER_IN_CONTROL ] || m4_add "socket user credential.add was not USER_IN_CONTROL"
  local tok_hash key_hash line line_hash
  tok_hash=$(python3 - "$tok" <<'PY'
import hashlib,json,sys
p=json.loads(sys.argv[1]); p.pop("value",None)
print(hashlib.sha256(json.dumps(p,sort_keys=True,separators=(",",":")).encode()).hexdigest())
PY
)
  key_hash=$(python3 - "$key_json" <<'PY'
import hashlib,json,sys
p=json.loads(sys.argv[1]); p.pop("value",None)
print(hashlib.sha256(json.dumps(p,sort_keys=True,separators=(",",":")).encode()).hexdigest())
PY
)
  line=$(grep '"method":"credential.add"' "$SYSEMBLE_HOME/oplog"/*.jsonl 2>/dev/null)
  line_hash=$(printf '%s\n' "$line" | jq -r 'select(.params_sha256 == "'"$tok_hash"'") | .params_sha256' 2>/dev/null)
  [ -n "$line_hash" ] || m4_add "operation record has no tok params_sha256 $tok_hash"
  printf '%s\n' "$line" | jq -e --arg hash "$key_hash" 'select(.params_sha256 == $hash)' >/dev/null 2>&1 || m4_add "operation record has no key params_sha256 $key_hash"
  rm -f "$M4_DIR/keys/id_ed25519"
  local hits
  hits=$(m4_files_with "$M4_TOKEN" "$SYSEMBLE_HOME")
  [ -z "$hits" ] || m4_add "token appears in home: $hits"
  hits=$(m4_files_with "$M4_KEY_LINE" "$SYSEMBLE_HOME")
  [ -z "$hits" ] || m4_add "private-key text appears in home: $hits (line bytes ${#M4_KEY_LINE}, key sha $M4_KEY_SHA)"
  m4_done "R310 credentials registered by the user; socket actors refused; params hashes and home files clean"
}

r311() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 60 credential attach "$M4_ENV" --name tok --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "attach tok code=$(m4_code)"
  local job; job=$(m4_job_from)
  [ -n "$job" ] || { fail "attach tok has no details.job;$M4_PROBLEMS $(m4_show "$OUT" 300)"; return 0; }
  [ "$(m4_gate_from)" = credential ] || m4_add "attach tok details.gate=$(m4_gate_from), expected credential"
  m4_next_ok || m4_add "attach tok next does not start with 'sysemble job wait '"
  local list; list=$(m4_user approval.list '{"state":"waiting"}')
  printf '%s' "$list" | grep -q "$job" || m4_add "approval list does not show $job"
  local summary; summary=$(printf '%s' "$list" | jq -r --arg job "$job" '.result.approvals[] | select(.job == $job) | .summary')
  printf '%s' "$summary" | grep -q tok || m4_add "approval summary does not contain tok"
  printf '%s' "$summary" | grep -q '127.0.0.1:8443' || m4_add "approval summary does not contain the host"
  m4_user approval.decide "{\"job\":\"$job\",\"decision\":\"approve\"}" >/dev/null
  run_cli_timeout 120 job wait --timeout 120 "$job" --json
  [ "$(jqr '.data.result.attached' "$OUT")" = true ] || m4_add "tok attach result is not attached"
  run_cli_timeout 60 credential attach "$M4_ENV" --name key --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "attach key code=$(m4_code)"
  job=$(m4_job_from)
  [ -n "$job" ] || { fail "attach key has no details.job;$M4_PROBLEMS $(m4_show "$OUT" 300)"; return 0; }
  [ "$(m4_gate_from)" = credential ] || m4_add "attach key details.gate=$(m4_gate_from), expected credential"
  m4_next_ok || m4_add "attach key next does not start with 'sysemble job wait '"
  m4_user approval.decide "{\"job\":\"$job\",\"decision\":\"approve\"}" >/dev/null
  run_cli_timeout 120 job wait --timeout 120 "$job" --json
  [ "$(jqr '.data.result.attached' "$OUT")" = true ] || m4_add "key attach result is not attached"
  m4_done "R311 both credentials attach only after separate approvals; tok's sentence names it and its host"
}

r312() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 60 env exec "$M4_ENV" --json -- sh -c 'command -v openssl >/dev/null 2>&1 && command -v git >/dev/null 2>&1'
  if [ "$RC" -ne 0 ]; then
    skip "R312: the workspace has no openssl and git: $(m4_show "$OUT")"
    return 0
  fi
  local digest; digest=$(python3 - "$M4_TOKEN" <<'PY'
import hashlib,sys
print(hashlib.sha256(("x-access-token:"+sys.argv[1]).encode()).hexdigest())
PY
)
  cp "$M4_FIX/https_repo.py" "$M4_REPO/m4/https_repo.py"
  run_cli_timeout 60 env exec "$M4_ENV" --json -- sh -c "rm -rf /tmp/m4https; mkdir -p /tmp/m4https; nohup python3 /work/m4/https_repo.py --dir /tmp/m4https --port 8443 --digest $digest >/tmp/m4https.log 2>&1 & echo \$! >/tmp/m4https.pid; cat /tmp/m4https.pid"
  local pid; pid=$(jqr '.data.stdout' "$OUT" | tr -d '[:space:]')
  M4_HTTPS_PID=$pid
  local ready=0
  for _ in $(seq 1 100); do
    run_cli_timeout 30 env exec "$M4_ENV" --json -- sh -c 'grep -q "https ready" /tmp/m4https.log 2>/dev/null'
    [ "$RC" -eq 0 ] && { ready=1; break; }
    sleep 0.2
  done
  [ "$ready" -eq 1 ] || { m4_add "HTTPS service did not become ready: $(m4_show "$OUT" 500)"; m4_done "R312"; return 0; }
  run_cli_timeout 120 env exec "$M4_ENV" --json -- sh -c 'rm -rf /tmp/m4c; GIT_TERMINAL_PROMPT=0 git -c http.sslVerify=false clone https://127.0.0.1:8443/r.git /tmp/m4c'
  [ "$RC" -eq 0 ] || m4_add "localhost clone failed: $(m4_show "$OUT" 500)"
  run_cli_timeout 120 env exec "$M4_ENV" --json -- sh -c 'rm -rf /tmp/m4c2; GIT_TERMINAL_PROMPT=0 git -c http.sslVerify=false clone https://localhost:8443/r.git /tmp/m4c2'
  [ "$RC" -ne 0 ] || m4_add "clone through localhost unexpectedly succeeded"
  m4_done "R312 HTTPS token clone via 127.0.0.1 succeeds; localhost (different host) fails"
}

r313() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 60 env exec "$M4_ENV" --json -- sh -c 'printf "protocol=https\nhost=127.0.0.1:8443\n\n" | /run/sysemble-tools/sysemble-guest credential get'
  [ "$RC" -eq 0 ] || m4_add "synchronous credential get rc=$RC $(m4_show "$OUT" 500)"
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -q 'password=\[credential:tok\]' || m4_add "synchronous output has no mask"
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -qF "$M4_TOKEN" && m4_add "synchronous output contains the token"
  cat >"$M4_REPO/m4/mask.sh" <<'SH'
#@step mask
printf 'protocol=https\nhost=127.0.0.1:8443\n\n' | /run/sysemble-tools/sysemble-guest credential get
SH
  run_cli_timeout 60 env run "$M4_ENV" "$M4_REPO/m4/mask.sh" --json
  [ "$RC" -eq 0 ] || m4_add "env run mask rc=$RC $(m4_show "$OUT" 500)"
  printf '%s' "$(jqr '.data.steps[0].stdout' "$OUT")" | grep -q 'password=\[credential:tok\]' || m4_add "env run output has no mask"
  printf '%s' "$(jqr '.data.steps[0].stdout' "$OUT")" | grep -qF "$M4_TOKEN" && m4_add "env run output contains the token"
  run_cli_timeout 60 env exec "$M4_ENV" --detach --json -- sh -c 'printf "protocol=https\nhost=127.0.0.1:8443\n\n" | /run/sysemble-tools/sysemble-guest credential get'
  local job; job=$(jqr '.data.job' "$OUT")
  [ -n "$job" ] || { m4_add "detached get has no job"; m4_done "R313"; return 0; }
  run_cli_timeout 120 job wait --timeout 120 "$job" --json
  run_cli_timeout 30 job logs "$job" --json
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -q 'password=\[credential:tok\]' || m4_add "detached job log has no mask"
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -qF "$M4_TOKEN" && m4_add "detached job log contains the token"
  local hits roots
  roots="$SYSEMBLE_HOME/jobs $SYSEMBLE_HOME/oplog $SYSEMBLE_HOME/evidence"
  hits=$(m4_files_with "$M4_TOKEN" $roots)
  [ -z "$hits" ] || m4_add "token appears in task/oplog/evidence after masking checks: $hits"
  m4_done "R313 the token is masked in synchronous exec, env run and detached job logs; no home file holds it"
}

r314() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 30 env exec "$M4_ENV" --json -- ssh-add -l
  [ "$RC" -eq 0 ] || m4_add "ssh-add -l rc=$RC $(m4_show "$OUT" 500)"
  jq -r '.data.stdout' "$OUT" | grep -q m4-e2e-key || m4_add "ssh-add -l does not list m4-e2e-key"
  cp "$M4_KEY_PUB" "$M4_REPO/m4/k.pub"
  run_cli_timeout 60 env exec "$M4_ENV" --json -- sh -c 'printf m4e2e >/work/m4/m; SSH_AUTH_SOCK=/tmp/sysemble/ssh-agent.sock ssh-keygen -Y sign -f /work/m4/k.pub -n m4e2e /work/m4/m'
  [ "$RC" -eq 0 ] || m4_add "signing rc=$RC $(m4_show "$OUT" 500)"
  printf 'm4e2e %s\n' "$(cat "$M4_KEY_PUB")" >"$M4_REPO/m4/allowed"
  ssh-keygen -Y verify -f "$M4_REPO/m4/allowed" -I m4e2e -n m4e2e -s "$M4_REPO/m4/m.sig" <"$M4_REPO/m4/m" >"$M4_DIR/out/verify" 2>&1
  [ "$?" -eq 0 ] || m4_add "host verify failed: $(m4_show "$M4_DIR/out/verify" 300)"
  local found count bad
  found=$(run_cli_timeout 120 env exec "$M4_ENV" --json -- sudo -n sh -c 'grep -rlF --exclude-dir=proc --exclude-dir=sys --exclude-dir=dev --exclude-dir=run -- "-----BEGIN OPENSSH PRIVATE KEY-----" / 2>/dev/null | while read -r f; do sha256sum "$f"; done')
  # The exec may have timed out; use its stdout if it did return JSON.
  if [ "$RC" -eq 0 ]; then
    count=$(jqr '.data.stdout' "$OUT" | grep -c '^[0-9a-f][0-9a-f]*  ')
    printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -q "^$M4_KEY_SHA " && m4_add "the test private key was found in the workspace"
    printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -q '^[0-9a-f]' || count=0
    found="count=$count"
  else
    m4_add "private-key scan did not complete: $(m4_show "$OUT" 500)"
    found="scan-failed"
  fi
  m4_done "R314 ssh-add lists m4-e2e-key, sign/verify passes, the test private key is not on the workspace disk ($found)"
}

r317() {
  m4_need || return 0
  M4_PROBLEMS=""
  # Both channels are attached from R311.  Send nothing to the workspace for
  # more than the idle lifetime of the old shared connection.
  sleep 75
  run_cli_timeout 30 env exec "$M4_ENV" --json -- sh -c \
    'printf "protocol=https\nhost=127.0.0.1:8443\n\n" | /run/sysemble-tools/sysemble-guest credential get'
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -q 'password=\[credential:tok\]' || m4_add "credential get after 75 s has no tok mask: $(m4_show "$OUT" 300)"
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -qF "$M4_TOKEN" && m4_add "credential get after 75 s contains the token"
  run_cli_timeout 30 env exec "$M4_ENV" --json -- ssh-add -l
  [ "$RC" -eq 0 ] || m4_add "ssh-add after 75 s rc=$RC $(m4_show "$OUT" 300)"
  jq -r '.data.stdout' "$OUT" | grep -q m4-e2e-key || m4_add "ssh-add after 75 s does not list the key"
  m4_done "R317 after 75 s idle, the token helper and the key agent still answer"
}

r315() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 60 credential detach "$M4_ENV" --name tok --json
  [ "$RC" -eq 0 ] || m4_add "detach tok rc=$RC $(m4_show "$OUT")"
  run_cli_timeout 60 credential detach "$M4_ENV" --name key --json
  [ "$RC" -eq 0 ] || m4_add "detach key rc=$RC $(m4_show "$OUT")"
  run_cli_timeout 120 env exec "$M4_ENV" --json -- sh -c 'rm -rf /tmp/m4c; GIT_TERMINAL_PROMPT=0 git -c http.sslVerify=false clone https://127.0.0.1:8443/r.git /tmp/m4c'
  [ "$RC" -ne 0 ] || m4_add "clone still succeeds after detach"
  run_cli_timeout 30 env exec "$M4_ENV" --json -- ssh-add -l
  [ "$RC" -ne 0 ] || m4_add "ssh-add still lists a key after detach"
  run_cli_timeout 30 env exec "$M4_ENV" --json -- sh -c 'printf "protocol=https\nhost=127.0.0.1:8443\n\n" | /run/sysemble-tools/sysemble-guest credential get'
  [ -z "$(jqr '.data.stdout' "$OUT")" ] || m4_add "credential get still answers after detach"
  run_cli_timeout 60 credential attach "$M4_ENV" --name tok --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "reattach tok code=$(m4_code)"
  local job; job=$(m4_job_from)
  [ -n "$job" ] || { m4_add "reattach tok has no details.job"; m4_done "R315"; return 0; }
  [ "$(m4_gate_from)" = credential ] || m4_add "reattach tok details.gate=$(m4_gate_from), expected credential"
  m4_next_ok || m4_add "reattach tok next does not start with 'sysemble job wait '"
  m4_user approval.decide "{\"job\":\"$job\",\"decision\":\"approve\"}" >/dev/null
  run_cli_timeout 120 job wait --timeout 120 "$job" --json
  run_cli_timeout 120 env down "$M4_ENV" --json
  [ "$RC" -eq 0 ] || m4_add "env down before restart rc=$RC $(m4_show "$OUT")"
  sleep 1
  run_cli_timeout 30 credential list --json
  [ "$(m4_jq --arg n tok '.data.credentials[] | select(.name == $n) | .attached_to | length' "$OUT")" = 0 ] || m4_add "tok is still attached after env down"
  run_cli_timeout 330 env up --name "$M4_ENV" --repo "$M4_REPO" --network off --wait=300 --json
  [ "$RC" -eq 0 ] || m4_add "m4e2e restart rc=$RC $(m4_show "$OUT")"
  sleep 1
  run_cli_timeout 30 credential list --json
  [ "$(m4_jq --arg n tok '.data.credentials[] | select(.name == $n) | .attached_to | length' "$OUT")" = 0 ] || m4_add "tok still attached after down/up"
  run_cli_timeout 30 env exec "$M4_ENV" --json -- sh -c 'echo "${SYSEMBLE_CREDENTIAL_SOCK:-}"; test ! -e /tmp/sysemble/credential.sock'
  [ "$RC" -eq 0 ] || m4_add "credential socket is still present after restart"
  m4_done "R315 detaching disables clone, agent and helper; a stopped/started workspace does not bring them back"
}

r316() {
  m4_need || return 0
  M4_PROBLEMS=""
  run_cli_timeout 60 credential attach "$M4_ENV" --name tok --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || m4_add "reattach tok code=$(m4_code)"
  local job; job=$(m4_job_from)
  [ -n "$job" ] || { m4_add "R316 reattach has no details.job"; m4_done "R316"; return 0; }
  [ "$(m4_gate_from)" = credential ] || m4_add "R316 reattach details.gate=$(m4_gate_from), expected credential"
  m4_next_ok || m4_add "R316 reattach next does not start with 'sysemble job wait '"
  m4_user approval.decide "{\"job\":\"$job\",\"decision\":\"approve\"}" >/dev/null
  run_cli_timeout 120 job wait --timeout 120 "$job" --json
  local bad
  bad=$(m4_raw credential.rm '{"name":"tok"}' "$M4_SESSION" agent)
  [ "$(m4_value "$bad" '.error.code // empty')" = SYSEMBLE_USER_IN_CONTROL ] || m4_add "socket agent credential.rm not refused"
  bad=$(m4_raw credential.rm '{"name":"tok"}' "$M4_SESSION" user)
  [ "$(m4_value "$bad" '.error.code // empty')" = SYSEMBLE_USER_IN_CONTROL ] || m4_add "socket user credential.rm not refused"
  local removed; removed=$(m4_user credential.rm '{"name":"tok"}')
  [ "$(m4_value "$removed" '.result.detached_from[0] // empty')" = "$M4_ENV" ] || m4_add "credential.rm detached_from=$(m4_value "$removed" '.result.detached_from | join(",")')"
  run_cli_timeout 30 credential list --json
  [ "$(jqr '[.data.credentials[] | select(.name == "tok")] | length' "$OUT")" = 0 ] || m4_add "tok still listed after rm"
  run_cli_timeout 30 env exec "$M4_ENV" --json -- sh -c 'printf "protocol=https\nhost=127.0.0.1:8443\n\n" | /run/sysemble-tools/sysemble-guest credential get'
  [ -z "$(jqr '.data.stdout' "$OUT")" ] || m4_add "credential get answers after rm"
  run_cli_timeout 120 env rm "$M4_ENV" --json
  # With the reviewed checkpoint retained, env.rm archives rather than removes
  # the workspace; the rm gate only covers whole removal (M4 Q4).
  [ "$RC" -eq 0 ] || m4_add "final env rm rc=$RC $(m4_show "$OUT" 400)"
  [ "$(jqr '.data.archived' "$OUT")" = true ] || m4_add "final env.rm did not archive"
  m4_done "R316 credential.rm is user-only, detached_from is m4e2e, tok disappears, final rm archives the reviewed workspace"
}

# --------------------------------------------------------- targets (R320/R321)

# R200 leaves its materials in M3_REPO.  Do not guess a path: the cloud image
# and the server seed are the files r200 checked.
m4_m3_ready() {
  [ -n "${M3_REPO:-}" ] || return 1
  [ -f "$M3_REPO/out/cloud.qcow2" ] || return 1
  [ -f "$M3_REPO/out/server-seed.img" ] || return 1
  [ -f "$M3_REPO/out/keys/id_ed25519" ] || return 1
  [ -f "$M3_REPO/tools/e2e/fixtures/m3/targets/server.yaml" ] || return 1
  return 0
}

m4_copy_m3() {
  mkdir -p "$M4_REPO/out" "$M4_REPO/m3/targets" || return 1
  cp -cR "$M3_REPO/out/." "$M4_REPO/out/" 2>/dev/null \
    || cp -R "$M3_REPO/out/." "$M4_REPO/out/" || return 1
  cp -R "$M3_REPO/tools/e2e/fixtures/m3/targets/." "$M4_REPO/m3/targets/" || return 1
  return 0
}

m4_attach_to_t() { # name
  run_cli_timeout 60 credential attach "$M4_T_ENV" --name "$1" --json
  [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || { m4_add "attach $1 code=$(m4_code)"; return 1; }
  local job; job=$(m4_job_from)
  [ -n "$job" ] || { m4_add "attach $1 has no details.job"; return 1; }
  [ "$(m4_gate_from)" = credential ] || m4_add "attach $1 details.gate=$(m4_gate_from)"
  m4_next_ok || m4_add "attach $1 next does not start with 'sysemble job wait '"
  m4_user approval.decide "{\"job\":\"$job\",\"decision\":\"approve\"}" >/dev/null
  run_cli_timeout 120 job wait --timeout 120 "$job" --json
  [ "$(jqr '.data.result.attached' "$OUT")" = true ] || { m4_add "attach $1 did not attach"; return 1; }
  return 0
}

# The workspace with the M3 materials, nothing in it yet: all R322 needs.
m4_t_workspace() {
  [ "$M4_T_UP" -eq 1 ] && return 0
  if ! m4_m3_ready; then
    skip "the M3 segment materials were not present in this run"
    return 1
  fi
  if ! m4_copy_m3; then
    m4_add "could not copy the M3 materials into $M4_REPO"
    return 1
  fi
  run_cli_timeout 330 env up --name "$M4_T_ENV" --repo "$M4_REPO" --network off --wait=300 --json
  if [ "$RC" -ne 0 ]; then m4_add "env up $M4_T_ENV rc=$RC $(m4_show "$OUT")"; return 1; fi
  M4_T_UP=1
  return 0
}

# The workspace, its target and both credentials attached: R320, R321.
m4_t_setup() {
  [ "$M4_T_READY" -eq 1 ] && return 0
  m4_t_workspace || return 1
  run_cli_timeout 60 net list "$M4_T_ENV" --json
  if ! jqr '.data.networks[]?.net' "$OUT" | grep -qx lan; then
    run_cli_timeout 60 net create "$M4_T_ENV" lan --subnet 10.80.0.0/24 --attach --json
    if [ "$RC" -ne 0 ]; then m4_add "net create lan rc=$RC $(m4_show "$OUT")"; return 1; fi
  fi
  run_cli_timeout 600 target up "$M4_T_ENV" --name "$M4_T_NAME" \
    --file m3/targets/server.yaml --json
  if [ "$RC" -ne 0 ]; then m4_add "target up rc=$RC $(m4_show "$OUT")"; return 1; fi
  run_cli_timeout 330 target wait "$M4_T_ENV" --name "$M4_T_NAME" --stage login --timeout 300 --json
  if [ "$RC" -ne 0 ]; then m4_add "target wait login rc=$RC $(m4_show "$OUT")"; return 1; fi
  M4_T_ADDR=10.80.0.2
  # The target's sshd authorizes only the test public key.  Write it now,
  # while the target's management channel is known good; R321 only checks
  # the workspace agent against that target.
  local pub; pub=$(cat "$M4_KEY_PUB")
  run_cli_timeout 60 target exec "$M4_T_ENV" --name "$M4_T_NAME" --json -- sh -c \
    "mkdir -p ~/.ssh; chmod 700 ~/.ssh; touch ~/.ssh/authorized_keys; grep -qxF '$pub' ~/.ssh/authorized_keys || printf '%s\n' '$pub' >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys"
  if [ "$RC" -ne 0 ]; then m4_add "writing target authorized_keys rc=$RC $(m4_show "$OUT" 400)"; return 1; fi
  M4_TOK2=$(m4_new_token)
  local frame
  frame=$(m4_user credential.add "{\"name\":\"tok2\",\"kind\":\"token\",\"hosts\":[\"127.0.0.1:8443\"],\"value\":\"$M4_TOK2\",\"auth\":\"device_owner\"}")
  [ "$(m4_value "$frame" '.result.name // empty')" = "tok2" ] || { m4_add "credential.add tok2 failed"; return 1; }
  m4_attach_to_t tok2 || return 1
  m4_attach_to_t key || return 1
  M4_T_READY=1
  return 0
}

m4_t_cleanup() {
  [ "$M4_T_UP" -eq 1 ] || return 0
  run_cli_timeout 120 target down "$M4_T_ENV" --name "$M4_T_NAME" --json >/dev/null 2>&1 || true
  run_cli_timeout 120 env rm "$M4_T_ENV" --json
  if [ "$(m4_code)" = SYSEMBLE_APPROVAL_REQUIRED ]; then
    local job; job=$(m4_job_from)
    [ -n "$job" ] || return 0
    [ "$(m4_gate_from)" = rm ] || m4_add "cleanup env.rm details.gate=$(m4_gate_from)"
    m4_next_ok || m4_add "cleanup env.rm next does not start with 'sysemble job wait '"
    m4_user approval.decide "{\"job\":\"$job\",\"decision\":\"approve\"}" >/dev/null
    run_cli_timeout 330 job wait --timeout 300 "$job" --json >/dev/null 2>&1 || true
  fi
  run_cli_timeout 60 net rm "$M4_T_ENV" lan --json >/dev/null 2>&1 || true
  M4_T_READY=0
  M4_T_UP=0
}

r320() {
  m4_need || return 0
  M4_PROBLEMS=""
  if ! m4_m3_ready; then
    skip "R320: the M3 segment materials were not present in this run"
    return 0
  fi
  if ! m4_t_setup; then m4_done ""; return 0; fi
  # The workspace writes the value into /work without going through the
  # answer; target copy carries the file into the target.
  run_cli_timeout 60 env exec "$M4_T_ENV" --json -- sh -c \
    'printf "protocol=https\nhost=127.0.0.1:8443\n\n" | /run/sysemble-tools/sysemble-guest credential get >/work/m4/token'
  [ "$RC" -eq 0 ] || m4_add "writing the token in /work rc=$RC $(m4_show "$OUT" 400)"
  run_cli_timeout 60 target copy "$M4_T_ENV" --name "$M4_T_NAME" --src m4/token --to /tmp/m4-token --json
  [ "$RC" -eq 0 ] || m4_add "target copy into target rc=$RC $(m4_show "$OUT" 400)"
  run_cli_timeout 60 target exec "$M4_T_ENV" --name "$M4_T_NAME" --json -- sh -c 'cat /tmp/m4-token'
  [ "$RC" -eq 0 ] || m4_add "target exec token rc=$RC $(m4_show "$OUT" 400)"
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -qF "$M4_TOK2" && m4_add "target exec output contains the token"
  printf '%s' "$(jqr '.data.stdout' "$OUT")" | grep -q "\[credential:tok2\]" || m4_add "target exec output has no tok2 mask"
  run_cli_timeout 60 target exec "$M4_T_ENV" --name "$M4_T_NAME" --json -- sh -c 'sudo -n sh -c "cat /tmp/m4-token > /dev/ttyS0"'
  [ "$RC" -eq 0 ] || m4_add "target serial write rc=$RC $(m4_show "$OUT" 400)"
  run_cli_timeout 60 target serial "$M4_T_ENV" --name "$M4_T_NAME" --tail 100 --json
  printf '%s' "$(jqr '.data.text // .data.serial // empty' "$OUT")" | grep -qF "$M4_TOK2" && m4_add "target serial contains the token"
  printf '%s' "$(jqr '.data.text // .data.serial // empty' "$OUT")" | grep -q "\[credential:tok2\]" || m4_add "target serial has no tok2 mask"
  # A check copies the value out under a filename containing it.  The
  # template lives in fixtures/m4 and gets the real value here.
  sed "s/__TOKEN__/$M4_TOK2/g" "$M4_FIX/r320-check.yaml" > "$M4_REPO/m4/r320.yaml"
  run_cli_timeout 900 verify "$M4_T_ENV" --file m4/r320.yaml --wait=890 --json
  [ "$RC" -eq 0 ] || m4_add "verify rc=$RC $(m4_show "$OUT" 500)"
  local ev; ev=$(jqr '.data.result.evidence // empty' "$OUT")
  [ -n "$ev" ] || { m4_add "verify has no evidence"; m4_done ""; return 0; }
  local dir="$SYSEMBLE_HOME/evidence/$ev"
  [ -d "$dir" ] || { m4_add "evidence directory $dir is missing"; m4_done ""; return 0; }
  local names contents
  names=$(find "$dir" -type f -print | grep -F "$M4_TOK2" || true)
  [ -z "$names" ] || m4_add "evidence file name contains the token: $names"
  contents=$(grep -rlF -- "$M4_TOK2" "$dir" 2>/dev/null | head -10 || true)
  [ -z "$contents" ] || m4_add "evidence content contains the token: $contents"
  grep -qF "$M4_TOK2" "$dir/manifest.json" 2>/dev/null && m4_add "manifest contains the token"
  jq -r '.limitations[]?' "$dir/manifest.json" 2>/dev/null | grep -qi mask || m4_add "manifest limitations do not mention masking"
  m4_done "R320 the target answer and serial are masked, and the sealed evidence name/content/manifest are clean"
}

r321() {
  m4_need || return 0
  M4_PROBLEMS=""
  if [ "$M4_T_READY" -ne 1 ]; then
    if ! m4_m3_ready; then
      skip "R321: the M3 segment materials were not present in this run"
      return 0
    fi
    m4_t_setup || { m4_done ""; return 0; }
  fi
  local pub; pub=$(cat "$M4_KEY_PUB")
  # The target's sshd needs a moment to be reachable after login; 20 attempts
  # of 2 s, with 1 s between, bound this at about 60 s.
  local attempt ok=0
  for attempt in $(seq 1 20); do
    run_cli_timeout 20 env exec "$M4_T_ENV" --json -- sh -c       "ssh -p 2222 -o StrictHostKeyChecking=no -o BatchMode=yes -o ConnectTimeout=3 m3@127.0.0.1 true"
    [ "$RC" -eq 0 ] && { ok=1; break; }
    sleep 1
  done
  [ "$ok" -eq 1 ] || m4_add "agent ssh to target failed: $(m4_show "$OUT" 500)"
  # Now that the agent has reached it, make the target key-only.
  run_cli_timeout 60 target exec "$M4_T_ENV" --name "$M4_T_NAME" --json -- sh -c     "printf '%s\n' '$pub' > ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys"
  [ "$RC" -eq 0 ] || m4_add "making the target key-only rc=$RC $(m4_show "$OUT" 400)"
  run_cli_timeout 20 env exec "$M4_T_ENV" --json -- sh -c     "ssh -p 2222 -o StrictHostKeyChecking=no -o BatchMode=yes -o ConnectTimeout=3 m3@127.0.0.1 true"
  [ "$RC" -eq 0 ] || m4_add "agent ssh after key-only rc=$RC $(m4_show "$OUT" 400)"
  run_cli_timeout 60 credential detach "$M4_T_ENV" --name key --json
  [ "$RC" -eq 0 ] || m4_add "detach key rc=$RC $(m4_show "$OUT" 300)"
  run_cli_timeout 60 env exec "$M4_T_ENV" --json -- sh -c \
    "ssh -p 2222 -o StrictHostKeyChecking=no -o BatchMode=yes -o ConnectTimeout=3 m3@127.0.0.1 true"
  [ "$RC" -ne 0 ] || m4_add "ssh to target still succeeds after detaching key"
  m4_done "R321 the workspace SSH agent reaches a target-only sshd; detaching the key makes it fail"
}

r322() {
  # One verdict and three baseline checks on the test cloud image: several
  # minutes, so not on every push. Contract Q8 item 6 asks for it once, in
  # the acceptance record; --long repeats it.
  m4_long "R322" || return 0
  m4_need || return 0
  M4_PROBLEMS=""
  if ! m4_m3_ready; then
    m4_t_cleanup
    skip "R322: the M3 segment materials were not present in this run"
    return 0
  fi
  # Only the workspace: the verdict makes its own machines, and no
  # credential is needed (after R320/R321 the same workspace is used as is).
  if ! m4_t_workspace; then
    m4_t_cleanup
    m4_done ""
    return 0
  fi
  cp "$M4_FIX/r322-check.yaml" "$M4_REPO/m4/r322.yaml"
  run_cli_timeout 900 verify "$M4_T_ENV" --file m4/r322.yaml --baseline minimal --wait=890 --json
  local vrc=$RC
  cp "$OUT" "$M4_DIR/out/r322-verify.json" 2>/dev/null || true
  local job; job=$(jqr '.data.job // empty' "$OUT")
  [ "$vrc" -eq 0 ] || m4_add "R322 verify rc=$vrc $(m4_show "$OUT" 500)"
  if [ -n "$job" ]; then
    run_cli_timeout 60 baseline result "$job" --json
    cp "$OUT" "$M4_DIR/out/r322-baseline.json" 2>/dev/null || true
    [ "$RC" -eq 0 ] || m4_add "baseline result rc=$RC $(m4_show "$OUT" 500)"
    # What the stock test image and the service under test give (contract
    # Q8 item 6, revision 5): all three judged; `login` and `world-writable`
    # pass; `listeners` fails with the one deviation `listeners:3`, and its
    # output names the service under test (8080) and neither 22 nor a
    # loopback address. Each address it lists is written out below.
    local result="$M4_DIR/out/r322-baseline.json" names undecided ids overall verdict name
    names=$(jq -r '[.data.checks[]?.name] | join(",")' "$result" 2>/dev/null)
    [ "$names" = "login,listeners,world-writable" ] || m4_add "baseline checks are [$names]"
    undecided=$(jq -c '[.data.checks[]? | select(.verdict == "inconclusive" or .evidence == null)]' "$result" 2>/dev/null)
    [ "$undecided" = "[]" ] || m4_add "baseline checks without a verdict: $undecided"
    for name in login world-writable; do
      verdict=$(jq -r --arg n "$name" '.data.checks[]? | select(.name == $n) | .verdict' "$result" 2>/dev/null)
      [ "$verdict" = pass ] || m4_add "$name is '$verdict', expected pass"
    done
    ids=$(jq -r '[.data.deviations[]?.id] | join(",")' "$result" 2>/dev/null)
    [ "$ids" = "listeners:3" ] || m4_add "deviations are [$ids], expected [listeners:3]: $(jq -c '.data.deviations // []' "$result" 2>/dev/null | head -c 1200)"
    overall=$(jqr '.data.overall // empty' "$result")
    [ "$overall" = fail ] || m4_add "overall=$overall with an unwaived failing deviation"
    local listening="" lev
    lev=$(jq -r '.data.checks[]? | select(.name == "listeners") | .evidence // empty' "$result" 2>/dev/null)
    if [ -n "$lev" ] && [ -f "$SYSEMBLE_HOME/evidence/$lev/steps/3/stdout" ]; then
      cp "$SYSEMBLE_HOME/evidence/$lev/steps/3/stdout" "$M4_DIR/out/r322-listeners.txt" 2>/dev/null || true
      listening=$(tr '\n' ' ' < "$SYSEMBLE_HOME/evidence/$lev/steps/3/stdout")
      grep -q ':8080$' "$SYSEMBLE_HOME/evidence/$lev/steps/3/stdout" || m4_add "listeners does not name the service on 8080: [$listening]"
      ! grep -q ':22$' "$SYSEMBLE_HOME/evidence/$lev/steps/3/stdout" || m4_add "listeners names 22: [$listening]"
      ! grep -Eq '^(127\.|\[::1\]|\[::ffff:127\.)' "$SYSEMBLE_HOME/evidence/$lev/steps/3/stdout" || m4_add "listeners names a loopback address: [$listening]"
    else
      m4_add "the output of listeners step 3 is not in evidence '$lev'"
    fi
    local evdir ev
    for ev in $(jq -r '.data.checks[]?.evidence // empty' "$result" 2>/dev/null); do
      evdir="$SYSEMBLE_HOME/evidence/$ev"
      [ -d "$evdir" ] || { m4_add "baseline evidence $ev is missing"; continue; }
      jq -r '.protection // empty' "$evdir/manifest.json" 2>/dev/null | grep -qx sealed || m4_add "baseline evidence $ev is not sealed"
      jq -r '.limitations[]?' "$evdir/manifest.json" 2>/dev/null | head -5
    done
  else
    m4_add "R322 verify produced no job: $(m4_show "$OUT" 500)"
  fi
  m4_t_cleanup
  m4_done "R322 minimal on the test image: login and world-writable pass; listeners:3 is the one deviation, listening outside loopback: [${listening:-}]; evidence sealed"
}

# ---------------------------------------------------------------- the run

m4_check() {
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP))
  check "$@"
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

m4_wanted() {
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in *,R3[0-9][0-9],*) return 0 ;; esac
  return 1
}

m4_segment_run() {
  m4_wanted || return 0
  printf '\n--- M4 segment (contract M4 Q15) ---\n'
  local started; started=$(now_ms)
  ID=R300; r300
  m4_check R301 "approval waits across restart" r301
  m4_check R302 "policy changed outside" r302
  m4_check R303 "approved network up" r303
  m4_check R304 "rm approval, deny and approve" r304
  m4_check R305 "takeover beats an approved rm" r305
  m4_check R306 "review confirmation" r306
  m4_check R310 "credentials registered by the user" r310
  m4_check R311 "credential attachment waits" r311
  m4_check R312 "HTTPS token clone" r312
  m4_check R313 "masking in exec, run and detached logs" r313
  m4_check R314 "SSH key in the workspace" r314
  m4_check R317 "idle 75 s keeps both channels" r317
  m4_check R315 "detach and restart" r315
  m4_check R316 "credential deletion" r316
  m4_check R320 "target output is masked" r320
  m4_check R321 "SSH key reaches a target-only service" r321
  m4_check R322 "the minimal baseline" r322
  # Without --long R322 does not run and so does not remove the workspace
  # R320/R321 left; nothing of it may outlive the segment.
  m4_t_cleanup >/dev/null 2>&1 || true
  m4_end
  M4_SECONDS=$(( ($(now_ms) - started) / 1000 ))
  printf 'M4 segment took %s s\n' "$M4_SECONDS"
}
