# The EV segment of runtime_real.sh: evidence that leaves the app (design
# 0032). Checks R780-R789. Nothing comes on the screen. Sourced after the MV
# segment; it uses the MP segment's image and helpers.
#
# The segment has a workspace of its own and one real sealed verdict on a
# peer target, or, where the host has none yet, on the workspace's own state.
# The check is written to fail in its last step, so that every format has a
# failure to show. The rest works on the exported folder with the standalone
# verifier, ssh-keygen, the host's SHA-256 program and python3.
#
# `--only EV` runs all of it; the setup runs whenever one of its checks does.

EV_ENV=""
EV_DIR=""
EV_REPO=""
EV_READY=0
EV_ID=""
EV_JOB=""
EV_PROBLEMS=""
EV_COPY=""
EV_COPIES=0
EV_SESSION="ev"
EV_VERIFY="${E2E_VERIFY:-$ROOT/target/debug/sysemble-verify}"

ev_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
ev_add() { EV_PROBLEMS="$EV_PROBLEMS $*;"; }
ev_value() { jqr "$1" "$OUT" 2>/dev/null; }
ev_code() { ev_value '.error.code // empty'; }
ev_done() {
  if [ -z "$EV_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    fail "$EV_PROBLEMS"
  fi
}
ev_need() {
  EV_PROBLEMS=""
  [ "$EV_READY" -eq 1 ] && return 0
  skip "the EV setup (R780) did not go through"
  return 1
}

# One request as the app's user, its last frame in $OUT.
ev_user() { # method params
  CLI_SEQ=$((CLI_SEQ + 1))
  OUT="$TMP/evidence/cli-$CLI_SEQ.out"
  socket_call "$1" "$2" "$EV_SESSION" user >"$OUT" 2>"$TMP/evidence/cli-$CLI_SEQ.err"
  RC=$?
}

# The verifier's exit code is what counts; what it said is kept.
ev_verifies() { # expected-exit what dir [option...]
  local expected=$1 what=$2 rc
  shift 2
  "$EV_VERIFY" "$@" --lang en >"$EV_DIR/verify.out" 2>&1
  rc=$?
  [ "$rc" -eq "$expected" ] || ev_add "$what: the verifier ended with $rc, expected $expected: $(ev_show "$EV_DIR/verify.out" 400)"
}
ev_said() { # text
  grep -qF -- "$1" "$EV_DIR/verify.out" || ev_add "the verifier did not say \"$1\": $(ev_show "$EV_DIR/verify.out" 400)"
}

# The bundle that most checks look at, made once.
ev_bundle() {
  [ -f "$EV_DIR/out/bundle/MANIFEST.sha256" ] && return 0
  run_cli_timeout 120 evidence export "$EV_ID" --out "$EV_DIR/out/bundle" --json
  [ "$RC" -eq 0 ] && return 0
  ev_add "evidence export rc=$RC $(ev_code): $(ev_show "$OUT" 400)"
  return 1
}
# A copy of it of one's own, in $EV_COPY.
ev_copy() {
  EV_COPIES=$((EV_COPIES + 1))
  EV_COPY="$EV_DIR/out/copy-$EV_COPIES"
  cp -R "$EV_DIR/out/bundle" "$EV_COPY"
}
ev_key() { # name comment
  [ -f "$EV_DIR/keys/$1" ] || ssh-keygen -q -t ed25519 -N '' -C "$2" -f "$EV_DIR/keys/$1"
}

ev_begin() {
  host_stop
  local suffix
  suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  EV_ENV="ev-$suffix"
  EV_DIR="$TMP/ev"
  EV_REPO="$EV_DIR/repo"
  mkdir -p "$EV_DIR/home/images" "$EV_REPO/mp" "$EV_DIR/out" "$EV_DIR/keys" || return 1
  chmod 700 "$EV_DIR/keys"
  # The MP segment is over; its helpers now work on this workspace.
  MP_ENV=$EV_ENV
  MP_DIR=$EV_DIR
  MP_REPO=$EV_REPO
  MP_SESSION=$EV_SESSION
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  export SYSEMBLE_HOME="$EV_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$EV_ENV" --repo "$EV_REPO" --cpus 2 --memory-mb 2048 --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(ev_value '.data.result.state')" = ready ]
}

ev_end() {
  if [ -n "$EV_ENV" ] && [ -n "$HOST_PID" ]; then
    run_cli_timeout 120 env rm "$EV_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$EV_DIR" ] && chmod -R u+w "$EV_DIR/home/evidence" "$EV_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

r780() {
  ID=R780
  if [ ! -x "$EV_VERIFY" ]; then
    ( cd "$ROOT" && cargo build --offline -p sysemble-verify ) >"$TMP/evidence/build-verify.log" 2>&1 || true
  fi
  [ -x "$EV_VERIFY" ] || { fail "there is no sysemble-verify at $EV_VERIFY"; return 0; }
  if ! ev_begin; then fail "a workspace for the EV segment did not start: $(ev_show "$OUT" 300) $(ev_show "$HOST_LOG" 300)"; return 0; fi
  local judged
  if [ "$HOST_PEERS" -eq 1 ]; then
    if ! mp_material; then fail "the arm64 image: ${MP_WHY:-unknown}"; return 0; fi
    ev_peer_check
    judged="a peer target"
  else
    ev_state_check
    judged="its own state"
  fi
  run_cli_timeout 30 verify "$EV_ENV" --file mp/check-out.yaml --json
  local job; job=$(ev_value '.data.job // empty')
  [ -n "$job" ] || { fail "the verdict did not start rc=$RC $(ev_code): $(ev_show "$OUT" 400)"; return 0; }
  wait_job_terminal "$job" 600 >/dev/null || true
  run_cli_timeout 30 job status "$job" --json
  EV_ID=$(ev_value '.data.result.evidence // empty')
  if [ -z "$EV_ID" ] || [ "$(ev_value '.data.result.verdict')" != fail ]; then
    fail "the verdict left no evidence of a failure: $(ev_show "$OUT" 600)"
    return 0
  fi
  EV_READY=1
  pass "sealed verdict of $EV_ENV on $judged failed as written; evidence $EV_ID"
}

# Four steps each, of which the last fails.
ev_peer_check() {
  cat >"$EV_REPO/mp/peer-out.yaml" <<'TARGET'
apiVersion: sysemble.dev/target/v1
image: mp/debian.raw
arch: aarch64
backend: peer
cpus: 2
memory_mb: 2048
TARGET
  cat >"$EV_REPO/mp/check-out.yaml" <<'CHECK'
apiVersion: sysemble.dev/check/v1
target: mp/peer-out.yaml
security_baseline: {id: ev-never-printed, title: "The console prints a line that nothing prints", level: warning}
steps:
  - boot: {}
  - wait: {stage: login, timeout: 180}
  - assert: {stage: login}
  - assert: {serial: "NEVER-PRINTED-BY-THE-EV-TARGET"}
CHECK
}
ev_state_check() {
  cat >"$EV_REPO/mp/state-out.yaml" <<TARGET
apiVersion: sysemble.dev/target/v1
backend: workspace
image: checkpoint
arch: $GUEST_ARCH
cpus: 2
memory_mb: 2048
TARGET
  cat >"$EV_REPO/mp/check-out.yaml" <<'CHECK'
apiVersion: sysemble.dev/check/v1
target: mp/state-out.yaml
security_baseline: {id: ev-never-printed, title: "The console prints a line that nothing prints", level: warning}
steps:
  - boot: {}
  - assert: {exec: "systemctl is-system-running --wait >/dev/null 2>&1; true", timeout: 180}
  - assert: {exec: "test $(id -u root) = 0"}
  - assert: {exec: "sudo -n dmesg | grep NEVER-PRINTED-BY-THE-EV-TARGET"}
CHECK
}

r781() {
  ev_need || return 0
  if ev_bundle; then
    local dir="$EV_DIR/out/bundle" name
    for name in report.html verdict.json history.jsonl MANIFEST.sha256 evidence/manifest.json evidence/check.yaml; do
      [ -s "$dir/$name" ] || ev_add "no $name in the bundle"
    done
    cmp -s "$dir/evidence/check.yaml" "$EV_REPO/mp/check-out.yaml" || ev_add "the check file in the bundle is another"
    [ "$(jqr '"\(.format) \(.evidence) \(.verdict) \(.machine.workspace)"' "$dir/verdict.json")" = "sysemble.dev/evidence-bundle/v1 $EV_ID fail $EV_ENV" ] \
      || ev_add "verdict.json says $(jq -c '{format, evidence, verdict, machine}' "$dir/verdict.json" 2>/dev/null | head -c 400)"
    ( cd "$dir" && $SHA256 -c MANIFEST.sha256 ) >"$EV_DIR/shasum.out" 2>&1 \
      || ev_add "$SHA256 does not accept the manifest: $(ev_show "$EV_DIR/shasum.out")"
    grep -Eqi '<script|https?://|<img|<link' "$dir/report.html" && ev_add "the report loads something or has a script"
    run_cli_timeout 60 evidence verify --json
    [ "$RC" -eq 0 ] || ev_add "the runtime's own evidence does not verify after the export: $(ev_show "$OUT")"
  fi
  ev_done "bundle of $EV_ID: its files are there, $SHA256 accepts the manifest, the report stands alone"
}

r782() {
  ev_need || return 0
  if ev_bundle; then
    # On a copy, and without the runtime's environment around it.
    ev_copy
    ( cd / && env -i PATH="$PATH" "$EV_VERIFY" "$EV_COPY" ) >"$EV_DIR/verify.out" 2>&1 \
      || ev_add "a copy without the runtime's environment does not verify"
    ev_said "Everything holds."
  fi
  ev_done "the standalone verifier accepts a copy of the bundle, without the runtime's environment"
}

r783() {
  ev_need || return 0
  if ev_bundle; then
    local log
    log=$(cd "$EV_DIR/out/bundle" && find evidence -name '*.log' -type f | head -1)
    [ -n "$log" ] || log=evidence/target.yaml
    ev_copy
    printf 'NEVER-PRINTED-BY-THE-EV-TARGET\n' >>"$EV_COPY/$log"
    ev_verifies 1 "a changed transcript" "$EV_COPY"; ev_said "$log is not the file"
    ev_copy
    mv "$EV_COPY/$log" "$EV_DIR/taken-out"
    ev_verifies 1 "a removed file" "$EV_COPY"; ev_said "$log is missing"
    ev_copy
    : >"$EV_COPY/evidence/extra"
    ev_verifies 1 "an added file" "$EV_COPY"; ev_said "evidence/extra was added"
    # The verdict turned round, with the manifest made to match.
    ev_copy
    jq '.verdict = "pass"' "$EV_DIR/out/bundle/verdict.json" >"$EV_COPY/verdict.json"
    ev_relist verdict.json
    ev_verifies 1 "a verdict turned round" "$EV_COPY"; ev_said "does not agree with the evidence: verdict"
  fi
  ev_done "a changed, a removed and an added file and a verdict turned round are all found"
}
# Give one file of $EV_COPY its new digest in the copy's manifest.
ev_relist() { # file
  local digest
  digest=$($SHA256 "$EV_COPY/$1" | cut -d' ' -f1)
  sed "s#^[0-9a-f]*  $1\$#$digest  $1#" "$EV_DIR/out/bundle/MANIFEST.sha256" >"$EV_COPY/MANIFEST.sha256"
}

r784() {
  ev_need || return 0
  run_cli_timeout 60 evidence export "$EV_ID" --out "$EV_DIR/out/junit" --format junit --json
  [ "$RC" -eq 0 ] || ev_add "export rc=$RC $(ev_code): $(ev_show "$OUT" 400)"
  local said
  said=$(python3 - "$EV_DIR/out/junit/junit.xml" "$EV_ID" <<'PY' 2>&1
import sys
import xml.etree.ElementTree as tree
root = tree.parse(sys.argv[1]).getroot()
suites = root.findall("testsuite")
suite = suites[0]
cases = suite.findall("testcase")
found = {item.get("name"): item.get("value") for item in suite.iter("property")}
wrong = []
if root.tag != "testsuites" or len(suites) != 1:
    wrong.append("not one suite")
if len(cases) != 4 or suite.get("tests") != "4":
    wrong.append("%d cases" % len(cases))
if len(suite.findall("testcase/failure")) != 1 or suite.get("failures") != "1":
    wrong.append("not one failure")
if found.get("sysemble.evidence") != sys.argv[2]:
    wrong.append("evidence %s" % found.get("sysemble.evidence"))
print("; ".join(wrong))
PY
)
  [ -z "$said" ] || ev_add "junit.xml: $said"
  ev_done "junit.xml is well-formed: one suite, four cases, one failure, the evidence's id"
}

r785() {
  ev_need || return 0
  run_cli_timeout 60 evidence export "$EV_ID" --out "$EV_DIR/out/sarif" --format sarif --json
  [ "$RC" -eq 0 ] || ev_add "export rc=$RC $(ev_code): $(ev_show "$OUT" 400)"
  jq -e --arg env "$EV_ENV" '
    .version == "2.1.0" and (.runs | length) == 1
    and (.runs[0] | .tool.driver.rules[0].id == "ev-never-printed"
      and (.results | length) == 1
      and .results[0].ruleId == "ev-never-printed" and .results[0].level == "warning"
      and (.results[0].locations[0].logicalLocations[0].fullyQualifiedName | startswith($env)))' \
    "$EV_DIR/out/sarif/results.sarif" >/dev/null 2>&1 \
    || ev_add "results.sarif: $(ev_show "$EV_DIR/out/sarif/results.sarif" 600)"
  ev_done "results.sarif: version 2.1.0, one rule, one result with the machine as its place"
}

r786() {
  ev_need || return 0
  mkdir -p "$EV_DIR/out/full"
  printf 'mine\n' >"$EV_DIR/out/full/mine"
  local place
  for place in "$SYSEMBLE_HOME/evidence/out" "$EV_DIR/out/full"; do
    run_cli_timeout 60 evidence export "$EV_ID" --out "$place" --json
    [ "$(ev_code)" = SYSEMBLE_INVALID_ARGUMENT ] || ev_add "exporting to $place gave rc=$RC $(ev_code)"
  done
  [ ! -e "$SYSEMBLE_HOME/evidence/out" ] || ev_add "something was written into the runtime's directory"
  [ "$(cat "$EV_DIR/out/full/mine")" = mine ] || ev_add "a file that was there was changed"
  run_cli_timeout 60 evidence export "$EV_ID" --out "$EV_DIR/out/spanish" --lang es --json
  [ "$RC" -eq 0 ] || ev_add "a Spanish report rc=$RC $(ev_code): $(ev_show "$OUT")"
  grep -q 'Informe de verificación' "$EV_DIR/out/spanish/report.html" 2>/dev/null || ev_add "the report is not in Spanish"
  ev_done "no export into the runtime's directory or over files; a report in Spanish"
}

# Ask for the bundle to be signed with the throwaway key; the job that
# waits is in $EV_JOB.
ev_ask_to_sign() {
  [ -z "$EV_JOB" ] || return 0
  ev_bundle || return 1
  ev_key lab lab@example.invalid || { ev_add "no throwaway key"; return 1; }
  run_cli_timeout 60 evidence sign "$EV_DIR/out/bundle" --key "$EV_DIR/keys/lab.pub" --json
  [ "$(ev_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || ev_add "signing answered rc=$RC $(ev_code): $(ev_show "$OUT" 400)"
  EV_JOB=$(ev_value '.error.details.job // empty')
  [ -n "$EV_JOB" ]
}

r787() {
  ev_need || return 0
  if ev_ask_to_sign; then
    ev_user approval.decide "{\"job\":\"$EV_JOB\",\"decision\":\"approve\"}"
    [ "$(ev_code)" = SYSEMBLE_INVALID_ARGUMENT ] || ev_add "approved without the device owner: $(ev_show "$OUT")"
    [ ! -e "$EV_DIR/out/bundle/MANIFEST.sha256.sig" ] || ev_add "it was signed before it was approved"
  fi
  ev_done "signing waits for the user; an approval without the device owner's verification is refused"
}

r788() {
  ev_need || return 0
  if ev_ask_to_sign; then
    local dir="$EV_DIR/out/bundle"
    ev_user approval.decide "{\"job\":\"$EV_JOB\",\"decision\":\"approve\",\"auth\":\"device_owner\"}"
    [ -z "$(ev_code)" ] || ev_add "the approval was refused: $(ev_show "$OUT")"
    local state; state=$(wait_job_terminal "$EV_JOB" 60)
    [ "$state" = succeeded ] || ev_add "the signing ended as ${state:-nothing}"
    printf 'the-lab namespaces="sysemble-evidence" %s\n' "$(cut -d' ' -f1,2 "$EV_DIR/keys/lab.pub")" >"$EV_DIR/keys/signers"
    ev_verifies 0 "the signed bundle, own list" "$dir" --signers "$EV_DIR/keys/signers"
    ev_said "good signature by the-lab"
    ssh-keygen -Y verify -f "$dir/SIGNERS" -I lab@example.invalid -n sysemble-evidence \
      -s "$dir/MANIFEST.sha256.sig" <"$dir/MANIFEST.sha256" >"$EV_DIR/ssh.out" 2>&1 \
      || ev_add "ssh-keygen does not accept the signature: $(ev_show "$EV_DIR/ssh.out")"
    if grep -rq 'PRIVATE KEY' "$SYSEMBLE_HOME/oplog" "$SYSEMBLE_HOME/jobs" "$HOST_LOG" 2>/dev/null; then
      ev_add "a private key is in the runtime's records"
    fi
  fi
  ev_done "approved with the device owner's verification: signed with a throwaway key; the verifier and ssh-keygen accept it"
}

r789() {
  ev_need || return 0
  if [ ! -f "$EV_DIR/out/bundle/MANIFEST.sha256.sig" ]; then skip "needs the signed bundle of R788"; return 0; fi
  ev_copy
  printf ' \n' >>"$EV_COPY/report.html"
  ev_relist report.html
  ev_verifies 1 "a manifest edited after signing" "$EV_COPY"; ev_said "the signature does not verify"
  ev_key other other@example.invalid || ev_add "no second key"
  printf 'the-lab namespaces="sysemble-evidence" %s\n' "$(cut -d' ' -f1,2 "$EV_DIR/keys/other.pub")" >"$EV_DIR/keys/others"
  ev_verifies 1 "a signature by a key that is not on the list" "$EV_DIR/out/bundle" --signers "$EV_DIR/keys/others"
  local method rows
  for method in evidence.export evidence.sign; do
    run_cli_timeout 60 history --method "$method" --json
    rows=$(ev_value "[.data.records[]? | select(.result == \"ok\" and .target == \"$EV_ID\")] | length")
    [ "${rows:-0}" -ge 1 ] 2>/dev/null || ev_add "no history row of $method: $(ev_show "$OUT" 400)"
  done
  ev_done "an edit after signing and a key that is not on the reader's list are found; the export and the signature are in the history"
}

ev_check() {
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP))
  if [ "$ONLY_SET" -eq 1 ] && [[ ",$ONLY," == *",EV,"* ]]; then
    ID=$1
    "$3"
  else
    check "$@"
  fi
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

ev_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,EV,*|*,R78[0-9],*) return 0 ;;
  esac
  return 1
}

ev_segment_run() {
  ev_wanted || return 0
  printf '\n--- EV segment (evidence that leaves the app, 0032) ---\n'
  local started; started=$(now_ms)
  r780
  printf '     %-4s took %s s\n' R780 "$(( ($(now_ms) - started) / 1000 ))"
  ev_check R781 "the exported bundle" r781
  ev_check R782 "the standalone verifier" r782
  ev_check R783 "tampering is found" r783
  ev_check R784 "JUnit" r784
  ev_check R785 "SARIF" r785
  ev_check R786 "where an export may go" r786
  ev_check R787 "signing is asked for" r787
  ev_check R788 "signed and verified" r788
  ev_check R789 "after signing" r789
  ev_end
  printf 'EV segment took %s s\n' "$(( ($(now_ms) - started) / 1000 ))"
}
