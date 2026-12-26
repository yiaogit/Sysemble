# The M2 segment of runtime_real.sh: checks R100-R124.
#
# Sourced by runtime_real.sh and uses its helpers (check, pass, fail, skip,
# run_cli_timeout, jqr, host_start, host_stop, now_ms). What each check
# stands for is the M2 contract, docs/plan/M2-contract.md L13: the numbered
# acceptance items ("item N" below) and the three speed targets.
#
# The segment runs in a data directory and a shared directory of its own,
# with a runtime started for it: whatever the M1 checks left behind (a stopped
# runtime, a history that was tampered with on purpose) does not reach it.
#
# One workspace, m2e2e. The target under test is the Debian cloud image from
# the manifest plus a first-boot seed built here; its login password is made
# up for each run, lives in one file in the temporary tree and never appears
# on a command line or in the output.
#
# Every check reports one line. A failing check names what it saw: nothing
# here is adjusted to what the runtime happens to do.

M2_ENV=m2e2e
M2_DIR=""          # $TMP/m2
M2_REPO=""         # the shared directory, /work in the workspace
M2_READY=0         # R100 went through
M2_UP=""           # which target definition is at its login prompt: text|graphic|""
M2_WHY=""          # why a helper gave up
M2_JOB=""          # the job of the R111 verdict (also read by R119)
M2_EV=""           # its evidence
M2_NOT_PASS_EV=""  # evidence of the latest verdict that was not a pass
M2_STAGE_CP=""     # the milestone made by R120
M2_SECONDS=0

m2_tool() { python3 "$ROOT/tools/e2e/lib/m2_tool.py" "$@"; }
m2_q() { jq -e "$@" "$OUT" >/dev/null 2>&1; } # like jqb, and takes --arg
m2_new_name() { # dir "names before": the first entry of dir not among them
  local name
  for name in $(ls "$1" 2>/dev/null | sort); do
    case " $2 " in
      *" $name "*) ;;
      *) printf '%s\n' "$name"; return 0 ;;
    esac
  done
}
m2_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
m2_code() { jqr '.error.code // empty' "$OUT"; }
m2_add() { M2_PROBLEMS="$M2_PROBLEMS $*;"; }
m2_done() { # message when fine
  if [ -z "$M2_PROBLEMS" ]; then pass "$1"; else fail "$M2_PROBLEMS"; fi
}

# ------------------------------------------------------------------ setup

m2_begin() {
  host_stop
  M2_DIR="$TMP/m2"
  M2_REPO="$M2_DIR/repo"
  mkdir -p "$M2_DIR/home/images" "$M2_REPO/m2" "$M2_DIR/out" || return 1
  export SYSEMBLE_HOME="$M2_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1
}

m2_end() {
  host_stop
  # Evidence is stored read-only; the temporary tree must still be removable.
  [ -n "$M2_DIR" ] && chmod -R u+w "$M2_DIR/home/evidence" "$M2_DIR/home/artifacts" 2>/dev/null
  return 0
}

# Fixed materials (manifest.json), the seed sources and the definitions go
# into the shared directory; the seed disk is built in the workspace, which
# has the tools for it.
r100() {
  local fixtures="$ROOT/tools/e2e/fixtures/m2"
  local cache="${SYSEMBLE_E2E_CACHE:-$ROOT/../.tools/e2e-cache}/m2"
  local cloud rc
  cloud=$(m2_tool material "$fixtures/manifest.json" cloud "$cache" 2>"$TMP/m2-material.err"); rc=$?
  if [ "$rc" -eq 3 ]; then skip "M2 segment: $(m2_show "$TMP/m2-material.err")"; return 0; fi
  if [ "$rc" -ne 0 ]; then fail "material: $(m2_show "$TMP/m2-material.err")"; return 0; fi
  if ! m2_begin; then fail "a runtime for the M2 segment did not start: $(tail -n 3 "$HOST_LOG" 2>/dev/null | tr '\n' ' ')"; return 0; fi

  # A clone, not a second name. The verdict refuses inputs with two names.
  clone_file "$cloud" "$M2_REPO/m2/cloud.qcow2" || { fail "cannot copy the cloud image"; return 0; }
  M2_INSTALLER=$(m2_tool material "$fixtures/manifest.json" installer "$cache" 2>/dev/null) || M2_INSTALLER=""
  if [ -n "$M2_INSTALLER" ]; then clone_file "$M2_INSTALLER" "$M2_REPO/m2/installer.iso"; fi

  ( umask 077; python3 -c 'import secrets; print(secrets.token_hex(8))' >"$M2_DIR/password" )
  cp "$fixtures/issue.txt" "$M2_DIR/issue"
  m2_tool fill "$fixtures/seed/user-data.in" "$M2_REPO/m2/user-data" "PASSWORD=$M2_DIR/password" "ISSUE=$M2_DIR/issue" || { fail "cannot fill the seed"; return 0; }
  cp "$fixtures/seed/meta-data" "$M2_REPO/m2/meta-data"
  local name
  for name in text graphic; do
    m2_tool fill "$fixtures/targets/$name.yaml.in" "$M2_REPO/m2/t-$name.yaml" "PASSWORD=$M2_DIR/password" || { fail "cannot fill t-$name.yaml"; return 0; }
  done
  for name in noaccess empty installer; do cp "$fixtures/targets/$name.yaml" "$M2_REPO/m2/t-$name.yaml"; done
  cp "$fixtures/checks/"*.yaml "$M2_REPO/m2/"
  cp "$ROOT/tools/e2e/fixtures/seq-writer.sh" "$M2_REPO/m2/seq-writer.sh"
  dd if=/dev/zero of="$M2_REPO/m2/empty.img" bs=1048576 count=0 seek=64 2>/dev/null
  # A repository with one commit, made before the directory is ever shared:
  # R123 reads the commit a checkpoint recorded. The big files stay out of it.
  printf 'm2/cloud.qcow2\nm2/installer.iso\nm2/seed.img\nm2/empty.img\n' >"$M2_REPO/.gitignore"
  cp "$fixtures/issue.txt" "$M2_REPO/m2/issue.txt"
  git -C "$M2_REPO" init -q 2>/dev/null \
    && git -C "$M2_REPO" add .gitignore m2/issue.txt 2>/dev/null \
    && git -C "$M2_REPO" -c user.name=e2e -c user.email=e2e@example.invalid commit -qm initial 2>/dev/null
  M2_COMMIT=$(git -C "$M2_REPO" rev-parse HEAD 2>/dev/null || true)

  run_cli_timeout 400 env up --name "$M2_ENV" --repo "$M2_REPO" --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    fail "workspace $M2_ENV did not start (rc=$RC $(m2_code)): $(m2_show "$OUT")"; return 0
  fi
  run_cli_timeout 120 env exec "$M2_ENV" --json -- sudo sh -c 'cd /work/m2 && rm -f seed.img && truncate -s 8M seed.img && /usr/sbin/mkfs.vfat -n CIDATA seed.img >/dev/null && mcopy -i seed.img user-data ::user-data && mcopy -i seed.img meta-data ::meta-data && chmod 644 seed.img && rm -f user-data'
  if [ "$RC" -ne 0 ] || [ ! -s "$M2_REPO/m2/seed.img" ]; then
    fail "the seed disk was not built (rc=$RC): $(m2_show "$OUT")"; return 0
  fi
  M2_READY=1
  local installer=absent; [ -n "$M2_INSTALLER" ] && installer=present
  pass "materials by digest (cloud $(basename "$cloud" | cut -c1-12), installer $installer); seed built; $M2_ENV ready"
}

