# The PRB segment of runtime_real.sh: `assert probe`, the checker machine's
# look at the judged machine from outside (docs/design/0035-assert-probe.md,
# MP2b contract revision 1), checks R820-R829. Sourced after the BL segment;
# it uses the MP segment's image and helpers and the state the BL segment
# brings that image into: keys only, and a packet filter that drops whatever
# is not SSH.
#
# Every verdict starts from a fresh clone of that image. What a port has to
# do for a check (refuse, reject, answer) is arranged by the check's own
# first steps, over SSH, in the sealed copy.
#
# The checker's image is a build product (engine/vm/checker/build-checker.sh):
# taken from SYSEMBLE_CHECKER_IMAGE_DIR, or engine/vm/checker/build. Without
# it R820 fails and the others but R827 are skipped.

PRB_ENV=""
PRB_DIR=""
PRB_REPO=""
PRB_UP=0
PRB_READY=0
PRB_WHY="R820 did not run"
PRB_PROBLEMS=""
PRB_EV=""
PRB_LOOKS_EV=""

prb_add() { PRB_PROBLEMS="$PRB_PROBLEMS $*;"; }
prb_done() {
  if [ -z "$PRB_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    fail "$PRB_PROBLEMS"
  fi
}
prb_need() {
  [ "$PRB_READY" -eq 1 ] && return 0
  skip "the PRB setup (R820) did not go through: $PRB_WHY"
  return 1
}

# A check file: the steps read from standard input after the login prompt.
prb_check() { # name
  {
    printf 'apiVersion: sysemble.dev/check/v1\ntarget: checks/baseline/target.yaml\nsteps:\n  - boot: {}\n  - wait: {stage: login, timeout: 300}\n'
    cat
  } >"$PRB_REPO/mp/prb-$1.yaml"
}

# The shipped outside file with its defect planted first and, when given, one
# more command run after that. Prints how many steps were put in front.
prb_with_defect() { # check [command]
  python3 - "$1" "${2:-}" "$PRB_REPO/checks/baseline/$1" <<'PY'
import json, sys
name, command, directory = sys.argv[1:4]
text = open(directory + "/check.outside.yaml", encoding="utf-8").read()
first = "  - wait: {stage: login}\n"
head, found, tail = text.partition(first)
if not found:
    sys.exit("no first wait in the outside file of " + name)
planted = (
    "  - copy: {to: /var/tmp/defect.sh, src: checks/baseline/%s/defect.sh}\n"
    '  - assert: {exec: "sh /var/tmp/defect.sh && sync", timeout: 120}\n' % name
)
if command:
    planted += "  - assert: {exec: %s}\n" % json.dumps(command)
with open(directory + "/check.outside-defect.yaml", "w", encoding="utf-8") as out:
    out.write(head + first + planted + tail)
print(2 + planted.count("  - "))
PY
}

# One sealed verdict to its end; the answer in OUT, the evidence in PRB_EV.
prb_verify() { # file pass|fail|inconclusive
  run_cli_timeout 900 verify "$PRB_ENV" --file "$1" --wait=840 --json
  local said; said=$(jqr '.data.result.verdict // .error.message // empty' "$OUT")
  PRB_EV=$(jqr '.data.result.evidence // empty' "$OUT")
  [ "$said" = "$2" ] || prb_add "$1: [$said], expected $2: $(prb_said)"
}

prb_said() {
  jq -c '[.data.result.runs[]?.steps[]? | select(.verdict != "pass") | "\(.index) \(.kind) \(.verdict)/\(.reason // "-") \((.detail // "")[0:160])"]' "$OUT" 2>/dev/null | head -c 600
}

# What each probe step of the last answer came to, one line a step:
# `<port or ssh> <verdict>/<reason> <seen>/<by or offered> <from>`.
prb_seen() { # file
  jq -r '.data.result.runs[0].steps[]? | select(.params.probe != null)
    | "\(.params.probe.tcp // "ssh") \(.verdict)/\(.reason // "-") \(.probe.seen // "-")/\(.probe.by // ((.probe.offered // []) | join(",")) | if . == "" then "-" else . end) \(.probe.from // "-")"' "$1" 2>/dev/null
}

# The lines above against the expected ones.
prb_expect() { # what expected-lines
  local got; got=$(prb_seen "$OUT")
  [ "$got" = "$2" ] || prb_add "$1: [$(printf '%s' "$got" | tr '\n' '|')], expected [$(printf '%s' "$2" | tr '\n' '|')]"
}

prb_begin() {
  host_stop
  PRB_ENV="prb-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  PRB_DIR="$TMP/prb"
  PRB_REPO="$PRB_DIR/repo"
  mkdir -p "$PRB_DIR/home/images" "$PRB_REPO/mp" "$PRB_REPO/checks" "$PRB_DIR/out" || return 1
  cp -R "$ROOT/checks/baseline" "$PRB_REPO/checks/baseline" || return 1
  cp "$ROOT/tools/e2e/fixtures/bl/prepare.sh" "$PRB_REPO/mp/bl-prepare.sh" || return 1
  # The segments before are over; their helpers now work on this workspace.
  MP_ENV=$PRB_ENV; MP_DIR=$PRB_DIR; MP_REPO=$PRB_REPO; MP_SESSION=prb
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  BL_ENV=$PRB_ENV; BL_DIR=$PRB_DIR; BL_REPO=$PRB_REPO
  export SYSEMBLE_HOME="$PRB_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$PRB_ENV" --repo "$PRB_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.state' "$OUT")" = ready ] && PRB_UP=1
}

