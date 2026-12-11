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
  return 0
}

mh_end() {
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
  mh_end
  MH_SECONDS=$(( ($(now_ms) - started) / 1000 ))
  printf 'MH segment took %s s\n' "$MH_SECONDS"
}