m2_need() {
  [ "$M2_READY" -eq 1 ] && return 0
  skip "the M2 setup (R100) did not go through"
  return 1
}

m2_target_down() {
  run_cli_timeout 90 target down "$M2_ENV" --json
  M2_UP=""
}

# Bring one of the two definitions to its login prompt, unless it is there.
m2_want() { # text|graphic
  [ "$M2_UP" = "$1" ] && return 0
  m2_target_down
  run_cli_timeout 150 target up "$M2_ENV" --file "m2/t-$1.yaml" --json
  if [ "$RC" -ne 0 ]; then M2_WHY="target up t-$1 rc=$RC $(m2_code): $(m2_show "$OUT")"; return 1; fi
  run_cli_timeout 330 target wait "$M2_ENV" --stage login --timeout 300 --json
  if [ "$RC" -ne 0 ]; then M2_WHY="wait --stage login rc=$RC $(m2_code): $(m2_show "$OUT")"; return 1; fi
  M2_UP=$1
}

# Median of five `target ui` calls, in milliseconds, end to end as a caller sees it.
m2_ui_median() {
  local i t0 all=""
  for i in 1 2 3 4 5; do
    t0=$(now_ms)
    run_cli_timeout 60 target ui "$M2_ENV" --json
    [ "$RC" -eq 0 ] || { M2_WHY="target ui rc=$RC $(m2_code)"; return 1; }
    all="$all $(( $(now_ms) - t0 ))"
  done
  M2_MEDIAN=$(printf '%s\n' $all | sort -n | sed -n 3p)
  M2_ALL=$all
}

# A verdict, waited for. Leaves the result in $OUT and, when there is one,
# the evidence in M2_LAST_EV.
m2_verdict() { # seconds file [repeat]
  local seconds=$1 file=$2 repeat=${3:-}
  m2_target_down
  if [ -n "$repeat" ]; then
    run_cli_timeout "$seconds" verify "$M2_ENV" --file "$file" --repeat "$repeat" --wait="$((seconds - 30))" --json
  else
    run_cli_timeout "$seconds" verify "$M2_ENV" --file "$file" --wait="$((seconds - 30))" --json
  fi
  M2_LAST_EV=$(jqr '.data.result.evidence // empty' "$OUT")
}

# ------------------------------------------------- eyes, hands, boot stages

# Item 1, first half.
r101() {
  m2_need || return 0
  m2_want text || { fail "$M2_WHY"; return 0; }
  run_cli_timeout 60 target status "$M2_ENV" --json
  local stages; stages=$(jqr '[.data.stages[].stage] | join(",")' "$OUT")
  if [ "$RC" -eq 0 ] && [ "$(jqr '.data.state' "$OUT")" = "running" ] && m2_q '[.data.stages[].stage] | index("login") != null'; then
    pass "cloud image with the seed reached login; status reports stages: $stages"
  else
    fail "status after login: rc=$RC state=$(jqr '.data.state' "$OUT") stages=$stages"
  fi
}

# Item 2. The expectation is the file in the repository, never what was read back.
r102() {
  m2_need || return 0
  m2_want text || { fail "$M2_WHY"; return 0; }
  run_cli_timeout 60 target ui "$M2_ENV" --json
  M2_PROBLEMS=""
  [ "$RC" -eq 0 ] || m2_add "target ui rc=$RC"
  [ "$(jqr '.data.source' "$OUT")" = "textbuf" ] || m2_add "source is $(jqr '.data.source' "$OUT"), not textbuf"
  local line n=0
  while IFS= read -r line; do
    n=$((n + 1))
    jq -e --arg want "$line" '[.data.lines[].text | sub(" +$"; "")] | index($want) != null' "$OUT" >/dev/null 2>&1 \
      || m2_add "issue.txt line $n is not on the screen character for character"
  done <"$ROOT/tools/e2e/fixtures/m2/issue.txt"
  m2_done "all $n lines of issue.txt are on the screen exactly; source textbuf"
}

# Item 13.
r103() {
  m2_need || return 0
  m2_want text || { fail "$M2_WHY"; return 0; }
  local out="$M2_DIR/out"
  M2_PROBLEMS=""
  # The cursor of a text screen blinks, and the two pictures are not taken at
  # the same moment: of up to five pairs one has to match in every pixel. A
  # region from the wrong place matches in none.
  local cmp="" look
  for look in 1 2 3 4 5; do
    rm -f "$out/whole.png" "$out/part.png" "$out/x.png" "$out/y.png"
    run_cli_timeout 60 target frame "$M2_ENV" --out "$out/whole.png" --json
    [ "$RC" -eq 0 ] || { m2_add "whole frame rc=$RC"; break; }
    run_cli_timeout 60 target frame "$M2_ENV" --out "$out/part.png" --region 0,0,360,200 --scale 2 --json
    [ "$RC" -eq 0 ] || { m2_add "region frame rc=$RC"; break; }
    if cmp=$(m2_tool pixels "$out/whole.png" "$out/part.png" 0 0 360 200 2 2>&1); then break; fi
    [ "$look" -lt 5 ] || m2_add "pixels, five times: $cmp"
    sleep 0.15
  done
  case "$cmp" in "whole 720x400 "*) ;; *) m2_add "the text-mode frame is not 720x400 ($cmp)" ;; esac
  run_cli_timeout 60 target frame "$M2_ENV" --out "$out/x.png" --region 700,0,100,100 --json
  { [ "$RC" -eq 64 ] && [ ! -e "$out/x.png" ]; } || m2_add "a region outside the frame: rc=$RC, file written: $([ -e "$out/x.png" ] && echo yes || echo no)"
  run_cli_timeout 60 target frame "$M2_ENV" --out "$out/y.png" --scale 5 --json
  { [ "$RC" -eq 64 ] && [ ! -e "$out/y.png" ]; } || m2_add "--scale 5: rc=$RC, file written: $([ -e "$out/y.png" ] && echo yes || echo no)"
  m2_done "region 0,0,360,200 at scale 2 is 720x400 and matches the frame pixel for pixel (pair $look); a region outside and --scale 5 are refused, nothing written"
}