prb_end() {
  if [ -n "$PRB_ENV" ] && [ -n "$HOST_PID" ]; then
    mp_clear_targets
    run_cli_timeout 120 env rm "$PRB_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$PRB_DIR" ] && chmod -R u+w "$PRB_DIR/home/evidence" "$PRB_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

# The checker's image where the runtime looks for it.
prb_checker_image() {
  local from=${SYSEMBLE_CHECKER_IMAGE_DIR:-$ROOT/engine/vm/checker/build} version to said
  version=$(tr -d '[:space:]' <"$ROOT/engine/vm/checker/version")
  if ! said=$(bash "$ROOT/engine/vm/checker/build-checker.sh" --verify "$from" 2>&1); then
    PRB_WHY="no checker image: $(printf '%s' "$said" | head -c 300) (build version $version with engine/vm/checker/build-checker.sh)"
    return 1
  fi
  to="$SYSEMBLE_HOME/images/sysemble-checker-$version"
  mkdir -p "$to"
  cp "$from/sysemble-checker.json" "$to/" || { PRB_WHY="cannot copy the checker's manifest"; return 1; }
  cp -c "$from/checker.img" "$to/" 2>/dev/null || cp "$from/checker.img" "$to/" \
    || { PRB_WHY="cannot copy the checker's disk"; return 1; }
}

r820() {
  ID=R820
  if ! prb_begin; then PRB_WHY="no workspace"; fail "a workspace for the PRB segment did not start: $(mp_show "$OUT" 300)"; return 0; fi
  if ! mp_material; then PRB_WHY="no arm64 image"; fail "the arm64 image: ${MP_WHY:-unknown}"; return 0; fi
  if ! mp_prepare_ssh; then PRB_WHY="no SSH copy of the image"; fail "the SSH copy of the image: $MP_SSH_WHY"; return 0; fi
  if ! bl_prepare; then PRB_WHY="the image could not be prepared"; fail "bringing the image into the baseline's state rc=$RC: $(mp_show "$OUT" 500)"; return 0; fi
  cat >"$PRB_REPO/checks/baseline/target.yaml" <<'YAML'
apiVersion: sysemble.dev/target/v1
image: mp/debian-ssh.raw
arch: aarch64
backend: peer
cpus: 2
memory_mb: 2048
network: ssh
access:
  ssh: {user: root, key: mp/id}
YAML
  if ! prb_checker_image; then fail "$PRB_WHY"; return 0; fi
  PRB_READY=1
  pass "$PRB_ENV ready; image $MP_IMAGE_NAME ($MP_HOW), keys only, everything but SSH dropped; the checker's image is in place"
}

