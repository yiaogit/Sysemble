# The NW segment of runtime_real.sh: port forwards, a peer target that
# reaches out, and sound (docs/design/0029-network-and-devices.md, section 9:
# S41 a to i), checks R850-R859. Sourced after the PRB segment; it uses the MP
# segment's image and helpers.
#
# Requests that need the user are sent as an agent's, wait, and are approved
# through the test host's door for the user, as the M4 segment does. The host
# itself listens on nothing here but what the runtime opens and, for one
# check, a listener on 127.0.0.1.

NW_ENV=""
NW_DIR=""
NW_REPO=""
NW_READY=0
NW_SSH_READY=0
NW_PROBLEMS=""
NW_SESSION=nw
NW_SHA=""
NW_PORT=""
NW_TARGET_PORT=""

nw_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
nw_add() { NW_PROBLEMS="$NW_PROBLEMS $*;"; }
nw_value() { jqr "$1" "$OUT" 2>/dev/null; }
nw_code() { jqr '.error.code // empty' "$OUT"; }
nw_done() {
  if [ -z "$NW_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    fail "$NW_PROBLEMS"
  fi
}
nw_need() {
  NW_PROBLEMS=""
  [ "$NW_READY" -eq 1 ] && return 0
  skip "the NW setup (R850) did not go through"
  return 1
}
nw_user() { # method params
  socket_call "$1" "$2" "$NW_SESSION" user
}

# The digest of what a port of 127.0.0.1 serves; empty when it serves nothing.
nw_fetch() { # port
  local file="$NW_DIR/out/fetched"
  rm -f "$file"
  curl -fsS --noproxy '*' --max-time 30 -o "$file" "http://127.0.0.1:$1/" 2>"$NW_DIR/out/curl.err" || return 1
  $SHA256 "$file" | awk '{print $1}'
}

# Whether nothing takes a connection there.
nw_refused() { # address port
  python3 - "$1" "$2" <<'PY'
import socket, sys
try:
    socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=3).close()
except OSError:
    sys.exit(0)
sys.exit(1)
PY
}

nw_free_port() {
  python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

# An agent's request that has to wait (its answer is in $OUT), then the
# user's yes, then the job's end. Says what went wrong, or nothing; so it is
# called in $(...), which keeps its $OUT to itself: what the job said is in
# out/approved.json.
nw_approve() { # gate
  local job got
  [ "$(nw_code)" = SYSEMBLE_APPROVAL_REQUIRED ] || { printf 'not held: rc=%s %s' "$RC" "$(nw_show "$OUT")"; return 1; }
  got=$(nw_value '.error.details.gate // empty')
  [ "$got" = "$1" ] || printf 'gate %s, expected %s; ' "$got" "$1"
  job=$(nw_value '.error.details.job // empty')
  [ -n "$job" ] || { printf 'no job in the answer'; return 1; }
  nw_user approval.decide "{\"job\":\"$job\",\"decision\":\"approve\"}" >"$NW_DIR/out/decided"
  run_cli_timeout 240 job wait --timeout 200 "$job" --json
  cp "$OUT" "$NW_DIR/out/approved.json"
  [ "$RC" -eq 0 ] || { printf 'the approved job: rc=%s %s' "$RC" "$(nw_show "$OUT" 400)"; return 1; }
}

# The command line of the helper that runs a target or the workspace.
nw_helper() { # word that must be on it
  ps -axww -o args= | grep '[s]ysemble-vm serve' | grep -F -- "$1" | head -n 1
}

# What is in the guest: network cards by address, and whether a virtio sound
# device (type 25) is on the bus. The bus is asked, not the driver.
NW_LOOK='for card in /sys/class/net/*; do [ -e "$card/device" ] && echo "card $(cat "$card/address")"; done; for d in /sys/bus/virtio/devices/*/device; do [ "$(cat "$d")" = 0x0019 ] && echo sound; done; ip -4 route show default 2>/dev/null | sed "s/^/route /"; true'

nw_begin() {
  host_stop
  NW_ENV="nw-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  NW_DIR="$TMP/nw"
  NW_REPO="$NW_DIR/repo"
  mkdir -p "$NW_DIR/home/images" "$NW_REPO/mp" "$NW_REPO/nw" "$NW_DIR/out" || return 1
  # The MP segment is over; its helpers now work on this workspace.
  MP_ENV=$NW_ENV
  MP_DIR=$NW_DIR
  MP_REPO=$NW_REPO
  MP_SESSION=$NW_SESSION
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  export SYSEMBLE_HOME="$NW_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$NW_ENV" --repo "$NW_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(nw_value '.data.result.state')" = ready ]
}

