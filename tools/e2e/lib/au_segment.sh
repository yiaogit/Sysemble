# The AU segment of runtime_real.sh: a system's disk looked at from outside, by
# the disk reader (docs/design/0038-audit.md), and every TCP port of a running
# machine, checks R870-R879. Sourced after the IN segment; it uses the MP
# segment's image and helpers.
#
# The system is the one of checks/examples/new-system: made from nothing in
# the workspace (the host downloads nothing), once with care and once with
# eight mistakes in it. Nothing of it is ever started.
#
# The reader's image is a build product (engine/vm/reader/build-reader.sh):
# taken from SYSEMBLE_READER_IMAGE_DIR, or engine/vm/reader/build. Without it
# R870 fails and the others are skipped.

AU_ENV=""
AU_DIR=""
AU_REPO=""
AU_READY=0
AU_WHY="R870 did not run"
AU_PROBLEMS=""
AU_EV=""
AU_RULES=""
AU_EX=checks/examples/new-system

au_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
au_add() { AU_PROBLEMS="$AU_PROBLEMS $*;"; }
au_value() { jqr "$1" "$OUT" 2>/dev/null; }
au_done() {
  if [ -z "$AU_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    cp "$OUT" "$TMP/evidence/failure-$ID/answer.json" 2>/dev/null
    fail "$AU_PROBLEMS"
  fi
}
au_need() {
  AU_PROBLEMS=""
  [ "$AU_READY" -eq 1 ] && return 0
  skip "the AU setup (R870) did not go through: $AU_WHY"
  return 1
}

# One look, to its end; the answer in OUT.
au_audit() { # pass|fail|inconclusive arguments...
  local want=$1
  shift
  run_cli_timeout 420 audit "$AU_ENV" "$@" --wait=400 --json
  local said; said=$(au_value '.data.result.verdict // .error.message // empty')
  [ "$said" = "$want" ] || au_add "$*: [$said], expected $want: $(au_value '.data.result.detail // empty' | head -c 300)"
}

# How a rule came out in the last answer: `<outcome> <exam> <count>`.
au_rule() { # id
  jq -r --arg id "$1" '.data.result.report.rules[]? | select(.id == $id) | "\(.outcome) \(.exam) \(.count)"' "$OUT" 2>/dev/null
}
# Whether a rule has a finding about that very thing.
au_found() { # id what
  jq -e --arg id "$1" --arg what "$2" '[.data.result.report.rules[]? | select(.id == $id) | .findings[] | select(.what == $what)] | length > 0' "$OUT" >/dev/null 2>&1
}
# Everything that must hold of any report: every rule of the catalogue is in
# it, in order, none missed the defect that was planted for it, and none passes
# that was not examined.
au_sound() { # what
  local rules missed untried
  rules=$(jq -r '[.data.result.report.rules[]?.id] | join(" ")' "$OUT" 2>/dev/null)
  [ "$rules" = "$AU_RULES" ] || au_add "$1: the rules in the report are not those of the catalogue: [$(printf '%s' "$rules" | head -c 200)]"
  missed=$(jq -r '[.data.result.report.rules[]? | select(.exam == "missed") | .id] | join(" ")' "$OUT" 2>/dev/null)
  [ -z "$missed" ] || au_add "$1: these did not notice their planted defect: $missed"
  untried=$(jq -r '[.data.result.report.rules[]? | select(.outcome == "pass" and .exam != "noticed") | .id] | join(" ")' "$OUT" 2>/dev/null)
  [ -z "$untried" ] || au_add "$1: these pass and were not examined: $untried"
}

# Nothing of a look is left: no machine, no directory, no memory taken.
au_left() { # what
  local i=0 left
  while [ "$i" -lt 100 ]; do
    left=$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)
    [ -z "$left" ] && return 0
    sleep 0.2
    i=$((i + 1))
  done
  au_add "$1: left in runners: $left"
}

au_begin() {
  host_stop
  AU_ENV="au-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  AU_DIR="$TMP/au"
  AU_REPO="$AU_DIR/repo"
  mkdir -p "$AU_DIR/home/images" "$AU_REPO/mp" "$AU_REPO/checks/examples" "$AU_REPO/out" "$AU_DIR/out" || return 1
  cp -R "$ROOT/$AU_EX" "$AU_REPO/$AU_EX" || return 1
  # The segments before are over; their helpers now work on this workspace.
  MP_ENV=$AU_ENV; MP_DIR=$AU_DIR; MP_REPO=$AU_REPO; MP_SESSION=au
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  export SYSEMBLE_HOME="$AU_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$AU_ENV" --repo "$AU_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.state' "$OUT")" = ready ]
}

