# The second step of the second package of peer targets (docs/plan/
# MP2b-contract.md): `copy`, `assert exec` and `assert file_sha256` in a
# sealed verdict, done by a checker machine. Checks R530-R539, run by the MP
# segment (mp_segment.sh) in its workspace, before it is taken down; what
# they use of it is `mp_*` and the verdict image of R500 (mp/verdict.raw: a
# key for root, a password account `mp`, `MP-SSH-READY` on the serial port).
#
# The checker's image is a build product (engine/vm/checker/build-checker.sh):
# taken from SYSEMBLE_CHECKER_IMAGE_DIR, or engine/vm/checker/build. Without
# it R530 fails and the others are skipped.

MP2B_READY=0
MP2B_IMAGE=""
MP2B_WHY=""
MP2B_PASS_EV=""
MP2B_SHA=""
MP2B_NETWORK='virtio-net, internal link to the checker only'

mp2b_need() {
  mp_need_verdict || return 1
  [ "$MP2B_READY" -eq 1 ] && return 0
  skip "the checker machine's image is not ready: ${MP2B_WHY:-R530 did not run}"
  return 1
}

# The helpers of the machines of a verdict: the checker's, the judged one's.
mp2b_checker_pids() { pgrep -f 'sysemble-vm serve --mode target.*/runners/[^/]*/checker/peer' 2>/dev/null; }
mp2b_judged_pids() { pgrep -f 'sysemble-vm serve --mode target.*/runners/[^/]*/peer' 2>/dev/null; }

mp2b_steps_said() {
  jq -c '{state:.data.state,verdict:.data.result.verdict,steps:[.data.result.runs[]?.steps[]?|.kind+":"+.verdict+"/"+(.reason // "-")+" "+((.detail // "")[0:120])]}' "$OUT" 2>/dev/null | head -c 700
}

# One verdict to its end: the exit code and the verdict expected.
mp2b_verify() { # file rc verdict
  run_cli_timeout 480 verify "$MP_ENV" --file "$1" --wait=420 --json
  [ "$RC" -eq "$2" ] || mp_add "$1: rc=$RC, expected $2 $(mp_code): $(mp_show "$OUT" 300)"
  [ "$(mp_value '.data.result.verdict')" = "$3" ] || mp_add "$1: expected $3: $(mp2b_steps_said)"
}

# Nothing of a verdict is left.
mp2b_torn_down() { # after-what
  local i=0
  while [ "$i" -lt 150 ]; do
    [ -z "$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)" ] && [ -z "$(mp2b_checker_pids)" ] \
      && [ -z "$(mp2b_judged_pids)" ] && [ -z "$(mp_sockets)" ] && return 0
    sleep 0.1
    i=$((i + 1))
  done
  mp_add "after $1: runners [$(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | tr '\n' ' ')], helpers [$(mp2b_checker_pids | tr '\n' ' ')$(mp2b_judged_pids | tr '\n' ' ')], sockets [$(mp_sockets | tr '\n' ' ')]"
}

# Start a verdict that goes in once and then waits; its job in MP2B_JOB.
mp2b_hold() {
  cat >"$MP_REPO/mp/check-b-hold.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict-ssh.yaml
steps:
  - boot: {}
  - wait: {serial: "MP-SSH-READY", timeout: 180}
  - assert: {exec: "true"}
  - wait: {serial: "NEVER-SEEN-BY-A-PEER-VERDICT", timeout: 45}
  - assert: {exec: "true"}
EOF
  MP2B_JOB=""
  run_cli_timeout 30 verify "$MP_ENV" --file mp/check-b-hold.yaml --json
  MP2B_JOB=$(mp_value '.data.job')
  [ "$RC" -eq 0 ] && [ -n "$MP2B_JOB" ] || { mp_add "the held verdict did not start: $(mp_show "$OUT" 300)"; return 1; }
  mp_wait_progress "$MP2B_JOB" "verdict machine ready" 300 || { mp_add "the held verdict never was ready: $(mp_show "$OUT" 300)"; return 1; }
  local i=0
  while [ -z "$(mp2b_checker_pids)" ] && [ "$i" -lt 100 ]; do sleep 0.1; i=$((i + 1)); done
  [ -n "$(mp2b_checker_pids)" ] || { mp_add "no helper of a checker machine is running"; return 1; }
  return 0
}

