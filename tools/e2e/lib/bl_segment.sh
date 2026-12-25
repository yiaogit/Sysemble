# The BL segment of runtime_real.sh: the security baseline checks shipped in
# checks/baseline/ (docs/design/0033-baseline-checks.md), checks R790-R799.
# Sourced after the MV segment; it uses the MP segment's image and helpers.
#
# One peer image is brought into the state all six checks ask for
# (fixtures/bl/prepare.sh, in a chroot inside the workspace). Each check is
# then run twice as a self-test. Every self-test starts from a fresh clone of
# that image, so the second run plants the defect by hand in a copy: a check
# file made from the shipped one, whose first steps run the shipped
# defect.sh. The first run must pass, the second must fail in the check's own
# script, with the words that belong to this defect.

BL_ENV=""
BL_DIR=""
BL_REPO=""
BL_READY=0
BL_PROBLEMS=""
BL_SHIPPED="$ROOT/checks/baseline"

bl_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
bl_add() { BL_PROBLEMS="$BL_PROBLEMS $*;"; }
bl_done() {
  if [ -z "$BL_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    fail "$BL_PROBLEMS"
  fi
}

bl_need() {
  [ "$BL_READY" -eq 1 ] && return 0
  skip "the BL setup (R790) did not go through"
  return 1
}

# The shipped check with the defect planted first. `cut`: the power is cut
# after that, so that the check meets a machine that has started with the
# defect; `live`: the check goes on in the same boot.
bl_with_defect() { # check cut|live
  python3 - "$1" "$2" "$BL_REPO/checks/baseline/$1" <<'PY'
import sys
name, how, directory = sys.argv[1:4]
text = open(directory + "/check.yaml", encoding="utf-8").read()
first = "  - wait: {stage: login}\n"
head, found, tail = text.partition(first)
if not found:
    sys.exit("no first wait in the check of " + name)
planted = (
    "  - copy: {to: /var/tmp/defect.sh, src: checks/baseline/%s/defect.sh}\n"
    '  - assert: {exec: "sh /var/tmp/defect.sh && sync", timeout: 120}\n' % name
)
if how == "cut":
    planted += "  - fault: {power_cut: {after_s: 1}}\n  - boot: {}\n" + first
with open(directory + "/check.with-defect.yaml", "w", encoding="utf-8") as out:
    out.write(head + first + planted + tail)
print(2 + planted.count("  - "))
PY
}

# What a self-test's answer says that it should not, or nothing. A failure
# has to come from the check's script, after the planted steps, and in its
# words.
bl_judge() { # file pass|fail planted-steps words
  jq -r --arg want "$2" --argjson after "$3" --arg words "$4" '
    .data as $d | ($d.result.runs[0].steps // []) as $steps
    | [ (if $d.state == "succeeded" then empty else "job state \($d.state)" end),
        (if $d.result.verdict == $want then empty
         else "verdict \($d.result.verdict) (\($d.result.reason)), expected \($want)" end),
        ($steps[] | select($want == "pass" and .verdict != "pass" and .reason != "not_run")
          | "step \(.index) \(.kind): \(.detail)"),
        (if $want == "fail" then
           ([$steps[] | select(.verdict != "pass")][0]) as $first
           | if $first == null then "no step failed"
             elif $first.index <= $after then "step \($first.index) failed, which plants the defect: \($first.detail)"
             elif (($first.detail // "") | contains($words) | not) then "step \($first.index) says \($first.detail), expected [\($words)]"
             else empty end
         else empty end)
      ] | join(", ")' "$1" 2>/dev/null || printf 'not a self-test result: %s' "$(bl_show "$1" 300)"
}

bl_run() { # file-below-/work
  mp_clear_targets
  run_cli_timeout 1500 check run "$BL_ENV" --file "$1" --wait=1440 --json
}

# One check both ways.
bl_both() { # id check cut|live words
  bl_need || return 0
  BL_PROBLEMS=""
  local said planted
  bl_run "checks/baseline/$2/check.yaml"
  said=$(bl_judge "$OUT" pass 0 "")
  [ -z "$said" ] || bl_add "on the prepared machine: $said"
  if ! planted=$(bl_with_defect "$2" "$3" 2>&1); then
    bl_add "$planted"
  else
    bl_run "checks/baseline/$2/check.with-defect.yaml"
    said=$(bl_judge "$OUT" fail "$planted" "$4")
    [ -z "$said" ] || bl_add "with its defect: $said"
  fi
  bl_done "$1 $2: passes on the prepared machine, fails with its defect ($4)"
}

bl_begin() {
  host_stop
  BL_ENV="bl-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  BL_DIR="$TMP/bl"
  BL_REPO="$BL_DIR/repo"
  mkdir -p "$BL_DIR/home/images" "$BL_REPO/mp" "$BL_REPO/checks" "$BL_DIR/out" || return 1
  cp -R "$BL_SHIPPED" "$BL_REPO/checks/baseline" || return 1
  cp "$ROOT/tools/e2e/fixtures/bl/prepare.sh" "$BL_REPO/mp/bl-prepare.sh" || return 1
  # The MP segment is over; its helpers now work on this workspace.
  MP_ENV=$BL_ENV
  MP_DIR=$BL_DIR
  MP_REPO=$BL_REPO
  MP_SESSION=bl
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  export SYSEMBLE_HOME="$BL_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$BL_ENV" --repo "$BL_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.state' "$OUT")" = ready ]
}

bl_end() {
  if [ -n "$BL_ENV" ] && [ -n "$HOST_PID" ]; then
    mp_clear_targets
    run_cli_timeout 120 env rm "$BL_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$BL_DIR" ] && chmod -R u+w "$BL_DIR/home/evidence" "$BL_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

# The MP segment's SSH copy, brought into the baseline's state in a chroot.
# The workspace has the same architecture, and the network for packages.
bl_prepare() {
  cat >"$BL_REPO/mp/bl-inject.sh" <<'INJECT'
#!/bin/sh
# Inside the workspace, as root.
set -eu
dev=$(losetup -fP --show /work/mp/debian-ssh.raw)
r=/mnt/bl
finish() {
  for sub in proc sys dev; do umount "$r/$sub" 2>/dev/null || true; done
  umount "$r" 2>/dev/null || true
  losetup -d "$dev" 2>/dev/null || true
}
trap finish EXIT
udevadm settle 2>/dev/null || sleep 1
root=""
for part in "$dev"p*; do
  if [ "$(blkid -o value -s TYPE "$part" 2>/dev/null)" = ext4 ]; then root=$part; break; fi
done
[ -n "$root" ] || { echo "no ext4 partition"; exit 4; }
mkdir -p "$r"
mount "$root" "$r"
mount -t proc proc "$r/proc"
mount -t sysfs sysfs "$r/sys"
mount --bind /dev "$r/dev"
# The workspace's name servers, for the packages only.
resolv="$r/etc/resolv.conf"
[ ! -L "$resolv" ] && [ ! -e "$resolv" ] || mv "$resolv" "$resolv.kept"
cat /etc/resolv.conf >"$resolv"
install -m 0755 /work/mp/bl-prepare.sh "$r/root/bl-prepare.sh"
chroot "$r" /bin/sh /root/bl-prepare.sh
rm -f "$r/root/bl-prepare.sh" "$r/etc/resolv.conf"
[ ! -L "$resolv.kept" ] && [ ! -e "$resolv.kept" ] || mv "$resolv.kept" "$resolv"
sync
echo injected
INJECT
  run_cli_timeout 900 env exec "$BL_ENV" --json -- sudo -n sh /work/mp/bl-inject.sh
  [ "$RC" -eq 0 ] && jqr '.data.stdout // empty' "$OUT" | grep -q injected
}

r790() {
  ID=R790
  if ! bl_begin; then fail "a workspace for the BL segment did not start: $(bl_show "$OUT" 300) $(bl_show "$HOST_LOG" 300)"; return 0; fi
  if ! mp_material; then fail "the image of a peer target: ${MP_WHY:-unknown}"; return 0; fi
  if ! mp_prepare_ssh; then fail "the SSH copy of the image: $MP_SSH_WHY"; return 0; fi
  if ! bl_prepare; then fail "bringing the image into the baseline's state rc=$RC: $(jqr '(.data.stdout // "") + (.data.stderr // "") + (.error.message // "")' "$OUT" | tail -c 500 | tr '\n' ' ')"; return 0; fi
  cat >"$BL_REPO/checks/baseline/target.yaml" <<YAML
apiVersion: sysemble.dev/target/v1
image: mp/debian-ssh.raw
arch: $GUEST_ARCH
backend: peer
cpus: 2
memory_mb: 2048
network: ssh
access:
  ssh: {user: root, key: mp/id}
YAML
  BL_READY=1
  pass "$BL_ENV ready; image $MP_IMAGE_NAME ($MP_HOW) in the state the baseline asks for"
}

# The filter's defect shows only after a power cut, so the first boot after
# planting it has the rules: planted live, the comparison itself must fail.
r791() { bl_both R791 packet-filter-power-cut live "the packet filter after the power cut is not the one before it"; }
r792() { bl_both R792 declared-tcp-ports cut "listening without being declared: 47021"; }
r793() { bl_both R793 ssh-keys-only cut "passwordauthentication is 'yes'"; }
r794() { bl_both R794 privileged-programs cut "/usr/local/bin/sysemble-defect-setuid"; }
r795() { bl_both R795 services-after-reboot cut "sysemble-defect-failed.service"; }
r796() { bl_both R796 audit-disk-full cut "audit records are not in"; }

# Verdicts, which need the checker machine's image: the two views from outside
# (design 0035; with their defects they are R824 and R826), and a check that
# goes in.
bl_sealed() { # id file-below-checks/baseline
  bl_need || return 0
  BL_PROBLEMS=""
  mp_clear_targets
  run_cli_timeout 1500 verify "$BL_ENV" --file "checks/baseline/$2" --wait=1440 --json
  if [ "$(jqr '.error.code // empty' "$OUT")" = SYSEMBLE_HOST_UNSUPPORTED ]; then
    skip "a sealed verdict of $2: $(jqr '.error.message' "$OUT" | head -c 300)"
    return 0
  fi
  jqb '.data.state == "succeeded" and .data.result.verdict == "pass" and (.data.result.evidence | test("^e[1-9][0-9]*$"))' \
    || bl_add "the verdict: $(jq -c '{error, state: .data.state, verdict: .data.result.verdict, reason: .data.result.reason}' "$OUT" 2>/dev/null | head -c 500)"
  bl_done "$1 $2 as a sealed verdict passes, evidence $(jqr '.data.result.evidence // empty' "$OUT")"
}
r797() { bl_sealed R797 declared-tcp-ports/check.outside.yaml; }
r798() { bl_sealed R798 ssh-keys-only/check.outside.yaml; }
r799() { bl_sealed R799 packet-filter-power-cut/check.yaml; }

bl_check() {
  local started before
  started=$(now_ms)
  before=$((PASS + FAIL + SKIP))
  check "$@"
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

bl_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,BL,*|*,R79[0-9],*) return 0 ;;
  esac
  return 1
}

bl_segment_run() {
  bl_wanted || return 0
  printf '\n--- BL segment (security baseline checks 0033) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  local started; started=$(now_ms)
  r790
  printf '     %-4s took %s s\n' R790 "$(( ($(now_ms) - started) / 1000 ))"
  bl_check R791 "packet filter after a power cut" r791
  bl_check R792 "declared TCP ports, from inside" r792
  bl_check R793 "SSH keys only" r793
  bl_check R794 "privileged programs" r794
  bl_check R795 "services after a reboot" r795
  bl_check R796 "audit records with the disk full" r796
  bl_check R797 "declared TCP ports, from outside" r797
  bl_check R798 "SSH logins on offer, from outside" r798
  bl_check R799 "a baseline check as a sealed verdict" r799
  bl_end
  printf 'BL segment took %s s\n' "$(( ($(now_ms) - started) / 1000 ))"
}

# ------------------------------------------------------------------- BLW
# The second form of the checks, for a workspace itself (check.workspace.yaml):
# checks R840-R846, `--only BLW`. The work is the same fixtures/bl/prepare.sh,
# done in the running workspace. Every verdict is on a sealed copy of a
# checkpoint; no peer image and no checker machine is needed, but the
# workspace needs the network for its packages.

BLW_ENV=""
BLW_DIR=""
BLW_REPO=""
BLW_BASE=""
BLW_READY=0

# What is wrong with a comparison. The state after the work has to pass; the
# effect has to be one of those given.
blw_judge_pair() { # file effects...
  local file=$1
  shift
  jq -r --arg wanted "$*" '
    (.data.result // {}) as $r | ($wanted | split(" ")) as $w
    | [ (if $r.head.result == "pass" then empty else "after the work: \($r.head.result)" end),
        (if ($r.effect as $e | $w | index([$e])) then empty else "effect \($r.effect), expected \($wanted)" end)
      ] | join(", ")' "$file" 2>/dev/null || printf 'not a comparison: %s' "$(bl_show "$file" 300)"
}

blw_judge_probe() { # file
  jq -r '(.data.result // {}) as $r
    | if $r.sensitive == true then ""
      else "sensitive=\($r.sensitive) (without the defect \($r.control.result), with it \($r.result), \($r.why))" end' "$1" 2>/dev/null \
    || printf 'not a probe: %s' "$(bl_show "$1" 300)"
}

# Why the last step of a verdict came out as it did, for the report.
blw_why() { # evidence
  [ -n "$1" ] || return 0
  run_cli evidence show "$1" --json
  jqr '[.data.manifest.runs[0].steps[] | select(.verdict != "pass" and .reason != "not_run")][0].detail // empty' "$OUT" | head -c 400
}

blw_both() { # id check words-with-the-defect effects...
  if [ "$BLW_READY" -ne 1 ]; then skip "the BLW setup (R840) did not go through"; return 0; fi
  local id=$1 name=$2 words=$3 file="checks/baseline/$2/check.workspace.yaml" said evidence
  shift 3
  BL_PROBLEMS=""
  run_cli_timeout 2700 verify compare "$BLW_ENV" --check "$file" --base "$BLW_BASE" --wait=2600 --json
  said=$(blw_judge_pair "$OUT" "$@")
  if [ -n "$said" ]; then
    evidence=$(jqr '.data.result.head.evidence // empty' "$OUT")
    bl_add "compare: $said $(blw_why "$evidence")"
  fi
  run_cli_timeout 2700 verify probe "$BLW_ENV" --check "$file" --wait=2600 --json
  said=$(blw_judge_probe "$OUT")
  evidence=$(jqr '.data.result.evidence // .data.result.control.evidence // empty' "$OUT")
  if [ -n "$said" ]; then
    bl_add "probe: $said $(blw_why "$evidence")"
  else
    said=$(blw_why "$evidence")
    case "$said" in *"$words"*) ;; *) bl_add "with its defect it says [$said], expected [$words]" ;; esac
  fi
  bl_done "$id $name on the workspace itself: compared, and it notices its defect ($words)"
}

r840() {
  ID=R840
  host_stop
  BLW_ENV="blw-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  BLW_DIR="$TMP/blw"
  BLW_REPO="$BLW_DIR/repo"
  mkdir -p "$BLW_DIR/home/images" "$BLW_REPO/checks" || { fail "no directory for the BLW segment"; return 0; }
  cp -R "$BL_SHIPPED" "$BLW_REPO/checks/baseline"
  cp "$ROOT/tools/e2e/fixtures/bl/prepare.sh" "$BLW_REPO/prepare.sh"
  export SYSEMBLE_HOME="$BLW_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || { fail "the runtime did not start for the BLW segment: $(bl_show "$HOST_LOG" 300)"; return 0; }
  run_cli_timeout 400 env up --name "$BLW_ENV" --repo "$BLW_REPO" --cpus 2 --memory-mb 2048 --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "env up rc=$RC: $(bl_show "$OUT" 400)"; return 0; }
  run_cli env checkpoint "$BLW_ENV" --json
  BLW_BASE=$(jqr '.data.checkpoint // empty' "$OUT")
  [ -n "$BLW_BASE" ] || { fail "no checkpoint before the work: $(bl_show "$OUT")"; return 0; }
  run_cli_timeout 900 env exec "$BLW_ENV" --json -- sudo -n sh /work/prepare.sh
  [ "$RC" -eq 0 ] || { fail "the work in the workspace rc=$RC: $(jqr '(.data.stdout // "") + (.data.stderr // "") + (.error.message // "")' "$OUT" | tail -c 500 | tr '\n' ' ')"; return 0; }
  # What the workspace's image has beyond a small server's programs is
  # declared, as a person would who has read the list.
  run_cli_timeout 300 env exec "$BLW_ENV" --json -- sudo -n sh -c 'find / -xdev -type f -perm -4000 -printf "ALLOW=setuid %p\n"; find / -xdev -type f -perm -2000 -printf "ALLOW=setgid %p\n"; find / -xdev -type f -exec getcap {} + | sed "s/^/ALLOW=capability /"'
  jqr '.data.stdout // empty' "$OUT" | grep '^ALLOW=' >>"$BLW_REPO/checks/baseline/privileged-programs/params.conf" \
    || { fail "the workspace's privileged programs could not be listed: $(bl_show "$OUT")"; return 0; }
  sh "$BLW_REPO/checks/baseline/pin.sh" >/dev/null || { fail "pin.sh failed on the copy of the checks"; return 0; }
  BLW_READY=1
  pass "R840 $BLW_ENV: state $BLW_BASE kept, then brought into the state the baseline asks for"
}