nw_end() {
  if [ -n "$NW_ENV" ] && [ -n "$HOST_PID" ]; then
    mp_clear_targets
    run_cli_timeout 120 env rm "$NW_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$NW_DIR" ] && chmod -R u+w "$NW_DIR/home/evidence" "$NW_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

# The page servers in the workspace: on every address, on 127.0.0.1 alone and
# on ::1 alone. They end with the workspace.
nw_serve_workspace() {
  local where
  for where in "8000" "8001 127.0.0.1" "8002 ::1"; do
    run_cli_timeout 60 env exec "$NW_ENV" --detach --json -- \
      sh -c "exec perl /work/nw/serve.pl ${where%% *} /work/nw/page.bin $(printf '%s' "${where#"${where%% *}"}")"
    [ "$RC" -eq 0 ] || return 1
  done
  run_cli_timeout 60 env exec "$NW_ENV" --json -- sh -c \
    'for u in 127.0.0.1:8000 127.0.0.1:8001 "[::1]:8002"; do n=0; until curl -gfsS -o /dev/null "http://$u/"; do n=$((n + 1)); [ "$n" -lt 50 ] || exit 1; sleep 0.2; done; done'
  [ "$RC" -eq 0 ] && [ "$(nw_value '.data.exit_code')" = 0 ]
}

# A copy of the SSH image in which every card asks for an address and the
# page is served from the start.
nw_prepare_target() {
  cat >"$NW_REPO/nw/inject.sh" <<'INJECT'
#!/bin/sh
# Inside the workspace, as root.
set -eu
dev=$(losetup -fP --show /work/mp/debian-ssh.raw)
trap 'umount /mnt/nw 2>/dev/null || true; losetup -d "$dev" 2>/dev/null || true' EXIT
udevadm settle 2>/dev/null || sleep 1
root=""
for part in "$dev"p*; do
  if [ "$(blkid -o value -s TYPE "$part" 2>/dev/null)" = ext4 ]; then root=$part; break; fi
done
[ -n "$root" ] || { echo "no ext4 partition"; exit 4; }
mkdir -p /mnt/nw
mount "$root" /mnt/nw
r=/mnt/nw
install -D -m 0755 /work/nw/serve.pl "$r/usr/local/lib/nw/serve.pl"
install -m 0644 /work/nw/page.bin "$r/usr/local/lib/nw/page.bin"
printf '[Match]\nType=ether\n\n[Network]\nDHCP=ipv4\n' >"$r/etc/systemd/network/06-nw.network"
cat >"$r/etc/systemd/system/nw-page.service" <<'UNIT'
[Unit]
After=network.target
[Service]
ExecStart=/usr/bin/perl /usr/local/lib/nw/serve.pl 8000 /usr/local/lib/nw/page.bin
Restart=on-failure
UNIT
ln -sf /etc/systemd/system/nw-page.service "$r/etc/systemd/system/multi-user.target.wants/nw-page.service"
sync
echo injected
INJECT
  run_cli_timeout 180 env exec "$NW_ENV" --json -- sudo -n sh /work/nw/inject.sh
  [ "$RC" -eq 0 ] && nw_value '.data.stdout' | grep -q injected
}

r850() {
  ID=R850
  if ! nw_begin; then fail "a workspace for the NW segment did not start: $(nw_show "$OUT") $(nw_show "$HOST_LOG")"; return 0; fi
  cp "$ROOT/tools/e2e/fixtures/nw/serve.pl" "$NW_REPO/nw/serve.pl" || { fail "no serve.pl fixture"; return 0; }
  head -c 8388608 /dev/urandom >"$NW_REPO/nw/page.bin"
  NW_SHA=$($SHA256 "$NW_REPO/nw/page.bin" | awk '{print $1}')
  if ! nw_serve_workspace; then fail "the page server in the workspace: rc=$RC $(nw_show "$OUT" 400)"; return 0; fi
  NW_READY=1
  local peer="the peer target's image is ready"
  if ! mp_material; then peer="no peer target: ${MP_WHY:-unknown}"
  elif ! mp_prepare_ssh; then peer="no peer target: $MP_SSH_WHY"
  elif ! nw_prepare_target; then peer="no peer target: rc=$RC $(nw_show "$OUT" 300)"
  else
    NW_SSH_READY=1
    cat >"$NW_REPO/nw/plain.yaml" <<YAML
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
    { cat "$NW_REPO/nw/plain.yaml"; printf 'outbound: true\n'; } >"$NW_REPO/nw/out.yaml"
    { cat "$NW_REPO/nw/plain.yaml"; printf 'sound: true\n'; } >"$NW_REPO/nw/sound.yaml"
    { cat "$NW_REPO/nw/out.yaml"; printf 'sound: true\n'; } >"$NW_REPO/nw/both.yaml"
    printf 'apiVersion: sysemble.dev/check/v1\ntarget: nw/both.yaml\nsteps:\n  - boot: {}\n  - wait: {serial: "login:", timeout: 180}\n  - assert: {serial: "login:"}\n' >"$NW_REPO/nw/check.yaml"
  fi
  if [ "$NW_SSH_READY" -eq 1 ]; then pass "$NW_ENV serves a page of 8 MiB; $peer"; else fail "$peer"; fi
}

nw_need_target() {
  nw_need || return 1
  [ "$NW_SSH_READY" -eq 1 ] && return 0
  skip "the peer target's image of R850 is not ready"
  return 1
}

# Until the target answers over SSH.
nw_wait_target() { # name
  mp_wait_address "$1" 120 || return 1
  local deadline=$(( $(date +%s) + 90 ))
  while :; do
    run_cli_timeout 90 target exec "$NW_ENV" --name "$1" --json -- true
    [ "$RC" -eq 0 ] && return 0
    [ "$(date +%s)" -ge "$deadline" ] && return 1
    sleep 3
  done
}

# S41 a: an agent's forward into the workspace waits, opens once approved,
# serves the page on 127.0.0.1 and is not to be reached from anywhere else.
r851() {
  nw_need || return 0
  local port why got
  port=$(nw_free_port)
  run_cli_timeout 60 env forward "$NW_ENV" --action add --guest-port 8000 --host-port "$port" --json
  nw_refused 127.0.0.1 "$port" || nw_add "something listens on $port before the user said yes"
  why=$(nw_approve forward) || { fail "forward: $why"; return 0; }
  [ -z "$why" ] || nw_add "$why"
  got=$(nw_fetch "$port") || nw_add "curl: $(nw_show "$NW_DIR/out/curl.err")"
  [ "$got" = "$NW_SHA" ] || nw_add "the page through the forward has sha256 $got, expected $NW_SHA"
  # The host's address on the network of the machines, seen from one.
  run_cli_timeout 60 env exec "$NW_ENV" --json -- bash -c \
    "gw=\$(ip -4 route show default | awk '{print \$3; exit}'); timeout 5 bash -c \"exec 3<>/dev/tcp/\$gw/$port\" 2>/dev/null && echo OPEN || echo closed \$gw"
  got=$(nw_value '.data.stdout' | tr -d '\n')
  case "$got" in "closed "[0-9]*) ;; *) nw_add "from the workspace to the host's address: [$got]" ;; esac
  # And the host's own address on its network, when it has one.
  local lan said="no other network on this host"
  lan=$(host_lan_address)
  if [ -n "$lan" ]; then
    said="the host's address on its network refused"
    nw_refused "$lan" "$port" || nw_add "the forward answers on the host's own network"
  fi
  # What listens on the workspace's loopback alone is reached over SSH.
  local inner back
  for inner in 8001 8002; do
    back=$(nw_user env.forward "{\"env\":\"$NW_ENV\",\"action\":\"add\",\"guest_port\":$inner}")
    lan=$(printf '%s' "$back" | jq -r '.result.forward.host_port // empty' 2>/dev/null)
    [ -n "$lan" ] && [ "$(nw_fetch "$lan")" = "$NW_SHA" ] || nw_add "the server on the loopback alone, port $inner: $(printf '%s' "$back" | head -c 200) $(nw_show "$NW_DIR/out/curl.err")"
    nw_user env.forward "{\"env\":\"$NW_ENV\",\"action\":\"remove\",\"host_port\":${lan:-0}}" >/dev/null
  done
  # The same one again needs no yes and changes nothing.
  run_cli_timeout 60 env forward "$NW_ENV" --action add --guest-port 8000 --host-port "$port" --json
  [ "$RC" -eq 0 ] && [ "$(nw_value '.data.changed')" = false ] || nw_add "asked again: rc=$RC $(nw_show "$OUT")"
  run_cli_timeout 60 env status "$NW_ENV" --json
  [ "$(jq -c '[.data.forwards[] | [.host, .host_port, .guest_port, .by]]' "$OUT" 2>/dev/null)" = "[[\"127.0.0.1\",$port,8000,\"agent\"]]" ] \
    || nw_add "status: $(jq -c '.data.forwards' "$OUT" 2>/dev/null)"
  NW_PORT=$port
  nw_done "waited for the user, then 8 MiB the same on 127.0.0.1:$port; closed from the workspace ($got), $said; servers on 127.0.0.1 and ::1 alone reached too; asked again: unchanged"
}