# 443 answers, 23 is let through with nobody there, 24 is rejected by the
# filter, 80 is dropped as everything else is.
PRB_ARRANGE_SH='nft insert rule inet filter input tcp dport { 23, 443 } accept && nft insert rule inet filter input tcp dport 24 reject && systemd-run --quiet --unit=prb-listen --property=Type=simple python3 -c "import socket; s = socket.create_server((\"\", 443)); [s.accept() for _ in iter(int, 1)]" && for i in 1 2 3 4 5 6 7 8 9 10; do ss -Hltn sport = :443 | grep -q . && exit 0; sleep 1; done; exit 1'
# A check's command runs in the user's login shell, whichever that is.
PRB_ARRANGE="sh -c '$PRB_ARRANGE_SH'"
prb_arranged() {
  python3 -c 'import json, sys; print("  - assert: {exec: %s, timeout: 60}" % json.dumps(sys.argv[1]))' "$PRB_ARRANGE"
  cat
}

r821() {
  prb_need || return 0
  PRB_PROBLEMS=""
  prb_arranged <<'EOF_STEPS' | prb_check seen
  - assert: {probe: {tcp: 22, expect: open}}
  - assert: {probe: {tcp: 443, expect: open}}
  - assert: {probe: {tcp: 23, expect: closed}}
  - assert: {probe: {tcp: 24, expect: closed}}
  - assert: {probe: {tcp: 80, expect: closed, or_silent: true}}
EOF_STEPS
  prb_verify mp/prb-seen.yaml pass
  prb_expect "what the checker saw" "22 pass/- open/syn_ack checker
443 pass/- open/syn_ack checker
23 pass/- closed/reset checker
24 pass/- closed/icmp_3_3 checker
80 pass/- no_answer/- checker"
  prb_done "open, reset, rejected and dropped ports are told apart ($PRB_EV)"
}

# Each wrong expectation in a verdict of its own: the first failure ends one.
r822() {
  prb_need || return 0
  PRB_PROBLEMS=""
  local name step want line
  for name in closed-is-open open-is-closed dropped-is-closed dropped-is-open; do
    case "$name" in
      closed-is-open) step='tcp: 23, expect: open'; want=fail; line="23 fail/- closed/reset checker" ;;
      open-is-closed) step='tcp: 443, expect: closed, or_silent: true'; want=fail; line="443 fail/- open/syn_ack checker" ;;
      dropped-is-closed) step='tcp: 80, expect: closed'; want=inconclusive; line="80 inconclusive/no_access no_answer/- checker" ;;
      dropped-is-open) step='tcp: 80, expect: open'; want=inconclusive; line="80 inconclusive/no_access no_answer/- checker" ;;
    esac
    printf '  - assert: {probe: {%s}}\n' "$step" | prb_arranged | prb_check "$name"
    prb_verify "mp/prb-$name.yaml" "$want"
    prb_expect "$name" "$line"
  done
  prb_done "a wrong expectation fails; no answer is neither open nor closed"
}

r823() {
  prb_need || return 0
  PRB_PROBLEMS=""
  prb_verify checks/baseline/ssh-keys-only/check.outside.yaml pass
  prb_expect "the SSH service" "ssh pass/- methods/publickey checker"
  local keys; keys=$(jq -r '.host_keys | length' "$SYSEMBLE_HOME/evidence/$PRB_EV/steps/3/checker.json" 2>/dev/null)
  [ "$keys" = 1 ] || prb_add "host keys in the record of the step: [$keys]"
  prb_done "the shipped outside file of ssh-keys-only passes: the service offers publickey only ($PRB_EV)"
}