# Item 14, first half.
r104() {
  m2_need || return 0
  m2_want text || { fail "$M2_WHY"; return 0; }
  local t0; t0=$(now_ms)
  run_cli_timeout 30 target wait "$M2_ENV" --serial "Linux version" --timeout 1 --json
  local ms=$(( $(now_ms) - t0 ))
  if [ "$RC" -eq 0 ]; then pass "wait --serial \"Linux version\" --timeout 1 after login succeeds at once ($ms ms)"; else fail "rc=$RC $(m2_code) after $ms ms: $(m2_show "$OUT")"; fi
}

# Speed target: text mode, end to end, at most 1 s.
r105() {
  m2_need || return 0
  m2_want text || { fail "$M2_WHY"; return 0; }
  m2_ui_median || { fail "$M2_WHY"; return 0; }
  if [ "$M2_MEDIAN" -le 1000 ]; then pass "target ui in text mode: median $M2_MEDIAN ms of 5 (target 1000; all:$M2_ALL)"; else fail "target ui in text mode: median $M2_MEDIAN ms, over the 1000 ms target (all:$M2_ALL)"; fi
}

# Item 12: stop, save, start, change, compare, go back.
r106() {
  m2_need || return 0
  m2_want text || { fail "$M2_WHY"; return 0; }
  M2_PROBLEMS=""
  # In the login user's home: the comparison leaves out what every boot
  # re-creates (/tmp, /var/tmp, logs; the guest tool's excludes/default.txt).
  local marker=/home/m2e2e/m2e2e-after-save
  run_cli_timeout 60 target checkpoint "$M2_ENV" --json
  [ "$RC" -eq 75 ] || m2_add "checkpoint while running: rc=$RC, expected 75"
  run_cli_timeout 90 target exec "$M2_ENV" --json -- sync
  [ "$RC" -eq 0 ] || m2_add "sync in the target rc=$RC"
  run_cli_timeout 90 target down "$M2_ENV" --keep --json; M2_UP=""
  [ "$RC" -eq 0 ] || m2_add "down --keep rc=$RC"
  run_cli_timeout 60 target status "$M2_ENV" --json
  [ "$(jqr '.data.state' "$OUT")" = "stopped" ] || m2_add "after down --keep the state is $(jqr '.data.state' "$OUT")"
  run_cli_timeout 120 target checkpoint "$M2_ENV" --json
  local save; save=$(jqr '.data.checkpoint // empty' "$OUT")
  { [ "$RC" -eq 0 ] && [ -n "$save" ]; } || m2_add "checkpoint when stopped rc=$RC $(m2_code)"
  run_cli_timeout 150 target up "$M2_ENV" --json
  [ "$RC" -eq 0 ] || m2_add "up without a definition rc=$RC $(m2_code)"
  run_cli_timeout 330 target wait "$M2_ENV" --stage login --timeout 300 --json
  [ "$RC" -eq 0 ] || m2_add "login after the second start rc=$RC"
  run_cli_timeout 90 target exec "$M2_ENV" --json -- sh -c "echo made-after-the-save > $marker && sync"
  [ "$RC" -eq 0 ] || m2_add "making the file rc=$RC"
  run_cli_timeout 90 target down "$M2_ENV" --keep --json
  [ "$RC" -eq 0 ] || m2_add "second down --keep rc=$RC"
  if [ -n "$save" ]; then
    run_cli_timeout 200 target diff "$M2_ENV" --from "$save" --wait=180 --json
    [ "$RC" -eq 0 ] || m2_add "diff rc=$RC $(m2_code)"
    jq -e --arg name "${marker#/}" '[.data.result.disks[]?.partitions[]?.report.files.added[]? | tostring] | any(contains($name))' "$OUT" >/dev/null 2>&1 \
      || m2_add "diff --from $save does not list $marker as added: $(m2_show "$OUT" 400)"
    run_cli_timeout 120 target restore "$M2_ENV" "$save" --json
    [ "$RC" -eq 0 ] || m2_add "restore $save rc=$RC $(m2_code)"
    run_cli_timeout 150 target up "$M2_ENV" --json
    run_cli_timeout 330 target wait "$M2_ENV" --stage login --timeout 300 --json
    [ "$RC" -eq 0 ] || m2_add "login after the restore rc=$RC"
    run_cli_timeout 90 target exec "$M2_ENV" --json -- sh -c "test ! -e $marker"
    [ "$RC" -eq 0 ] || m2_add "after the restore the file is still there (rc=$RC)"
  fi
  run_cli_timeout 90 target down "$M2_ENV" --json
  [ "$RC" -eq 0 ] || m2_add "final down rc=$RC"
  run_cli_timeout 60 target status "$M2_ENV" --json
  [ "$RC" -eq 68 ] || m2_add "status after down: rc=$RC, expected 68"
  m2_done "busy while running; saved $save when stopped; restarted without a definition; diff lists the new file; restore takes it away; down leaves no target"
}

# Item 14, second half. The definition has no assertion, so its verdict is
# inconclusive / no_assert and the exit code is 2: what is checked here is
# the fault step and the state it leaves.
r107() {
  m2_need || return 0
  m2_target_down
  run_cli_timeout 420 check run "$M2_ENV" --file m2/cut-when.yaml --wait=400 --json
  M2_PROBLEMS=""
  [ "$RC" -eq 2 ] || m2_add "rc=$RC, expected 2"
  [ "$(jqr '.data.result.reason' "$OUT")" = "no_assert" ] || m2_add "reason is $(jqr '.data.result.reason' "$OUT")"
  m2_q '[.data.result.runs[0].steps[] | select(.kind == "fault")] | length == 1 and .[0].verdict == "pass"' \
    || m2_add "the fault step: $(jq -c '[.data.result.runs[0].steps[] | {kind, verdict, reason}]' "$OUT" 2>/dev/null | head -c 300)"
  run_cli_timeout 60 target status "$M2_ENV" --json
  [ "$(jqr '.data.state' "$OUT")" = "stopped" ] || m2_add "afterwards the target is $(jqr '.data.state' "$OUT") (rc=$RC)"
  m2_target_down
  m2_done "a power cut waiting for \"Linux version\" after login fires at once: the step passes, the target is left stopped"
}

