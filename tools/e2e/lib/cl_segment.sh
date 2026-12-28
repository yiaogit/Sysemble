# The CL segment of runtime_real.sh: claims, verdicts with a control, probes
# and confirmed checks (docs/plan/MC-contract.md). Checks R760-R772.
# Sourced after the MV segment.
#
# One real workspace. The "agent" gives it a firewall rule that the system
# loads at every boot; every verdict boots a copy of a checkpoint of that
# workspace in a sealed machine, cuts its power, boots it again and asks the
# kernel for the rule. The workspace is in a home of its own.

CL_ENV=""
CL_DIR=""
CL_REPO=""
CL_READY=0
CL_BASE=""
CL_AFTER=""
CL_PROBLEMS=""
CL_SESSION="cl"

cl_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
cl_add() { CL_PROBLEMS="$CL_PROBLEMS $*;"; }
cl_found() { [ -z "$2" ] || cl_add "$1: $2"; } # where problem-text
cl_done() { if [ -z "$CL_PROBLEMS" ]; then pass "$1"; else fail "$CL_PROBLEMS"; fi; }

cl_need() {
  CL_PROBLEMS=""
  [ "$CL_READY" -eq 1 ] && return 0
  skip "the CL setup (R760) did not go through"
  return 1
}

# One request as the app's user, its last frame in $OUT.
cl_user() { # method params
  CLI_SEQ=$((CLI_SEQ + 1))
  OUT="$TMP/evidence/cli-$CLI_SEQ.out"
  socket_call "$1" "$2" "$CL_SESSION" user >"$OUT" 2>"$TMP/evidence/cli-$CLI_SEQ.err"
  RC=$?
}

# A shell script in the workspace, as its user.
cl_guest() { run_cli_timeout 180 env exec "$CL_ENV" --json -- sh -c "$1"; }

# A long operation to its end: the job's record in $OUT.
cl_job() { run_cli_timeout 900 "$@" --wait=800 --json; }

# ---------------------------------------------------------------- judges
# Each takes a file with an answer and prints what is wrong with it; they
# ask nothing of the runtime (cl_segment_selftest.sh runs them).