# S41 b: the same into a peer target, commands over SSH going on meanwhile.
r852() {
  nw_need_target || return 0
  run_cli_timeout 150 target up "$NW_ENV" --name nt --file nw/plain.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up rc=$RC $(nw_show "$OUT" 400)"; return 0; }
  nw_wait_target nt || { fail "the target does not answer: $(nw_show "$OUT") $(mp_serial_tail nt)"; return 0; }
  local why got port done_n=0 i
  run_cli_timeout 60 target forward "$NW_ENV" --name nt --action add --guest-port 8000 --json
  why=$(nw_approve forward) || { fail "forward: $why"; return 0; }
  [ -z "$why" ] || nw_add "$why"
  port=$(jqr '.data.result.forward.host_port // empty' "$NW_DIR/out/approved.json")
  [ -n "$port" ] || { fail "no port in the approved job: $(nw_show "$NW_DIR/out/approved.json" 400)"; return 0; }
  got=$(nw_fetch "$port") || nw_add "curl: $(nw_show "$NW_DIR/out/curl.err")"
  [ "$got" = "$NW_SHA" ] || nw_add "the page has sha256 $got, expected $NW_SHA"
  # Eight at a time, over and over, while commands run in the target.
  ( cd "$NW_DIR/out" && for i in 1 2 3 4 5 6 7 8; do
      ( for _ in 1 2 3 4; do curl -fsS --noproxy '*' --max-time 60 "http://127.0.0.1:$port/" | $SHA256 | awk '{print $1}'; done >"busy-$i" 2>"busy-$i.err" ) &
    done; wait ) &
  local busy=$! started; started=$(now_ms)
  for i in 1 2 3 4 5; do
    run_cli_timeout 60 target exec "$NW_ENV" --name nt --json -- true
    [ "$RC" -eq 0 ] && [ "$(nw_value '.data.exit_code')" = 0 ] && done_n=$((done_n + 1))
  done
  local took=$(( $(now_ms) - started ))
  wait "$busy" 2>/dev/null
  got=$(cat "$NW_DIR"/out/busy-[1-8] 2>/dev/null | grep -c "^$NW_SHA\$")
  [ "$done_n" = 5 ] || nw_add "$done_n of 5 commands went through beside the forward: $(nw_show "$OUT")"
  [ "$got" = 32 ] || nw_add "$got of 32 pages came whole: $(cat "$NW_DIR"/out/busy-*.err 2>/dev/null | sort | uniq -c | head -c 300 | tr '\n' ' ')"
  NW_TARGET_PORT=$port
  nw_done "8 MiB the same on 127.0.0.1:$port; 32 more, eight at once, with 5 commands over SSH beside them in $took ms"
}