mp2b_cancel_held() {
  [ -n "$MP2B_JOB" ] || return 0
  run_cli_timeout 60 job cancel "$MP2B_JOB" --json >/dev/null 2>&1 || true
  run_cli_timeout 150 job wait --timeout 120 "$MP2B_JOB" --json >/dev/null 2>&1 || true
}

# MP2b: the checker's image is there, is what its manifest says, and is where
# the runtime looks.
r530() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  local version; version=$(tr -d '[:space:]' <"$ROOT/engine/vm/checker/version")
  MP2B_IMAGE=${SYSEMBLE_CHECKER_IMAGE_DIR:-$ROOT/engine/vm/checker/build}
  local said
  if ! said=$(bash "$ROOT/engine/vm/checker/build-checker.sh" --verify "$MP2B_IMAGE" 2>&1); then
    MP2B_WHY=$(printf '%s' "$said" | head -c 300)
    fail "no checker image: $MP2B_WHY (build it with engine/vm/checker/build-checker.sh)"
    return 0
  fi
  local to="$SYSEMBLE_HOME/images/sysemble-checker-$version"
  mkdir -p "$to"
  cp "$MP2B_IMAGE/sysemble-checker.json" "$to/" || mp_add "cannot copy the manifest"
  cp -c "$MP2B_IMAGE/checker.img" "$to/" 2>/dev/null || cp "$MP2B_IMAGE/checker.img" "$to/" || mp_add "cannot copy the disk"

  python3 -c 'import random, sys; random.seed(530); open(sys.argv[1], "wb").write(random.randbytes(3000000))' "$MP_REPO/mp/b-tool.bin"
  MP2B_SHA=$(shasum -a 256 "$MP_REPO/mp/b-tool.bin" | awk '{print $1}')
  { cat "$MP_REPO/mp/peer-verdict.yaml"; printf 'network: ssh\naccess:\n  ssh:\n    user: mp\n    password: "%s"\n' "$MP_PASSWORD"; } >"$MP_REPO/mp/peer-verdict-pw.yaml"
  sed "s#password: \"$MP_PASSWORD\"#password: \"not-$MP_PASSWORD\"#" "$MP_REPO/mp/peer-verdict-pw.yaml" >"$MP_REPO/mp/peer-verdict-pw-wrong.yaml"
  cat >"$MP_REPO/mp/check-b-pass.yaml" <<EOF
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict-ssh.yaml
steps:
  - boot: {}
  - wait: {serial: "MP-SSH-READY", timeout: 180}
  - copy: {to: /tmp/b-tool.bin, src: mp/b-tool.bin}
  - assert: {exec: "wc -c < /tmp/b-tool.bin; id -un", expect_stdout_contains: "root"}
  - assert: {file_sha256: {path: /tmp/b-tool.bin, sha256: "$MP2B_SHA"}}
  - copy: {from: /tmp/b-tool.bin, dst: out/b-tool.bin}
EOF
  [ -z "$MP_PROBLEMS" ] && MP2B_READY=1
  mp_done "$said"
}

# MP2b: the three steps, the copy both ways, pass in one sealed verdict.
r531() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  mp2b_verify mp/check-b-pass.yaml 0 pass
  MP2B_PASS_EV=$(mp_value '.data.result.evidence')
  jq -e '[.data.result.runs[0].steps[].verdict] == ["pass","pass","pass","pass","pass","pass"]' "$OUT" >/dev/null 2>&1 \
    || mp_add "the steps: $(mp2b_steps_said)"
  if [ -n "$MP2B_PASS_EV" ]; then
    run_cli_timeout 120 evidence verify "$MP2B_PASS_EV" --json
    [ "$RC" -eq 0 ] || mp_add "evidence verify $MP2B_PASS_EV rc=$RC $(mp_code)"
  else
    mp_add "no evidence"
  fi
  mp_done "copy in, assert exec, assert file_sha256 and copy out of 3 MB passed in a sealed verdict ($MP2B_PASS_EV)"
}