r824() {
  prb_need || return 0
  PRB_PROBLEMS=""
  if ! prb_with_defect ssh-keys-only >/dev/null; then prb_add "the defect could not be put in front"; fi
  prb_verify checks/baseline/ssh-keys-only/check.outside-defect.yaml fail
  prb_expect "the SSH service with the defect" "ssh fail/- methods/publickey,password checker"
  prb_done "with password login planted the same file fails"
}

r825() {
  prb_need || return 0
  PRB_PROBLEMS=""
  prb_verify checks/baseline/declared-tcp-ports/check.outside.yaml pass
  local seen; seen=$(prb_seen "$OUT")
  [ "$(printf '%s\n' "$seen" | grep -c ' pass/- no_answer/- checker$')" = 6 ] \
    || prb_add "six dropped ports: [$(printf '%s' "$seen" | tr '\n' '|')]"
  PRB_LOOKS_EV=$PRB_EV
  prb_done "the shipped outside file of declared-tcp-ports passes on a machine that drops the rest ($PRB_EV)"
}

# Behind the filter the planted port would be silent: it is let through.
r826() {
  prb_need || return 0
  PRB_PROBLEMS=""
  if ! prb_with_defect declared-tcp-ports 'nft insert rule inet filter input tcp dport 47021 accept' >/dev/null; then
    prb_add "the defect could not be put in front"
  fi
  prb_verify checks/baseline/declared-tcp-ports/check.outside-defect.yaml fail
  [ "$(prb_seen "$OUT" | grep '^47021 ')" = "47021 fail/- open/syn_ack checker" ] \
    || prb_add "the planted port: [$(prb_seen "$OUT" | grep '^47021 ')]"
  prb_done "with the undeclared port planted and let through the same file fails at 47021"
}