# S41 c: whatever ends the machine's start or the user's control closes the
# forward, and nothing opens it again.
r853() {
  nw_need || return 0
  local port=$NW_PORT said="" back
  if [ -n "$NW_TARGET_PORT" ]; then
    mp_drop nt
    nw_refused 127.0.0.1 "$NW_TARGET_PORT" || nw_add "after target down $NW_TARGET_PORT still answers"
    said="target down, "
  fi
  # The user takes over and hands back.
  if [ -n "$port" ]; then
    nw_user env.takeover "{\"env\":\"$NW_ENV\"}" >"$NW_DIR/out/take"
    nw_fetch "$port" >/dev/null || nw_add "under the user's control the forward is gone already"
    nw_user env.handback "{\"env\":\"$NW_ENV\"}" >"$NW_DIR/out/hand"
    nw_refused 127.0.0.1 "$port" || nw_add "after the handback $port still answers"
    said="${said}handback, "
  fi
  # Stop and start.
  back=$(nw_user env.forward "{\"env\":\"$NW_ENV\",\"action\":\"add\",\"guest_port\":8000}")
  port=$(printf '%s' "$back" | jq -r '.result.forward.host_port // empty' 2>/dev/null)
  [ -n "$port" ] || { fail "the user's own forward: $(printf '%s' "$back" | head -c 300)"; return 0; }
  nw_fetch "$port" >/dev/null || nw_add "the user's own forward serves nothing"
  run_cli_timeout 120 env down "$NW_ENV" --json
  nw_refused 127.0.0.1 "$port" || nw_add "after env down $port still answers"
  run_cli_timeout 400 env up --name "$NW_ENV" --repo "$NW_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "the workspace did not start again: $(nw_show "$OUT")"; NW_READY=0; return 0; }
  nw_refused 127.0.0.1 "$port" || nw_add "after the next start $port answers again"
  run_cli_timeout 30 forward list --json
  [ "$(nw_value '.data.forwards | length')" = 0 ] || nw_add "still listed: $(nw_show "$OUT")"
  nw_serve_workspace || nw_add "the page server does not start again"
  # The runtime goes.
  back=$(nw_user env.forward "{\"env\":\"$NW_ENV\",\"action\":\"add\",\"guest_port\":8000}")
  port=$(printf '%s' "$back" | jq -r '.result.forward.host_port // empty' 2>/dev/null)
  nw_fetch "$port" >/dev/null || nw_add "no page before the runtime goes"
  kill -KILL "$HOST_PID" 2>/dev/null; wait "$HOST_PID" 2>/dev/null; HOST_PID=""
  nw_refused 127.0.0.1 "$port" || nw_add "after the runtime was killed $port still answers"
  wait_no_vm || true
  host_start 1 || { fail "the runtime did not start again"; NW_READY=0; return 0; }
  run_cli_timeout 400 env up --name "$NW_ENV" --repo "$NW_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "the workspace did not start after the kill: $(nw_show "$OUT")"; NW_READY=0; return 0; }
  run_cli_timeout 30 forward list --json
  [ "$(nw_value '.data.forwards | length')" = 0 ] || nw_add "after the kill still listed: $(nw_show "$OUT")"
  nw_refused 127.0.0.1 "$port" || nw_add "after the kill and the next start $port answers"
  nw_done "closed by ${said}env down and kill -9 of the runtime; none came back with the next start"
}