au_end() {
  if [ -n "$AU_ENV" ] && [ -n "$HOST_PID" ]; then
    mp_clear_targets
    run_cli_timeout 120 env rm "$AU_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$AU_DIR" ] && chmod -R u+w "$AU_DIR/home/evidence" "$AU_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

# The reader's image where the runtime looks for it.
au_reader_image() {
  local from=${SYSEMBLE_READER_IMAGE_DIR:-$ROOT/engine/vm/reader/build} version to said
  version=$(tr -d '[:space:]' <"$ROOT/engine/vm/reader/version")
  if ! said=$(bash "$ROOT/engine/vm/reader/build-reader.sh" --verify "$from" 2>&1); then
    AU_WHY="no reader image: $(printf '%s' "$said" | head -c 300) (build version $version with engine/vm/reader/build-reader.sh)"
    return 1
  fi
  to="$SYSEMBLE_HOME/images/sysemble-reader-$version"
  mkdir -p "$to"
  cp "$from/sysemble-reader.json" "$to/" || { AU_WHY="cannot copy the reader's manifest"; return 1; }
  clone_file "$from/reader.img" "$to/reader.img" || { AU_WHY="cannot copy the reader's disk"; return 1; }
}

r870() {
  ID=R870
  if ! au_begin; then AU_WHY="no workspace"; fail "a workspace for the AU segment did not start: $(au_show "$OUT")"; return 0; fi
  if ! au_reader_image; then fail "$AU_WHY"; return 0; fi
  local kind
  for kind in careful careless; do
    run_cli_timeout 300 env exec "$AU_ENV" --timeout 280 --json -- sh "/work/$AU_EX/build.sh" "$kind"
    if [ "$RC" -ne 0 ] || [ "$(jqr '.data.exit_code' "$OUT")" != 0 ]; then AU_WHY="the $kind disk could not be built"; fail "$AU_WHY: $(au_show "$OUT" 600)"; return 0; fi
  done
  for kind in fieldbox fieldbox-careless; do
    if [ ! -s "$AU_REPO/out/$kind.raw" ]; then AU_WHY="out/$kind.raw is not in the repository"; fail "$AU_WHY: $(au_show "$OUT" 600)"; return 0; fi
  done
  # The definition is for the processor of this host.
  python3 - "$AU_REPO/$AU_EX/target.yaml" "$GUEST_ARCH" <<'PY'
import sys
path, arch = sys.argv[1:3]
text = open(path, encoding="utf-8").read()
open(path, "w", encoding="utf-8").write(text.replace("arch: aarch64\n", "arch: %s\n" % arch))
PY
  sed 's#out/fieldbox.raw#out/fieldbox-careless.raw#' "$AU_REPO/$AU_EX/target.yaml" >"$AU_REPO/$AU_EX/target-careless.yaml"
  sed "s#$AU_EX/target.yaml#$AU_EX/target-careless.yaml#" "$AU_REPO/$AU_EX/check.yaml" >"$AU_REPO/$AU_EX/check-careless.yaml"
  run_cli_timeout 60 audit --rules --json
  AU_RULES=$(jq -r '[.data.rules[].id] | join(" ")' "$OUT" 2>/dev/null)
  [ "$(printf '%s\n' $AU_RULES | grep -c .)" -ge 25 ] || { AU_WHY="no list of rules"; fail "$AU_WHY: $(au_show "$OUT")"; return 0; }
  AU_READY=1
  pass "$AU_ENV ready; $(file_bytes "$AU_REPO/out/fieldbox.raw") bytes of a system made from nothing, twice; $(printf '%s\n' $AU_RULES | grep -c .) rules"
}

r871() {
  au_need || return 0
  local began took
  began=$(date +%s)
  au_audit pass out/fieldbox.raw --system "$AU_EX/system.yaml"
  took=$(( $(date +%s) - began ))
  au_sound "the careful disk"
  jq -e '.data.result.report | .system.declared == "Fieldbox 0.3" and .disk.table == "gpt" and .disk.root == 1 and .disk.root_filesystem == "ext4"' "$OUT" >/dev/null 2>&1 \
    || au_add "the disk: $(jq -c '.data.result.report | {disk, system}' "$OUT" 2>/dev/null | head -c 400)"
  local noticed; noticed=$(jq '[.data.result.report.rules[] | select(.exam == "noticed")] | length' "$OUT" 2>/dev/null)
  [ "${noticed:-0}" -ge 15 ] || au_add "only ${noticed:-0} rules noticed a planted defect"
  au_left "after a look"
  au_done "the careful system is what its maker says, in $took s ($(jq -c '.data.result.counts' "$OUT" 2>/dev/null)); $noticed rules noticed the defect planted for them"
}