# MP2b: each of them fails when the machine is not as the check says.
r532() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  local head name step
  head=$(printf 'apiVersion: sysemble.dev/check/v1\ntarget: mp/peer-verdict-ssh.yaml\nsteps:\n  - boot: {}\n  - wait: {serial: "MP-SSH-READY", timeout: 180}\n')
  for name in exit output digest missing late; do
    case "$name" in
      exit) step='  - assert: {exec: "exit 7"}' ;;
      output) step='  - assert: {exec: "id -un", expect_stdout: "nobody-of-this-name"}' ;;
      digest) step="  - assert: {file_sha256: {path: /etc/hostname, sha256: \"$MP2B_SHA\"}}" ;;
      missing) step='  - copy: {from: /no/such/file, dst: out/none}
  - assert: {exec: "true"}' ;;
      late) step='  - assert: {exec: "sleep 60", timeout: 3}' ;;
    esac
    printf '%s\n%s\n' "$head" "$step" >"$MP_REPO/mp/check-b-fail-$name.yaml"
    mp2b_verify "mp/check-b-fail-$name.yaml" 1 fail
    [ "$(mp_value '.data.result.runs[0].steps[2].verdict')" = fail ] || mp_add "$name: $(mp2b_steps_said)"
  done
  mp_done "a wrong exit code, output and digest, a file that is not there and a command over its limit are each a fail"
}

# MP2b: in with a password, again after the power was cut; a wrong password
# is no verdict on the machine.
r533() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-b-pw.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict-pw.yaml
steps:
  - boot: {}
  - wait: {serial: "MP-SSH-READY", timeout: 180}
  - assert: {exec: "id -un", expect_stdout: "mp"}
  - fault: {power_cut: {when_serial: "SEQ-SYNCED"}}
  - boot: {}
  - wait: {serial: "MP-SSH-READY", timeout: 180}
  - assert: {exec: "id -un", expect_stdout: "mp"}
EOF
  mp2b_verify mp/check-b-pw.yaml 0 pass
  local ev; ev=$(mp_value '.data.result.evidence')
  jq -e '(.boots | length) == 2 and ([.boots[].host_keys | length] | all(. == 1)) and .boots[0].host_keys == .boots[1].host_keys' \
    "$SYSEMBLE_HOME/evidence/$ev/checker/checker.json" >/dev/null 2>&1 \
    || mp_add "the boots of the record: $(jq -c '.boots' "$SYSEMBLE_HOME/evidence/$ev/checker/checker.json" 2>/dev/null | head -c 300)"
  sed 's#peer-verdict-pw.yaml#peer-verdict-pw-wrong.yaml#' "$MP_REPO/mp/check-b-pw.yaml" >"$MP_REPO/mp/check-b-pw-wrong.yaml"
  mp2b_verify mp/check-b-pw-wrong.yaml 2 inconclusive
  [ "$(mp_value '.data.result.runs[0].steps[2].reason')" = no_access ] || mp_add "a wrong password: $(mp2b_steps_said)"
  mp_done "password login before and after a power cut, one host key in each boot; a wrong password is inconclusive/no_access"
}

# MP2b: sealed: two machines while it runs, neither listed, nothing of the host's listening, no way out of the judged one.
r534() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  if mp2b_hold; then
    [ "$(mp2b_checker_pids | wc -l | tr -d ' ')" = 1 ] || mp_add "helpers of checkers: $(mp2b_checker_pids | tr '\n' ' ')"
    local pid
    run_cli_timeout 60 target list "$MP_ENV" --json
    grep -q 'checker\|verdict:' "$OUT" && mp_add "target list shows a machine of the verdict: $(mp_show "$OUT" 300)"
    run_cli_timeout 60 env list --json
    grep -q 'checker\|verdict:' "$OUT" && mp_add "env list shows a machine of the verdict: $(mp_show "$OUT" 300)"
    for pid in $HOST_PID $(mp2b_checker_pids) $(mp2b_judged_pids); do
      local listens; listens=$(lsof -nP -a -p "$pid" -iTCP -sTCP:LISTEN 2>/dev/null | tail -n +2)
      [ -z "$listens" ] || mp_add "process $pid listens: $(printf '%s' "$listens" | head -c 200)"
    done
    # Its sockets are files of the runtime's own directory; the workspace's
    # shared directory and its control directory have none of them.
    run_cli_timeout 60 env exec "$MP_ENV" --json -- sh -c 'ls /tmp/sysemble 2>/dev/null | grep -c "^peer-" || true'
    [ "$(jqr '.data.stdout // empty' "$OUT" | tr -d '\n')" = 0 ] || mp_add "the workspace has a way in: $(mp_show "$OUT" 200)"
  fi
  mp2b_cancel_held
  cat >"$MP_REPO/mp/check-b-out.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict-ssh.yaml