# Item 1, second half. Sixty seconds of waiting: only with --long.
r108() {
  m2_need || return 0
  if [ "$LONG" -ne 1 ]; then skip "an empty disk never reaches the bootloader: waits 60 s, only with --long"; return 0; fi
  m2_target_down
  run_cli_timeout 150 target up "$M2_ENV" --file m2/t-empty.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up on the empty disk rc=$RC $(m2_code): $(m2_show "$OUT")"; return 0; }
  run_cli_timeout 100 target wait "$M2_ENV" --stage bootloader --timeout 60 --json
  M2_PROBLEMS=""
  [ "$RC" -eq 70 ] || m2_add "rc=$RC, expected 70"
  [ "$(m2_code)" = "SYSEMBLE_TIMEOUT" ] || m2_add "code is $(m2_code)"
  local message="$M2_DIR/out/empty-disk.txt" reached shown said
  jqr '.error.message' "$OUT" >"$message"
  reached=$(grep -E '^--- boot stages reached: ' "$message" | head -n 1)
  # Item 1: the stage reached is firmware, or none was observed.
  case "$reached" in
    "--- boot stages reached: none observed ---" | "--- boot stages reached: firmware ("*") ---") ;;
    *) m2_add "the stages the error reports: ${reached:-missing}" ;;
  esac
  # ... and the last 20 lines of the serial port, which may be none.
  said=$(sed -n 's/^--- the last \([0-9][0-9]*\) line(s) of serial output ---$/\1/p' "$message" | head -n 1)
  if [ -z "$said" ]; then
    m2_add "the error has no serial section: $(head -c 200 "$message" | tr '\n' ' ')"
  else
    shown=$(awk '/^--- the last [0-9]+ line\(s\) of serial output ---$/ {on = 1; next} on && /^--- / {on = 0} on {n++} END {print n + 0}' "$message")
    { [ "$said" -le 20 ] && [ "$shown" -eq "$said" ]; } || m2_add "the serial section says $said line(s) and shows $shown"
  fi
  m2_target_down
  reached=${reached#--- }
  m2_done "wait --stage bootloader --timeout 60 on a 64 MiB empty disk: SYSEMBLE_TIMEOUT, ${reached% ---}, ${said:-?} serial line(s) shown"
}

# Item 3. Needs the installer image; the manifest has no digest for it yet.
r109() {
  m2_need || return 0
  if [ ! -s "$M2_REPO/m2/installer.iso" ]; then skip "the installer image is not among the materials on this machine (manifest: no digest yet)"; return 0; fi
  m2_target_down
  M2_PROBLEMS=""
  run_cli_timeout 150 target up "$M2_ENV" --file m2/t-installer.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up on the installer rc=$RC $(m2_code): $(m2_show "$OUT")"; return 0; }
  local how="wait --text finds \"Install\" by recognition"
  if [ "$HOST_READS_SCREENS" -eq 1 ]; then
    run_cli_timeout 150 target wait "$M2_ENV" --text "Install" --timeout 120 --json
    [ "$RC" -eq 0 ] || m2_add "wait --text Install rc=$RC $(m2_code)"
    [ "$(jqr '.data.source' "$OUT")" = "ocr" ] || m2_add "the match came from $(jqr '.data.source' "$OUT"), not ocr"
  else
    # Nothing here reads a picture: the wait says so when its time is up.
    how="wait --text says that this host reads no text off a picture"
    run_cli_timeout 60 target wait "$M2_ENV" --text "Install" --timeout 20 --json
    [ "$(m2_code)" = "SYSEMBLE_TIMEOUT" ] || m2_add "wait --text Install rc=$RC $(m2_code), expected SYSEMBLE_TIMEOUT"
    jqr '.error.message' "$OUT" | grep -q "the screen could not be read: " || m2_add "the wait does not say why nothing was read: $(m2_show "$OUT")"
  fi
  m2_target_down
  run_cli_timeout 420 check run "$M2_ENV" --file m2/menu-text.yaml --wait=400 --json
  [ "$RC" -eq 2 ] || m2_add "check run rc=$RC, expected 2"
  { [ "$(jqr '.data.result.verdict' "$OUT")" = "inconclusive" ] && [ "$(jqr '.data.result.reason' "$OUT")" = "approximate_only" ]; } \
    || m2_add "the assertion on recognised text gave $(jqr '.data.result.verdict' "$OUT") / $(jqr '.data.result.reason' "$OUT")"
  m2_target_down
  m2_done "the installer menu: $how; a check that needs the text is inconclusive, approximate_only"
}

# Speed target: graphics mode, end to end, at most 3 s.
r110() {
  m2_need || return 0
  m2_want graphic || { fail "$M2_WHY"; return 0; }
  run_cli_timeout 60 target status "$M2_ENV" --json
  local mode; mode=$(jqr '.data.display_mode' "$OUT")
  m2_ui_median || { fail "$M2_WHY"; return 0; }
  local source; source=$(jqr '.data.source' "$OUT")
  M2_PROBLEMS=""
  [ "$mode" = "graphics" ] || m2_add "the display mode is $mode, not graphics"
  [ "$source" = "ocr" ] || m2_add "the text came from $source, not ocr"
  [ "$M2_MEDIAN" -le 3000 ] || m2_add "median $M2_MEDIAN ms is over the 3000 ms target (all:$M2_ALL)"
  m2_target_down
  m2_done "target ui in graphics mode: median $M2_MEDIAN ms of 5 (target 3000; all:$M2_ALL)"
}

# ---------------------------------------------------- verdicts and evidence