r872() {
  au_need || return 0
  au_audit fail out/fieldbox-careless.raw --system "$AU_EX/system.yaml"
  au_sound "the careless disk"
  local line rule what
  while read -r rule what; do
    [ -n "$rule" ] || continue
    au_found "$rule" "$what" || au_add "$rule says nothing of $what ($(au_rule "$rule"))"
  done <<'EOF_MISTAKES'
one-root-account svc
accounts-as-declared svc
no-empty-password root
account-files-protected /etc/shadow
privileged-programs-accounted-for /usr/lib/fonts/.cache
no-file-anyone-can-change /etc/inittab
programs-can-start /usr/bin/sfdisk
no-secrets-on-disk /etc/keys/device.pem
EOF_MISTAKES
  [ "$(au_rule no-remote-shell-at-boot | cut -d' ' -f1)" = fail ] || au_add "the telnet server at boot: $(au_rule no-remote-shell-at-boot)"
  au_done "all eight mistakes of the careless system are found, each by its rule"
}

r873() {
  au_need || return 0
  au_audit fail out/fieldbox-careless.raw
  au_sound "without a declaration"
  local rule
  for rule in accounts-as-declared password-login-as-declared login-keys-as-declared every-file-has-an-origin; do
    [ "$(au_rule "$rule" | cut -d' ' -f1)" = not_applicable ] || au_add "$rule without a declaration: $(au_rule "$rule")"
  done
  for rule in one-root-account no-empty-password no-file-anyone-can-change programs-can-start; do
    [ "$(au_rule "$rule" | cut -d' ' -f1)" = fail ] || au_add "$rule needs no declaration: $(au_rule "$rule")"
  done
  au_done "without a declaration the rules that need one say so, and the others find what they found"
}

r874() {
  au_need || return 0
  local draft="$AU_REPO/draft.yaml" sum rule
  rm -f "$draft"
  run_cli_timeout 420 audit "$AU_ENV" out/fieldbox.raw --draft "$draft" --wait=400 --json
  [ -s "$draft" ] || au_add "no draft was written: rc=$RC $(au_show "$OUT")"
  head -1 "$draft" 2>/dev/null | grep -q '^#' || au_add "it does not begin by saying what it is: $(head -1 "$draft" 2>/dev/null)"
  run_cli_timeout 60 validate "$draft" --json
  [ "$RC" -eq 0 ] || au_add "the draft is not a valid declaration: $(au_show "$OUT")"
  sum=$($SHA256 "$draft" 2>/dev/null | cut -c1-64)
  run_cli_timeout 420 audit "$AU_ENV" out/fieldbox.raw --draft "$draft" --wait=400 --json
  [ "$RC" -ne 0 ] || au_add "a second draft went over the first"
  [ "$($SHA256 "$draft" 2>/dev/null | cut -c1-64)" = "$sum" ] || au_add "the first draft was changed"
  run_cli_timeout 420 audit "$AU_ENV" out/fieldbox.raw --system draft.yaml --wait=400 --json
  for rule in accounts-as-declared privileged-programs-accounted-for; do
    [ "$(au_rule "$rule" | cut -d' ' -f1)" = pass ] || au_add "$rule against the disk's own draft: $(au_rule "$rule")"
  done
  au_done "a declaration drafted from the disk is valid, fits the disk, and is never written over a file"
}