# A port somebody has on 127.0.0.1 is refused, not replaced.
r854() {
  nw_need || return 0
  local port back
  python3 -c 'import socket, sys, time
s = socket.socket(); s.bind(("127.0.0.1", 0)); s.listen(4); print(s.getsockname()[1], flush=True); time.sleep(120)' >"$NW_DIR/out/taken" &
  local holder=$!
  for _ in 1 2 3 4 5 6 7 8 9 10; do [ -s "$NW_DIR/out/taken" ] && break; sleep 0.2; done
  port=$(cat "$NW_DIR/out/taken")
  back=$(nw_user env.forward "{\"env\":\"$NW_ENV\",\"action\":\"add\",\"guest_port\":8000,\"host_port\":$port}")
  [ "$(printf '%s' "$back" | jq -r '.error.code // empty')" = SYSEMBLE_BUSY ] || nw_add "a taken port: $(printf '%s' "$back" | head -c 300)"
  kill "$holder" 2>/dev/null; wait "$holder" 2>/dev/null
  back=$(nw_user env.forward "{\"env\":\"$NW_ENV\",\"action\":\"add\",\"guest_port\":8000,\"host_port\":80}")
  [ "$(printf '%s' "$back" | jq -r '.error.code // empty')" = SYSEMBLE_INVALID_ARGUMENT ] || nw_add "port 80: $(printf '%s' "$back" | head -c 300)"
  nw_done "127.0.0.1:$port taken: SYSEMBLE_BUSY; port 80: SYSEMBLE_INVALID_ARGUMENT"
}