# Item 5, and the pass of item 4. While the verdict runs: the image in the
# workspace is changed, the verifier is looked for in `env list --all`, and
# its address is tried with the workspace's own key.
r111() {
  m2_need || return 0
  m2_target_down
  M2_PROBLEMS=""
  local runners="$SYSEMBLE_HOME/runners" before rid="" addr="" i ssh_out="" ssh_seen=""
  before=$(ls "$runners" 2>/dev/null | sort | tr '\n' ' ')
  run_cli_timeout 60 verify "$M2_ENV" --file m2/pass.yaml --json
  M2_JOB=$(jqr '.data.job // empty' "$OUT")
  [ -n "$M2_JOB" ] || { fail "verify did not give a job (rc=$RC $(m2_code)): $(m2_show "$OUT")"; return 0; }
  for i in $(seq 1 240); do
    rid=$(m2_new_name "$runners" "$before")
    [ -n "$rid" ] && break
    sleep 0.5
  done
  if [ -z "$rid" ]; then
    m2_add "no new directory appeared under runners/ within 120 s"
  else
    # The inputs were taken before the verifier was made: this change must not reach the verdict.
    printf 'x' >>"$M2_REPO/m2/cloud.qcow2"
    run_cli_timeout 60 env list --all --json
    m2_q --arg rid "$rid" '[.data.envs[].name] | index($rid) == null and (map(select(. != "m2e2e")) | length == 0)' \
      || m2_add "env list --all shows more than the workspace: $(jqr '[.data.envs[].name] | join(",")' "$OUT")"
    local key; key=$(jq -r '.ssh.key // empty' "$SYSEMBLE_HOME/workspaces/$M2_ENV/workspace.json" 2>/dev/null)
    for i in $(seq 1 60); do
      addr=$(jq -r --arg rid "$rid" '.leases[$rid] | if type == "object" then (.address // .ip // empty) else (. // empty) end' "$SYSEMBLE_HOME/net/leases.json" 2>/dev/null)
      if [ -n "$addr" ] && [ -n "$key" ]; then
        ssh_out=$(runner_ssh "$runners/$rid" -i "$key" -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=3 "dev@$addr" true 2>&1)
        if [ $? -eq 0 ]; then ssh_seen=accepted; break; fi
        case "$ssh_out" in *"Permission denied"*) ssh_seen=refused; break ;; esac
      fi
      [ -d "$runners/$rid" ] || break
      sleep 1
    done
    case "$ssh_seen" in
      refused) ;;
      accepted) m2_add "the verifier at $addr let the workspace's key in" ;;
      *) m2_add "could not put the workspace's key to the verifier (address: ${addr:-none}; last: $(printf '%s' "$ssh_out" | tail -n 1 | head -c 120))" ;;
    esac
  fi
  run_cli_timeout 700 job wait "$M2_JOB" --timeout 600 --json
  local rc=$RC
  M2_EV=$(jqr '.data.result.evidence // empty' "$OUT")
  { [ "$rc" -eq 0 ] && [ "$(jqr '.data.result.verdict' "$OUT")" = "pass" ]; } || m2_add "the verdict: rc=$rc verdict=$(jqr '.data.result.verdict' "$OUT") reason=$(jqr '.data.result.reason' "$OUT")"
  [ "$(jqr '.data.result.protection' "$OUT")" = "sealed" ] || m2_add "protection is $(jqr '.data.result.protection' "$OUT")"
  # Put the image back the way the manifest has it.
  m2_tool resize "$M2_REPO/m2/cloud.qcow2" "$(jq -r '.materials[] | select(.name == "cloud") | .bytes' "$ROOT/tools/e2e/fixtures/m2/manifest.json")"
  if [ -n "$M2_EV" ]; then
    run_cli_timeout 60 evidence show "$M2_EV" --json
    local want; want=$(jq -r '.materials[] | select(.name == "cloud") | .sha256' "$ROOT/tools/e2e/fixtures/m2/manifest.json")
    m2_q --arg want "$want" '[.data.manifest.inputs.files[] | select(.path | endswith("cloud.qcow2")) | .sha256] == [$want]' \
      || m2_add "the evidence does not record the image by the digest it had when the verdict began: $(jq -c '[.data.manifest.inputs.files[] | {path, sha256: .sha256[0:12]}]' "$OUT" 2>/dev/null | head -c 300)"
  else
    m2_add "no evidence id in the result"
  fi
  [ -z "$rid" ] || [ ! -d "$runners/$rid" ] || m2_add "the verifier's directory runners/$rid is still there"
  m2_done "pass.yaml sealed: pass, evidence $M2_EV; the image changed meanwhile is recorded by its original digest; the verifier ($rid at $addr) is not in env list --all and refuses the workspace's key"
}

m2_need_evidence() {
  [ -n "$M2_EV" ] && return 0
  m2_verdict 700 m2/pass.yaml
  M2_EV=$M2_LAST_EV
  M2_JOB=$(jqr '.data.job // empty' "$OUT")
  [ -n "$M2_EV" ] || { M2_WHY="no evidence to work on (verify rc=$RC $(m2_code))"; return 1; }
}

# Item 6.
r112() {
  m2_need || return 0
  m2_need_evidence || { fail "$M2_WHY"; return 0; }
  M2_PROBLEMS=""
  run_cli_timeout 120 evidence verify --json
  [ "$RC" -eq 0 ] || m2_add "evidence verify rc=$RC $(m2_code)"
  local file="$SYSEMBLE_HOME/evidence/$M2_EV/check.yaml" size
  if [ -f "$file" ]; then
    size=$(wc -c <"$file" | tr -d ' ')
    chmod u+w "$file" && printf 'x' >>"$file"
    run_cli_timeout 120 evidence verify --json
    { [ "$RC" -eq 74 ] && [ "$(m2_code)" = "SYSEMBLE_INTEGRITY" ]; } || m2_add "one byte added to $M2_EV/check.yaml: rc=$RC $(m2_code), expected 74 SYSEMBLE_INTEGRITY"
    m2_tool resize "$file" "$size"; chmod a-w "$file"
    run_cli_timeout 120 evidence verify --json
    [ "$RC" -eq 0 ] || m2_add "with the byte taken away again: rc=$RC"
  else
    m2_add "$M2_EV/check.yaml is not there"
  fi
  run_cli_timeout 120 history verify --json
  [ "$RC" -eq 0 ] || m2_add "history verify rc=$RC $(m2_code)"
  run_cli_timeout 60 history --method evidence.seal --json
  m2_q --arg ev "$M2_EV" '[.data.records[] | select(.target == $ev)] | length == 1' \
    || m2_add "history --method evidence.seal has no line for $M2_EV (rc=$RC): $(m2_show "$OUT" 300)"
  m2_done "evidence verify passes; one added byte is SYSEMBLE_INTEGRITY and taking it away passes again; history verify passes and shows the evidence.seal line of $M2_EV"
}

