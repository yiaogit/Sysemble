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
MH_TARGETS_READY=0
MH_TARGETS_WHY=""
MH_TAG=""
MH_INPUT_TAG=""
MH_EVENT_DEV=""
MH_TARGET_TEXT=t
MH_TARGET_POINTER=tp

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
  ssh -i "$key" -p "${port:-22}" -o StrictHostKeyChecking=no \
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
  local cloud="$ROOT/../.tools/e2e-cache/m2/7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008"
  local fixtures="$ROOT/tools/e2e/fixtures/m2"
  local tool="$ROOT/tools/e2e/lib/m2_tool.py"
  MH_TARGETS_WHY=""
  if [ ! -f "$cloud" ]; then MH_TARGETS_WHY="the M2 cloud image is not in the local cache"; return 1; fi
  mkdir -p "$MH_REPO/m2" || return 1
  cp -c "$cloud" "$MH_REPO/m2/cloud.qcow2" 2>/dev/null || cp "$cloud" "$MH_REPO/m2/cloud.qcow2" || { MH_TARGETS_WHY="could not copy the M2 cloud"; return 1; }
  printf 'h2a issue %s\n' "$suffix" >"$MH_REPO/m2/issue"
  python3 -c 'import secrets; print(secrets.token_hex(8))' >"$MH_DIR/password" || return 1
  python3 "$tool" fill "$fixtures/seed/user-data.in" "$MH_REPO/m2/user-data" PASSWORD="$MH_DIR/password" ISSUE="$MH_REPO/m2/issue" || { MH_TARGETS_WHY="could not fill user-data"; return 1; }
  cp "$fixtures/seed/meta-data" "$MH_REPO/m2/meta-data" || return 1
  python3 "$tool" fill "$fixtures/targets/text.yaml.in" "$MH_REPO/m2/t-text.yaml" PASSWORD="$MH_DIR/password" || { MH_TARGETS_WHY="could not fill the text target"; return 1; }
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
    *,MH,*|*,R4[0-9][0-9],*) return 0 ;;
  esac
  return 1
}

mh_segment_run() {
  mh_wanted || return 0
  printf '\n--- MH segment (H1 handover, design 0021) ---\n'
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
  mh_end
  MH_SECONDS=$(( ($(now_ms) - started) / 1000 ))
  printf 'MH segment took %s s\n' "$MH_SECONDS"
}