# What the look into a guest says that it should not, or nothing.
nw_judge_out() { # look
  local first=0 second="" routes card
  card=$(printf '%s\n' "$1" | sed -n 's/^card //p')
  printf '%s\n' "$card" | grep -qx '02:33:00:00:00:02' && first=1
  second=$(printf '%s\n' "$card" | grep '^02:34:' | head -n 1)
  routes=$(printf '%s\n' "$1" | grep '^route ')
  [ "$first" = 1 ] || printf 'no card of the runtime; '
  [ -n "$second" ] || printf 'no card that reaches out; '
  [ "$(printf '%s\n' "$card" | grep -c .)" = 2 ] || printf 'cards: %s; ' "$(printf '%s' "$card" | tr '\n' ' ')"
  [ "$(printf '%s\n' "$routes" | grep -c .)" = 1 ] || printf 'default routes: %s; ' "$(printf '%s' "$routes" | tr '\n' '|')"
  case "$routes" in *"via 192.168.127."*) printf 'the way out is the runtime'"'"'s card; ' ;; esac
}

# S41 d and f: a target that reaches out waits for a yes at every start, is
# then on two cards, its way out the second; the same address every time.
r855() {
  nw_need_target || return 0
  local why look macs="" mac n port got
  for n in 1 2 3; do
    if [ "$n" = 1 ]; then
      run_cli_timeout 150 target up "$NW_ENV" --name no --file nw/out.yaml --json
    else
      run_cli_timeout 90 target down "$NW_ENV" --name no --keep --json
      run_cli_timeout 150 target up "$NW_ENV" --name no --json
    fi
    [ -z "$(nw_helper --outbound-mac)" ] || nw_add "start $n: a helper with the card runs before the yes"
    why=$(nw_approve network) || { fail "start $n: $why"; mp_drop no; return 0; }
    [ -z "$why" ] || nw_add "start $n: $why"
    nw_wait_target no || { fail "start $n: the target does not answer: $(nw_show "$OUT") $(mp_serial_tail no)"; mp_drop no; return 0; }
    run_cli_timeout 60 target exec "$NW_ENV" --name no --json -- sh -c "sleep 5; $NW_LOOK"
    look=$(nw_value '.data.stdout')
    why=$(nw_judge_out "$look")
    [ -z "$why" ] || nw_add "start $n: $why"
    mac=$(printf '%s\n' "$look" | sed -n 's/^card \(02:34:.*\)/\1/p' | head -n 1)
    macs="$macs$mac
"
  done
  [ "$(printf '%s' "$macs" | sort -u | grep -c .)" = 1 ] || nw_add "addresses: $(printf '%s' "$macs" | tr '\n' ' ')"
  run_cli_timeout 60 target status "$NW_ENV" --name no --json
  [ "$(nw_value '.data.peer.outbound')" = true ] || nw_add "status: outbound=$(nw_value '.data.peer.outbound')"
  # Out to the world: by address, and by name.
  run_cli_timeout 90 target exec "$NW_ENV" --name no --timeout 60 --json -- bash -c \
    'for t in 1.1.1.1/443 deb.debian.org/80; do timeout 10 bash -c "exec 3<>/dev/tcp/$t" 2>/dev/null && echo "open $t" || echo "closed $t"; done'
  got=$(nw_value '.data.stdout' | tr '\n' ' ')
  case "$got" in *"open "*) ;; *) nw_add "nothing outside answers: $got" ;; esac
  # A forward goes on working beside it.
  local back; back=$(nw_user target.forward "{\"env\":\"$NW_ENV\",\"name\":\"no\",\"action\":\"add\",\"guest_port\":8000}")
  port=$(printf '%s' "$back" | jq -r '.result.forward.host_port // empty' 2>/dev/null)
  [ -n "$port" ] && [ "$(nw_fetch "$port")" = "$NW_SHA" ] || nw_add "the forward beside it: $(printf '%s' "$back" | head -c 200)"
  mp_drop no
  nw_done "three starts, three times asked; two cards, the way out by $mac each time; $got; SSH and a forward beside it"
}

