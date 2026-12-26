# The MH segment of runtime_real.sh: handover with freeze (H1, design 0021),
# checks R400-R406.  Sourced after the M4 segment.
#
# The segment starts its own workspace under this run's suffix, uses the user
# door for takeover/handback (the same path as M4's approvals), and deletes
# the workspace and its own host when it is done.  A failure says what was
# actually read; no expectation is relaxed to what the runtime does.

MH_ENV=""
MH_TMP_ENV=""
MH_DIR=""
MH_REPO=""
MH_READY=0
MH_SECONDS=0
MH_SESSION=mh
MH_PROBLEMS=""
MH_DISPLAY_ENV=""
MH_DISPLAY_HELPER_PID=""
MH_DISPLAY_RSS=""
MH_NODISPLAY_ENV=""
MH_DISPLAY_READY_SEC=""
MH_NO_DISPLAY_RSS=""
MH_TARGETS_READY=0
MH_TARGETS_WHY=""
MH_TAG=""
MH_INPUT_TAG=""
MH_EVENT_DEV=""
MH_TARGET_TEXT=t
MH_TARGET_POINTER=tp
# The previous image (see the M3 segment for the same line).
: "${OLD_IMAGE_DIR:=${SYSEMBLE_E2E_OLD_IMAGE_DIR:-$ROOT/target/images/0.4.1}}"

mh_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
mh_add() { MH_PROBLEMS="$MH_PROBLEMS $*;"; }
mh_done() { if [ -z "$MH_PROBLEMS" ]; then pass "$1"; else fail "$MH_PROBLEMS"; fi; }
mh_code() { jqr '.error.code // empty' "$OUT"; }
mh_value() { jqr "$1" "$OUT" 2>/dev/null; }
mh_user() { # method params
  socket_call "$1" "$2" "$MH_SESSION" user
}

mh_begin() {
  host_stop
  local suffix
  suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  MH_ENV="mh-$suffix"
  MH_TMP_ENV="mht-$suffix"
  MH_TAG="h2a-$suffix"
  MH_INPUT_TAG="input-$suffix"
  MH_DIR="$TMP/mh"
  MH_REPO="$MH_DIR/repo"
  mkdir -p "$MH_DIR/home/images" "$MH_REPO" "$MH_DIR/out" || return 1
  printf 'hello from the MH repo\n' >"$MH_REPO/hello.txt"
  export SYSEMBLE_HOME="$MH_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$MH_ENV" --repo "$MH_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(mh_value '.data.result.state')" = ready ] || return 1
  MH_READY=1
  mh_targets_prepare || true
  return 0
}