# Needs a workspace, but no checker image and no prepared machine.
r827() {
  [ "$PRB_UP" -eq 1 ] || { skip "no workspace: $PRB_WHY"; return 0; }
  PRB_PROBLEMS=""
  cat >"$PRB_REPO/checks/baseline/target.yaml.refused" <<'YAML'
apiVersion: sysemble.dev/target/v1
image: mp/none.raw
arch: aarch64
backend: peer
memory_mb: 512
access:
  ssh: {user: root, key: mp/id}
YAML
  grep -v '^backend:' "$PRB_REPO/checks/baseline/target.yaml.refused" >"$PRB_REPO/mp/prb-emulated-target.yaml"
  mv "$PRB_REPO/checks/baseline/target.yaml.refused" "$PRB_REPO/mp/prb-peer-target.yaml"
  local kind
  for kind in peer emulated; do
    printf 'apiVersion: sysemble.dev/check/v1\ntarget: mp/prb-%s-target.yaml\nsteps:\n  - boot: {}\n  - assert: {probe: {tcp: 443, expect: open}}\n' "$kind" \
      >"$PRB_REPO/mp/prb-refused-$kind.yaml"
  done
  prb_refused "a self-test" peer check run "$PRB_ENV" --file mp/prb-refused-peer.yaml --json
  prb_refused "an emulated target" emulated verify "$PRB_ENV" --file mp/prb-refused-emulated.yaml --json
  [ -z "$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)" ] || prb_add "a refused verdict made a runner directory"
  prb_done "a self-test and an emulated target are refused at once, with what to do instead"
}
prb_refused() { # what backend cli-arguments...
  local what=$1 backend=$2
  shift 2
  run_cli_timeout 60 "$@"
  jq -e --arg backend "$backend" '.error.code == "SYSEMBLE_INVALID_ARGUMENT" and .error.details.backend == $backend
      and .error.details.step == 2 and ((.error.next // "") | contains("backend: peer"))' "$OUT" >/dev/null 2>&1 \
    || prb_add "$what: $(mp_show "$OUT" 400)"
}

r828() {
  prb_need || return 0
  PRB_PROBLEMS=""
  local d="$SYSEMBLE_HOME/evidence/${PRB_LOOKS_EV:-none}"
  if [ ! -d "$d" ]; then skip "needs the evidence of R825"; return 0; fi
  run_cli_timeout 120 evidence verify "$PRB_LOOKS_EV" --json
  [ "$RC" -eq 0 ] || prb_add "evidence verify rc=$RC"
  jq -e '.protocol == 2 and .broken == null and .requests == 7
      and .link.ports.named == [22,23,80,111,443,5355,47021] and .link.ports.looked == 7 and .link.ports.not_named == 0' \
    "$d/checker/checker.json" >/dev/null 2>&1 || prb_add "checker.json: $(jq -c . "$d/checker/checker.json" 2>/dev/null | head -c 500)"
  local n
  for n in 3 4 5 6 7 8 9; do
    jq -e '.from == "checker" and .request.op == "probe_tcp" and (.answer.seen | length) > 0' "$d/steps/$n/checker.json" >/dev/null 2>&1 \
      || prb_add "steps/$n/checker.json: $(jq -c . "$d/steps/$n/checker.json" 2>/dev/null | head -c 300)"
  done
  # Nobody logs in, so the key is not taken at all.
  run_cli_timeout 60 evidence show "$PRB_LOOKS_EV" --json
  jq -e '[.data.manifest.inputs.files[].role] | index("key") == null' "$OUT" >/dev/null 2>&1 \
    || prb_add "the inputs: $(jq -c '.data.manifest.inputs.files' "$OUT" 2>/dev/null | head -c 300)"
  prb_done "the evidence names the seven ports, says of each look that the checker made it and what it saw, and holds no key"
}

r829() {
  prb_need || return 0
  PRB_PROBLEMS=""
  prb_check cut <<'EOF_STEPS'
  - assert: {probe: {tcp: 22, expect: open}}
  - assert: {probe: {ssh_password: refused}}
  - fault: {power_cut: {after_s: 1}}
  - boot: {}
  - wait: {stage: login, timeout: 300}
  - assert: {probe: {tcp: 22, expect: open}}
  - assert: {probe: {ssh_password: refused}}
EOF_STEPS
  prb_verify mp/prb-cut.yaml pass
  local d="$SYSEMBLE_HOME/evidence/$PRB_EV" times
  jq -e '.boots | length == 2 and .[0].host_keys == .[1].host_keys and (.[0].host_keys | length) == 1' \
    "$d/checker/checker.json" >/dev/null 2>&1 || prb_add "the boots: $(jq -c .boots "$d/checker/checker.json" 2>/dev/null | head -c 300)"
  times=$(jq -r '"\(.request.op) \(.duration_ms) ms"' "$d"/steps/*/checker.json 2>/dev/null | tr '\n' ',')
  # Nothing of it is left.
  local i=0
  while [ "$i" -lt 150 ]; do
    [ -z "$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)" ] && [ -z "$(mp_sockets)" ] && break
    sleep 0.1
    i=$((i + 1))
  done
  [ "$i" -lt 150 ] || prb_add "left behind: runners [$(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | tr '\n' ' ')], sockets [$(mp_sockets | tr '\n' ' ')]"
  prb_done "both looks before and after a power cut; $times nothing left behind"
}

prb_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,PRB,*|*,R82[0-9],*) return 0 ;;
  esac
  return 1
}

prb_segment_run() {
  prb_wanted || return 0
  printf '\n--- PRB segment (assert probe, 0035) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  r820
  mp_check R821 "open, refused, rejected and silent ports" r821
  mp_check R822 "wrong expectations of a port" r822
  mp_check R823 "SSH logins on offer: keys only" r823
  mp_check R824 "SSH logins on offer with the defect" r824
  mp_check R825 "the shipped port file from outside" r825
  mp_check R826 "the shipped port file with the defect" r826
  mp_check R827 "refused without a checker" r827
  mp_check R828 "what the evidence says of a look" r828
  mp_check R829 "looks across a power cut" r829
  prb_end
}