# S41 e: without `outbound` the same machine has one card and gets nowhere.
# And a request that is denied starts nothing.
r856() {
  nw_need_target || return 0
  local job look
  run_cli_timeout 150 target up "$NW_ENV" --name nd --file nw/out.yaml --json
  job=$(nw_value '.error.details.job // empty')
  [ -n "$job" ] || nw_add "not held: $(nw_show "$OUT")"
  nw_user approval.decide "{\"job\":\"$job\",\"decision\":\"deny\"}" >/dev/null
  sleep 2
  [ -z "$(nw_helper '--mode target')" ] || nw_add "a target's helper runs after the no"
  run_cli_timeout 150 target up "$NW_ENV" --name nt --file nw/plain.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up rc=$RC $(nw_show "$OUT" 400)"; return 0; }
  nw_wait_target nt || { fail "the target does not answer: $(nw_show "$OUT") $(mp_serial_tail nt)"; mp_drop nt; return 0; }
  run_cli_timeout 60 target exec "$NW_ENV" --name nt --timeout 40 --json -- bash -c \
    "$NW_LOOK; timeout 5 bash -c 'exec 3<>/dev/tcp/1.1.1.1/443' 2>/dev/null && echo OPEN || echo closed"
  look=$(nw_value '.data.stdout')
  [ "$(printf '%s\n' "$look" | grep '^card ')" = "card 02:33:00:00:00:02" ] || nw_add "cards: $(printf '%s' "$look" | tr '\n' '|')"
  printf '%s\n' "$look" | grep -qx closed || nw_add "it got out: $(printf '%s' "$look" | tr '\n' '|')"
  printf '%s\n' "$look" | grep -qx sound && nw_add "it has a sound device"
  mp_drop nt
  nw_done "denied: nothing started; without outbound one card, nothing outside answers, no sound device"
}

# Where a machine cannot have sound: said before anything starts, and nobody is
# asked about the card that the same definition wants.
nw_no_sound() {
  nw_need_target || return 0
  local file said
  for file in sound both; do
    run_cli_timeout 60 target up "$NW_ENV" --name ns --file "nw/$file.yaml" --json
    said="$(nw_code) $(jqr '.error.message // empty' "$OUT" | cut -d: -f1)"
    [ "$said" = "SYSEMBLE_HOST_UNSUPPORTED sound" ] || nw_add "$file.yaml: rc=$RC $(nw_show "$OUT")"
  done
  run_cli_timeout 60 env up --name nw-sound --repo "$NW_REPO" --sound --wait=300 --json
  [ "$(nw_code)" = SYSEMBLE_INVALID_ARGUMENT ] || nw_add "a workspace with sound and no display: rc=$RC $(nw_show "$OUT")"
  [ -z "$(nw_helper '--mode target')" ] || nw_add "a target's helper runs"
  nw_done "no sound on this host: a target that asks for it is refused by name, before anybody is asked and before anything starts"
}

# S41 g and h: sound is there when asked for, in a workspace and in a peer
# target, and a checkpoint of a workspace with sound goes as without. Whether
# the host is heard is for a person to say.
r857() {
  nw_need || return 0
  if [ "$HOST_SOUND" -eq 0 ]; then nw_no_sound; return 0; fi
  local look point said=""
  run_cli_timeout 120 env down "$NW_ENV" --json
  run_cli_timeout 60 env up --name "$NW_ENV" --repo "$NW_REPO" --sound --wait=300 --json
  [ "$(nw_code)" = SYSEMBLE_INVALID_ARGUMENT ] || nw_add "sound without a display: rc=$RC $(nw_show "$OUT")"
  run_cli_timeout 400 env up --name "$NW_ENV" --repo "$NW_REPO" --display --sound --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "a workspace with sound does not start: rc=$RC $(nw_show "$OUT" 400)"; NW_READY=0; return 0; }
  run_cli_timeout 60 env exec "$NW_ENV" --json -- sh -c "$NW_LOOK; cat /proc/asound/cards 2>/dev/null"
  look=$(nw_value '.data.stdout')
  printf '%s\n' "$look" | grep -qx sound || nw_add "no sound device in the workspace: $(printf '%s' "$look" | tr '\n' '|')"
  said=$(printf '%s\n' "$look" | sed -n 's/^ *[0-9] \[.*\]: *//p' | head -n 1)
  run_cli_timeout 30 env status "$NW_ENV" --json
  [ "$(nw_value '.data.sound')" = true ] || nw_add "status: sound=$(nw_value '.data.sound')"
  run_cli_timeout 200 env checkpoint "$NW_ENV" --label sound --json
  point=$(nw_value '.data.checkpoint')
  [ "$RC" -eq 0 ] && [ -n "$point" ] || nw_add "a checkpoint with a sound device: rc=$RC $(nw_show "$OUT")"
  if [ "$NW_SSH_READY" -eq 1 ]; then
    run_cli_timeout 150 target up "$NW_ENV" --name ns --file nw/sound.yaml --json
    [ "$RC" -eq 0 ] || nw_add "a target with sound: rc=$RC $(nw_show "$OUT" 400)"
    if nw_wait_target ns; then
      run_cli_timeout 60 target exec "$NW_ENV" --name ns --json -- sh -c "$NW_LOOK"
      look=$(nw_value '.data.stdout')
      printf '%s\n' "$look" | grep -qx sound || nw_add "no sound device in the target: $(printf '%s' "$look" | tr '\n' '|')"
      [ "$(printf '%s\n' "$look" | grep -c '^card ')" = 1 ] || nw_add "the target's cards: $(printf '%s' "$look" | tr '\n' '|')"
    else
      nw_add "the target with sound does not answer: $(mp_serial_tail ns)"
    fi
    mp_drop ns
  fi
  nw_done "a sound device in the workspace (driver: ${said:-none loaded}) and in the target; checkpoint $point taken; refused without a display"
}