# Items 4 and 8: fail, twice.
r113() {
  m2_need || return 0
  m2_verdict 800 m2/fail.yaml 2
  M2_PROBLEMS=""
  [ "$RC" -eq 1 ] || m2_add "rc=$RC, expected 1"
  m2_q '.data.result.verdict == "fail" and (.data.result.runs | length == 2) and ([.data.result.runs[].verdict] | all(. == "fail")) and .data.result.tally.fail == 2' \
    || m2_add "result: verdict=$(jqr '.data.result.verdict' "$OUT") runs=$(jq -c '[.data.result.runs[].verdict]' "$OUT" 2>/dev/null) tally=$(jq -c '.data.result.tally' "$OUT" 2>/dev/null)"
  m2_q '[.data.result.runs[].steps[3] | (.verdict == "inconclusive" and .reason == "not_run")] | all' \
    || m2_add "the step after the failed assertion: $(jq -c '[.data.result.runs[].steps[3] | {verdict, reason}]' "$OUT" 2>/dev/null)"
  [ -n "$M2_LAST_EV" ] && M2_NOT_PASS_EV=$M2_LAST_EV
  m2_done "fail.yaml --repeat 2: both executions ran and failed, the step after the failed one is not_run, overall fail (evidence $M2_LAST_EV)"
}

# Item 4: no way in.
r114() {
  m2_need || return 0
  m2_verdict 500 m2/inconclusive.yaml
  [ -n "$M2_LAST_EV" ] && M2_NOT_PASS_EV=$M2_LAST_EV
  if [ "$RC" -eq 2 ] && [ "$(jqr '.data.result.verdict' "$OUT")" = "inconclusive" ] && [ "$(jqr '.data.result.reason' "$OUT")" = "no_access" ]; then
    pass "an exec assertion on a target with no access: inconclusive, no_access (evidence $M2_LAST_EV)"
  else
    fail "rc=$RC verdict=$(jqr '.data.result.verdict' "$OUT") reason=$(jqr '.data.result.reason' "$OUT") $(m2_code)"
  fi
}

# Item 4: nothing asserted.
r115() {
  m2_need || return 0
  m2_verdict 500 m2/no-assert.yaml
  [ -n "$M2_LAST_EV" ] && M2_NOT_PASS_EV=$M2_LAST_EV
  if [ "$RC" -eq 2 ] && [ "$(jqr '.data.result.verdict' "$OUT")" = "inconclusive" ] && [ "$(jqr '.data.result.reason' "$OUT")" = "no_assert" ]; then
    pass "a definition with no assertion: inconclusive, no_assert (evidence $M2_LAST_EV)"
  else
    fail "rc=$RC verdict=$(jqr '.data.result.verdict' "$OUT") reason=$(jqr '.data.result.reason' "$OUT") $(m2_code)"
  fi
}

# Item 9. The verifier needs the target's memory plus 1024 MiB. The size
# asked for here is the machine's whole memory budget (six tenths of what it
# has), so the verifier cannot fit whatever else is running. Nothing may be
# left behind.
r116() {
  m2_need || return 0
  m2_target_down
  local total_mb ask evidence_before runners_before
  total_mb=$(( $(sysctl -n hw.memsize 2>/dev/null || echo 17179869184) / 1048576 ))
  ask=$(( total_mb * 6 / 10 ))
  sed "s/^memory_mb: 1024\$/memory_mb: $ask/" "$M2_REPO/m2/t-text.yaml" >"$M2_REPO/m2/t-big.yaml"; chmod 600 "$M2_REPO/m2/t-big.yaml"
  sed 's|^target: m2/t-text.yaml$|target: m2/t-big.yaml|' "$M2_REPO/m2/pass.yaml" >"$M2_REPO/m2/pass-big.yaml"
  run_cli_timeout 60 evidence list --json; evidence_before=$(jqr '.data.evidence | length' "$OUT")
  runners_before=$(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | wc -l | tr -d ' ')
  run_cli_timeout 120 verify "$M2_ENV" --file m2/pass-big.yaml --wait=100 --json
  M2_PROBLEMS=""
  { [ "$RC" -eq 69 ] && [ "$(m2_code)" = "SYSEMBLE_BUDGET_EXCEEDED" ]; } || m2_add "rc=$RC $(m2_code), expected 69 SYSEMBLE_BUDGET_EXCEEDED: $(m2_show "$OUT")"
  m2_q --arg env "$M2_ENV" '.error | tostring | contains($env)' || m2_add "the error does not name who holds the budget: $(jqr '.error.message' "$OUT" | head -c 200)"
  [ "$(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | wc -l | tr -d ' ')" = "$runners_before" ] || m2_add "a directory was left under runners/"
  run_cli_timeout 60 evidence list --json
  [ "$(jqr '.data.evidence | length' "$OUT")" = "$evidence_before" ] || m2_add "evidence appeared for a verdict that never started"
  m2_done "a target of $ask MiB (the verifier would need $((ask + 1024))) is refused with SYSEMBLE_BUDGET_EXCEEDED naming $M2_ENV; no runner, no evidence"
}

# Item 7. Once by default with a random wait; twenty times with --long, the
# waits drawn before the first one starts. Whether a cut was faithful is
# judged from the evidence by m2_power_cut_check.py, not by the definition.
r117() {
  m2_need || return 0
  local times=1 waits i sec dirs="" bad=""
  [ "$LONG" -eq 1 ] && times=20
  waits=$(python3 -c "import random; print(' '.join(str(random.randint(5, 20)) for _ in range($times)))")
  i=0
  for sec in $waits; do
    i=$((i + 1))
    sed -e 's|@TARGET@|m2/t-text.yaml|' -e 's|@WRITER@|m2/seq-writer.sh|' -e "s|@AFTER_S@|$sec|" \
      "$ROOT/tools/e2e/fixtures/m2/checks/power-cut.yaml.in" >"$M2_REPO/m2/cut-$i.yaml"
    m2_verdict 800 "m2/cut-$i.yaml"
    if [ "$RC" -ne 0 ] || [ -z "$M2_LAST_EV" ]; then
      bad="$bad #$i(wait ${sec}s): rc=$RC verdict=$(jqr '.data.result.verdict' "$OUT") reason=$(jqr '.data.result.reason' "$OUT") $(m2_code);"
      continue
    fi
    dirs="$dirs $SYSEMBLE_HOME/evidence/$M2_LAST_EV"
  done
  local report="$M2_DIR/out/power-cut.txt"
  # shellcheck disable=SC2086
  if [ -n "$dirs" ]; then python3 "$ROOT/tools/e2e/m2_power_cut_check.py" $dirs >"$report" 2>&1 || bad="$bad the judge: $(tail -n 2 "$report" | tr '\n' ' ');"; fi
  if [ -z "$bad" ]; then
    pass "power cut: $(tail -n 1 "$report") (waits:$(printf ' %s' $waits))"
  else
    fail "power cut:$bad (waits:$(printf ' %s' $waits))"
  fi
}