mh_end() {
  mh_targets_cleanup
  [ "$MH_READY" -eq 1 ] && run_cli_timeout 120 env rm "$MH_ENV" --json >/dev/null 2>&1 || true
  host_stop
  [ -n "$MH_DIR" ] && chmod -R u+w "$MH_DIR/home/evidence" "$MH_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

mh_need() {
  [ "$MH_READY" -eq 1 ] && return 0
  skip "the MH setup did not go through"
  return 1
}

mh_checkpoints() {
  run_cli_timeout 30 env checkpoint list "$MH_ENV" --json
  mh_value '.data.checkpoints | length'
}

mh_login() { # shell command
  run_cli env status "$MH_ENV" --json
  local host user key port
  host=$(mh_value '.data.ssh.host'); user=$(mh_value '.data.ssh.user')
  key=$(mh_value '.data.ssh.key'); port=$(mh_value '.data.ssh.port')
  [ -n "$host" ] && [ -n "$user" ] && [ -n "$key" ] || return 1
  guest_ssh "$SYSEMBLE_HOME/workspaces/$MH_ENV/ssh/known_hosts" \
    -i "$key" -p "${port:-22}" -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=5 -o BatchMode=yes \
    "$user@$host" "$1"
}

# R400: an agent command is still running when the user takes over.
r400() {
  MH_PROBLEMS=""
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c \
    "nohup sh -c 'sleep 20; echo 0 > /home/dev/mh-sleep-rc' >/dev/null 2>&1 & echo started"
  [ "$RC" -eq 0 ] || { fail "R400 could not start the background sleep (rc=$RC): $(mh_show "$OUT")"; return 0; }
  sleep 1
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c "ps -ef | grep '[s]leep 20' >/dev/null"
  [ "$RC" -eq 0 ] || { fail "R400 the sleep is not running before takeover: $(mh_show "$OUT")"; return 0; }
  local count_before; count_before=$(mh_checkpoints)
  start
  local take; take=$(mh_user env.takeover "{\"env\":\"$MH_ENV\"}")
  local elapsed; elapsed=$(elapsed_ms)
  printf '%s' "$take" >"$MH_DIR/out/r400-takeover.json"
  local owner cp warnings
  owner=$(printf '%s' "$take" | jq -r '.result.owner // empty')
  cp=$(printf '%s' "$take" | jq -r '.result.checkpoint // empty')
  warnings=$(printf '%s' "$take" | jq -r '.result.warnings | length' 2>/dev/null)
  [ "$owner" = user ] || mh_add "takeover owner=$owner, expected user"
  [ -n "$cp" ] || mh_add "takeover checkpoint is empty"
  [ "$warnings" = 0 ] || mh_add "takeover warnings=$warnings: $(printf '%s' "$take" | jq -c '.result.warnings')"
  [ "$elapsed" -le 5000 ] || mh_add "takeover took ${elapsed}ms (limit 5000)"
  run_cli_timeout 30 env checkpoint list "$MH_ENV" --json
  [ "$(mh_value '.data.checkpoints | length')" = "$((count_before + 1))" ] || mh_add "checkpoint count after takeover=$(mh_value '.data.checkpoints | length'), before=$count_before"
  local kind label; kind=$(jq -r --arg id "$cp" '.data.checkpoints[] | select(.id == $id) | .kind' "$OUT" 2>/dev/null)
  label=$(jq -r --arg id "$cp" '.data.checkpoints[] | select(.id == $id) | .label // empty' "$OUT" 2>/dev/null)
  [ "$kind" = handover ] || mh_add "takeover checkpoint kind=$kind, expected handover"
  [ "$label" = "before takeover" ] || mh_add "takeover checkpoint label=$label, expected 'before takeover'"
  sleep 20
  mh_login 'cat /home/dev/mh-sleep-rc' >"$MH_DIR/out/r400-sleep" 2>&1
  [ "$(tr -d '\r\n' <"$MH_DIR/out/r400-sleep")" = 0 ] || mh_add "the sleep did not finish with 0 (file: $(mh_show "$MH_DIR/out/r400-sleep"))"
  mh_done "R400 takeover during a running command: owner=user, checkpoint=$cp, warnings=0, took ${elapsed}ms; sleep finished"
}

# R401: agent is refused; the user logs in and writes a file.
r401() {
  mh_need || return 0
  MH_PROBLEMS=""
  run_cli_timeout 30 env exec "$MH_ENV" --json -- true
  [ "$(mh_code)" = SYSEMBLE_USER_IN_CONTROL ] || mh_add "agent exec code=$(mh_code), expected SYSEMBLE_USER_IN_CONTROL: $(mh_show "$OUT")"
  mh_login 'printf from-user > /home/dev/mh-user-file' >"$MH_DIR/out/r401-login" 2>&1
  [ "$?" -eq 0 ] || mh_add "user login could not create mh-user-file: $(mh_show "$MH_DIR/out/r401-login")"
  mh_login 'cat /home/dev/mh-user-file' >"$MH_DIR/out/r401-file" 2>&1
  [ "$(tr -d '\r\n' <"$MH_DIR/out/r401-file")" = from-user ] || mh_add "user file read=$(mh_show "$MH_DIR/out/r401-file"), expected from-user"
  mh_done "R401 agent exec is SYSEMBLE_USER_IN_CONTROL; user login wrote /home/dev/mh-user-file"
}

# R402: hand back without discard; the user's file stays and next names both checkpoints.
r402() {
  mh_need || return 0
  MH_PROBLEMS=""
  local before after hand
  before=$(jq -r '.result.checkpoint // empty' "$MH_DIR/out/r400-takeover.json")
  hand=$(mh_user env.handback "{\"env\":\"$MH_ENV\"}")
  printf '%s' "$hand" >"$MH_DIR/out/r402-handback.json"
  local owner discarded
  owner=$(printf '%s' "$hand" | jq -r '.result.owner // empty')
  after=$(printf '%s' "$hand" | jq -r '.result.checkpoint // empty')
  discarded=$(printf '%s' "$hand" | jq -r '.result.discarded // false')
  [ "$owner" = agent ] || mh_add "handback owner=$owner, expected agent"
  [ -n "$after" ] || mh_add "handback checkpoint is empty"
  [ "$discarded" = false ] || mh_add "handback discarded=$discarded, expected false"
  run_cli_timeout 30 env status "$MH_ENV" --json
  local s_before s_after s_next
  s_before=$(mh_value '.data.handover.before // empty')
  s_after=$(mh_value '.data.handover.after // empty')
  s_next=$(mh_value '.data.handover.next // empty')
  [ "$s_before" = "$before" ] || mh_add "status before=$s_before, handback result before=$before"
  [ "$s_after" = "$after" ] || mh_add "status after=$s_after, handback result after=$after"
  [ "$s_next" = "sysemble env diff $MH_ENV --from $before --to $after" ] || mh_add "status next=$s_next, expected the diff command"
  run_cli_timeout 30 env exec "$MH_ENV" --json -- cat /home/dev/mh-user-file
  [ "$(mh_value '.data.stdout' | tr -d '\r\n')" = from-user ] || mh_add "agent read after handback=$(mh_show "$OUT"), expected from-user"
  mh_done "R402 handback: owner=agent, before=$before, after=$after, discarded=false, next names both checkpoints; user file kept"
}

# R403: the diff named by next contains the user file, not an agent file made after.
r403() {
  mh_need || return 0
  MH_PROBLEMS=""
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c 'printf agent > /home/dev/mh-agent-file'
  [ "$RC" -eq 0 ] || { fail "R403 could not create mh-agent-file: $(mh_show "$OUT")"; return 0; }
  local before after job
  before=$(jq -r '.result.checkpoint // empty' "$MH_DIR/out/r400-takeover.json")
  after=$(jq -r '.result.checkpoint // empty' "$MH_DIR/out/r402-handback.json")
  run_cli_timeout 600 env diff "$MH_ENV" --from "$before" --to "$after" --json
  [ "$RC" -eq 0 ] || { fail "R403 env diff failed (rc=$RC): $(mh_show "$OUT" 500)"; return 0; }
  job=$(mh_value '.data.job // empty')
  [ -n "$job" ] || { fail "R403 env diff has no job: $(mh_show "$OUT")"; return 0; }
  run_cli_timeout 330 job wait --timeout 300 "$job" --json
  [ "$RC" -eq 0 ] || { fail "R403 diff job failed (rc=$RC): $(mh_show "$OUT" 500)"; return 0; }
  grep -qF '/home/dev/mh-user-file' "$OUT" || mh_add "diff does not contain /home/dev/mh-user-file: $(mh_show "$OUT" 500)"
  ! grep -qF 'mh-agent-file' "$OUT" || mh_add "diff contains the post-handback mh-agent-file"
  cp "$OUT" "$MH_DIR/out/r403-diff.json" 2>/dev/null || true
  mh_done "R403 diff between $before and $after contains mh-user-file and not mh-agent-file"
}

# R404: second takeover, user changes, discard handback restores the before checkpoint.
r404() {
  mh_need || return 0
  MH_PROBLEMS=""
  local hostname_before hostname_after
  hostname_before=$(mh_login 'cat /etc/hostname' 2>/dev/null | tr -d '\r\n')
  local take; take=$(mh_user env.takeover "{\"env\":\"$MH_ENV\"}")
  printf '%s' "$take" >"$MH_DIR/out/r404-takeover.json"
  local before; before=$(printf '%s' "$take" | jq -r '.result.checkpoint // empty')
  [ "$(printf '%s' "$take" | jq -r '.result.owner // empty')" = user ] || mh_add "second takeover owner=$(printf '%s' "$take" | jq -r '.result.owner // empty')"
  [ -n "$before" ] || mh_add "second takeover checkpoint is empty"
  mh_login 'sudo -n rm -f /etc/hostname; printf second > /home/dev/mh-second' >"$MH_DIR/out/r404-user" 2>&1
  [ "$?" -eq 0 ] || mh_add "user could not delete /etc/hostname/create mh-second: $(mh_show "$MH_DIR/out/r404-user")"
  local hand; hand=$(mh_user env.handback "{\"env\":\"$MH_ENV\",\"discard\":true}")
  printf '%s' "$hand" >"$MH_DIR/out/r404-handback.json"
  local owner discarded after
  owner=$(printf '%s' "$hand" | jq -r '.result.owner // empty')
  discarded=$(printf '%s' "$hand" | jq -r '.result.discarded // false')
  after=$(printf '%s' "$hand" | jq -r '.result.checkpoint // empty')
  [ "$owner" = agent ] || mh_add "discard handback owner=$owner, expected agent"
  [ "$discarded" = true ] || mh_add "discard handback discarded=$discarded, expected true"
  [ -n "$after" ] || mh_add "discard handback checkpoint is empty"
  sleep 2
  run_cli_timeout 30 env status "$MH_ENV" --json
  [ "$(mh_value '.data.handover.discarded // false')" = true ] || mh_add "status handover.discarded=$(mh_value '.data.handover.discarded // false'), expected true"
  [ -z "$(mh_value '.data.handover.next // empty')" ] || mh_add "status handover.next is not empty: $(mh_value '.data.handover.next // empty')"
  run_cli_timeout 30 env exec "$MH_ENV" --json -- true
  [ "$RC" -eq 0 ] || mh_add "agent exec after discard rc=$RC: $(mh_show "$OUT")"
  hostname_after=$(mh_login 'cat /etc/hostname' 2>/dev/null | tr -d '\r\n')
  [ "$hostname_after" = "$hostname_before" ] || mh_add "hostname after discard=[$hostname_after], before=[$hostname_before]"
  mh_login 'test ! -e /home/dev/mh-second' >/dev/null 2>&1
  [ "$?" -eq 0 ] || mh_add "/home/dev/mh-second survived discard"
  mh_login 'test -e /home/dev/mh-user-file' >/dev/null 2>&1
  [ "$?" -eq 0 ] || mh_add "/home/dev/mh-user-file is gone after discard"
  mh_done "R404 discard handback: owner=agent, discarded=true, hostname restored, mh-second gone, mh-user-file still present, next empty"
}

# R405: the handback checkpoint contains the user's second file and not the removed hostname.
r405() {
  mh_need || return 0
  MH_PROBLEMS=""
  local after
  after=$(jq -r '.result.checkpoint // empty' "$MH_DIR/out/r404-handback.json")
  [ -n "$after" ] || { fail "R405 no handback checkpoint: $(mh_show "$MH_DIR/out/r404-handback.json")"; return 0; }
  run_cli_timeout 400 env up --name "$MH_TMP_ENV" --from "$MH_ENV:$after" --wait=300 --json
  if [ "$RC" -ne 0 ] || [ "$(mh_value '.data.result.state')" != ready ]; then
    fail "R405 env up from $MH_ENV:$after failed (rc=$RC): $(mh_show "$OUT" 500)"
    return 0
  fi
  run_cli_timeout 30 env exec "$MH_TMP_ENV" --json -- sh -c 'test -e /home/dev/mh-second && test ! -e /etc/hostname'
  [ "$RC" -eq 0 ] || mh_add "temp workspace content: $(mh_show "$OUT"): expected mh-second and no /etc/hostname"
  run_cli_timeout 120 env rm "$MH_TMP_ENV" --json >/dev/null 2>&1 || true
  mh_done "R405 checkpoint $after started a temp workspace with mh-second and no /etc/hostname; removed it"
}

# R406: handback outside control, and a second takeover inside one.
r406() {
  mh_need || return 0
  MH_PROBLEMS=""
  local before; before=$(mh_checkpoints)
  local h; h=$(mh_user env.handback "{\"env\":\"$MH_ENV\"}")
  printf '%s' "$h" >"$MH_DIR/out/r406-no-control.json"
  [ "$(printf '%s' "$h" | jq -r '.result.owner // empty')" = agent ] || mh_add "handback outside control owner=$(printf '%s' "$h" | jq -r '.result.owner // empty')"
  [ -z "$(printf '%s' "$h" | jq -r '.result.checkpoint // empty')" ] || mh_add "handback outside control checkpoint=$(printf '%s' "$h" | jq -r '.result.checkpoint // empty')"
  local after; after=$(mh_checkpoints)
  [ "$after" = "$before" ] || mh_add "handback outside control changed count: before=$before after=$after"
  local t1 t2 cp1 cp2 c1 c2
  t1=$(mh_user env.takeover "{\"env\":\"$MH_ENV\"}"); printf '%s' "$t1" >"$MH_DIR/out/r406-take1.json"
  cp1=$(printf '%s' "$t1" | jq -r '.result.checkpoint // empty'); c1=$(mh_checkpoints)
  [ -n "$cp1" ] || mh_add "first takeover in R406 has no checkpoint"
  [ "$c1" = "$((after + 1))" ] || mh_add "first takeover count=$c1, expected $((after + 1))"
  t2=$(mh_user env.takeover "{\"env\":\"$MH_ENV\"}"); printf '%s' "$t2" >"$MH_DIR/out/r406-take2.json"
  cp2=$(printf '%s' "$t2" | jq -r '.result.checkpoint // empty'); c2=$(mh_checkpoints)
  [ -z "$cp2" ] || mh_add "second takeover checkpoint=$cp2, expected empty"
  [ "$c2" = "$c1" ] || mh_add "second takeover count=$c2, expected $c1"
  mh_user env.handback "{\"env\":\"$MH_ENV\"}" >"$MH_DIR/out/r406-final.json"
  mh_done "R406 handback outside control: checkpoint empty, count unchanged; second takeover: checkpoint empty, count stayed $c1"
}

# --------------------------------------------------------- target setup (H2a)

# The target materials are the M2 segment's: its cloud image from the local
# cache, its seed and its text definition.  Nothing is fetched here.
mh_targets_prepare() {
  local cloud="${SYSEMBLE_E2E_CACHE:-$ROOT/../.tools/e2e-cache}/m2/7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008"
  local fixtures="$ROOT/tools/e2e/fixtures/m2"
  local tool="$ROOT/tools/e2e/lib/m2_tool.py"
  MH_TARGETS_WHY=""
  if [ ! -f "$cloud" ]; then MH_TARGETS_WHY="the M2 cloud image is not in the local cache"; return 1; fi
  mkdir -p "$MH_REPO/m2" || return 1
  clone_file "$cloud" "$MH_REPO/m2/cloud.qcow2" || { MH_TARGETS_WHY="could not copy the M2 cloud"; return 1; }
  printf 'h2a issue %s\n' "$suffix" >"$MH_REPO/m2/issue"
  python3 -c 'import secrets; print(secrets.token_hex(8))' >"$MH_DIR/password" || return 1
  python3 "$tool" fill "$fixtures/seed/user-data.in" "$MH_REPO/m2/user-data" PASSWORD="$MH_DIR/password" ISSUE="$MH_REPO/m2/issue" || { MH_TARGETS_WHY="could not fill user-data"; return 1; }
  cp "$fixtures/seed/meta-data" "$MH_REPO/m2/meta-data" || return 1
  python3 "$tool" fill "$fixtures/targets/text.yaml.in" "$MH_REPO/m2/t-text.yaml" PASSWORD="$MH_DIR/password" || { MH_TARGETS_WHY="could not fill the text target"; return 1; }
  python3 "$tool" fill "$fixtures/targets/graphic.yaml.in" "$MH_REPO/m2/t-graphic.yaml" PASSWORD="$MH_DIR/password" || { MH_TARGETS_WHY="could not fill the graphic target"; return 1; }
  awk '1; /^apiVersion:/{print "pointer: true"}' "$MH_REPO/m2/t-text.yaml" >"$MH_REPO/m2/t-pointer.yaml"
  [ -f "$MH_REPO/m2/t-pointer.yaml" ] || { MH_TARGETS_WHY="could not write the pointer target definition"; return 1; }
  run_cli_timeout 120 env exec "$MH_ENV" --json -- sudo sh -c \
    'cd /work/m2 && rm -f seed.img && truncate -s 8M seed.img && /usr/sbin/mkfs.vfat -n CIDATA seed.img >/dev/null && mcopy -i seed.img user-data ::user-data && mcopy -i seed.img meta-data ::meta-data && chmod 644 seed.img && rm -f user-data'
  if [ "$RC" -ne 0 ] || [ ! -s "$MH_REPO/m2/seed.img" ]; then
    MH_TARGETS_WHY="the M2 seed disk was not built: $(mh_show "$OUT" 300)"
    return 1
  fi
  MH_TARGETS_READY=1
  return 0
}

mh_targets_cleanup() {
  [ "$MH_TARGETS_READY" -eq 1 ] || return 0
  run_cli_timeout 60 target list "$MH_ENV" --json
  local names name
  names=$(jqr '.data.targets[]?.name' "$OUT" 2>/dev/null)
  for name in $names; do run_cli_timeout 90 target down "$MH_ENV" --name "$name" --json >/dev/null 2>&1 || true; done
  MH_TARGETS_READY=0
}

mh_target_up() { # name file
  run_cli_timeout 150 target up "$MH_ENV" --name "$1" --file "$2" --json
  [ "$RC" -eq 0 ] || return 1
  run_cli_timeout 330 target wait "$MH_ENV" --name "$1" --stage login --timeout 300 --json
  [ "$RC" -eq 0 ]
}

mh_target_list() { run_cli_timeout 30 target list "$MH_ENV" --json; }
mh_target_show() { # name
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c \
    'for f in /var/tmp/sysemble-target*/launch.json; do echo FILE:$f; cat "$f"; echo; done'
  jqr '.data.stdout // empty' "$OUT"
}
mh_target_cmdline() {
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c \
    'ps -ef | grep "[q]emu-system" | grep -o "virtio-tablet-pci" | head -1'
  jqr '.data.stdout // empty' "$OUT"
}
mh_target_ui() { run_cli_timeout 60 target ui "$MH_ENV" --name "$1" --json; jq -r '.data.lines[]?.text' "$OUT" 2>/dev/null; }
mh_target_serial() { run_cli_timeout 30 target serial "$MH_ENV" --name "$1" --tail 200 --json; jqr '.data.text // empty' "$OUT"; }
mh_target_event_device() { # name
  run_cli_timeout 60 target exec "$MH_ENV" --name "$1" --json -- sh -c \
    'for e in /sys/class/input/event*/; do printf "%s:%s\n" "$(basename "$e")" "$(cat "$e/device/name")"; done'
  jqr '.data.stdout // empty' "$OUT"
}
mh_target_reader() { # name device outfile
  run_cli_timeout 30 target exec "$MH_ENV" --name "$1" --json -- sh -c \
    "sudo -n sh -c 'echo READY > /tmp/$3; exec cat /dev/input/$2 >> /tmp/$3' >/dev/null 2>&1 & echo started"
  [ "$RC" -eq 0 ]
}
mh_target_events() { # name outfile
  run_cli_timeout 60 target exec "$MH_ENV" --name "$1" --json -- sudo -n python3 -c \
    'import json,struct,sys; d=open("/tmp/"+sys.argv[1],"rb").read(); d=d.split(b"\n",1)[1] if b"\n" in d else d; ev=[struct.unpack_from("<qqHHi",d,i) for i in range(0,len(d)-23,24)]; print(json.dumps([{"type":t,"code":c,"value":v} for _,_,t,c,v in ev]))' "$2"
  jqr '.data.stdout // empty' "$OUT"
}

# ------------------------------------------------------------- H2a checks

mh_h2a_ready() { # id
  if [ "$MH_TARGETS_READY" -ne 1 ]; then
    skip "$1: target materials unavailable: ${MH_TARGETS_WHY:-unknown reason}"
    return 1
  fi
  return 0
}

mh_frame() { # name tag
  run_cli_timeout 60 target frame "$MH_ENV" --name "$1" --out "$MH_DIR/out/$2.png" --json
  jqr '.data.frame.digest // empty' "$OUT"
}

mh_target_summary() { # name
  mh_target_list
  jq -c --arg n "$1" '.data.targets[] | select(.name == $n)' "$OUT" 2>/dev/null
}

mh_launch_all() { # stdout from workspace find
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c \
    'for f in /var/tmp/sysemble-target*/launch.json; do echo "FILE:$f"; cat "$f"; echo; done'
  jqr '.data.stdout // empty' "$OUT"
}

mh_event_pairs() { # events-json
  printf '%s' "$1" | jq -c '[.[] | select(.type == 3)]' 2>/dev/null
}

mh_event_check() { # events-json width height
  python3 - "$1" "$2" "$3" <<'PY'
import json,sys
events=json.loads(sys.argv[1]); w=int(sys.argv[2]); h=int(sys.argv[3])
pairs=[]; current={'x':0,'y':0}; keys=[]; rel=[]
for e in events:
    t,c,v=e.get('type'),e.get('code'),e.get('value')
    if t==3 and c==0: current['x']=v
    elif t==3 and c==1: current['y']=v
    elif t==0:
        pairs.append((current['x'],current['y']))
    elif t==1: keys.append((c,v))
    elif t==2: rel.append((c,v))
def rnd(x): return (x*32767 + (w-1)//2)//(w-1) if w>1 else 0
def rndy(y): return (y*32767 + (h-1)//2)//(h-1) if h>1 else 0
expected=[(rnd(0),rndy(0)),(rnd(w-1),rndy(0)),(rnd(0),rndy(h-1)),(rnd(w-1),rndy(h-1)),(rnd(w//2),rndy(h//2))]
problems=[]
for p in expected:
    if p not in pairs: problems.append('missing abs %s in %s' % (p,pairs))
if not any(c==272 and v==1 for c,v in keys): problems.append('no left press in %s' % (keys,))
if not any(c==272 and v==0 for c,v in keys): problems.append('no left release in %s' % (keys,))
if not any(c==8 and v!=0 for c,v in rel): problems.append('no wheel in %s' % (rel,))
print('BAD ' + '; '.join(problems) if problems else 'OK pairs=%s keys=%s rel=%s' % (pairs,keys,rel))
PY
}

r410() {
  mh_h2a_ready R410 || return 0
  MH_PROBLEMS=""
  run_cli_timeout 30 env exec "$MH_ENV" --json -- ss -ltn
  jqr '.data.stdout // empty' "$OUT" >"$MH_DIR/out/ports-before.txt" 2>/dev/null || true
  if ! mh_target_up t m2/t-text.yaml; then
    fail "R410 target t did not start: $(mh_show "$OUT" 400)"; return 0
  fi
  mh_target_list
  local summary; summary=$(mh_target_summary t)
  [ "$(printf '%s' "$summary" | jq -r '.display')" = true ] || mh_add "target list display=$(printf '%s' "$summary" | jq -r '.display')"
  [ "$(printf '%s' "$summary" | jq -r '.pointer')" = false ] || mh_add "target list pointer=$(printf '%s' "$summary" | jq -r '.pointer')"
  # Log in on the target console and stop its cursor blinking, so two
  # frames taken without input are actually the same picture.
  run_cli_timeout 30 target input "$MH_ENV" --name t --type m2e2e --json
  run_cli_timeout 30 target input "$MH_ENV" --name t --key enter --json
  run_cli_timeout 30 target input "$MH_ENV" --name t --type "$(cat "$MH_DIR/password")" --json
  run_cli_timeout 30 target input "$MH_ENV" --name t --key enter --json
  run_cli_timeout 30 target input "$MH_ENV" --name t --type "setterm -cursor off" --json
  run_cli_timeout 30 target input "$MH_ENV" --name t --key enter --json
  sleep 1
  local d1 d2 d3
  d1=$(mh_frame t r410-static-a); d2=$(mh_frame t r410-static-b)
  [ -n "$d1" ] && [ "$d1" = "$d2" ] || mh_add "static frames differ: [$d1] [$d2]"
  run_cli_timeout 30 target input "$MH_ENV" --name t --type x --json
  [ "$RC" -eq 0 ] || mh_add "could not type x for the changing frame: $(mh_show "$OUT")"
  d3=$(mh_frame t r410-static-c)
  [ -n "$d3" ] && [ "$d3" != "$d2" ] || mh_add "frame did not change after input: before=[$d2] after=[$d3]"
  mh_done "R410 display target: static digests equal, a typed character changes the digest"
}

r411() {
  mh_h2a_ready R411 || return 0
  MH_PROBLEMS=""
  local take; take=$(mh_user env.takeover "{\"env\":\"$MH_ENV\"}")
  printf '%s' "$take" >"$MH_DIR/out/r411-takeover.json"
  [ "$(printf '%s' "$take" | jq -r '.result.owner // empty')" = user ] || mh_add "takeover owner=$(printf '%s' "$take" | jq -r '.result.owner // empty')"
  run_cli_timeout 30 target input "$MH_ENV" --name t --type "$MH_INPUT_TAG" --json
  [ "$(mh_code)" = SYSEMBLE_USER_IN_CONTROL ] || mh_add "agent target input code=$(mh_code), expected SYSEMBLE_USER_IN_CONTROL: $(mh_show "$OUT")"
  local ui serial
  ui=$(mh_target_ui t); serial=$(mh_target_serial t)
  printf '%s' "$ui" | grep -qF "$MH_INPUT_TAG" && mh_add "agent's marker appeared on screen while the user controlled it: $(mh_show "$OUT")"
  printf '%s' "$serial" | grep -qF "$MH_INPUT_TAG" && mh_add "agent's marker appeared on the serial console"
  local hand; hand=$(mh_user env.handback "{\"env\":\"$MH_ENV\"}")
  [ "$(printf '%s' "$hand" | jq -r '.result.owner // empty')" = agent ] || mh_add "handback owner=$(printf '%s' "$hand" | jq -r '.result.owner // empty')"
  run_cli_timeout 30 target input "$MH_ENV" --name t --type "$MH_INPUT_TAG" --json
  [ "$RC" -eq 0 ] || mh_add "agent input after handback failed: $(mh_show "$OUT")"
  run_cli_timeout 30 target input "$MH_ENV" --name t --key enter --json
  [ "$RC" -eq 0 ] || mh_add "agent enter after handback failed: $(mh_show "$OUT")"
  ui=$(mh_target_ui t)
  printf '%s' "$ui" | grep -qF "$MH_INPUT_TAG" || mh_add "agent's line is not on screen after handback: $(printf '%s' "$ui" | tr '\n' ' ')"
  mh_done "R411 user control refused the agent and hid its marker; after handback the agent's line is on screen"
}

r412() {
  mh_h2a_ready R412 || return 0
  MH_PROBLEMS=""
  run_cli_timeout 30 target input "$MH_ENV" --name t --pointer move:1,1 --json
  local code msg next
  code=$(mh_code); msg=$(jqr '.error.message // empty' "$OUT"); next=$(jqr '.error.next // empty' "$OUT")
  [ "$code" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "pointer without a device code=$code, expected SYSEMBLE_INVALID_ARGUMENT"
  printf '%s' "$msg" | grep -qi 'no pointing device' || mh_add "message=[$msg], expected 'no pointing device'"
  printf '%s' "$next" | grep -qF 'pointer: true' || mh_add "next=[$next], expected pointer: true"
  local launch cmd
  launch=$(mh_launch_all)
  printf '%s' "$launch" | grep -q '"version":2' || mh_add "launch.json is not version 2: $(printf '%s' "$launch" | head -c 400)"
  printf '%s' "$launch" | grep -q '"pointer"' && mh_add "launch.json has a pointer field for the non-pointer target"
  cmd=$(mh_target_cmdline)
  [ -z "$cmd" ] || mh_add "emulator command line contains virtio-tablet-pci for the non-pointer target"
  mh_done "R412 no pointer: invalid argument, no pointing device, pointer:true next, launch v2/no pointer, no emulator tablet"
}

r413() {
  mh_h2a_ready R413 || return 0
  MH_PROBLEMS=""
  run_cli_timeout 90 target down "$MH_ENV" --name t --json >/dev/null 2>&1 || true
  if ! mh_target_up tp m2/t-pointer.yaml; then
    fail "R413 pointer target did not start: $(mh_show "$OUT" 400)"; return 0
  fi
  local summary; summary=$(mh_target_summary tp)
  [ "$(printf '%s' "$summary" | jq -r '.pointer')" = true ] || mh_add "target list pointer=$(printf '%s' "$summary" | jq -r '.pointer')"
  local launch; launch=$(mh_launch_all)
  printf '%s' "$launch" | grep -q '"version":3' || mh_add "launch.json is not version 3: $(printf '%s' "$launch" | head -c 400)"
  printf '%s' "$launch" | grep -q '"pointer":true' || mh_add "launch.json pointer is not true"
  [ "$(mh_target_cmdline)" = virtio-tablet-pci ] || mh_add "emulator command line has no virtio-tablet-pci"
  local devices; devices=$(mh_target_event_device tp)
  MH_EVENT_DEV=$(printf '%s\n' "$devices" | awk -F: 'tolower($2) ~ /tablet/ {print $1; exit}')
  [ -n "$MH_EVENT_DEV" ] || mh_add "no absolute input device in the guest: $(printf '%s' "$devices" | tr '\n' ' ')"
  mh_done "R413 pointer target: list pointer=true, launch v3 pointer=true, emulator tablet, guest device ${MH_EVENT_DEV:-none}"
}

r414() {
  mh_h2a_ready R414 || return 0
  MH_PROBLEMS=""
  [ -n "$MH_EVENT_DEV" ] || { skip "R414: no guest event device"; return 0; }
  mh_target_reader tp "$MH_EVENT_DEV" h2a-events
  sleep 1
  run_cli_timeout 60 target input "$MH_ENV" --name tp --pointer move:0,0 --json
  [ "$RC" -eq 0 ] || { fail "R414 first move failed: $(mh_show "$OUT")"; return 0; }
  local w h; w=$(jqr '.data.screen.width // empty' "$OUT"); h=$(jqr '.data.screen.height // empty' "$OUT")
  [ -n "$w" ] && [ -n "$h" ] || { fail "R414 receipt has no screen: $(mh_show "$OUT")"; return 0; }
  run_cli_timeout 60 target frame "$MH_ENV" --name tp --out "$MH_DIR/out/r414.png" --json
  local fw fh; fw=$(jqr '.data.frame.width // empty' "$OUT"); fh=$(jqr '.data.frame.height // empty' "$OUT")
  [ "$fw" = "$w" ] && [ "$fh" = "$h" ] || mh_add "screen=${w}x${h}, frame=${fw}x${fh}"
  local cx=$((w/2)) cy=$((h/2))
  run_cli_timeout 120 target input "$MH_ENV" --name tp \
    --pointer "move:10,10" --pointer "move:0,0" --pointer "move:$((w-1)),0" --pointer "move:0,$((h-1))" \
    --pointer "move:$((w-1)),$((h-1))" --pointer "move:$cx,$cy" \
    --pointer "click:$cx,$cy" --pointer scroll:2 --json
  [ "$RC" -eq 0 ] || { fail "R414 pointer actions failed: $(mh_show "$OUT")"; return 0; }
  sleep 2
  local ev; ev=$(mh_target_events tp h2a-events)
  cp "$ev" "$MH_DIR/out/r414-events.json" 2>/dev/null || printf '%s' "$ev" >"$MH_DIR/out/r414-events.json"
  local check; check=$(mh_event_check "$ev" "$w" "$h")
  case "$check" in OK*) ;; *) mh_add "$check";; esac
  [ "$(jqr '.data.screen.width // empty' "$OUT")" = "$w" ] || mh_add "final pointer receipt screen width differs"
  cp "$ev" "$MH_DIR/out/r414-events.json" 2>/dev/null || true
  mh_done "R414 ${w}x${h}: corners/center, click and wheel; $check"
}

r415() {
  mh_h2a_ready R415 || return 0
  MH_PROBLEMS=""
  [ -n "$MH_EVENT_DEV" ] || { skip "R415: no guest event device"; return 0; }
  local w h; w=$(jqr '.data.screen.width // empty' "$OUT"); h=$(jqr '.data.screen.height // empty' "$OUT")
  [ -n "$w" ] && [ -n "$h" ] || { skip "R415: no previous screen size"; return 0; }
  mh_target_reader tp "$MH_EVENT_DEV" h2a-events2
  sleep 1
  run_cli_timeout 60 target input "$MH_ENV" --name tp --pointer move:1,1 --pointer "click:$w,0" --json
  local code msg
  code=$(mh_code); msg=$(jqr '.error.message // empty' "$OUT")
  [ "$code" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "out-of-range code=$code, expected SYSEMBLE_INVALID_ARGUMENT"
  printf '%s' "$msg" | grep -qF "$w" || mh_add "message=[$msg], expected the out-of-range coordinate $w"
  printf '%s' "$msg" | grep -qF "${w}x${h}" || mh_add "message=[$msg], expected the screen size ${w}x${h}"
  sleep 1
  local ev; ev=$(mh_target_events tp h2a-events2)
  [ "$ev" = "[]" ] || mh_add "events were sent despite the out-of-range action: $ev"
  mh_done "R415 out-of-range: invalid argument names $w and ${w}x${h}; no guest event was sent"
}

# ------------------------------------------------------------- H2b helpers

MH_DISPLAY_SOCKET=""
MH_DISPLAY_TOKEN=""
MH_DISPLAY_EXPIRES=""
MH_R425_TOKEN=""
MH_PROBE="${SYSEMBLE_E2E_DISPLAY_PROBE:-$ROOT/apps/desktop/src-tauri/target/debug/examples/display_probe}"
MH_TARGET_STATE_T="/var/tmp/sysemble-target-t"
MH_TARGET_STATE_G="/var/tmp/sysemble-target-g"

# Where this home's display sockets are made (design 0023 §3): `run/display-`,
# or the short form when that and the last part would be 100 bytes or more.
mh_display_stem() {
  python3 - "$SYSEMBLE_HOME" "$(id -u)" <<'PY'
import hashlib,os,sys
normal=sys.argv[1]+'/run/display-'
if len(os.fsencode(normal))+len('0123456789abcdef.sock')<100: print(normal)
else: print('/tmp/sysemble-%s/display-%s-' % (sys.argv[2], hashlib.sha256(os.fsencode(os.path.realpath(sys.argv[1]))).hexdigest()[:8]))
PY
}
mh_display_sockets() {
  local stem; stem=$(mh_display_stem)
  find "$SYSEMBLE_HOME/run" "${stem%/*}" -maxdepth 1 \( -path "$SYSEMBLE_HOME/run/display-*.sock" -o -path "$stem*.sock" \) -print 2>/dev/null | sort -u
}
mh_display_open() { # target-name
  local resp
  resp=$(mh_user target.display "{\"env\":\"$MH_ENV\",\"name\":\"$1\"}")
  MH_DISPLAY_RESP=$resp
  [ -n "$resp" ] || return 1
  MH_DISPLAY_SOCKET=$(printf '%s' "$resp" | jq -r '.result.socket // empty' 2>/dev/null)
  MH_DISPLAY_TOKEN=$(printf '%s' "$resp" | jq -r '.result.token // empty' 2>/dev/null)
  MH_DISPLAY_EXPIRES=$(printf '%s' "$resp" | jq -r '.result.expires_s // empty' 2>/dev/null)
  [ -n "$MH_DISPLAY_SOCKET" ] && [ -n "$MH_DISPLAY_TOKEN" ]
}
mh_display_probe() { # outfile args...
  local out=$1; shift
  printf '%s\n' "$MH_DISPLAY_TOKEN" | "$MH_PROBE" "$MH_DISPLAY_SOCKET" "$@" >"$out" 2>"$out.err"
}
mh_connect_no_token() { # socket
  python3 - "$1" <<'PY'
import socket,sys,time
try:
    s=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.settimeout(3); s.connect(sys.argv[1])
    start=time.time(); data=b''; closed=False
    while time.time()-start < 3:
        try: x=s.recv(4096)
        except socket.timeout: break
        # What Linux says of a peer that closed without reading everything.
        except ConnectionResetError: x=b''
        if not x: closed=True; break
        data+=x
    print('bytes=%d elapsed=%.3f closed=%s' % (len(data), time.time()-start, closed))
except Exception as e:
    print('error=%s' % e)
PY
}
mh_connect_data() { # socket data
  python3 - "$1" "$2" <<'PY'
import socket,sys,time
try:
    s=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.settimeout(3); s.connect(sys.argv[1])
    s.sendall(sys.argv[2].encode('latin1')); start=time.time(); data=b''; closed=False
    while time.time()-start < 3:
        try: x=s.recv(4096)
        except socket.timeout: break
        # What Linux says of a peer that closed without reading everything.
        except ConnectionResetError: x=b''
        if not x: closed=True; break
        data+=x
    print('bytes=%d elapsed=%.3f closed=%s' % (len(data), time.time()-start, closed))
except Exception as e:
    print('error=%s' % e)
PY
}
mh_ports() { # file
  run_cli_timeout 30 env exec "$MH_ENV" --json -- ss -ltn
  jqr '.data.stdout // empty' "$OUT" >"$1" 2>/dev/null || true
}
mh_ports_new_59() { # before after
  comm -13 <(sort "$1") <(sort "$2") | grep -E ':(59[0-9][0-9])[[:space:]]' || true
}
mh_target_state_show() { # dir
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c \
    "test -S '$1/display.sock' && test -f '$1/display-socket' && echo ok || echo missing"
  jqr '.data.stdout // empty' "$OUT"
}
mh_target_vnc_line() {
  run_cli_timeout 30 env exec "$MH_ENV" --json -- sh -c \
    "ps -ef | grep '[q]emu-system' | grep -- '-vnc unix:$MH_TARGET_STATE_T/display.sock' | head -1"
  jqr '.data.stdout // empty' "$OUT"
}
mh_lsof_listen() {
  lsof -nP -iTCP -sTCP:LISTEN 2>&1
}

# ------------------------------------------------------------- H2b checks

r420() {
  mh_h2a_ready R420 || return 0
  MH_PROBLEMS=""
  if ! mh_target_up t m2/t-text.yaml; then fail "R420 text target did not restart: $(mh_show "$OUT" 400)"; return 0; fi
  local launch; launch=$(mh_launch_all)
  printf '%s' "$launch" | grep -q '"version":2' || printf '%s' "$launch" | grep -q '"version":3' || mh_add "launch.json version is neither 2 nor 3"
  printf '%s' "$launch" | grep -q '"display_socket"' && mh_add "launch.json gained a display_socket field"
  local state; state=$(mh_target_state_show "$MH_TARGET_STATE_T")
  [ "$state" = ok ] || mh_add "target state has no display.sock/marker: $state"
  local line; line=$(mh_target_vnc_line)
  [ -n "$line" ] || mh_add "emulator command line has no -vnc unix:$MH_TARGET_STATE_T/display.sock"
  mh_ports "$MH_DIR/out/ports-after.txt"
  local new; new=$(mh_ports_new_59 "$MH_DIR/out/ports-before.txt" "$MH_DIR/out/ports-after.txt")
  [ -z "$new" ] || mh_add "new listening TCP port(s) in 59xx: $new"
  mh_done "R420 display.sock marker/socket and -vnc present; launch unchanged; no new 59xx listener"
}

r421() {
  mh_h2a_ready R421 || return 0
  MH_PROBLEMS=""
  local resp agent_code agent_msg user_code user_next
  resp=$(socket_call target.display "{\"env\":\"$MH_ENV\",\"name\":\"t\"}" "$MH_SESSION" agent)
  agent_code=$(printf '%s' "$resp" | jq -r '.error.code // empty' 2>/dev/null)
  agent_msg=$(printf '%s' "$resp" | jq -r '.error.message // empty' 2>/dev/null)
  [ "$agent_code" = SYSEMBLE_USER_IN_CONTROL ] || mh_add "agent code=$agent_code, expected SYSEMBLE_USER_IN_CONTROL: $(printf '%s' "$resp" | head -c 300)"
  printf '%s' "$agent_msg" | grep -qF 'only be called by the user' || mh_add "agent message=[$agent_msg], expected only be called by the user"
  resp=$(mh_user target.display "{\"env\":\"$MH_ENV\",\"name\":\"t\"}")
  user_code=$(printf '%s' "$resp" | jq -r '.error.code // empty' 2>/dev/null)
  user_next=$(printf '%s' "$resp" | jq -r '.error.next // empty' 2>/dev/null)
  [ "$user_code" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "user code=$user_code, expected SYSEMBLE_INVALID_ARGUMENT"
  printf '%s' "$user_next" | grep -qi take || mh_add "user next=[$user_next], expected take"
  [ -z "$(mh_display_sockets)" ] || mh_add "run/ has display sockets after refused opens: $(mh_display_sockets | tr '\n' ' ')"
  mh_done "R421 agent=$agent_code (only be called by the user) user=$user_code (take); no display socket left"
}

r422() {
  mh_h2a_ready R422 || return 0
  MH_PROBLEMS=""
  mh_user env.takeover "{\"env\":\"$MH_ENV\"}" >/dev/null
  mh_display_open t || { fail "R422 target.display did not open: $(printf '%s' "${MH_DISPLAY_RESP:-}" | head -c 300)"; return 0; }
  [ "$MH_DISPLAY_EXPIRES" = 10 ] || mh_add "expires_s=$MH_DISPLAY_EXPIRES, expected 10"
  printf '%s' "$MH_DISPLAY_TOKEN" | grep -Eq '^[0-9a-f]{64}$' || mh_add "token is not 64 hex characters"
  local stem; stem=$(mh_display_stem)
  case "$MH_DISPLAY_SOCKET" in "$stem"*) ;; *) mh_add "socket=$MH_DISPLAY_SOCKET does not begin with $stem" ;; esac
  [ "$(file_mode "$MH_DISPLAY_SOCKET" 2>/dev/null)" = 600 ] || mh_add "socket mode is not 600"
  local res; res=$(mh_connect_no_token "$MH_DISPLAY_SOCKET")
  printf '%s' "$res" | grep -q 'bytes=0' || mh_add "no-token connection read bytes/err: $res"
  printf '%s' "$res" | grep -q 'closed=True' || mh_add "no-token connection did not close within 3s: $res"
  [ ! -e "$MH_DISPLAY_SOCKET" ] || mh_add "socket still exists after no-token connection"
  if python3 - "$MH_DISPLAY_SOCKET" <<'PY' 2>/dev/null
import socket,sys
s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.settimeout(1); s.connect(sys.argv[1])
PY
  then mh_add "correct-token connection still works after the opening was cancelled"; fi
  mh_done "R422 expires=10, token=64 hex, socket=600; no-token connection closed within 3s with 0 bytes and the opening was cancelled"
}

r423() {
  mh_h2a_ready R423 || return 0
  MH_PROBLEMS=""
  mh_display_open t || { fail "R423 first target.display did not open"; return 0; }
  local sock; sock=$MH_DISPLAY_SOCKET
  local res; res=$(mh_connect_data "$sock" "$(printf '0%.0s' $(seq 1 64))")
  printf '%s' "$res" | grep -q 'bytes=0' || mh_add "wrong-token response: $res"
  printf '%s' "$res" | grep -q 'closed=True' || mh_add "wrong-token connection did not close: $res"
  [ ! -e "$sock" ] || mh_add "socket survives a wrong token"
  mh_display_open t || { fail "R423 second target.display did not open"; return 0; }
  sock=$MH_DISPLAY_SOCKET
  res=$(mh_connect_data "$sock" "$(printf 'A%.0s' $(seq 1 200))")
  printf '%s' "$res" | grep -q 'bytes=0' || mh_add "no-newline response: $res"
  printf '%s' "$res" | grep -q 'closed=True' || mh_add "no-newline connection did not close: $res"
  [ ! -e "$sock" ] || mh_add "socket survives a 200-byte no-newline opening"
  mh_done "R423 64 zeros and 200 bytes without newline are closed silently and the socket is gone"
}

r424() {
  mh_h2a_ready R424 || return 0
  MH_PROBLEMS=""
  mh_display_open t || { fail "R424 target.display did not open"; return 0; }
  sleep 11
  [ ! -e "$MH_DISPLAY_SOCKET" ] || mh_add "socket still exists after 11 s without a connection"
  mh_done "R424 an unused opening disappears after 11 s"
}

r425() {
  mh_h2a_ready R425 || return 0
  MH_PROBLEMS=""
  mkdir -p "$ROOT/target/reports/h2b-e2e-2"
  mh_display_open t || { fail "R425 target.display did not open: $(printf '%s' "${MH_DISPLAY_RESP:-}" | head -c 300)"; return 0; }
  local before_lsof after_lsof lsof_note=""
  before_lsof=$(mh_lsof_listen 2>&1) || lsof_note="$before_lsof"
  local psock=$MH_DISPLAY_SOCKET ptoken=$MH_DISPLAY_TOKEN pfile="$MH_DIR/out/r425-probe.json"
  ( printf '%s
' "$ptoken" | "$MH_PROBE" "$psock" --keys 20 --key KeyA --dump "$MH_DIR/out/r425.ppm" >"$pfile" 2>"$pfile.err" ) &
  local ppid=$!
  local accepted=0
  for _ in $(seq 1 50); do
    [ ! -e "$psock" ] && { accepted=1; break; }
    kill -0 "$ppid" 2>/dev/null || break
    sleep 0.1
  done
  [ "$accepted" -eq 1 ] || mh_add "R425 the socket did not disappear when the probe connected"
  local second=""
  if [ "$accepted" -eq 1 ]; then
    second=$(mh_connect_no_token "$psock")
    printf '%s' "$second" | grep -q 'error=' || mh_add "R425 a second connection while the probe ran was not refused: $second"
    printf '%s' "$second" >"$MH_DIR/out/r425-second.txt"
  fi
  wait "$ppid"; local rc=$?
  [ "$rc" -eq 0 ] || { fail "R425 display_probe failed rc=$rc: $(mh_show "$pfile.err" 400)"; return 0; }
  cp "$pfile" "$ROOT/target/reports/h2b-e2e-2/r425-probe.json" 2>/dev/null || true
  after_lsof=$(mh_lsof_listen 2>&1) || lsof_note="$after_lsof"
  local probe; probe=$(cat "$pfile")
  local w h connect first answered median p95
  w=$(printf '%s' "$probe" | jq -r '.width'); h=$(printf '%s' "$probe" | jq -r '.height')
  connect=$(printf '%s' "$probe" | jq -r '.connect_ms'); first=$(printf '%s' "$probe" | jq -r '.first_picture_ms')
  answered=$(printf '%s' "$probe" | jq -r '.key.answered // 0'); median=$(printf '%s' "$probe" | jq -r '.key.median_ms // "null"'); p95=$(printf '%s' "$probe" | jq -r '.key.p95_ms // "null"')
  run_cli_timeout 30 target frame "$MH_ENV" --name t --out "$MH_DIR/out/r425-frame.png" --json
  local fw fh; fw=$(jqr '.data.frame.width // empty' "$OUT"); fh=$(jqr '.data.frame.height // empty' "$OUT")
  [ "$fw" = "$w" ] && [ "$fh" = "$h" ] || mh_add "probe ${w}x${h}, frame ${fw}x${fh}"
  [ "$answered" -ge 18 ] || mh_add "answered=$answered, expected at least 18"
  [ ! -e "$MH_DISPLAY_SOCKET" ] || mh_add "display socket still exists while/after the probe"
  # keep the token in a variable for R428; do not write it anywhere
  MH_R425_TOKEN=$MH_DISPLAY_TOKEN
  if [ -z "$lsof_note" ]; then
    printf '%s' "$before_lsof" >"$MH_DIR/out/r425-lsof-before.txt"
    printf '%s' "$after_lsof" >"$MH_DIR/out/r425-lsof-after.txt"
    [ "$before_lsof" = "$after_lsof" ] || mh_add "host TCP listen list changed while the fast path was open"
  else
    printf '%s' "$lsof_note" >"$MH_DIR/out/r425-lsof-unavailable.txt"
  fi
  # A second opening presses Backspace over the typed characters.
  mh_display_open t || { mh_add "R425 second target.display did not open"; mh_done "R425"; return 0; }
  mh_display_probe "$MH_DIR/out/r425-backspace.json" --keys 20 --key Backspace --gap-ms 50
  [ "$?" -eq 0 ] || mh_add "R425 Backspace probe failed: $(mh_show "$MH_DIR/out/r425-backspace.json.err" 300)"
  local png=""
  ppm_to_png "$MH_DIR/out/r425.ppm" "$ROOT/target/reports/h2b-e2e-2/r425.png" && png="$ROOT/target/reports/h2b-e2e-2/r425.png"
  [ -n "$png" ] || mh_add "could not convert the PPM to PNG; the PPM is at $MH_DIR/out/r425.ppm"
  mh_done "R425 text ${w}x${h}: answered=$answered connect_ms=$connect first_picture_ms=$first median_ms=$median p95_ms=$p95; probe output saved"
}

r426() {
  mh_h2a_ready R426 || return 0
  MH_PROBLEMS=""
  mh_user env.handback "{\"env\":\"$MH_ENV\"}" >/dev/null
  run_cli_timeout 90 target down "$MH_ENV" --name t --json >/dev/null 2>&1 || true
  if ! mh_target_up g m2/t-graphic.yaml; then fail "R426 graphic target did not start: $(mh_show "$OUT" 400)"; return 0; fi
  # The agent starts a delayed screen workload before the user takes control;
  # the first five seconds are the static control, then it changes.
  run_cli_timeout 30 target exec "$MH_ENV" --name g --json -- sh -c \
    'sudo -n sh -c "sleep 5; while :; do seq 1 999999 > /dev/tty1; done" >/dev/null 2>&1 & echo started'
  [ "$RC" -eq 0 ] || mh_add "R426 could not schedule the screen workload: $(mh_show "$OUT")"
  mh_user env.takeover "{\"env\":\"$MH_ENV\"}" >/dev/null
  mh_display_open g || { fail "R426 target.display did not open"; return 0; }
  mh_display_probe "$MH_DIR/out/r426-static.json" --watch 5
  local src=$?
  [ "$src" -eq 0 ] || mh_add "R426 static watch failed: $(mh_show "$MH_DIR/out/r426-static.json.err" 300)"
  sleep 1
  mh_display_open g || { mh_add "R426 changing target.display did not open"; mh_done "R426"; return 0; }
  mh_display_probe "$MH_DIR/out/r426-changing.json" --watch 10
  local crc=$?
  [ "$crc" -eq 0 ] || { fail "R426 changing probe failed: $(mh_show "$MH_DIR/out/r426-changing.json.err" 300)"; return 0; }
  cp "$MH_DIR/out/r426-static.json" "$ROOT/target/reports/h2b-e2e-2/r426-static.json" 2>/dev/null || true
  cp "$MH_DIR/out/r426-changing.json" "$ROOT/target/reports/h2b-e2e-2/r426-changing.json" 2>/dev/null || true
  local s c
  s=$(jq -c '.watch // empty' "$MH_DIR/out/r426-static.json"); c=$(jq -c '.watch // empty' "$MH_DIR/out/r426-changing.json")
  mh_done "R426 800x600 static watch=$s changing watch=$c"
}

r427() {
  mh_h2a_ready R427 || return 0
  MH_PROBLEMS=""
  mh_display_open g || { fail "R427 target.display did not open"; return 0; }
  local sock=$MH_DISPLAY_SOCKET token=$MH_DISPLAY_TOKEN
  ( printf '%s\n' "$token" | "$MH_PROBE" "$sock" --watch 30 >"$MH_DIR/out/r427-probe.json" 2>&1 ) &
  local pid=$!
  sleep 1
  mh_user env.handback "{\"env\":\"$MH_ENV\"}" >/dev/null
  local gone=0
  for _ in $(seq 1 30); do kill -0 "$pid" 2>/dev/null || { gone=1; break; }; sleep 0.1; done
  if [ "$gone" -ne 1 ]; then kill "$pid" 2>/dev/null || true; mh_add "R427 probe did not end within 3 s of handback"; fi
  wait "$pid" 2>/dev/null; local prc=$?
  [ "$prc" -ne 0 ] || mh_add "R427 probe exited zero after handback"
  printf '%s' "$(cat "$MH_DIR/out/r427-probe.json")" | grep -qi closed || mh_add "R427 probe output has no closed: $(head -c 300 "$MH_DIR/out/r427-probe.json")"
  [ -z "$(mh_display_sockets)" ] || mh_add "display socket left after handback: $(mh_display_sockets | tr '\n' ' ')"
  local r; r=$(mh_user target.display "{\"env\":\"$MH_ENV\",\"name\":\"g\"}")
  [ "$(printf '%s' "$r" | jq -r '.error.code // empty')" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "target.display after handback did not return SYSEMBLE_INVALID_ARGUMENT"
  mh_done "R427 handback closed the probe in under 3 s; no display socket; target.display after handback invalid"
}

r428() {
  mh_h2a_ready R428 || return 0
  MH_PROBLEMS=""
  [ -n "$MH_R425_TOKEN" ] || { fail "R428 no R425 token held"; return 0; }
  local hits rc
  # The home holds disk images of many gigabytes, most of them holes: grep
  # takes a hole for one line and needs up to three quarters of an hour.
  hits=$(printf '%s' "$MH_R425_TOKEN" | python3 "$ROOT/tools/e2e/lib/find_bytes.py" "$SYSEMBLE_HOME" 2>"$MH_DIR/out/r428.err")
  rc=$?
  [ -z "$hits" ] || mh_add "R425 token appears in home files: $(printf '%s\n' "$hits" | head -10)"
  [ "$rc" -eq 0 ] || mh_add "not every file was looked at: $(head -c 300 "$MH_DIR/out/r428.err")"
  unset MH_R425_TOKEN
  mh_done "R428 the R425 token appears in no file under the host home"
}

r429() {
  mh_h2a_ready R429 || return 0
  MH_PROBLEMS=""
  mh_user env.takeover "{\"env\":\"$MH_ENV\"}" >/dev/null
  mh_display_open g || { fail "R429 target.display did not open"; return 0; }
  local sock=$MH_DISPLAY_SOCKET token=$MH_DISPLAY_TOKEN
  ( printf '%s\n' "$token" | "$MH_PROBE" "$sock" --watch 30 >"$MH_DIR/out/r429-probe.json" 2>&1 ) &
  local pid=$!
  sleep 1
  mh_user env.down "{\"env\":\"$MH_ENV\"}" >/dev/null
  local gone=0
  for _ in $(seq 1 30); do kill -0 "$pid" 2>/dev/null || { gone=1; break; }; sleep 0.1; done
  if [ "$gone" -ne 1 ]; then kill "$pid" 2>/dev/null || true; mh_add "R429 probe did not end within 3 s of env down"; fi
  wait "$pid" 2>/dev/null || true
  [ -z "$(mh_display_sockets)" ] || mh_add "display socket left after env down: $(mh_display_sockets | tr '\n' ' ')"
  mh_done "R429 env down ended the probe and removed the display socket"
}


r430() {
  mh_h2a_ready R430 || return 0
  MH_PROBLEMS=""
  local deep suffix name old_home="$SYSEMBLE_HOME" old_socket="$SOCKET" old_log="$HOST_LOG" old_pid="$HOST_PID"
  suffix=$(python3 -c 'import secrets; print(secrets.token_hex(4))')
  deep="$MH_DIR/deep-$(python3 -c 'print("d"*64)')-$suffix"
  mkdir -p "$deep/home" "$deep/repo" || { fail "R430 could not create the deep home"; return 0; }
  name="mh-deep-$suffix"
  host_stop
  export SYSEMBLE_HOME="$deep/home"
  HOST_LOG="$deep/host.log"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  if ! host_start 1; then
    fail "R430 deep-home host did not start: $(mh_show "$HOST_LOG" 400)"; MH_READY=0; return 0
  fi
  SOCKET=$(awk '/^ready /{print $2; exit}' "$HOST_LOG")
  MH_ENV="$name"
  run_cli_timeout 400 env up --name "$MH_ENV" --repo "$MH_REPO" --wait=300 --json
  if [ "$RC" -ne 0 ]; then
    fail "R430 deep workspace did not start: $(mh_show "$OUT" 400)"
    host_stop; rm -rf -- "$deep"; MH_READY=0; return 0
  fi
  if ! mh_target_up t m2/t-text.yaml; then
    fail "R430 deep target did not start: $(mh_show "$OUT" 400)"
    run_cli_timeout 90 env rm "$MH_ENV" --json >/dev/null 2>&1 || true; host_stop; rm -rf -- "$deep"; MH_READY=0; return 0
  fi
  mh_user env.takeover "{\"env\":\"$MH_ENV\"}" >/dev/null
  if ! mh_display_open t; then
    mkdir -p "$ROOT/target/reports/h2b-e2e-2"
    printf '%s' "${MH_DISPLAY_RESP:-}" | jq 'if .result.token then del(.result.token) else . end' >"$ROOT/target/reports/h2b-e2e-2/r430-error.json" 2>/dev/null || true
    fail "R430 deep target.display did not open: $(printf '%s' "${MH_DISPLAY_RESP:-}" | jq -c 'if .result.token then del(.result.token) else . end' 2>/dev/null | head -c 400); deep=$deep"
    host_stop
    MH_READY=0
    return 0
  fi
  local sock=$MH_DISPLAY_SOCKET token=$MH_DISPLAY_TOKEN
  case "$sock" in /tmp/sysemble-$(id -u)/display-*) ;; *) mh_add "deep socket=$sock is not under /tmp/sysemble-$(id -u)/display-" ;; esac
  [ "$(file_mode "$sock" 2>/dev/null)" = 600 ] || mh_add "deep socket mode is not 600"
  [ "${#sock}" -lt 104 ] || mh_add "deep socket path is ${#sock} bytes, expected <104"
  printf '%s\n' "$token" | "$MH_PROBE" "$sock" >"$MH_DIR/out/r430-probe.json" 2>"$MH_DIR/out/r430-probe.err"
  local prc=$?
  [ "$prc" -eq 0 ] || mh_add "R430 probe failed rc=$prc: $(mh_show "$MH_DIR/out/r430-probe.err" 300)"
  cp "$MH_DIR/out/r430-probe.json" "$ROOT/target/reports/h2b-e2e-2/r430-probe.json" 2>/dev/null || true
  local pw ph fw fh first
  pw=$(jq -r '.width // empty' "$MH_DIR/out/r430-probe.json" 2>/dev/null); ph=$(jq -r '.height // empty' "$MH_DIR/out/r430-probe.json" 2>/dev/null)
  first=$(jq -r '.first_picture_ms // empty' "$MH_DIR/out/r430-probe.json" 2>/dev/null)
  run_cli_timeout 30 target frame "$MH_ENV" --name t --out "$MH_DIR/out/r430-frame.png" --json
  fw=$(jqr '.data.frame.width // empty' "$OUT"); fh=$(jqr '.data.frame.height // empty' "$OUT")
  [ "$pw" = "$fw" ] && [ "$ph" = "$fh" ] || mh_add "R430 probe=${pw}x${ph}, frame=${fw}x${fh}"
  [ -n "$first" ] || mh_add "R430 first_picture_ms is empty"
  local stem; stem=$(basename "$sock"); stem=${stem%-*}; # display-<digest>-<random> -> display-<digest>
  mh_user env.handback "{\"env\":\"$MH_ENV\"}" >/dev/null
  sleep 1
  local left; left=$(find "/tmp/sysemble-$(id -u)" -maxdepth 1 -name "$stem-*" -print 2>/dev/null)
  [ -z "$left" ] || mh_add "R430 display files left after handback: $left"
  run_cli_timeout 90 env rm "$MH_ENV" --json >/dev/null 2>&1 || true
  host_stop
  rm -rf -- "$deep"
  MH_READY=0
  MH_TARGETS_READY=0
  mh_done "R430 deep home (${#SYSEMBLE_HOME} bytes) short socket=$sock len=${#sock}, 600, first_picture_ms=$first, ${pw}x${ph}; cleaned"
}


# ------------------------------------------------------------- H3a helpers

mh_png_digest() { # file -> SHA-256 of the PNG bytes
  $SHA256 "$1" 2>/dev/null | awk '{print $1}'
}
mh_png_size() { # file -> "WxH"
  python3 - "$1" <<'PY'
import struct,sys
with open(sys.argv[1],'rb') as f: d=f.read(33)
if d[:8] != b'\x89PNG\r\n\x1a\n' or d[12:16] != b'IHDR': print('not-png'); raise SystemExit
w,h=struct.unpack('>II',d[16:24]); print('%dx%d'%(w,h))
PY
}
mh_helper_pid() { # env-name
  pgrep -f "sysemble-vm serve.*$1" 2>/dev/null | head -1
}
mh_helper_line() {
  process_lines 'sysemble-vm serve'
}
mh_rss() { # pid -> KiB
  local v; v=$(ps -o rss= -p "$1" 2>/dev/null | tr -d ' \n')
  if [ -n "$v" ]; then printf '%s' "$v"; return; fi
  python3 - "$1" <<'PY'
import ctypes,os,struct,sys
try:
    lib=ctypes.CDLL('/usr/lib/libproc.dylib')
    lib.proc_pidinfo.argtypes=[ctypes.c_int,ctypes.c_int,ctypes.c_uint64,ctypes.c_void_p,ctypes.c_int]
    lib.proc_pidinfo.restype=ctypes.c_int
    buf=ctypes.create_string_buffer(256)
    if lib.proc_pidinfo(int(sys.argv[1]),4,0,buf,256) > 0:
        print(struct.unpack_from('<2Q',buf.raw,0)[1]//1024)
except Exception:
    pass
PY
}
mh_env_status() { # name
  run_cli_timeout 30 env status "$1" --json
}
mh_env_frame() { # name outfile [extra...]
  local n=$1 out=$2; shift 2
  run_cli_timeout 60 env frame "$n" --out "$out" "$@" --json
}
mh_wait_job() { # job id
  run_cli_timeout 400 job wait "$1" --json
}

# ------------------------------------------------------------- H3a checks

r440() {
  MH_PROBLEMS=""
  if ! mh_ensure_host; then fail "R440 could not start the MH host"; return 0; fi
  # The base MH workspace is not reused for H3a.
  if [ -n "${MH_ENV:-}" ]; then
    mh_user env.handback "{\"env\":\"$MH_ENV\"}" >/dev/null 2>&1 || true
    run_cli_timeout 90 env rm "$MH_ENV" --json >/dev/null 2>&1 || true
  fi
  local suffix; suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  MH_DISPLAY_ENV="mhd-$suffix"
  local st; st=$(now_ms)
  run_cli_timeout 400 env up --name "$MH_DISPLAY_ENV" --repo "$MH_REPO" --display --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(mh_value '.data.result.state')" = ready ] || { fail "R440 display env up failed: $(mh_show "$OUT" 500)"; return 0; }
  MH_DISPLAY_READY_SEC=$(( ($(now_ms) - st) / 1000 ))
  MH_ENV="$MH_DISPLAY_ENV"
  mh_env_status "$MH_DISPLAY_ENV"
  [ "$RC" -eq 0 ] || { fail "R440 env status failed: $(mh_show "$OUT" 300)"; return 0; }
  local dw dh wo; dw=$(mh_value '.data.display.width'); dh=$(mh_value '.data.display.height'); wo=$(mh_value '.data.display.window_open')
  [ "$dw" = 1280 ] && [ "$dh" = 800 ] || mh_add "display=${dw}x${dh}, expected 1280x800"
  [ "$wo" = false ] || mh_add "display.window_open=$wo, expected false"
  local line pid; line=$(process_lines "sysemble-vm serve.*$MH_DISPLAY_ENV" | head -1); pid=$(printf '%s\n' "$line" | awk '{print $1}')
  [ -n "$line" ] || mh_add "no helper serve line found for $MH_DISPLAY_ENV"
  printf '%s' "$line" | grep -q -- '--display 1280x800' || mh_add "helper line lacks --display 1280x800: $line"
  MH_DISPLAY_HELPER_PID=$pid
  [ -n "$pid" ] && MH_DISPLAY_RSS=$(mh_rss "$pid")
  run_cli_timeout 30 env exec "$MH_DISPLAY_ENV" --json -- cat /proc/cmdline
  [ "$RC" -eq 0 ] || mh_add "could not read /proc/cmdline: $(mh_show "$OUT")"
  printf '%s' "$(mh_value '.data.stdout')" | grep -q 'sysemble.display=1' || mh_add "/proc/cmdline lacks sysemble.display=1: $(mh_value '.data.stdout')"
  mh_done "R440 display ready in ${MH_DISPLAY_READY_SEC}s, status=1280x800 window_open=false, helper=--display 1280x800, cmdline marker present"
}

r441() {
  MH_PROBLEMS=""
  [ -n "$MH_DISPLAY_ENV" ] || { fail "R441 no display env"; return 0; }
  mkdir -p "$ROOT/target/reports/h3a-e2e"
  mh_env_frame "$MH_DISPLAY_ENV" "$ROOT/target/reports/h3a-e2e/r441.png"
  [ "$RC" -eq 0 ] || { fail "R441 env frame failed: $(mh_show "$OUT" 500)"; return 0; }
  local digest size dims
  digest=$(mh_value '.data.frame.digest'); size=$(file_bytes "$ROOT/target/reports/h3a-e2e/r441.png" 2>/dev/null || echo 0)
  dims=$(mh_png_size "$ROOT/target/reports/h3a-e2e/r441.png")
  MH_R441_DIGEST=$digest
  [ -n "$digest" ] || mh_add "frame.digest is empty"
  [ "$dims" = 1280x800 ] || mh_add "PNG is $dims, expected 1280x800"
  [ "$size" -gt 2048 ] || mh_add "PNG is only $size bytes, expected more than 2 KB"
  mh_done "R441 frame 1280x800, digest non-empty, PNG $size bytes"
}

mh_desktop_solid() { # r g b
  local r=$1 g=$2 b=$3 color; color=$(printf '#%02x%02x%02x' "$r" "$g" "$b")
  run_cli_timeout 40 env exec "$MH_DISPLAY_ENV" --json -- sh -c \
    "export DISPLAY=:0 XAUTHORITY=/home/dev/.Xauthority; pid=\$(pgrep -x xfce4-session | head -1); if [ -n \"\$pid\" ] && [ -r /proc/\$pid/environ ]; then export DBUS_SESSION_BUS_ADDRESS=\$(tr '\\000' '\\n' < /proc/\$pid/environ | sed -n 's/^DBUS_SESSION_BUS_ADDRESS=//p'); fi; mon=\$(xrandr --query 2>/dev/null | awk '/ connected/{print \$1; exit}'); [ -n \"\$mon\" ] || mon=monitor0; base=/backdrop/screen0/monitor\$mon/workspace0; if command -v xfconf-query >/dev/null 2>&1; then xfconf-query -c xfce4-desktop -p \$base/color-style -n -t int -s 0 --create >/dev/null 2>&1 || true; xfconf-query -c xfce4-desktop -p \$base/rgba1 -n -t string -s 'rgba($r,$g,$b,1.0)' --create >/dev/null 2>&1 || true; xfconf-query -c xfce4-desktop -p \$base/image-style -n -t int -s 0 --create >/dev/null 2>&1 || true; fi; if command -v xsetroot >/dev/null 2>&1; then xsetroot -solid '$color' 2>/dev/null || true; fi; if command -v xfdesktop >/dev/null 2>&1; then xfdesktop --reload >/dev/null 2>&1 || true; fi; if ! command -v xfconf-query >/dev/null 2>&1 && ! command -v xsetroot >/dev/null 2>&1; then exit 64; fi"
}


mh_desktop_terminal() { # r g b
  local r=$1 g=$2 b=$3 color; color=$(printf '#%02x%02x%02x' "$r" "$g" "$b")
  run_cli_timeout 40 env exec "$MH_DISPLAY_ENV" --json -- sh -c \
    "export DISPLAY=:0 XAUTHORITY=/home/dev/.Xauthority; pid=\$(pgrep -x xfce4-session | head -1); if [ -n \"\$pid\" ] && [ -r /proc/\$pid/environ ]; then export DBUS_SESSION_BUS_ADDRESS=\$(tr '\\000' '\\n' < /proc/\$pid/environ | sed -n 's/^DBUS_SESSION_BUS_ADDRESS=//p'); fi; for p in \$(pgrep -f '^xfce4-terminal.*r442term' 2>/dev/null); do kill \$p 2>/dev/null || true; done; sleep 0.5; nohup xfce4-terminal --disable-server --geometry=60x12+900+600 --title=r442term --color-bg='$color' --color-text='#ffffff' --hide-menubar --hide-toolbar --hide-scrollbar -x sh -c 'printf r442; sleep 600' >/dev/null 2>&1 & sleep 2; pgrep -f '^xfce4-terminal.*r442term' >/dev/null"
}

r442() {
  MH_PROBLEMS=""
  [ -n "$MH_DISPLAY_ENV" ] || { fail "R442 no display env"; return 0; }
  if ! mh_desktop_terminal 170 0 0; then fail "R442 could not start the red desktop window: $(mh_show "$OUT" 400)"; return 0; fi
  sleep 2.5
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r442-a1.png" --region 1000,700,160,16
  [ "$RC" -eq 0 ] || { fail "R442 A1 frame failed: $(mh_show "$OUT" 300)"; return 0; }
  local a1; a1=$(mh_png_digest "$MH_DIR/out/r442-a1.png")
  sleep 1.5
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r442-a2.png" --region 1000,700,160,16
  [ "$RC" -eq 0 ] || { fail "R442 A2 frame failed: $(mh_show "$OUT" 300)"; return 0; }
  local a2; a2=$(mh_png_digest "$MH_DIR/out/r442-a2.png")
  if ! mh_desktop_terminal 0 0 170; then fail "R442 could not start the blue desktop window: $(mh_show "$OUT" 400)"; return 0; fi
  sleep 2.5
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r442-b.png" --region 1000,700,160,16
  [ "$RC" -eq 0 ] || { fail "R442 B frame failed: $(mh_show "$OUT" 300)"; return 0; }
  local b; b=$(mh_png_digest "$MH_DIR/out/r442-b.png")
  if ! mh_desktop_terminal 170 0 0; then fail "R442 could not restart the red desktop window: $(mh_show "$OUT" 400)"; return 0; fi
  sleep 2.5
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r442-a3.png" --region 1000,700,160,16
  [ "$RC" -eq 0 ] || { fail "R442 A3 frame failed: $(mh_show "$OUT" 300)"; return 0; }
  local a3; a3=$(mh_png_digest "$MH_DIR/out/r442-a3.png")
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r442-k.png" --region 0,0,160,16
  [ "$RC" -eq 0 ] || { fail "R442 K frame failed: $(mh_show "$OUT" 300)"; return 0; }
  local k; k=$(mh_png_digest "$MH_DIR/out/r442-k.png")
  local sa sb sk; sa=$(printf '%s' "$a1" | cut -c1-12); sb=$(printf '%s' "$b" | cut -c1-12); sk=$(printf '%s' "$k" | cut -c1-12)
  [ -n "$a1" ] || mh_add "A1 digest is empty"
  [ "$a1" = "$a2" ] || mh_add "A1=$sa A2=$(printf '%s' "$a2" | cut -c1-12), expected equal"
  [ "$b" != "$a1" ] || mh_add "B=$sb equals A1, expected different"
  [ "$a3" = "$a1" ] || mh_add "A3=$(printf '%s' "$a3" | cut -c1-12) A1=$sa, expected equal"
  [ "$k" != "$a1" ] || mh_add "K=$sk equals A1, expected different"
  mh_done "R442 fixed desktop window regions: A1=$sa A2 equal; B=$sb differs; A3 returns to A1=$sa; K (panel)=$sk differs"
}

r443() {
  MH_PROBLEMS=""
  [ -n "$MH_DISPLAY_ENV" ] || { fail "R443 no display env"; return 0; }
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r443-small.png" --region 0,0,320,200
  [ "$RC" -eq 0 ] || { fail "R443 region failed: $(mh_show "$OUT" 300)"; return 0; }
  [ "$(mh_png_size "$MH_DIR/out/r443-small.png")" = 320x200 ] || mh_add "region size=$(mh_png_size "$MH_DIR/out/r443-small.png"), expected 320x200"
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r443-large.png" --region 0,0,320,200 --scale 2
  [ "$RC" -eq 0 ] || { fail "R443 scale failed: $(mh_show "$OUT" 300)"; return 0; }
  [ "$(mh_png_size "$MH_DIR/out/r443-large.png")" = 640x400 ] || mh_add "scaled size=$(mh_png_size "$MH_DIR/out/r443-large.png"), expected 640x400"
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r443-out.png" --region 1200,700,200,200
  [ "$(mh_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "out-of-range code=$(mh_code), expected SYSEMBLE_INVALID_ARGUMENT: $(mh_show "$OUT" 300)"
  mh_done "R443 320x200, 640x400, and out-of-range invalid"
}

r444() {
  MH_PROBLEMS=""
  [ -n "$MH_DISPLAY_ENV" ] || { fail "R444 no display env"; return 0; }
  local take owner; take=$(mh_user env.takeover "{\"env\":\"$MH_DISPLAY_ENV\"}"); owner=$(printf '%s' "$take" | jq -r '.result.owner // empty')
  [ "$owner" = user ] || mh_add "takeover owner=$owner"
  run_cli_timeout 30 env frame "$MH_DISPLAY_ENV" --out "$MH_DIR/out/r444-agent.png" --json
  [ "$(mh_code)" = SYSEMBLE_USER_IN_CONTROL ] || mh_add "agent frame while user controls code=$(mh_code), expected SYSEMBLE_USER_IN_CONTROL: $(mh_show "$OUT" 300)"
  local user; user=$(mh_user env.frame "{\"env\":\"$MH_DISPLAY_ENV\"}")
  printf '%s' "$user" | jq -e '.result.png_base64 | length > 0' >/dev/null 2>&1 || mh_add "user env.frame has no png_base64: $(printf '%s' "$user" | head -c 300)"
  mh_user env.handback "{\"env\":\"$MH_DISPLAY_ENV\"}" >/dev/null
  run_cli_timeout 30 env frame "$MH_DISPLAY_ENV" --out "$MH_DIR/out/r444-back.png" --json
  [ "$RC" -eq 0 ] || mh_add "agent frame after handback failed: $(mh_show "$OUT" 300)"
  mh_done "R444 agent refused, user frame has png_base64, agent frame works after handback"
}

r445() {
  MH_PROBLEMS=""
  [ -n "$MH_DISPLAY_ENV" ] || { fail "R445 no display env"; return 0; }
  run_cli_timeout 90 env down "$MH_DISPLAY_ENV" --json
  [ "$RC" -eq 0 ] || mh_add "env down failed: $(mh_show "$OUT" 300)"
  run_cli_timeout 30 env frame "$MH_DISPLAY_ENV" --out "$MH_DIR/out/r445-down.png" --json
  [ "$(mh_code)" = SYSEMBLE_BUSY ] || mh_add "frame after down code=$(mh_code), expected SYSEMBLE_BUSY: $(mh_show "$OUT" 300)"
  printf '%s' "$(mh_value '.error.message')" | grep -q 'not running' || mh_add "frame after down message=$(mh_value '.error.message')"
  run_cli_timeout 400 env up --name "$MH_DISPLAY_ENV" --repo "$MH_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R445 env up without --display failed: $(mh_show "$OUT" 400)"; return 0; }
  mh_env_status "$MH_DISPLAY_ENV"
  [ "$(mh_value '.data.display.width')" = 1280 ] && [ "$(mh_value '.data.display.height')" = 800 ] || mh_add "record display after up=$(mh_value '.data.display')"
  run_cli_timeout 30 env frame "$MH_DISPLAY_ENV" --out "$MH_DIR/out/r445-restored.png" --json
  [ "$RC" -eq 0 ] || mh_add "frame after record restore failed: $(mh_show "$OUT" 300)"
  local resp code msg; resp=$(socket_call env.up "{\"name\":\"$MH_DISPLAY_ENV\",\"display\":false}" "$MH_SESSION")
  code=$(printf '%s' "$resp" | jq -r '.error.code // empty' 2>/dev/null); msg=$(printf '%s' "$resp" | jq -r '.error.message // empty' 2>/dev/null)
  [ "$code" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "running display:false code=$code"
  printf '%s' "$msg" | grep -qF 'already running with a different configuration' || mh_add "running display:false message=[$msg]"
  printf '%s' "$msg" | grep -qF 'display' || mh_add "running display:false message lacks display=[$msg]"
  run_cli_timeout 90 env down "$MH_DISPLAY_ENV" --json
  local resp2 job; resp2=$(socket_call env.up "{\"name\":\"$MH_DISPLAY_ENV\",\"repo\":\"$MH_REPO\",\"display\":false}" "$MH_SESSION")
  printf '%s' "$resp2" | jq -e '.error == null' >/dev/null 2>&1 || mh_add "display:false up after down failed: $(printf '%s' "$resp2" | head -c 300)"
  job=$(printf '%s' "$resp2" | jq -r '.result.job // empty' 2>/dev/null)
  [ -n "$job" ] && mh_wait_job "$job" >/dev/null
  mh_env_status "$MH_DISPLAY_ENV"
  jq -e '.data | has("display")' "$OUT" >/dev/null 2>&1 && mh_add "status still has a display key after display:false: $(mh_value '.data.display')" || true
  run_cli_timeout 30 env frame "$MH_DISPLAY_ENV" --out "$MH_DIR/out/r445-off.png" --json
  [ "$(mh_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "frame with display off code=$(mh_code), expected SYSEMBLE_INVALID_ARGUMENT"
  printf '%s' "$(mh_value '.error.message')" | grep -q 'has no display' || mh_add "frame off message=$(mh_value '.error.message')"
  run_cli_timeout 90 env rm "$MH_DISPLAY_ENV" --json >/dev/null 2>&1 || true
  mh_done "R445 down BUSY; record restore; running display:false rejected; off state has no display"
}

r446() {
  MH_PROBLEMS=""
  if ! mh_ensure_host; then fail "R446 no host"; return 0; fi
  local suffix; suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))'); MH_NODISPLAY_ENV="mhn-$suffix"
  local start; start=$(now_ms)
  run_cli_timeout 400 env up --name "$MH_NODISPLAY_ENV" --repo "$MH_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R446 no-display env up failed: $(mh_show "$OUT" 400)"; return 0; }
  local ready=$(( ($(now_ms) - start) / 1000 ))
  mh_env_status "$MH_NODISPLAY_ENV"
  jq -e '.data | has("display")' "$OUT" >/dev/null 2>&1 && mh_add "no-display status has a display key: $(mh_value '.data.display')" || true
  run_cli_timeout 30 env frame "$MH_NODISPLAY_ENV" --out "$MH_DIR/out/r446.png" --json
  [ "$(mh_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "no-display frame code=$(mh_code), expected SYSEMBLE_INVALID_ARGUMENT"
  printf '%s' "$(mh_value '.error.message')" | grep -q 'has no display' || mh_add "no-display frame message=$(mh_value '.error.message')"
  local line pid; line=$(process_lines "sysemble-vm serve.*$MH_NODISPLAY_ENV" | head -1); pid=$(printf '%s\n' "$line" | awk '{print $1}')
  [ -n "$line" ] || mh_add "no-display helper line not found"
  printf '%s' "$line" | grep -q -- '--display' && mh_add "no-display helper has --display: $line"
  MH_NO_DISPLAY_RSS=$([ -n "$pid" ] && mh_rss "$pid")
  run_cli_timeout 30 env exec "$MH_NODISPLAY_ENV" --json -- cat /proc/cmdline
  printf '%s' "$(mh_value '.data.stdout')" | grep -q 'sysemble.display' && mh_add "no-display cmdline has sysemble.display: $(mh_value '.data.stdout')"
  run_cli_timeout 90 env rm "$MH_NODISPLAY_ENV" --json >/dev/null 2>&1 || true
  mh_done "R446 no display: ready in ${ready}s, display absent, helper no --display, cmdline clean, rss display=${MH_DISPLAY_RSS:-unavailable} no-display=${MH_NO_DISPLAY_RSS:-unavailable}"
}

r447() {
  MH_PROBLEMS=""
  local suffix; suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  local name="mhx-$suffix" nodesk="$MH_DIR/image-nodesk" yaml="$MH_DIR/nodesk.yaml"
  rm -rf "$nodesk"; mkdir -p "$nodesk"
  ln -s "$IMAGE_DIR/disk.img" "$nodesk/disk.img"
  ln -s "$IMAGE_DIR/vmlinuz" "$nodesk/vmlinuz"
  ln -s "$IMAGE_DIR/initrd.img" "$nodesk/initrd.img"
  jq 'del(.dev.display) | .ref="sysemble-vm:0.5.0-nodesk" | .version="0.5.0-nodesk"' \
    "$IMAGE_DIR/sysemble-vm.json" >"$nodesk/sysemble-vm.json"
  ln -sfn "$nodesk" "$TMP/image-root/0.5.0-nodesk"
  cat >"$yaml" <<EOF
apiVersion: sysemble/env/v1
name: $name
image: $nodesk
repo:
  path: ../repo
display: true
EOF
  run_cli_timeout 400 env up --file "$yaml" --wait=300 --json
  [ "$(mh_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mh_add "nodesk up code=$(mh_code), expected SYSEMBLE_INVALID_ARGUMENT: $(mh_show "$OUT" 400)"
  printf '%s' "$(mh_value '.error.message')" | grep -q 'has no desktop' || mh_add "nodesk message=$(mh_value '.error.message')"
  run_cli_timeout 30 env list --json
  printf '%s\n' "$(jqr '.data.envs[]?.name' "$OUT")" | grep -qx "$name" && mh_add "$name was left after the nodesk refusal"
  mh_done "R447 manifest without dev.display: invalid with has no desktop; no $name workspace"
}

r448() {
  MH_PROBLEMS=""
  if ! mh_ensure_host; then fail "R448 no host"; return 0; fi
  local suffix; suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))'); local name="mhs-$suffix"
  local resp job; resp=$(socket_call env.up "{\"name\":\"$name\",\"repo\":\"$MH_REPO\",\"display\":{\"width\":1024,\"height\":768}}" "$MH_SESSION")
  printf '%s' "$resp" | jq -e '.error == null' >/dev/null 2>&1 || { fail "R448 sized env up failed: $(printf '%s' "$resp" | head -c 400)"; return 0; }
  job=$(printf '%s' "$resp" | jq -r '.result.job // empty' 2>/dev/null)
  [ -n "$job" ] && mh_wait_job "$job" >/dev/null
  mh_env_status "$name"
  [ "$(mh_value '.data.display.width')" = 1024 ] && [ "$(mh_value '.data.display.height')" = 768 ] || mh_add "sized status display=$(mh_value '.data.display')"
  run_cli_timeout 60 env frame "$name" --out "$MH_DIR/out/r448.png" --json
  [ "$RC" -eq 0 ] || mh_add "sized frame failed: $(mh_show "$OUT" 300)"
  [ "$(mh_png_size "$MH_DIR/out/r448.png")" = 1024x768 ] || mh_add "sized frame PNG=$(mh_png_size "$MH_DIR/out/r448.png")"
  local bad1 bad2
  bad1=$(socket_call env.up "{\"name\":\"mhbad-a-$suffix\",\"display\":{\"width\":1001,\"height\":700}}" "$MH_SESSION")
  bad2=$(socket_call env.up "{\"name\":\"mhbad-b-$suffix\",\"display\":{\"width\":4000,\"height\":3000}}" "$MH_SESSION")
  printf '%s' "$bad1" | jq -r '.error.code // empty' | grep -qx SYSEMBLE_INVALID_ARGUMENT || mh_add "1001x700 code=$(printf '%s' "$bad1" | jq -r '.error.code // empty')"
  printf '%s' "$bad1" | jq -r '.error.message // empty' | grep -q 'not offered' || mh_add "1001x700 message=$(printf '%s' "$bad1" | jq -r '.error.message // empty')"
  printf '%s' "$bad2" | jq -r '.error.code // empty' | grep -qx SYSEMBLE_INVALID_ARGUMENT || mh_add "4000x3000 code=$(printf '%s' "$bad2" | jq -r '.error.code // empty')"
  printf '%s' "$bad2" | jq -r '.error.message // empty' | grep -q 'not offered' || mh_add "4000x3000 message=$(printf '%s' "$bad2" | jq -r '.error.message // empty')"
  run_cli_timeout 30 env list --json
  for n in "mhbad-a-$suffix" "mhbad-b-$suffix"; do printf '%s\n' "$(jqr '.data.envs[]?.name' "$OUT")" | grep -qx "$n" && mh_add "invalid-size workspace $n was left"; done
  run_cli_timeout 90 env rm "$name" --json >/dev/null 2>&1 || true
  mh_done "R448 1024x768 works; 1001x700 and 4000x3000 invalid with not offered and no workspace"
}

mh_ensure_host() {
  if [ -z "${HOST_PID:-}" ] || ! kill -0 "$HOST_PID" 2>/dev/null || [ ! -S "$SOCKET" ]; then
    export SYSEMBLE_HOME="$MH_DIR/home"
    SOCKET="$SYSEMBLE_HOME/run/api.sock"
    HOST_LOG="$TMP/host.log"
    host_start 1 || return 1
  fi
  return 0
}


# ------------------------------------------------------------- H3a image 0.5.0 checks

mh_desktop_wait() { # name
  local i out term
  for i in $(seq 1 30); do
    out=$(MH_ENV="$1" mh_login 'systemctl is-active sysemble-desktop.service 2>/dev/null')
    term=$(MH_ENV="$1" mh_login 'ps -C xfce4-terminal --no-headers | wc -l' 2>/dev/null | tr -d ' ')
    [ "$out" = active ] && [ "${term:-0}" -ge 1 ] && return 0
    sleep 1
  done
  return 1
}

mh_desktop_state() { # name
  local n=$1
  MH_ENV="$n" mh_login "echo svc=\$(systemctl is-active sysemble-desktop.service 2>/dev/null)"
  MH_ENV="$n" mh_login "echo cond=\$(systemctl show sysemble-desktop.service -p ConditionResult 2>/dev/null | cut -d= -f2)"
  MH_ENV="$n" mh_login "echo tty=\$(cat /sys/class/tty/tty0/active 2>/dev/null)"
  MH_ENV="$n" mh_login "echo getty=\$(systemctl is-active getty@tty1.service 2>/dev/null)"
  MH_ENV="$n" mh_login "echo xorg=\$(pgrep -x Xorg | wc -l)"
  MH_ENV="$n" mh_login "echo xsess=\$(pgrep -x xfce4-session | wc -l)"
  MH_ENV="$n" mh_login "echo xfwm=\$(pgrep -x xfwm4 | wc -l)"
  MH_ENV="$n" mh_login "echo panel=\$(ps -C xfce4-panel --no-headers | wc -l)"
  MH_ENV="$n" mh_login "echo term=\$(ps -C xfce4-terminal --no-headers | wc -l)"
  MH_ENV="$n" mh_login "echo sessuser=\$(ps -o user= -C xfce4-session 2>/dev/null | head -1 | tr -d ' ')"
  MH_ENV="$n" mh_login "echo tcp6000=\$(ss -ltn 2>/dev/null | grep -c ':6000 ')"
  MH_ENV="$n" mh_login "echo mem=\$(awk '/MemTotal/{t=\$2}/MemAvailable/{a=\$2}END{print int((t-a)/1024)}' /proc/meminfo)"
}


mh_nodisplay_state() { # name
  local n=$1
  MH_ENV="$n" mh_login "echo svc=\$(systemctl is-active sysemble-desktop.service 2>/dev/null)"
  MH_ENV="$n" mh_login "echo cond=\$(systemctl show sysemble-desktop.service -p ConditionResult 2>/dev/null | cut -d= -f2)"
  MH_ENV="$n" mh_login "echo tty=\$(cat /sys/class/tty/tty0/active 2>/dev/null)"
  MH_ENV="$n" mh_login "echo getty=\$(systemctl is-active getty@tty1.service 2>/dev/null)"
  MH_ENV="$n" mh_login "echo xorg=\$(pgrep -x Xorg | wc -l)"
  MH_ENV="$n" mh_login "echo gpu=\$(lsmod | grep -c '^virtio_gpu ')"
  MH_ENV="$n" mh_login "echo usbhid=\$(lsmod | grep -c '^usbhid ')"
  MH_ENV="$n" mh_login "echo hid=\$(lsmod | grep -c '^hid_generic ')"
  MH_ENV="$n" mh_login "echo dri=\$([ -e /dev/dri ] && echo yes || echo no)"
  MH_ENV="$n" mh_login "echo fb=\$([ -e /sys/class/graphics/fb0 ] && echo yes || echo no)"
}


mh_module_list() { # name
  MH_ENV="$1" mh_login "lsmod 2>/dev/null | awk '{print \$1}' | sort"
}

r449() {
  MH_PROBLEMS=""
  local suffix; suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  MH_DISPLAY_ENV="mhd-$suffix"
  run_cli_timeout 400 env up --name "$MH_DISPLAY_ENV" --repo "$MH_REPO" --display --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R449 display env up failed: $(mh_show "$OUT" 400)"; return 0; }
  mh_desktop_wait "$MH_DISPLAY_ENV" || { fail "R449 desktop did not become active within 30 s"; return 0; }
  local st; st=$(mh_desktop_state "$MH_DISPLAY_ENV")
  local svc tty getty xorg xsess xfwm panel term sessuser tcp mem
  svc=$(printf '%s\n' "$st" | sed -n 's/^svc=//p'); tty=$(printf '%s\n' "$st" | sed -n 's/^tty=//p'); getty=$(printf '%s\n' "$st" | sed -n 's/^getty=//p'); xorg=$(printf '%s\n' "$st" | sed -n 's/^xorg=//p'); xsess=$(printf '%s\n' "$st" | sed -n 's/^xsess=//p'); xfwm=$(printf '%s\n' "$st" | sed -n 's/^xfwm=//p'); panel=$(printf '%s\n' "$st" | sed -n 's/^panel=//p'); term=$(printf '%s\n' "$st" | sed -n 's/^term=//p'); sessuser=$(printf '%s\n' "$st" | sed -n 's/^sessuser=//p'); tcp=$(printf '%s\n' "$st" | sed -n 's/^tcp6000=//p'); mem=$(printf '%s\n' "$st" | sed -n 's/^mem=//p')
  [ "$svc" = active ] || mh_add "desktop service=$svc"
  [ "$tty" = tty7 ] || mh_add "active tty=$tty"
  [ "$getty" = active ] || mh_add "getty@tty1=$getty"
  [ "$xorg" -ge 1 ] || mh_add "Xorg count=$xorg"
  [ "$xsess" -ge 1 ] || mh_add "xfce4-session count=$xsess"
  [ "$xfwm" -ge 1 ] || mh_add "xfwm4 count=$xfwm"
  [ "$panel" -ge 1 ] || mh_add "xfce4-panel count=$panel"
  [ "$term" -ge 1 ] || mh_add "xfce4-terminal count=$term"
  [ "$sessuser" = dev ] || mh_add "xfce4-session user=$sessuser"
  [ "$tcp" = 0 ] || mh_add "X server TCP 6000 listeners=$tcp"
  [ -n "$mem" ] || mh_add "memory reading empty"
  mh_env_frame "$MH_DISPLAY_ENV" "$ROOT/target/reports/h3a-e2e/desktop.png"
  [ "$RC" -eq 0 ] || { fail "R449 full frame failed: $(mh_show "$OUT" 300)"; return 0; }
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r449-panel.png" --region 0,0,160,28
  local pd; pd=$(mh_png_digest "$MH_DIR/out/r449-panel.png")
  mh_env_frame "$MH_DISPLAY_ENV" "$MH_DIR/out/r449-center.png" --region 560,380,160,16
  local cd; cd=$(mh_png_digest "$MH_DIR/out/r449-center.png")
  [ "$pd" != "$cd" ] || mh_add "panel and centre region digests are equal"
  mh_done "R449 desktop active, tty7, getty active, X/session/WM/panel/terminal running as dev, no 6000; memory=${mem} MiB; panel=${pd:0:12} centre=${cd:0:12}"
}

r450() {
  MH_PROBLEMS=""
  [ -n "$MH_DISPLAY_ENV" ] || { fail "R450 no display env"; return 0; }
  run_cli_timeout 90 env down "$MH_DISPLAY_ENV" --json
  [ "$RC" -eq 0 ] || mh_add "R450 down failed: $(mh_show "$OUT" 300)"
  run_cli_timeout 400 env up --name "$MH_DISPLAY_ENV" --repo "$MH_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R450 up without --display failed: $(mh_show "$OUT" 400)"; return 0; }
  mh_desktop_wait "$MH_DISPLAY_ENV" || { fail "R450 desktop did not return within 30 s"; return 0; }
  local st; st=$(mh_desktop_state "$MH_DISPLAY_ENV")
  printf '%s\n' "$st" | grep -qx 'svc=active' || mh_add "service after restart=$(printf '%s\n' "$st" | sed -n 's/^svc=//p')"
  printf '%s\n' "$st" | grep -qx 'tty=tty7' || mh_add "tty after restart=$(printf '%s\n' "$st" | sed -n 's/^tty=//p')"
  local x; x=$(printf '%s\n' "$st" | sed -n 's/^xorg=//p'); [ "$x" -ge 1 ] || mh_add "Xorg after restart=$x"
  local xs; xs=$(printf '%s\n' "$st" | sed -n 's/^xsess=//p'); [ "$xs" -ge 1 ] || mh_add "session after restart=$xs"
  run_cli_timeout 30 env frame "$MH_DISPLAY_ENV" --out "$MH_DIR/out/r450.png" --json
  [ "$RC" -eq 0 ] || mh_add "frame after restart failed: $(mh_show "$OUT" 300)"
  mh_done "R450 workspace restarted without --display; desktop back on tty7 and frame works"
}

r451() {
  MH_PROBLEMS=""
  # Free the base MH workspace's 4 GiB before the two-image comparison.
  if [ -n "${MH_ENV:-}" ]; then
    run_cli_timeout 90 env down "$MH_ENV" --json >/dev/null 2>&1 || true
    run_cli_timeout 90 env rm "$MH_ENV" --json >/dev/null 2>&1 || true
  fi
  # The display workspace from R449/R450 is not needed from here.
  if [ -n "$MH_DISPLAY_ENV" ]; then
    run_cli_timeout 90 env down "$MH_DISPLAY_ENV" --json >/dev/null 2>&1 || true
    run_cli_timeout 90 env rm "$MH_DISPLAY_ENV" --json >/dev/null 2>&1 || true
    MH_DISPLAY_ENV=""
  fi
  local suffix; suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  local name="mhn-$suffix"; local start ready
  start=$(now_ms)
  run_cli_timeout 400 env up --name "$name" --repo "$MH_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R451 no-display 0.5 env up failed: $(mh_show "$OUT" 400)"; return 0; }
  ready=$(( ($(now_ms) - start) / 1000 ))
  local st; st=$(mh_nodisplay_state "$name")
  printf '%s\n' "$st" | grep -qx 'svc=inactive' || mh_add "no-display service=$(printf '%s\n' "$st" | sed -n 's/^svc=//p')"
  printf '%s\n' "$st" | grep -qx 'cond=no' || mh_add "no-display condition=$(printf '%s\n' "$st" | sed -n 's/^cond=//p')"
  printf '%s\n' "$st" | grep -qx 'xorg=0' || mh_add "no-display Xorg=$(printf '%s\n' "$st" | sed -n 's/^xorg=//p')"
  printf '%s\n' "$st" | grep -qx 'gpu=0' || mh_add "no-display virtio_gpu=$(printf '%s\n' "$st" | sed -n 's/^gpu=//p')"
  printf '%s\n' "$st" | grep -qx 'usbhid=0' || mh_add "no-display usbhid=$(printf '%s\n' "$st" | sed -n 's/^usbhid=//p')"
  printf '%s\n' "$st" | grep -qx 'hid=0' || mh_add "no-display hid_generic=$(printf '%s\n' "$st" | sed -n 's/^hid=//p')"
  printf '%s\n' "$st" | grep -qx 'dri=no' || mh_add "no-display /dev/dri present"
  printf '%s\n' "$st" | grep -qx 'fb=no' || mh_add "no-display fb0 present"
  printf '%s\n' "$st" | grep -qx 'tty=tty1' || mh_add "no-display tty=$(printf '%s\n' "$st" | sed -n 's/^tty=//p')"
  printf '%s\n' "$st" | grep -qx 'getty=active' || mh_add "no-display getty=$(printf '%s\n' "$st" | sed -n 's/^getty=//p')"
  local mods05 mods04 ready04
  mods05=$(mh_module_list "$name")
  run_cli_timeout 90 env rm "$name" --json >/dev/null 2>&1 || true
  # The comparison needs the previous image, which is a build product kept
  # by hand (not in the repository). Without it the rest still stands.
  if [ ! -f "$OLD_IMAGE_DIR/sysemble-vm.json" ]; then
    mh_done "R451 no display: ready ${ready}s; service inactive/condition no, no X/modules/dri/fb, tty1 getty; module lists NOT compared (no 0.4.1 image at $OLD_IMAGE_DIR)"
    return 0
  fi
  ln -sfn "$OLD_IMAGE_DIR" "$TMP/image-root/0.4.1"
  local yaml="$MH_DIR/image-041.yaml"; cat >"$yaml" <<EOF
apiVersion: sysemble/env/v1
name: mh041-$suffix
repo:
  path: ../repo
image: sysemble-vm:0.4.1
EOF
  start=$(now_ms)
  run_cli_timeout 400 env up --name "mh041-$suffix" --file "$yaml" --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R451 0.4.1 env up failed: $(mh_show "$OUT" 400)"; return 0; }
  ready04=$(( ($(now_ms) - start) / 1000 ))
  run_cli_timeout 30 env status "mh041-$suffix" --json
  if [ "$(mh_value '.data.state')" != ready ]; then
    local list; list=$(run_cli_timeout 30 env list --all --json; mh_value '.data.envs[]?.name' | tr '
' ' ')
    fail "R451 0.4.1 workspace not ready: $(mh_show "$OUT" 300); list=[$list]"; return 0
  fi
  mods04=$(mh_module_list "mh041-$suffix")
  [ "$mods05" = "$mods04" ] || mh_add "0.5.0 no-display modules differ from 0.4.1: only05=[$(comm -23 <(printf '%s\n' "$mods05") <(printf '%s\n' "$mods04") | tr '\n' ' ')] only04=[$(comm -13 <(printf '%s\n' "$mods05") <(printf '%s\n' "$mods04") | tr '\n' ' ')]"
  run_cli_timeout 120 env rm "mh041-$suffix" --json >/dev/null 2>&1 || true
  mh_done "R451 no display: ready ${ready}s vs 0.4.1 ${ready04}s; service inactive/condition no, no X/modules/dri/fb, tty1 getty; module lists equal"
}

# R452/R453 are in the M3 segment (r225/r226); no duplicate here.

mh_check() {
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP))
  check "$@"
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

mh_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,MH,*|*,R4[0-9][0-9],*|*,R44x,*) return 0 ;;
  esac
  return 1
}

mh_segment_run() {
  mh_wanted || return 0
  printf '\n--- MH segment (H1 handover 0021, H2a/H2b target views, H3a workspace display 0024) ---\n'
  local started; started=$(now_ms)
  ID=R400
  if ! mh_begin; then
    fail "MH setup: a workspace did not start: $(mh_show "$HOST_LOG" 300)"
    mh_end
    return 0
  fi
  mh_check R400 "takeover during a running command" r400
  mh_check R401 "agent refused, user can enter" r401
  mh_check R402 "handback keeps the user's changes" r402
  mh_check R403 "diff shows only the user's changes" r403
  mh_check R404 "discard handback" r404
  mh_check R405 "handback checkpoint can start a workspace" r405
  mh_check R406 "handback outside control and repeated takeover" r406
  mh_check R410 "target frame changes" r410
  mh_check R411 "control of target input" r411
  mh_check R412 "target without a pointer" r412
  mh_check R413 "target with a pointer" r413
  mh_check R414 "pointer coordinates and buttons" r414
  mh_check R415 "out-of-range pointer is all-or-nothing" r415
  mh_check R420 "display socket on the target" r420
  mh_check R421 "who may open target.display" r421
  mh_check R422 "no token" r422
  mh_check R423 "wrong token" r423
  mh_check R424 "token expiry" r424
  mh_check R425 "text fast path" r425
  mh_check R426 "changing graphic fast path" r426
  mh_check R427 "handback closes the fast path" r427
  mh_check R428 "token leaves no trace" r428
  mh_check R429 "workspace stop closes the fast path" r429
  mh_check R430 "deep home uses the short display socket" r430
  mh_check R440 "workspace display comes up" r440
  mh_check R441 "workspace frame is an image" r441
  mh_check R442 "workspace frame follows console output" r442
  mh_check R443 "workspace frame region and scale" r443
  mh_check R444 "workspace frame follows control" r444
  mh_check R445 "display stops, is kept and can be turned off" r445
  mh_check R446 "workspace without a display is unchanged" r446
  mh_check R447 "no desktop image is refused without the switch" r447
  mh_check R448 "display sizes" r448
  mh_check R449 "desktop comes up" r449
  mh_check R450 "desktop survives a workspace restart" r450
  mh_check R451 "no-display workspace has no desktop" r451
  # R452/R453 (sealed verifier has no display; cross-image verdict inputs)
  # live in the M3 segment, where the check definitions and fixtures are.
  mh_end
  MH_SECONDS=$(( ($(now_ms) - started) / 1000 ))
  printf 'MH segment took %s s\n' "$MH_SECONDS"
}