# S41 i: the same definition with everything in it gives a verdict's machine
# and a self-test's none of it, and nobody is asked.
r858() {
  nw_need_target || return 0
  local method seen file pid got
  for method in check verify; do
    file="$NW_DIR/out/$method-helpers"
    : >"$file"
    ( while :; do ps -axww -o args= | grep '[s]ysemble-vm serve' >>"$file"; sleep 0.3; done ) &
    pid=$!
    if [ "$method" = check ]; then
      run_cli_timeout 400 check run "$NW_ENV" --file nw/check.yaml --wait=360 --json
    else
      run_cli_timeout 400 verify "$NW_ENV" --file nw/check.yaml --wait=360 --json
    fi
    kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
    got=$(nw_value '.data.result.verdict // .error.code // empty')
    [ "$got" = pass ] || nw_add "$method: $got $(nw_show "$OUT" 300)"
    # The workspace of R857 has sound; its own helper does not count.
    seen=$(sort -u "$file" | grep -vF -- "--name $NW_ENV " | grep -E -- '--outbound-mac|--sound')
    [ -z "$seen" ] || nw_add "$method: $(printf '%s' "$seen" | head -c 300)"
    [ "$(sort -u "$file" | grep -vcF -- "--name $NW_ENV ")" -ge 1 ] || nw_add "$method: its helper was not seen"
  done
  nw_done "self-test and verdict of a definition with outbound and sound: pass, neither on any helper's command line"
}

# What was opened and why it was closed is in the history, and nothing of
# what was carried.
r859() {
  nw_need || return 0
  run_cli_timeout 60 history --limit 500 --json
  local said; said=$(jq -r '.data.records[]? | select(.method == "env.forward" or .method == "target.forward") | .summary' "$OUT" 2>/dev/null)
  local want
  for want in 'forward: add 127.0.0.1:' '(approved)' 'the machine is stopped' 'the workspace is handed back'; do
    printf '%s\n' "$said" | grep -qF -- "$want" || nw_add "the history does not say [$want]"
  done
  printf '%s\n' "$said" | grep -qi 'GET /\|HTTP/' && nw_add "the history has what was carried"
  run_cli_timeout 60 history verify --json
  [ "$(nw_value '.data.ok')" = true ] || nw_add "history verify: $(nw_show "$OUT")"
  nw_done "$(printf '%s\n' "$said" | grep -c .) rows of forwards, with who closed them; the chain holds"
}

nw_check() {
  local started before
  started=$(now_ms)
  before=$((PASS + FAIL + SKIP))
  if [ "$ONLY_SET" -eq 1 ] && [[ ",$ONLY," == *",NW,"* ]]; then
    ID=$1
    "$3"
  else
    check "$@"
  fi
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

nw_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,NW,*|*,R85[0-9],*) return 0 ;;
  esac
  return 1
}

nw_segment_run() {
  nw_wanted || return 0
  printf '\n--- NW segment (port forwards, a target that reaches out, sound 0029) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  local started; started=$(now_ms)
  r850
  printf '     %-4s took %s s\n' R850 "$(( ($(now_ms) - started) / 1000 ))"
  nw_check R851 "a forward into the workspace" r851
  nw_check R852 "a forward into a peer target" r852
  nw_check R853 "what closes a forward" r853
  nw_check R854 "a port that is taken" r854
  nw_check R855 "a target that reaches out" r855
  nw_check R856 "a target that does not" r856
  nw_check R857 "sound" r857
  nw_check R858 "a verdict's machine gets none of it" r858
  nw_check R859 "forwards in the history" r859
  nw_end
  printf 'NW segment took %s s\n' "$(( ($(now_ms) - started) / 1000 ))"
}