steps:
  - boot: {}
  - wait: {serial: "MP-SSH-READY", timeout: 180}
  - assert: {exec: "for to in 1.1.1.1/443 192.168.127.1/22 192.168.127.1/2222 192.168.64.1/22; do timeout 4 bash -c \"exec 3<>/dev/tcp/$to\" 2>/dev/null && echo OUT $to; done; echo LOOKED", expect_stdout: "LOOKED"}
  - assert: {exec: "test $(ls /sys/class/net | wc -l) = 2"}
EOF
  mp2b_verify mp/check-b-out.yaml 0 pass
  local ev; ev=$(mp_value '.data.result.evidence')
  grep -q OUT "$SYSEMBLE_HOME/evidence/$ev/steps/3/stdout" 2>/dev/null \
    && mp_add "the judged machine got out: $(mp_show "$SYSEMBLE_HOME/evidence/$ev/steps/3/stdout")"
  [ -s "$SYSEMBLE_HOME/evidence/$ev/steps/3/stdout" ] || mp_add "no output of the way-out step"
  mp_done "one checker and one judged machine, in no list, no listening port on the host, nothing in the workspace; the judged machine reaches nothing"
}

# MP2b: what the evidence of R531 says, and that no secret is in any.
r535() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  local d="$SYSEMBLE_HOME/evidence/$MP2B_PASS_EV"
  if [ -z "$MP2B_PASS_EV" ] || [ ! -d "$d" ]; then skip "needs the evidence of R531"; return 0; fi
  run_cli_timeout 60 evidence show "$MP2B_PASS_EV" --json
  jq -e --arg net "$MP2B_NETWORK" '.data.manifest | .machine.devices.network == $net
      and ([.limitations[] | select(contains("checker/checker.json"))] | length) == 1
      and ([.inputs.files[].role] | (index("key") != null) and (index("copy_src") != null))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the manifest: $(jq -c '.data.manifest | {machine, limitations, inputs}' "$OUT" 2>/dev/null | head -c 500)"
  local image; image=$(jq -r .disk.sha256 "$MP2B_IMAGE/sysemble-checker.json")
  jq -e --arg image "$image" '.image.sha256 == $image and .broken == null and .requests == 4 and .memory_mb == 512
      and .link.used.connections >= 4 and .link.used.bytes_to_target > 3000000 and .link.used.bytes_to_checker > 3000000
      and (.answered_after_ms > 0) and (.boots | length) == 1' "$d/checker/checker.json" >/dev/null 2>&1 \
    || mp_add "checker.json: $(jq -c . "$d/checker/checker.json" 2>/dev/null | head -c 500)"
  local n
  for n in 3 4 5 6; do
    jq -e '.exit_code == 0 and (.host_keys | length) == 1' "$d/steps/$n/checker.json" >/dev/null 2>&1 \
      || mp_add "steps/$n/checker.json: $(jq -c . "$d/steps/$n/checker.json" 2>/dev/null | head -c 300)"
  done
  [ "$(shasum -a 256 "$d/steps/6/files/out/b-tool.bin" 2>/dev/null | awk '{print $1}')" = "$MP2B_SHA" ] || mp_add "the file copied out is not the one copied in"
  local secret
  secret=$(sed -n 2p "$MP_REPO/mp/id")
  grep -rqF -- "$secret" "$SYSEMBLE_HOME/evidence" "$SYSEMBLE_HOME/jobs" "$HOST_LOG" 2>/dev/null && mp_add "the private key is in the evidence, a job or the runtime's log"
  grep -rqF -- "$MP_PASSWORD" "$SYSEMBLE_HOME/evidence" "$SYSEMBLE_HOME/jobs" "$HOST_LOG" 2>/dev/null && mp_add "the password is in the evidence, a job or the runtime's log"
  mp_done "manifest, checker/checker.json (image ${image:0:12}), one record for each step; no key, no password"
}