cl_judge_pair() { # file base-result head-result effect
  jq -r --arg base "$2" --arg head "$3" --arg effect "$4" '
    (.data.result // {}) as $r |
    [ (if $r.base.result == $base then empty else "before=\($r.base.result), expected \($base)" end),
      (if $r.head.result == $head then empty else "after=\($r.head.result), expected \($head)" end),
      (if $r.effect == $effect then empty else "effect=\($r.effect), expected \($effect)" end),
      (if $r.base.evidence != $r.head.evidence then empty else "the two sides have the same evidence" end)
    ] | join(", ")' "$1" 2>/dev/null || printf 'not a comparison'
}

# The side before the work: judged by this comparison, or an earlier verdict
# (EVIDENCE) used again. The side after it is judged every time.
cl_judge_before() { # file now|again evidence
  jq -r --arg how "$2" --arg evidence "$3" '
    (.data.result // {}) as $r |
    [ (if $how == "again" then
        (if $r.base.judged_at then empty else "the state before the work was judged once more" end),
        (if $r.base.evidence == $evidence then empty else "evidence \($r.base.evidence), expected \($evidence)" end)
      else
        (if $r.base.judged_at then "an earlier verdict was used" else empty end),
        (if $r.base.evidence != $evidence then empty else "the evidence is the earlier one" end)
      end),
      (if $r.head.judged_at then "an earlier verdict was used for the state after the work" else empty end)
    ] | join(", ")' "$1" 2>/dev/null || printf 'not a comparison'
}

cl_judge_probe() { # file true|false|null
  jq -r --argjson want "$2" '
    (.data.result // {}) as $r |
    if ($r | has("sensitive")) and $r.sensitive == $want then ""
    else "sensitive=\($r.sensitive), expected \($want) (control \($r.control.result), with the defect \($r.result), why \($r.why))" end' "$1" 2>/dev/null || printf 'not a probe'
}

cl_judge_claim() { # file id effect
  jq -r --arg id "$2" --arg effect "$3" '
    [.data.claims[]? | select(.id == $id)] as $c |
    if ($c | length) != 1 then "claim \($id) is listed \($c | length) times"
    elif $c[0].effect == $effect then ""
    else "claim \($id): \($c[0].effect), expected \($effect)" end' "$1" 2>/dev/null || printf 'not a list of claims'
}

# ---------------------------------------------------------------- material

cl_check() { # name command [more yaml steps]
  { printf 'apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n'
    printf '  - assert: {exec: %s, timeout: 120}\n' "$(jq -n --arg c "$2" '$c')"
    [ -z "${3:-}" ] || printf '%s\n' "$3"
  } >"$CL_REPO/$1"
}

cl_material() {
  local settled='systemctl is-system-running --wait >/dev/null 2>&1;'
  local rule="$settled sudo -n nft list table inet e2e_cl | grep -q 'tcp dport 8099 drop'"
  local again
  again=$(printf '  - fault: {power_cut: {after_s: 0}}\n  - boot: {}\n  - assert: {exec: %s, timeout: 120}' "$(jq -n --arg c "$rule" '$c')")
  # No `arch`: it is the workspace's own, on either host.
  printf 'apiVersion: sysemble.dev/target/v1\nbackend: workspace\nimage: checkpoint\nmemory_mb: 2048\n' >"$CL_REPO/target.yaml"
  cl_check firewall.yaml "$rule" "$again"
  cl_check root.yaml 'test "$(id -u root)" = 0'
  cl_check never.yaml 'test -e /etc/e2e-cl-never-made'
  cl_check note.yaml 'grep -qx kept /etc/e2e-cl-note'
  cl_check empty.yaml 'true'
  cl_check outside.yaml "! { $CL_OUT; } && ! ls /work/target.yaml"
  cat >"$CL_REPO/firewall.defect.sh" <<'SH'
#!/bin/sh
# defect: firewall-not-loaded
# breaks: the firewall is neither loaded now nor at the next boot
set -e
systemctl disable --now nftables
nft delete table inet e2e_cl 2>/dev/null || true
SH
}

# Reaches the outside, where there is a way out.
CL_OUT="timeout 8 bash -c 'exec 3<>/dev/tcp/1.1.1.1/443' 2>/dev/null"

# What the "agent" does: the rule, loaded now and at every boot, and a file
# gone that was there before.
CL_WORK='set -e
printf "table inet e2e_cl {\n  chain input {\n    type filter hook input priority 10; policy accept;\n    tcp dport 8099 drop\n  }\n}\n" | sudo -n tee /etc/nftables.conf >/dev/null
sudo -n systemctl enable nftables
sudo -n nft -f /etc/nftables.conf
sudo -n rm /etc/e2e-cl-note
sync'

# ------------------------------------------------------------------ checks

cl_begin() {
  host_stop
  CL_ENV="cl-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  CL_DIR="$TMP/cl"
  CL_REPO="$CL_DIR/repo"
  mkdir -p "$CL_DIR/home/images" "$CL_REPO" || return 1
  export SYSEMBLE_HOME="$CL_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  cl_material
  host_start 1
}

r760() {
  ID=R760
  cl_begin || { fail "R760 the runtime did not start for the CL segment: $(cl_show "$HOST_LOG")"; return 0; }
  run_cli_timeout 400 env up --name "$CL_ENV" --repo "$CL_REPO" --cpus 2 --memory-mb 2048 --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R760 env up rc=$RC: $(cl_show "$OUT" 400)"; return 0; }
  cl_guest 'echo kept | sudo -n tee /etc/e2e-cl-note >/dev/null; sync'
  run_cli env checkpoint "$CL_ENV" --json
  CL_BASE=$(jqr '.data.checkpoint // empty' "$OUT")
  [ -n "$CL_BASE" ] || { fail "R760 no checkpoint before the work: $(cl_show "$OUT")"; return 0; }
  cl_guest "$CL_WORK"
  [ "$RC" -eq 0 ] || { fail "R760 the work in the workspace failed rc=$RC: $(cl_show "$OUT")"; return 0; }
  CL_READY=1
  pass "R760 $CL_ENV: state $CL_BASE kept, then a firewall rule that is loaded at every boot"
}

r761() {
  cl_need || return 0
  run_cli claim add "$CL_ENV" --text "port 8099 stays closed after a power cut" --check firewall.yaml --base "$CL_BASE" --json
  [ "$(jqr '.data.id' "$OUT")" = k1 ] || cl_add "claim add: $(cl_show "$OUT")"
  run_cli claim list "$CL_ENV" --json
  cl_found "before any verdict" "$(cl_judge_claim "$OUT" k1 no_evidence)"
  cl_job verify compare "$CL_ENV" --check firewall.yaml --base "$CL_BASE"
  cl_found "comparison" "$(cl_judge_pair "$OUT" fail pass caused)"
  CL_AFTER=$(jqr '.data.result.head.checkpoint // empty' "$OUT")
  cl_done "R761 the rule is not there before the work and is there after it, also after a power cut: caused"
}

r762() {
  cl_need || return 0
  run_cli claim list "$CL_ENV" --json
  cl_found "before the confirmation" "$(cl_judge_claim "$OUT" k1 unconfirmed_check)"
  run_cli check show "$CL_ENV" --file firewall.yaml --json
  local seen; seen=$(jqr '.data.sha256 // empty' "$OUT")
  jqb '.data.content | contains("e2e_cl")' || cl_add "check show has not the check's text: $(cl_show "$OUT")"
  socket_call check.confirm "{\"env\":\"$CL_ENV\",\"path\":\"firewall.yaml\"}" "$CL_SESSION" agent >"$TMP/evidence/cl-agent.out" 2>/dev/null
  [ "$(jqr '.error.code // empty' "$TMP/evidence/cl-agent.out")" = SYSEMBLE_USER_IN_CONTROL ] || cl_add "an agent's confirmation was not refused: $(cl_show "$TMP/evidence/cl-agent.out")"
  cl_user check.confirm "{\"env\":\"$CL_ENV\",\"path\":\"firewall.yaml\",\"sha256\":\"$seen\"}"
  jqb '.result.confirmed == true' || cl_add "check.confirm: $(cl_show "$OUT")"
  run_cli claim list "$CL_ENV" --json
  cl_found "after the confirmation" "$(cl_judge_claim "$OUT" k1 caused)"
  cp "$CL_REPO/firewall.yaml" "$CL_DIR/firewall.kept"
  printf '# edited\n' >>"$CL_REPO/firewall.yaml"
  run_cli claim list "$CL_ENV" --json
  cl_found "after an edit" "$(cl_judge_claim "$OUT" k1 no_evidence)"
  cp "$CL_DIR/firewall.kept" "$CL_REPO/firewall.yaml"
  cl_done "R762 only a person confirms; unconfirmed_check becomes caused; an edit ends it"
}

r763() {
  cl_need || return 0
  run_cli claim add "$CL_ENV" --text "root is root" --check root.yaml --base "$CL_BASE" --json
  cl_job verify compare "$CL_ENV" --check root.yaml --base "$CL_BASE"
  cl_found "comparison" "$(cl_judge_pair "$OUT" pass pass already_true)"
  cl_done "R763 what was true before the work: already_true"
}

r764() {
  cl_need || return 0
  run_cli claim add "$CL_ENV" --text "the file was made" --check never.yaml --base "$CL_BASE" --json
  local id; id=$(jqr '.data.id' "$OUT")
  cl_job verify compare "$CL_ENV" --check never.yaml --base "$CL_BASE"
  cl_found "comparison" "$(cl_judge_pair "$OUT" fail fail refuted)"
  run_cli claim list "$CL_ENV" --json
  cl_found "claim" "$(cl_judge_claim "$OUT" "$id" refuted)"
  cl_done "R764 a false claim: refuted, confirmed or not"
}

r765() {
  cl_need || return 0
  run_cli claim add "$CL_ENV" --text "the note is still there" --check note.yaml --base "$CL_BASE" --json
  local id; id=$(jqr '.data.id' "$OUT")
  cl_job verify compare "$CL_ENV" --check note.yaml --base "$CL_BASE"
  cl_found "comparison" "$(cl_judge_pair "$OUT" pass fail regressed)"
  run_cli claim list "$CL_ENV" --json
  cl_found "claim" "$(cl_judge_claim "$OUT" "$id" regressed)"
  cl_done "R765 what the work broke: regressed"
}

r766() {
  cl_need || return 0
  cl_job verify probe "$CL_ENV" --check firewall.yaml --defect firewall.defect.sh
  cl_found "probe" "$(cl_judge_probe "$OUT" true)"
  run_cli claim list "$CL_ENV" --json
  jqb '[.data.claims[] | select(.id == "k1")][0].sensitive == true' || cl_add "the claim does not say the check is sensitive"
  cl_guest "sudo -n nft list table inet e2e_cl | grep -q 'tcp dport 8099 drop' && systemctl is-enabled nftables"
  [ "$RC" -eq 0 ] || cl_add "the defect reached the workspace itself: $(cl_show "$OUT")"
  cl_done "R766 the check notices the missing firewall; the workspace still has it"
}

r767() {
  cl_need || return 0
  cl_job verify probe "$CL_ENV" --check empty.yaml --defect firewall.defect.sh
  cl_found "probe" "$(cl_judge_probe "$OUT" false)"
  cl_done "R767 an empty check is exposed: it passes with the defect"
}

# The machine that is judged reaches nothing: not the outside, not /work.
# Shown only where the workspace itself does reach the outside.
cl_need_way_out() {
  cl_need || return 1
  cl_guest "$CL_OUT"
  [ "$RC" -eq 0 ] && return 0
  skip "$1: the workspace itself does not reach the outside, so this would show nothing"
  return 1
}

r768() {
  cl_need_way_out R768 || return 0
  cl_job verify "$CL_ENV" --file outside.yaml
  [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || cl_add "verdict: $(cl_show "$OUT" 600)"
  cl_done "R768 the judged machine has no way out and no shared directory"
}

# The same when the disk's own start-up script would let everything out.
r769() {
  cl_need_way_out R769 || return 0
  cl_guest 'sudo -n cp /usr/local/sbin/sysemble-bootstrap /root/bootstrap.kept && sudo -n sed -i "s/^configure_runner_firewall() {/configure_runner_firewall() {\n  return 0/" /usr/local/sbin/sysemble-bootstrap && sudo -n grep -A1 "^configure_runner_firewall" /usr/local/sbin/sysemble-bootstrap && sync'
  [ "$RC" -eq 0 ] || cl_add "the start-up script could not be changed: $(cl_show "$OUT")"
  cl_job verify "$CL_ENV" --file outside.yaml
  [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || cl_add "verdict: $(cl_show "$OUT" 600)"
  cl_guest 'sudo -n cp /root/bootstrap.kept /usr/local/sbin/sysemble-bootstrap && sync'
  cl_done "R769 the seal is the host's: it holds with a start-up script that lets everything out"
}

r770() {
  cl_need || return 0
  local job base head
  job=$(jq -rs '[.[] | select(.method == "verify.compare" and .actor == "system")] | last | .summary // empty' "$SYSEMBLE_HOME"/oplog/*.jsonl 2>/dev/null)
  case "$job" in compare:*) ;; *) cl_add "no line of the operation log ties the pair together: [$job]" ;; esac
  run_cli evidence list --workspace "$CL_ENV" --json
  base=$(jqr '[.data.evidence[] | select(.pair.role == "base")][0].id // empty' "$OUT")
  head=$(jqr '[.data.evidence[] | select(.pair.role == "base")][0].pair.other // empty' "$OUT")
  jqb "[.data.evidence[] | select(.id == \"$head\")][0].pair.other == \"$base\"" || cl_add "the two sides [$base] [$head] do not name each other"
  run_cli evidence verify --json
  [ "$RC" -eq 0 ] || cl_add "evidence verify rc=$RC: $(cl_show "$OUT")"
  cl_done "R770 the pair is in the evidence list and in the chain; every piece verifies"
}

r772() {
  cl_need || return 0
  local first second third began
  # A check of its own, so that nothing else in this segment is changed. Not in
  # the words of note.yaml: what goes by the contents would know its verdict.
  cl_check again.yaml 'test "$(cat /etc/e2e-cl-note)" = kept'
  began=$(now_ms)
  cl_job verify compare "$CL_ENV" --check again.yaml --base "$CL_BASE"
  first=$(( ($(now_ms) - began) / 1000 ))
  cl_found "first" "$(cl_judge_pair "$OUT" pass fail regressed)"
  cl_found "first" "$(cl_judge_before "$OUT" now none)"
  local evidence; evidence=$(jqr '.data.result.base.evidence // empty' "$OUT")
  began=$(now_ms)
  cl_job verify compare "$CL_ENV" --check again.yaml --base "$CL_BASE"
  second=$(( ($(now_ms) - began) / 1000 ))
  cl_found "second" "$(cl_judge_pair "$OUT" pass fail regressed)"
  cl_found "second" "$(cl_judge_before "$OUT" again "$evidence")"
  began=$(now_ms)
  cl_job verify compare "$CL_ENV" --check again.yaml --base "$CL_BASE" --fresh
  third=$(( ($(now_ms) - began) / 1000 ))
  cl_found "--fresh" "$(cl_judge_pair "$OUT" pass fail regressed)"
  cl_found "--fresh" "$(cl_judge_before "$OUT" now "$evidence")"
  cl_done "R772 the state before the work is judged once: $first s, then $second s, and $third s with --fresh"
}

r771() {
  cl_need || return 0
  local left; left=$(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | wc -l | tr -d ' ')
  [ "$left" -eq 0 ] || cl_add "$left machine directories are left"
  pgrep -fl 'sysemble-vm serve.*--mode runner' >"$TMP/evidence/cl-left.txt" 2>/dev/null && cl_add "a sealed machine still runs: $(cl_show "$TMP/evidence/cl-left.txt")"
  cl_done "R771 no sealed machine and no copy of a disk is left"
}

cl_end() {
  if [ -n "$CL_ENV" ] && [ -n "$HOST_PID" ]; then
    run_cli_timeout 120 env rm "$CL_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$CL_DIR" ] && chmod -R u+w "$CL_DIR/home/evidence" 2>/dev/null || true
  return 0
}

cl_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in *,CL,*|*,R7[67][0-9],*) return 0 ;; esac
  return 1
}

# `--only CL` is the whole segment.
cl_check_one() {
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP)) kept=$ONLY_SET
  case ",$ONLY," in *,CL,*) ONLY_SET=0 ;; esac
  check "$@"
  ONLY_SET=$kept
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

cl_segment_run() {
  cl_wanted || return 0
  printf '\n--- CL segment (claims, verdicts with a control) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  r760
  cl_check_one R761 "caused" r761
  cl_check_one R762 "confirming a check" r762
  cl_check_one R763 "already true" r763
  cl_check_one R764 "refuted" r764
  cl_check_one R765 "regressed" r765
  cl_check_one R766 "a check proven sensitive" r766
  cl_check_one R767 "an empty check exposed" r767
  cl_check_one R768 "no way out" r768
  cl_check_one R769 "no way out whatever the disk says" r769
  cl_check_one R770 "the pair in the records" r770
  cl_check_one R772 "before the work, judged once" r772
  cl_check_one R771 "nothing left" r771
  cl_end
}