# One sealed verdict to its end; the evidence in AU_EV.
au_verify() { # file pass|fail|inconclusive
  run_cli_timeout 900 verify "$AU_ENV" --file "$1" --wait=840 --json
  local said; said=$(jqr '.data.result.verdict // .error.message // empty' "$OUT")
  AU_EV=$(jqr '.data.result.evidence // empty' "$OUT")
  [ "$said" = "$2" ] || au_add "$1: [$said], expected $2: $(jq -c '[.data.result.runs[]?.steps[]? | "\(.kind) \(.verdict)/\(.reason // "-") \((.detail // "")[0:200])"]' "$OUT" 2>/dev/null | head -c 500)"
}

r875() {
  au_need || return 0
  local good d out
  au_verify "$AU_EX/check.yaml" pass
  good=$AU_EV
  au_verify "$AU_EX/check-careless.yaml" fail
  d="$SYSEMBLE_HOME/evidence/${AU_EV:-none}"
  [ -s "$d/audit.json" ] && [ -s "$d/steps/1/audit/system.json" ] && [ -s "$d/steps/1/audit/reader.json" ] || au_add "files of the step: $(cd "$d" 2>/dev/null && find . -type f | sort | tr '\n' ' ' | head -c 400)"
  jq -e '[.rules[] | select(.id == "no-empty-password" and .outcome == "fail")] | length == 1' "$d/audit.json" >/dev/null 2>&1 || au_add "audit.json: $(au_show "$d/audit.json")"
  run_cli_timeout 120 evidence verify "$AU_EV" --json
  [ "$RC" -eq 0 ] || au_add "evidence verify rc=$RC"
  out="$AU_DIR/out/bundle"
  run_cli_timeout 120 evidence export "$AU_EV" --out "$out" --json
  [ "$RC" -eq 0 ] || au_add "evidence export rc=$RC $(au_show "$OUT")"
  grep -q 'svc' "$out/report.html" 2>/dev/null || au_add "the exported report does not name the account svc"
  "$ROOT/target/debug/sysemble-verify" "$out" >"$AU_DIR/verify.txt" 2>&1 || au_add "sysemble-verify: $(au_show "$AU_DIR/verify.txt")"
  # Nothing of the system was started, and nothing is left.
  [ ! -e "$d/serial.log" ] || [ ! -s "$d/serial.log" ] || au_add "the judged machine has a serial log"
  au_left "after two verdicts"
  au_done "a sealed verdict passes the careful system ($good) and fails the careless one ($AU_EV); the bundle checks out and its report says why"
}

r876() {
  au_need || return 0
  head -c 1048576 /dev/urandom >"$AU_REPO/out/noise.raw"
  au_audit inconclusive out/noise.raw
  [ "$(au_value '.data.result.reason')" = not_read ] || au_add "noise: reason [$(au_value '.data.result.reason')]"
  { printf 'QFI\373'; head -c 1048572 /dev/zero; } >"$AU_REPO/out/other.qcow2"
  run_cli_timeout 60 audit "$AU_ENV" out/other.qcow2 --wait=50 --json
  [ "$(au_value '.error.code')" = SYSEMBLE_INVALID_ARGUMENT ] || au_add "a qcow2: $(au_show "$OUT")"
  au_value '.error.next // .error.message' | grep -q 'qemu-img convert' || au_add "a qcow2: it does not say how to convert it: $(au_value '.error.next // empty')"
  au_left "after what could not be read"
  au_done "a disk that cannot be read is no conclusion, with the reason; a qcow2 is refused with the command that converts it"
}

# The workspace itself: Debian, with a package database.
r877() {
  au_need || return 0
  printf 'apiVersion: sysemble.dev/target/v1\nimage: checkpoint\narch: %s\nbackend: workspace\n' "$GUEST_ARCH" >"$AU_REPO/mp/au-self.yaml"
  printf 'apiVersion: sysemble.dev/check/v1\ntarget: mp/au-self.yaml\nsteps:\n  - audit: {fail_on: critical}\n' >"$AU_REPO/mp/au-self-check.yaml"
  au_verify mp/au-self-check.yaml pass
  local d="$SYSEMBLE_HOME/evidence/${AU_EV:-none}"
  jq -e '.system.id == "debian" and .system.packages.manager == "dpkg" and .system.packages.installed > 100 and .disk.files > 10000' "$d/audit.json" >/dev/null 2>&1 \
    || au_add "the workspace's disk: $(jq -c '{disk, system, limits}' "$d/audit.json" 2>/dev/null | head -c 500)"
  local missed; missed=$(jq -r '[.rules[] | select(.exam == "missed") | .id] | join(" ")' "$d/audit.json" 2>/dev/null)
  [ -z "$missed" ] || au_add "these did not notice their planted defect: $missed"
  au_left "after the workspace"
  au_done "the workspace's own state, $(jq '.disk.files' "$d/audit.json" 2>/dev/null) files of $(jq '.system.packages.installed' "$d/audit.json" 2>/dev/null) packages, in $(jq '[.took_ms[]] | add' "$d/audit.json" 2>/dev/null) ms ($AU_EV): $(jq -r '[.rules[] | select(.outcome == "fail") | "\(.id) \(.count)"] | join(", ")' "$d/audit.json" 2>/dev/null | head -c 500)"
}

r878() {
  au_need || return 0
  local before after job="" helpers waiting i=0
  before=$($SHA256 "$AU_REPO/out/fieldbox.raw" | cut -c1-64)
  # `audit` waits by itself, so it is started beside and its job looked up.
  "$CLI" audit "$AU_ENV" out/fieldbox.raw --json >"$AU_DIR/cancelled.json" 2>&1 &
  waiting=$!
  while [ "$i" -lt 100 ]; do
    run_cli_timeout 20 job list --json
    job=$(jq -r '[.data.jobs[] | select((.kind | startswith("audit.run")) and .state == "running") | .job][0] // empty' "$OUT" 2>/dev/null)
    [ -n "$job" ] && break
    sleep 0.05
    i=$((i + 1))
  done
  [ -n "$job" ] || au_add "no running look was found to cancel: $(au_show "$AU_DIR/cancelled.json")"
  run_cli_timeout 60 job cancel "$job" --json
  [ "$RC" -eq 0 ] || au_add "cancel: rc=$RC $(au_show "$OUT")"
  [ "$(wait_job_terminal "$job" 60)" = cancelled ] || au_add "the cancelled look: $(au_show "$OUT")"
  wait "$waiting" && au_add "the command that waited for it ended with 0"
  au_left "after a cancelled look"
  after=$($SHA256 "$AU_REPO/out/fieldbox.raw" | cut -c1-64)
  [ "$before" = "$after" ] || au_add "the disk that was looked at has changed"
  helpers=$(pgrep -f "sysemble-vm serve.*$AU_DIR/home/runners" 2>/dev/null | wc -l | tr -d ' ')
  [ "$helpers" = 0 ] || au_add "$helpers machines are left"
  au_done "a cancelled look leaves no machine and nothing on disk, and the disk it was given is as it was"
}

# Every TCP port of a running Debian, from the other end of its card.
r879() {
  au_need || return 0
  if ! mp_material; then skip "no image of a peer target: ${MP_WHY:-unknown}"; return 0; fi
  if ! mp_prepare_ssh; then skip "no SSH copy of the image: $MP_SSH_WHY"; return 0; fi
  printf 'apiVersion: sysemble.dev/target/v1\nimage: mp/debian-ssh.raw\narch: %s\nbackend: peer\ncpus: 2\nmemory_mb: 1024\nnetwork: ssh\naccess:\n  ssh: {user: root, key: mp/id}\n' "$GUEST_ARCH" >"$AU_REPO/mp/au-target.yaml"
  {
    printf 'apiVersion: sysemble.dev/check/v1\ntarget: mp/au-target.yaml\nsteps:\n  - boot: {}\n  - wait: {stage: login, timeout: 180}\n'
    printf '  - assert: {exec: "systemd-run --quiet --unit=au-listen busybox nc -lk -p 47021 || (setsid python3 -m http.server 47021 >/dev/null 2>&1 & sleep 2)", timeout: 60}\n'
    printf '  - assert: {probe: {tcp_only: [22]}}\n'
  } >"$AU_REPO/mp/au-ports.yaml"
  run_cli_timeout 600 check run "$AU_ENV" --file mp/au-ports.yaml --wait=560 --json
  local step; step=$(jq -c '[.data.result.runs[0].steps[]? | select(.probe.ports != null)][0]' "$OUT" 2>/dev/null)
  [ "$(printf '%s' "$step" | jq -r .verdict)" = fail ] || au_add "an open port that is not allowed: $(jq -c '[.data.result.runs[]?.steps[]? | "\(.kind) \(.verdict) \((.detail // "")[0:200])"]' "$OUT" 2>/dev/null | head -c 600)"
  printf '%s' "$step" | jq -e '.probe.from == "runtime" and (.probe.ports.open | index(22) != null and index(47021) != null) and (.probe.ports.open_count + .probe.ports.closed + .probe.ports.no_answer == 65535)' >/dev/null 2>&1 \
    || au_add "the ports: $(printf '%s' "$step" | jq -c .probe | head -c 300)"
  mp_clear_targets
  au_done "all 65535 ports of a running Debian in $(printf '%s' "$step" | jq '(.probe.elapsed_ms / 1000 | floor)') s: $(printf '%s' "$step" | jq -c '.probe.ports')"
}

au_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,AU,*|*,R87[0-9],*) return 0 ;;
  esac
  return 1
}

au_segment_run() {
  au_wanted || return 0
  printf '\n--- AU segment (a system'"'"'s disk from outside, 0038) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  r870
  mp_check R871 "a careful system against its declaration" r871
  mp_check R872 "a careless system: eight mistakes" r872
  mp_check R873 "without a declaration" r873
  mp_check R874 "a declaration drafted from the disk" r874
  mp_check R875 "sealed verdicts and what leaves the app" r875
  mp_check R876 "disks that cannot be read" r876
  mp_check R877 "the workspace's own state" r877
  mp_check R878 "a cancelled look" r878
  mp_check R879 "every TCP port of a running machine" r879
  au_end
}