# MP2b: nothing is left after a pass, a fail and a cancel.
r536() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  mp2b_verify mp/check-b-pass.yaml 0 pass
  mp2b_torn_down "a pass"
  if [ -f "$MP_REPO/mp/check-b-fail-exit.yaml" ]; then
    mp2b_verify mp/check-b-fail-exit.yaml 1 fail
    mp2b_torn_down "a fail"
  fi
  if mp2b_hold; then
    run_cli_timeout 60 job cancel "$MP2B_JOB" --json
    local state; state=$(wait_job_terminal "$MP2B_JOB" 120)
    [ "$state" = cancelled ] || mp_add "the cancelled verdict is [$state]"
    run_cli_timeout 60 job status "$MP2B_JOB" --json
    [ -n "$(mp_value '.data.result.evidence')" ] || mp_add "the cancelled verdict has no evidence"
  else
    mp2b_cancel_held
  fi
  mp2b_torn_down "a cancel"
  mp_done "after a pass, a fail and a cancel: no runner directory, no helper, no socket file"
}

# MP2b: the checker's helper is killed while it is at work: that step is the tool's error, never a verdict on the machine.
r537() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-b-killed.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict-ssh.yaml
steps:
  - boot: {}
  - wait: {serial: "MP-SSH-READY", timeout: 180}
  - assert: {exec: "sleep 25", timeout: 60}