# Item 8, first half: three in a row. About three minutes: only with --long.
r118() {
  m2_need || return 0
  if [ "$LONG" -ne 1 ]; then skip "pass.yaml --repeat 3 takes about three minutes, only with --long"; return 0; fi
  m2_verdict 1000 m2/pass.yaml 3
  M2_PROBLEMS=""
  [ "$RC" -eq 0 ] || m2_add "rc=$RC $(m2_code)"
  m2_q '.data.result.verdict == "pass" and (.data.result.runs | length == 3) and .data.result.tally.pass == 3' \
    || m2_add "result: verdict=$(jqr '.data.result.verdict' "$OUT") tally=$(jq -c '.data.result.tally' "$OUT" 2>/dev/null)"
  local n dir="$SYSEMBLE_HOME/evidence/$M2_LAST_EV"
  for n in 1 2 3; do
    [ -n "$(ls "$dir/frames/run-$n" 2>/dev/null)" ] || m2_add "no frames of execution $n in the evidence"
    [ -n "$(ls "$dir/serial/run-$n" 2>/dev/null)" ] || m2_add "no serial log of execution $n in the evidence"
  done
  m2_done "pass.yaml --repeat 3: three verdicts and a tally of 3 pass; frames and serial logs of each execution are in $M2_LAST_EV"
}

# Speed target: what a verdict costs on top of the check, at most 30 s.
r119() {
  m2_need || return 0
  m2_need_evidence || { fail "$M2_WHY"; return 0; }
  [ -n "$M2_JOB" ] || { fail "the job of the pass verdict is not known"; return 0; }
  run_cli_timeout 60 job status "$M2_JOB" --json
  local parts; parts=$(m2_tool overhead "$OUT" 2>&1) || { fail "$parts"; return 0; }
  # shellcheck disable=SC2086
  set -- $parts
  if [ "$(python3 -c "print(1 if $3 <= 30 else 0)")" = "1" ]; then
    pass "fixed cost of a verdict: $3 s (before the first step $1 s, after the last $2 s; target 30)"
  else
    fail "fixed cost of a verdict: $3 s, over the 30 s target (before the first step $1 s, after the last $2 s)"
  fi
}

# ------------------------------------------------------------------- nodes

# Item 10: a milestone, and a workspace started from it.
r120() {
  m2_need || return 0
  m2_target_down
  M2_PROBLEMS=""
  run_cli_timeout 120 env checkpoint "$M2_ENV" --stage e2e-built --json
  M2_STAGE_CP=$(jqr '.data.checkpoint // empty' "$OUT")
  { [ "$RC" -eq 0 ] && [ "$(jqr '.data.kind' "$OUT")" = "milestone" ] && [ "$(jqr '.data.stage' "$OUT")" = "e2e-built" ]; } \
    || m2_add "checkpoint --stage: rc=$RC kind=$(jqr '.data.kind' "$OUT") stage=$(jqr '.data.stage' "$OUT")"
  [ -z "${M2_COMMIT:-}" ] || [ "$(jqr '.data.repo_commit' "$OUT")" = "$M2_COMMIT" ] || m2_add "the milestone records commit $(jqr '.data.repo_commit' "$OUT"), the repository is at $M2_COMMIT"
  if [ -n "$M2_STAGE_CP" ]; then
    run_cli_timeout 400 env up --from "$M2_ENV:$M2_STAGE_CP" --name m2e2e-b --wait=300 --json
    { [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ]; } || m2_add "env up --from: rc=$RC $(m2_code) state=$(jqr '.data.result.state' "$OUT")"
  fi
  m2_done "milestone e2e-built is $M2_ENV:$M2_STAGE_CP with the repository's commit; m2e2e-b started from it"
}

# Item 10: the tree and the summary.
r121() {
  m2_need || return 0
  M2_PROBLEMS=""
  run_cli_timeout 60 env tree "$M2_ENV" --json
  [ "$RC" -eq 0 ] || m2_add "env tree rc=$RC $(m2_code)"
  m2_q '[.data.nodes[] | select(.kind == "auto" and (.evidence | length > 0))] | length > 0' \
    || m2_add "no automatic checkpoint in the tree carries a verdict"
  if [ -n "$M2_STAGE_CP" ]; then
    m2_q --arg id "$M2_ENV:$M2_STAGE_CP" '[.data.nodes[] | select(.id == $id and .kind == "milestone" and .stage == "e2e-built")] | length == 1' \
      || m2_add "the milestone $M2_ENV:$M2_STAGE_CP is not in the tree as one"
    m2_q --arg id "$M2_ENV:$M2_STAGE_CP" '[.data.workspaces[] | select(.name == "m2e2e-b" and .origin == $id)] | length == 1' \
      || m2_add "m2e2e-b is not in the tree with its origin: $(jq -c '.data.workspaces' "$OUT" 2>/dev/null | head -c 200)"
  fi
  run_cli_timeout 60 env tree "$M2_ENV"
  { [ "$RC" -eq 0 ] && [ -s "$OUT" ]; } || m2_add "the text form of env tree: rc=$RC"
  run_cli_timeout 60 summary --json
  local text="$M2_DIR/out/summary.txt"
  jqr '.data.text' "$OUT" >"$text"
  [ "$(wc -l <"$text" | tr -d ' ')" -le 40 ] || m2_add "the summary has more than 40 lines"
  local prefix
  for prefix in "工位：" "任务：" "判定："; do grep -q "^$prefix" "$text" || m2_add "the summary has no line starting with $prefix"; done
  if [ -n "$M2_NOT_PASS_EV" ]; then
    grep "^判定：" "$text" | grep -q "$M2_NOT_PASS_EV" || m2_add "the summary does not name $M2_NOT_PASS_EV as the latest verdict that was not a pass: $(grep '^判定：' "$text" | head -c 160)"
  fi
  m2_done "the tree has the milestone, m2e2e-b with its origin, and verdicts on automatic checkpoints; the summary has its parts and names ${M2_NOT_PASS_EV:-no failed verdict}"
}