r841() { blw_both R841 packet-filter-power-cut "the packet filter after the power cut is not the one before it" caused; }
r842() { blw_both R842 declared-tcp-ports "listening without being declared: 47021" caused already_true; }
# Sysemble sets up the workspace's SSH server for keys only by itself.
r843() { blw_both R843 ssh-keys-only "passwordauthentication is 'yes'" already_true; }
# Before the work there is no `getcap`, and a missing tool is a failure.
r844() { blw_both R844 privileged-programs "/usr/local/bin/sysemble-defect-setuid" caused already_true; }
r845() { blw_both R845 services-after-reboot "sysemble-defect-failed.service" caused already_true; }
r846() { blw_both R846 audit-disk-full "audit records are not in" caused; }

blw_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in *,BLW,*|*,R84[0-6],*) return 0 ;; esac
  return 1
}

# `--only BLW` is the whole segment.
blw_check() {
  local kept=$ONLY_SET
  case ",$ONLY," in *,BLW,*) ONLY_SET=0 ;; esac
  bl_check "$@"
  ONLY_SET=$kept
}

blw_segment_run() {
  blw_wanted || return 0
  printf '\n--- BLW segment (security baseline checks on a workspace itself) ---\n'
  r840
  blw_check R841 "packet filter, before and after" r841
  blw_check R842 "declared TCP ports, before and after" r842
  blw_check R843 "SSH keys only, before and after" r843
  blw_check R844 "privileged programs, before and after" r844
  blw_check R845 "services after a reboot, before and after" r845
  blw_check R846 "audit records with the disk full, before and after" r846
  if [ -n "$BLW_ENV" ] && [ -n "$HOST_PID" ]; then
    run_cli_timeout 120 env rm "$BLW_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -z "$BLW_DIR" ] || chmod -R u+w "$BLW_DIR/home/evidence" "$BLW_DIR/home/artifacts" 2>/dev/null || true
}