EOF
  run_cli_timeout 30 verify "$MP_ENV" --file mp/check-b-killed.yaml --json
  MP2B_JOB=$(mp_value '.data.job')
  if [ -n "$MP2B_JOB" ] && mp_wait_progress "$MP2B_JOB" "verdict machine ready" 300; then
    local runner="" serial="" i=0
    while [ "$i" -lt 600 ]; do
      for serial in "$SYSEMBLE_HOME"/runners/*/peer/serial.log; do
        grep -aq MP-SSH-READY "$serial" 2>/dev/null && runner=$serial
      done
      [ -n "$runner" ] && break
      sleep 0.2
      i=$((i + 1))
    done
    sleep 5
    kill -9 "$(mp2b_checker_pids | head -n 1)" 2>/dev/null || mp_add "no checker to kill"
    run_cli_timeout 200 job wait --timeout 180 "$MP2B_JOB" --json
    jq -e '.data.result.verdict == "inconclusive" and (.data.result.runs[0].steps[2] | .verdict == "inconclusive" and .reason == "tool_error" and (.detail | startswith("the checker machine ")))' "$OUT" >/dev/null 2>&1 \
      || mp_add "a checker killed at work: $(mp2b_steps_said)"
    local ev; ev=$(mp_value '.data.result.evidence')
    [ "$(jq -r '.broken // empty' "$SYSEMBLE_HOME/evidence/$ev/checker/checker.json" 2>/dev/null | cut -c1-19)" = "the checker machine" ] \
      || mp_add "checker.json does not say why: $(jq -c .broken "$SYSEMBLE_HOME/evidence/$ev/checker/checker.json" 2>/dev/null)"
  else
    mp_add "the verdict to kill the checker of did not get ready: $(mp_show "$OUT" 300)"
  fi
  mp2b_torn_down "a killed checker"
  mp_done "the checker killed at work: inconclusive, tool_error, the reason in the step and in checker.json; nothing left"
}

# MP2b: beside a workspace and one of its peer targets both machines of a
# verdict fit; when only the checker is too much it is said before anything
# starts.
r538() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  run_cli_timeout 150 target up "$MP_ENV" --name va --file mp/peer-verdict-small.yaml --json
  [ "$RC" -eq 0 ] || mp_add "target up va rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  mp2b_verify mp/check-b-pass.yaml 0 pass
  mp_drop va

  # A judged machine that alone leaves 256 MiB: the checker takes 512.
  run_cli_timeout 60 env list --json
  local taken room
  taken=$(jq '[.data.envs[]? | select(.state == "ready" or .state == "running") | .memory_mb // 0] | add // 0' "$OUT" 2>/dev/null)
  room=$(( MP_BIG_MB - ${taken:-0} - 256 ))
  if [ "${taken:-0}" -gt 0 ] && [ "$room" -gt 512 ]; then
    sed "s/memory_mb: 2048/memory_mb: $room/" "$MP_REPO/mp/peer-verdict-ssh.yaml" >"$MP_REPO/mp/peer-verdict-tight.yaml"
    sed 's#peer-verdict-ssh.yaml#peer-verdict-tight.yaml#' "$MP_REPO/mp/check-b-pass.yaml" >"$MP_REPO/mp/check-b-tight.yaml"
    run_cli_timeout 60 verify "$MP_ENV" --file mp/check-b-tight.yaml --json
    [ "$(mp_code)" = SYSEMBLE_BUDGET_EXCEEDED ] || mp_add "a verdict with 256 MiB for its checker: $(mp_show "$OUT" 300)"
    [ -z "$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)" ] || mp_add "a refused verdict made a runner directory"
  else
    mp_add "cannot tell what the workspace takes (taken=${taken:-?}, budget $MP_BIG_MB): $(mp_show "$OUT" 200)"
  fi
  mp_done "workspace, peer target, judged machine and checker at once; with 256 MiB left for the checker the verdict is refused"
}

# MP2b: what the checker costs: its start, and the time around the steps.
r539() {
  mp2b_need || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  local i ev job list=""
  for i in 1 2 3; do
    mp2b_verify mp/check-b-pass.yaml 0 pass
    ev=$(mp_value '.data.result.evidence'); job=$(mp_value '.data.job')
    [ -n "$ev" ] || continue
    cp "$OUT" "$MP_DIR/out/r539-$i.json" 2>/dev/null
    list="$list $(jq -r '.answered_after_ms // 0' "$SYSEMBLE_HOME/evidence/$ev/checker/checker.json" 2>/dev/null)"
    [ "$i" -eq 1 ] && run_cli_timeout 60 job status "$job" --json && cp "$OUT" "$MP_DIR/out/r539-job.json" 2>/dev/null
    local step
    for step in 3 4 5 6; do
      jq -c --arg step "$step" --arg run "$i" '{run: $run, step: $step, op: .request.op, ms: .duration_ms, asked_again}' \
        "$SYSEMBLE_HOME/evidence/$ev/steps/$step/checker.json" >>"$MP_DIR/out/r539-steps.jsonl" 2>/dev/null
    done
  done
  local worst; worst=$(printf '%s\n' $list | sort -n | tail -n 1)
  [ -n "$worst" ] && [ "$worst" -gt 0 ] || mp_add "no time to the first answer was recorded"
  # More than this and the design has to be thought over (S40-1).
  [ "${worst:-0}" -le 20000 ] || mp_add "the checker first answered after $worst ms, over 20 s"
  mp_done "the checker first answered after$list ms; steps: $(jq -r '"\(.op) \(.ms)"' "$MP_DIR/out/r539-steps.jsonl" 2>/dev/null | tr '\n' ',' | head -c 300)"
}

mp2b_checks() {
  printf '\n--- sealed verdicts that go into a peer target (MP2b) ---\n'
  mp_check R530 "the checker machine's image" r530
  mp_check R531 "copy, exec and sha256 in a sealed verdict" r531
  mp_check R532 "each of them failing" r532
  mp_check R533 "password login, and again after a power cut" r533
  mp_check R534 "the two machines are sealed" r534
  mp_check R535 "what the evidence says of the checker" r535
  mp_check R536 "nothing left after pass, fail and cancel" r536
  mp_check R537 "the checker killed" r537
  mp_check R538 "all machines in the memory budget" r538
  mp_check R539 "what the checker costs" r539
}