# Item 10: what collection keeps.
r122() {
  m2_need || return 0
  m2_need_evidence || { fail "$M2_WHY"; return 0; }
  run_cli_timeout 120 gc --dry-run --json
  M2_PROBLEMS=""
  [ "$RC" -eq 0 ] || m2_add "gc --dry-run rc=$RC $(m2_code)"
  m2_q --arg prefix "$M2_ENV/checkpoints/" '[.data.skipped[] | select((.id | startswith($prefix)) and (.reason | startswith("保留：")))] | length > 0' \
    || m2_add "no checkpoint of $M2_ENV is listed as kept: $(jq -c '.data.skipped' "$OUT" 2>/dev/null | head -c 300)"
  m2_q '[.data.skipped[] | select(.id == "artifacts")] | length == 1' || m2_add "no line for the artifact store"
  m2_q '[.data.removed[] | select((.path | tostring | test("/(evidence|artifacts)/")))] | length == 0' \
    || m2_add "something under evidence/ or artifacts/ is listed for removal"
  m2_done "gc --dry-run keeps the checkpoints evidence points at (with the reason), has its line for the artifact store, and lists nothing under evidence/ or artifacts/"
}

# Item 10: the receipt of a restore.
r123() {
  m2_need || return 0
  [ -n "$M2_STAGE_CP" ] || { fail "there is no milestone to restore to (R120)"; return 0; }
  run_cli_timeout 200 env restore "$M2_ENV" "$M2_STAGE_CP" --json
  M2_PROBLEMS=""
  [ "$RC" -eq 0 ] || m2_add "env restore rc=$RC $(m2_code): $(m2_show "$OUT")"
  m2_q '.data.repo_commit | test("^[0-9a-f]{40}$")' || m2_add "the receipt gives no commit: repo_commit=$(jqr '.data.repo_commit' "$OUT")"
  [ -z "${M2_COMMIT:-}" ] || [ "$(jqr '.data.repo_commit' "$OUT")" = "$M2_COMMIT" ] || m2_add "the receipt's commit is not the repository's ($M2_COMMIT)"
  m2_q '(.data.repo_note // "") | length > 0' || m2_add "the receipt does not say the repository was not taken back"
  m2_done "env restore's receipt says the repository was not taken back and gives the commit the milestone recorded"
}

# Item 10: removing. Last, because it ends the workspace.
r124() {
  m2_need || return 0
  m2_need_evidence || { fail "$M2_WHY"; return 0; }
  m2_target_down
  M2_PROBLEMS=""
  run_cli_timeout 60 env list --all --json
  if m2_q '[.data.envs[].name] | index("m2e2e-b") != null'; then
    run_cli_timeout 120 env rm m2e2e-b --json
    { [ "$RC" -eq 0 ] && m2_q '.data.removed == true and .data.archived == false'; } || m2_add "env rm m2e2e-b (nothing refers to it): rc=$RC $(jq -c '.data' "$OUT" 2>/dev/null | head -c 160)"
    [ ! -e "$SYSEMBLE_HOME/workspaces/m2e2e-b" ] || m2_add "the directory of m2e2e-b is still there"
  fi
  run_cli_timeout 120 env rm "$M2_ENV" --json
  { [ "$RC" -eq 0 ] && m2_q '.data.archived == true and .data.removed == false and (.data.kept_checkpoints | length > 0)'; } \
    || m2_add "env rm $M2_ENV (evidence refers to it): rc=$RC $(jq -c '.data' "$OUT" 2>/dev/null | head -c 200)"
  M2_READY=0
  run_cli_timeout 60 env list --json
  m2_q --arg env "$M2_ENV" '[.data.envs[].name] | index($env) == null' || m2_add "env list still shows $M2_ENV"
  run_cli_timeout 60 env list --all --json
  m2_q --arg env "$M2_ENV" '[.data.envs[] | select(.name == $env and .state == "archived")] | length == 1' || m2_add "env list --all does not show $M2_ENV as archived"
  m2_done "m2e2e-b, which nothing refers to, is removed whole; $M2_ENV, which evidence refers to, is archived with its checkpoints: not in env list, archived in env list --all"
}

# -------------------------------------------------------------------- run

m2_check() { # id description function: like check, and says how long it took
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP))
  check "$@"
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

m2_wanted() { # is any M2 check asked for?
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in *,R1[0-9][0-9],*) return 0 ;; esac
  return 1
}

m2_segment_run() {
  m2_wanted || return 0
  printf '\n--- M2 segment (contract M2 L13) ---\n'
  local started; started=$(now_ms)
  # The setup runs whichever M2 checks were asked for.
  ID=R100; r100
  m2_check R101 "boot to login, stages" r101
  m2_check R102 "exact text of the screen" r102
  m2_check R103 "frame region and scale" r103
  m2_check R104 "serial text from the start of the boot" r104
  m2_check R105 "speed: target ui, text mode" r105
  m2_check R106 "stop, save, start, diff, restore" r106
  m2_check R107 "power cut on serial text" r107
  m2_check R108 "empty disk: bootloader never comes" r108
  m2_check R109 "installer menu, recognised text" r109
  m2_check R110 "speed: target ui, graphics mode" r110
  m2_check R111 "sealed verdict" r111
  m2_check R112 "evidence and its chain" r112
  m2_check R119 "speed: fixed cost of a verdict" r119
  m2_check R113 "fail, repeated" r113
  m2_check R114 "inconclusive: no access" r114
  m2_check R115 "inconclusive: no assertion" r115
  m2_check R116 "budget" r116
  m2_check R117 "power cut" r117
  m2_check R118 "pass, three in a row" r118
  m2_check R120 "milestone, start from a node" r120
  m2_check R121 "tree and summary" r121
  m2_check R122 "gc keeps what evidence refers to" r122
  m2_check R123 "restore receipt" r123
  m2_check R124 "remove: whole or archived" r124
  m2_end
  M2_SECONDS=$(( ($(now_ms) - started) / 1000 ))
  printf 'M2 segment took %s s\n' "$M2_SECONDS"
}
