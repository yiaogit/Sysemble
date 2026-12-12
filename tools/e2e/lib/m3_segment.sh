# The M3 segment of runtime_real.sh: checks R200-R224.
#
# Sourced by runtime_real.sh, after the M2 segment, and uses its helpers
# (check, pass, fail, skip, run_cli_timeout, jqr, host_start, host_stop,
# now_ms) and m2_tool. What each check stands for is the M3 contract,
# docs/plan/M3-contract.md N14: the numbered acceptance items ("item N"
# below) and the speed targets. The default set is items 1-8, 13, 15 and the
# fixed cost of a verdict with two targets; --long adds items 9-12 and 14.
#
# The segment runs in a data directory and a shared directory of its own,
# with a runtime started for it. One workspace, m3e2e, with the fixtures of
# tools/e2e/fixtures/m3 and the M2 cloud image; the bisection of item 11
# gets a workspace of its own on a repository made for it.
#
# Every check reports one line. A failing check names what it saw: nothing
# here is adjusted to what the runtime happens to do.

M3_ENV=m3e2e
# The previous image, a build product kept by hand for the checks that compare
# against it (R226, R451). Not in the repository; where it is missing those
# checks say so instead of failing.
: "${OLD_IMAGE_DIR:=${SYSEMBLE_E2E_OLD_IMAGE_DIR:-$ROOT/target/images/0.4.1}}"
M3_DIR=""          # $TMP/m3
M3_REPO=""         # the shared directory, /work in the workspace
M3_READY=0         # R200 went through
M3_CLOUD=""        # the cloud image on the host
M3_SECONDS=0
M3_FIX=tools/e2e/fixtures/m3
M3_SUBNET=10.80.0.0/24
M3_PROBE=10.80.0.253
M3_HOSTING=10.80.0.254
M3_SERVER=10.80.0.2
M3_CLIENT=10.80.0.3
M3_PEER=10.80.0.4
M3_MACS=52:54:00:80:00:02,52:54:00:80:00:03,52:54:00:80:00:04

m3_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
m3_code() { jqr '.error.code // empty' "$OUT"; }
m3_add() { M3_PROBLEMS="$M3_PROBLEMS $*;"; }
m3_done() { if [ -z "$M3_PROBLEMS" ]; then pass "$1"; else fail "$M3_PROBLEMS"; fi; }
m3_q() { jq -e "$@" "$OUT" >/dev/null 2>&1; }

m3_need() {
  [ "$M3_READY" -eq 1 ] && return 0
  skip "the M3 setup (R200) did not go through"
  return 1
}

m3_long() { # what
  [ "$LONG" -eq 1 ] && return 0
  skip "$1: only with --long"
  return 1
}

# A command in a target, as its login user. Leaves the exit code in M3_RC
# and standard output in M3_STDOUT; M3_RC is 255 when the call itself failed.
m3_in() { # target seconds script
  run_cli_timeout "$2" target exec "$M3_ENV" --name "$1" --json -- sh -c "$3"
  if [ "$RC" -eq 0 ] || [ -n "$(jqr '.data.exit_code // empty' "$OUT")" ]; then
    M3_RC=$(jqr '.data.exit_code // 255' "$OUT")
    M3_STDOUT=$(jqr '.data.stdout // empty' "$OUT")
  else
    M3_RC=255
    M3_STDOUT=""
  fi
}

m3_up() { # name file: up and at its login prompt
  run_cli_timeout 150 target up "$M3_ENV" --name "$1" ${2:+--file "$2"} --json
  if [ "$RC" -ne 0 ]; then M3_WHY="target up $1 rc=$RC $(m3_code): $(m3_show "$OUT")"; return 1; fi
  run_cli_timeout 330 target wait "$M3_ENV" --name "$1" --stage login --timeout 300 --json
  if [ "$RC" -ne 0 ]; then M3_WHY="$1: wait --stage login rc=$RC $(m3_code): $(m3_show "$OUT")"; return 1; fi
}

m3_down() { # name... (whatever is there; errors are not this check's business)
  local name
  for name in "$@"; do run_cli_timeout 90 target down "$M3_ENV" --name "$name" --json; done
}

# Everything targets and networks in the workspace, gone.
m3_clean() {
  run_cli_timeout 60 target list "$M3_ENV" --json
  local name
  for name in $(jqr '.data.targets[]?.name' "$OUT"); do m3_down "$name"; done
  run_cli_timeout 60 net list "$M3_ENV" --json
  for name in $(jqr '.data.networks[]?.net' "$OUT"); do run_cli_timeout 60 net rm "$M3_ENV" "$name" --json; done
}

# Average round trip from a target to an address, in whole milliseconds.
m3_rtt() { # from address count
  m3_in "$1" 120 "ping -q -c $3 -i 0.2 -W 2 $2 | awk -F/ '/^(rtt|round-trip)/ {printf \"%d\", \$5 + 0.5}'"
  M3_RTT=$M3_STDOUT
  [ "$M3_RC" -eq 0 ] && [ -n "$M3_RTT" ]
}

# The interface of a target with a given MAC, and its carrier.
m3_carrier() { # target mac
  m3_in "$1" 60 "for d in /sys/class/net/*; do [ \"\$(cat \$d/address)\" = $2 ] && cat \$d/carrier; done"
  M3_CARRIER=$M3_STDOUT
}

# A self-test or a verdict, waited for; the result is in $OUT.
m3_check_run() { # seconds file
  run_cli_timeout "$1" check run "$M3_ENV" --file "$2" --wait="$(($1 - 30))" --json
}
m3_verify() { # seconds file
  run_cli_timeout "$1" verify "$M3_ENV" --file "$2" --wait="$(($1 - 30))" --json
  M3_LAST_EV=$(jqr '.data.result.evidence // empty' "$OUT")
}

# What a piece of evidence says of its first two steps that did not pass:
# index:kind/target/verdict/reason and the start of the detail. For a
# failure message; leaves $OUT as it was.
m3_why() { # evidence
  local kept=$OUT
  run_cli_timeout 60 evidence show "$1" --json
  jq -r '[.data.manifest.runs[]?.steps[]? | select(.verdict != "pass") | "\(.index):\(.kind)/\(.target // "-")/\(.verdict)/\(.reason // "-") \((.detail // "") | gsub("\n"; " ") | .[0:200])"] | .[0:2] | join(" | ")' "$OUT" 2>/dev/null
  OUT=$kept
}

# The steps of the result in $OUT, one line each: kind target verdict reason.
m3_steps() {
  jq -r '[.data.result.runs[0].steps[] | "\(.kind)/\(.target // "-")/\(.verdict)/\(.reason // "-")"] | join(" ")' "$OUT" 2>/dev/null
}

# ------------------------------------------------------------------ setup

m3_begin() {
  host_stop
  M3_DIR="$TMP/m3"
  M3_REPO="$M3_DIR/repo"
  mkdir -p "$M3_DIR/home/images" "$M3_REPO/m3" "$M3_REPO/tools/e2e/fixtures" "$M3_DIR/out" || return 1
  export SYSEMBLE_HOME="$M3_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1
}

m3_end() {
  host_stop
  [ -n "$M3_DIR" ] && chmod -R u+w "$M3_DIR/home/evidence" "$M3_DIR/home/artifacts" 2>/dev/null
  return 0
}

m3_target() { # file seed mac memory [extra lines]
  {
    printf 'apiVersion: sysemble.dev/target/v2\nimage: out/cloud.qcow2\narch: x86_64\nfirmware: bios\ncpus: 1\nmemory_mb: %s\n' "$4"
    printf 'disks:\n  - {image: %s, readonly: true}\n' "$2"
    [ -n "${5:-}" ] && printf '%s\n' "$5"
    printf 'access:\n  ssh: {user: m3, key: out/keys/id_ed25519}\n'
    [ -n "$3" ] && printf 'networks:\n  - {name: lan, mac: "%s"}\n' "$3"
  } >"$M3_REPO/$1"
}

# The definitions the checks below use, all under m3/ in the shared
# directory. The two machines of the fixtures stay as they are.
m3_write_definitions() {
  local t="$M3_FIX/targets"
  m3_target m3/t-peer.yaml out/peer-seed.img 52:54:00:80:00:04 512
  # Disk numbers (N7.1): 0 is the main disk, k the k-th of `disks` — here 1 is
  # the read-only seed and 2 the empty one.
  m3_target m3/t-disk.yaml out/server-seed.img "" 1024 '  - {size_gb: 1}'
  m3_target m3/t-mem.yaml out/server-seed.img "" 2048
  m3_target m3/t-nob.yaml out/nob-seed.img "" 2048
  m3_target m3/t-clock.yaml out/server-seed.img "" 1024
  printf 'clock: {start: "2030-01-01T00:00:00Z"}\n' >>"$M3_REPO/m3/t-clock.yaml"

  cat >"$M3_REPO/m3/pass.yaml" <<EOF
apiVersion: sysemble.dev/check/v2
networks:
  lan: {subnet: $M3_SUBNET}
targets:
  server: $t/server.yaml
  client: $t/client.yaml
steps:
  - boot: {target: server}
  - boot: {target: client}
  - wait: {target: server, stage: login}
  - wait: {target: client, stage: login}
  - assert: {port: {net: lan, address: $M3_SERVER, port: 22}}
  - assert: {port: {net: lan, address: $M3_SERVER, port: 9, expect: closed}}
  - assert: {target: client, exec: "ping -c 3 -W 2 $M3_SERVER"}
  - assert: {target: server, exec: "ping -c 3 -W 2 $M3_CLIENT"}
EOF
  cat >"$M3_REPO/m3/fail.yaml" <<EOF
apiVersion: sysemble.dev/check/v2
networks:
  lan: {subnet: $M3_SUBNET}
targets:
  server: $t/server.yaml
  client: $t/client.yaml
steps:
  - boot: {target: server}
  - boot: {target: client}
  - wait: {target: server, stage: login}
  - wait: {target: client, stage: login}
  - assert: {target: server, exec: "test -e /no/such/file"}
  - assert: {target: client, exec: "true"}
EOF
  cat >"$M3_REPO/m3/exited.yaml" <<EOF
apiVersion: sysemble.dev/check/v2
networks:
  lan: {subnet: $M3_SUBNET}
targets:
  server: $t/server.yaml
  client: $t/client.yaml
steps:
  - boot: {target: server}
  - boot: {target: client}
  - wait: {target: server, stage: login}
  - wait: {target: client, stage: login}
  - assert: {target: client, exec: "sudo systemd-run --on-active=3 systemctl poweroff --force --force"}
  - wait: {target: client, serial: "this line never comes", timeout: 120}
  - assert: {target: server, exec: "true"}
EOF
  cat >"$M3_REPO/m3/bad-clock.yaml" <<EOF
apiVersion: sysemble.dev/check/v2
targets:
  tick: m3/t-clock.yaml
steps:
  - boot: {target: tick}
  - fault: {clock: {target: tick, by_s: 60}}
EOF
  cat >"$M3_REPO/m3/no-target.yaml" <<EOF
apiVersion: sysemble.dev/check/v2
networks:
  lan: {subnet: $M3_SUBNET}
targets:
  server: $t/server.yaml
  client: $t/client.yaml
steps:
  - boot: {target: server}
  - boot: {}
EOF
  cat >"$M3_REPO/m3/isolated.yaml" <<EOF
apiVersion: sysemble.dev/check/v2
networks:
  lan: {subnet: $M3_SUBNET}
targets:
  server: $t/server.yaml
steps:
  - boot: {target: server}
  - wait: {target: server, stage: login}
  - copy: {target: server, src: $M3_FIX/isolation.sh, to: /tmp/isolation.sh}
  - assert: {target: server, exec: "sudo sh /tmp/isolation.sh $M3_PROBE", timeout: 300}
EOF
  cat >"$M3_REPO/m3/mem.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v2
targets:
  mem: m3/t-mem.yaml
steps:
  - boot: {target: mem}
  - wait: {target: mem, stage: login}
  - assert: {target: mem, exec: "sudo systemd-run --unit m3-hog python3 -c 'import time; b = bytearray(1500 * 1048576); time.sleep(3600)' && sleep 15 && systemctl is-active m3-hog"}
  - fault: {memory: {target: mem, mb: 512}}
  - assert: {target: mem, exec: "sleep 5; sudo journalctl -k --no-pager | grep -E 'Out of memory: Killed process [0-9]+ \\(python3\\)'"}
  - fault: {memory: {target: mem, clear: true}}
  - assert: {target: mem, exec: "python3 -c 'b = bytearray(1500 * 1048576); print(len(b))'"}
EOF
  cat >"$M3_REPO/m3/nob.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v2
targets:
  nob: m3/t-nob.yaml
steps:
  - boot: {target: nob}
  - wait: {target: nob, stage: login}
  - assert: {target: nob, exec: "! lsmod | grep -q '^virtio_balloon'"}
  - assert: {target: nob, exec: "free -m | awk '/^Mem:/ {print $2}' > /tmp/total0"}
  - fault: {memory: {target: nob, mb: 512, timeout: 30}}
  - assert: {target: nob, exec: "sudo modprobe virtio_balloon && sleep 30 && a=$(cat /tmp/total0) && b=$(free -m | awk '/^Mem:/ {print $2}') && d=$((a - b)) && [ ${d#-} -le 16 ]"}
EOF
  cat >"$M3_REPO/m3/clock-first.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v2
targets:
  tick: m3/t-clock.yaml
steps:
  - fault: {clock: {target: tick, to: "2031-06-01T00:00:00Z"}}
  - boot: {target: tick}
  - wait: {target: tick, stage: login}
  - assert: {target: tick, exec: "date -u +%Y", expect_stdout: "2031"}
EOF
}

# Item 1-15 materials: the cloud image by digest, the fixtures, the
# definitions above; the keys and seed disks are built in the workspace,
# which has the tools for it (build.sh, make-seed.sh).
r200() {
  local fixtures="$ROOT/tools/e2e/fixtures/m2"
  local cache="${SYSEMBLE_E2E_CACHE:-$ROOT/../.tools/e2e-cache}/m2"
  local rc
  M3_CLOUD=$(m2_tool material "$fixtures/manifest.json" cloud "$cache" 2>"$TMP/m3-material.err"); rc=$?
  if [ "$rc" -eq 3 ]; then skip "M3 segment: $(m3_show "$TMP/m3-material.err")"; return 0; fi
  if [ "$rc" -ne 0 ]; then fail "material: $(m3_show "$TMP/m3-material.err")"; return 0; fi
  if ! m3_begin; then fail "a runtime for the M3 segment did not start: $(tail -n 3 "$HOST_LOG" 2>/dev/null | tr '\n' ' ')"; return 0; fi
  cp -R "$ROOT/$M3_FIX" "$M3_REPO/tools/e2e/fixtures/" || { fail "cannot copy the fixtures"; return 0; }
  cp -c "$M3_CLOUD" "$M3_REPO/cloud.qcow2" 2>/dev/null || cp "$M3_CLOUD" "$M3_REPO/cloud.qcow2" || { fail "cannot copy the cloud image"; return 0; }
  m3_write_definitions

  run_cli_timeout 400 env up --name "$M3_ENV" --repo "$M3_REPO" --cpus 4 --memory-mb 6144 --wait=300 --json
  if [ "$RC" -ne 0 ] || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    fail "workspace $M3_ENV did not start (rc=$RC $(m3_code)): $(m3_show "$OUT")"; return 0
  fi
  # The two machines of the fixtures, a third on the same network, and a
  # seed that keeps the balloon driver out (item 6).
  run_cli_timeout 600 env exec "$M3_ENV" --json -- sh -c "cd /work && sh $M3_FIX/build.sh /work/cloud.qcow2 \
    && sh $M3_FIX/make-seed.sh client $M3_PEER/24 52:54:00:80:00:04 out/keys/id_ed25519.pub $M3_FIX/kv out/peer-seed.img $M3_SERVER \
    && cp out/server-seed.img out/nob-seed.img \
    && mcopy -i out/nob-seed.img ::user-data /tmp/m3-user-data \
    && printf 'bootcmd:\n  - [sh, -c, \"echo blacklist virtio_balloon > /etc/modprobe.d/m3-no-balloon.conf; rmmod virtio_balloon || true\"]\n' >>/tmp/m3-user-data \
    && mcopy -o -i out/nob-seed.img /tmp/m3-user-data ::user-data"
  local missing="" file
  for file in out/cloud.qcow2 out/keys/id_ed25519 out/server-seed.img out/client-seed.img out/peer-seed.img out/nob-seed.img; do
    [ -s "$M3_REPO/$file" ] || missing="$missing $file"
  done
  if [ "$RC" -ne 0 ] || [ -n "$missing" ]; then
    fail "the seeds were not built (rc=$RC, missing:${missing:- none}): $(m3_show "$OUT")"; return 0
  fi
  M3_READY=1
  pass "materials (cloud $(basename "$M3_CLOUD" | cut -c1-12)); keys, four seed disks, definitions; $M3_ENV ready"
}

# ------------------------------------------------- networks (items 1-4)

# Item 1, self-test half: a named network with the workspace on it, two
# targets that reach each other and the workspace.
r201() {
  m3_need || return 0
  m3_clean
  M3_PROBLEMS=""
  run_cli_timeout 60 net create "$M3_ENV" lan --subnet "$M3_SUBNET" --attach --json
  [ "$RC" -eq 0 ] || { fail "net create rc=$RC $(m3_code): $(m3_show "$OUT")"; return 0; }
  m3_up server "$M3_FIX/targets/server.yaml" || { fail "$M3_WHY"; return 0; }
  m3_up client "$M3_FIX/targets/client.yaml" || { fail "$M3_WHY"; return 0; }
  m3_in client 60 "ping -c 3 -W 2 $M3_SERVER"; [ "$M3_RC" -eq 0 ] || m3_add "client cannot ping the server ($M3_RC)"
  m3_in server 60 "ping -c 3 -W 2 $M3_CLIENT"; [ "$M3_RC" -eq 0 ] || m3_add "server cannot ping the client ($M3_RC)"
  m3_in server 60 "ping -c 3 -W 2 $M3_HOSTING"; [ "$M3_RC" -eq 0 ] || m3_add "server cannot ping the workspace ($M3_RC)"
  m3_in client 60 "ping -c 3 -W 2 $M3_HOSTING"; [ "$M3_RC" -eq 0 ] || m3_add "client cannot ping the workspace ($M3_RC)"
  local to
  for to in "$M3_SERVER" "$M3_CLIENT"; do
    run_cli_timeout 60 env exec "$M3_ENV" --json -- sudo -n ping -c 3 -W 2 "$to"
    [ "$RC" -eq 0 ] || m3_add "the workspace cannot ping $to (rc=$RC)"
  done
  run_cli_timeout 60 target list "$M3_ENV" --json
  m3_q '[.data.targets[] | select(.state == "running") | .name] | sort == ["client", "server"]' \
    || m3_add "target list: $(jq -c '[.data.targets[]? | {name, state}]' "$OUT" 2>/dev/null)"
  run_cli_timeout 60 net list "$M3_ENV" --json
  m3_q --arg w "$M3_HOSTING" '.data.networks | length == 1 and .[0].net == "lan" and .[0].workspace_address == $w and .[0].made_by == "agent"' \
    || m3_add "net list: $(m3_show "$OUT")"
  m3_done "lan with the workspace on it; server and client ping each other and the workspace, the workspace pings both"
}

# Item 2: nothing outside the network, in a self-test and in a verdict.
r202() {
  m3_need || return 0
  M3_PROBLEMS=""
  local script
  script=$(base64 <"$ROOT/$M3_FIX/isolation.sh" | tr -d '\n')
  m3_in server 400 "echo $script | base64 -d >/tmp/isolation.sh && sudo sh /tmp/isolation.sh $M3_PROBE $M3_MACS"
  [ "$M3_RC" -eq 0 ] || m3_add "self-test, from the server: rc=$M3_RC $(printf '%s' "$M3_STDOUT" | tr '\n' ' ' | head -c 300)"
  local said; said=$(printf '%s' "$M3_STDOUT" | head -n 1)
  m3_down server client
  run_cli_timeout 60 net rm "$M3_ENV" lan --json
  m3_verify 900 m3/isolated.yaml
  [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || m3_add "verdict: $(jqr '.data.result.verdict' "$OUT")/$(jqr '.data.result.reason' "$OUT") steps $(m3_steps)"
  m3_done "nothing reached from a target, in a self-test ($said) and in a verdict ($M3_LAST_EV); SSH through the forward ran every step"
}

# Item 3 and the speed of target.link: a delay one way and both ways, other
# pairs on the network unaffected, loss alone, clear.
r203() {
  m3_need || return 0
  m3_clean
  M3_PROBLEMS=""
  run_cli_timeout 60 net create "$M3_ENV" lan --subnet "$M3_SUBNET" --json
  m3_up server "$M3_FIX/targets/server.yaml" || { fail "$M3_WHY"; return 0; }
  m3_up client "$M3_FIX/targets/client.yaml" || { fail "$M3_WHY"; return 0; }
  m3_up peer m3/t-peer.yaml || { fail "$M3_WHY"; return 0; }
  m3_in client 60 "sudo systemctl stop kv-client.service"
  m3_in peer 60 "sudo systemctl stop kv-client.service"
  m3_rtt client "$M3_SERVER" 20 || { fail "baseline client to server: rc=$M3_RC"; return 0; }
  local base=$M3_RTT
  m3_rtt client "$M3_PEER" 20 || { fail "baseline client to peer: rc=$M3_RC"; return 0; }
  local base_peer=$M3_RTT t0 link_ms one both other loss
  t0=$(now_ms)
  run_cli_timeout 60 target link "$M3_ENV" --name server --net lan --delay 100 --direction to --json
  link_ms=$(( $(now_ms) - t0 ))
  [ "$RC" -eq 0 ] || m3_add "link --delay 100 --direction to rc=$RC $(m3_code)"
  m3_rtt client "$M3_SERVER" 20 && one=$((M3_RTT - base)) || one=x
  { [ "$one" != x ] && [ "$one" -ge 90 ] && [ "$one" -le 110 ]; } || m3_add "one way: round trip went up by $one ms, not 90-110"
  m3_rtt client "$M3_PEER" 20 && other=$((M3_RTT - base_peer)) || other=x
  { [ "$other" != x ] && [ "$other" -le 10 ]; } || m3_add "client to peer went up by $other ms"
  run_cli_timeout 60 target link "$M3_ENV" --name server --net lan --delay 100 --direction both --json
  [ "$RC" -eq 0 ] || m3_add "link --direction both rc=$RC $(m3_code)"
  m3_rtt client "$M3_SERVER" 20 && both=$((M3_RTT - base)) || both=x
  { [ "$both" != x ] && [ "$both" -ge 190 ] && [ "$both" -le 220 ]; } || m3_add "both ways: round trip went up by $both ms, not 190-220"
  run_cli_timeout 60 target link "$M3_ENV" --name server --net lan --clear --json
  m3_rtt client "$M3_SERVER" 20; [ "$((M3_RTT - base))" -le 10 ] || m3_add "after --clear the round trip is $M3_RTT ms (baseline $base)"
  # Loss on one direction: a ping is lost when its request is (7-13% of
  # 1000). On both (the default): when the request or the answer is,
  # 1 - 0.9^2 = 19% (15-23%) (contract N14 item 3, revision 3).
  local loss_to loss_both
  run_cli_timeout 60 target link "$M3_ENV" --name server --net lan --loss 10 --direction to --json
  [ "$RC" -eq 0 ] || m3_add "link --loss 10 --direction to rc=$RC $(m3_code)"
  m3_in client 120 "sudo ping -q -c 1000 -i 0.01 -W 1 $M3_SERVER | sed -n 's/.* \\([0-9.]*\\)% packet loss.*/\\1/p'"
  loss_to=$M3_STDOUT
  loss=$(printf '%.0f' "${M3_STDOUT:-0}" 2>/dev/null || echo x)
  { [ "$loss" != x ] && [ "$loss" -ge 7 ] && [ "$loss" -le 13 ]; } || m3_add "loss 10 to the target: $M3_STDOUT% of 1000 pings lost, not 7-13"
  run_cli_timeout 60 target link "$M3_ENV" --name server --net lan --loss 10 --json
  [ "$RC" -eq 0 ] || m3_add "link --loss 10 rc=$RC $(m3_code)"
  m3_in client 120 "sudo ping -q -c 1000 -i 0.01 -W 1 $M3_SERVER | sed -n 's/.* \\([0-9.]*\\)% packet loss.*/\\1/p'"
  loss_both=$M3_STDOUT
  loss=$(printf '%.0f' "${M3_STDOUT:-0}" 2>/dev/null || echo x)
  { [ "$loss" != x ] && [ "$loss" -ge 15 ] && [ "$loss" -le 23 ]; } || m3_add "loss 10 both ways: $M3_STDOUT% of 1000 pings lost, not 15-23"
  run_cli_timeout 60 target link "$M3_ENV" --name server --net lan --clear --json
  [ "$link_ms" -le 1000 ] || m3_add "target link took $link_ms ms, over the 1000 ms target"
  m3_done "one way +$one ms, both +$both ms, peer +$other ms, loss $loss_to% one way and $loss_both% both ways; target link $link_ms ms (target 1000)"
}

# Item 4: unplugged versus all lost.
r204() {
  m3_need || return 0
  M3_PROBLEMS=""
  local mac=52:54:00:80:00:03 i ok=0 back_ms t0
  run_cli_timeout 60 target link "$M3_ENV" --name client --net lan --unplug --json
  [ "$RC" -eq 0 ] || m3_add "unplug rc=$RC $(m3_code)"
  m3_carrier client "$mac"; [ "$M3_CARRIER" = 0 ] || m3_add "unplugged, carrier is '$M3_CARRIER'"
  m3_in client 30 "ping -c 2 -W 1 $M3_SERVER"; [ "$M3_RC" -ne 0 ] || m3_add "unplugged, the server still answers"
  t0=$(now_ms)
  run_cli_timeout 60 target link "$M3_ENV" --name client --net lan --plug --json
  [ "$RC" -eq 0 ] || m3_add "plug rc=$RC $(m3_code)"
  m3_in client 30 "timeout 2 sh -c 'until ping -c 1 -W 1 $M3_SERVER >/dev/null 2>&1; do sleep 0.1; done'"
  back_ms=$(( $(now_ms) - t0 ))
  [ "$M3_RC" -eq 0 ] || m3_add "plugged back in, the server does not answer within 2 s"
  m3_carrier client "$mac"; [ "$M3_CARRIER" = 1 ] || m3_add "plugged, carrier is '$M3_CARRIER'"
  run_cli_timeout 60 target link "$M3_ENV" --name client --net lan --loss 100 --json
  m3_carrier client "$mac"; [ "$M3_CARRIER" = 1 ] || m3_add "loss 100, carrier is '$M3_CARRIER'"
  m3_in client 30 "ping -c 3 -W 1 $M3_SERVER"; [ "$M3_RC" -ne 0 ] || m3_add "loss 100, the server still answers"
  run_cli_timeout 60 target link "$M3_ENV" --name client --net lan --clear --json
  m3_done "unplug: carrier 0, no traffic; plug: carrier 1, answers again ($back_ms ms from the call); loss 100: carrier 1, no traffic"
}

# ------------------------------------------- storage, memory, clock (5-7)

# Item 5: write errors on an empty disk; the main disk once, recorded.
r205() {
  m3_need || return 0
  m3_clean
  M3_PROBLEMS=""
  m3_up disk m3/t-disk.yaml || { fail "$M3_WHY"; return 0; }
  local dev="\$(lsblk -bdno NAME,SIZE | awk '\$2 == 1073741824 {print \$1; exit}')"
  m3_in disk 60 "d=$dev; [ -n \"\$d\" ] && head -c 1048576 /dev/urandom >/tmp/known && sudo dd if=/tmp/known of=/dev/\$d bs=1M count=1 oflag=direct status=none && echo \$d"
  local disk=$M3_STDOUT
  [ "$M3_RC" -eq 0 ] && [ -n "$disk" ] || { fail "writing the known content to the empty disk: rc=$M3_RC"; return 0; }
  run_cli_timeout 60 target fault "$M3_ENV" --name disk --disk-error 2 --json
  [ "$RC" -eq 0 ] || m3_add "--disk-error 2 rc=$RC $(m3_code)"
  m3_in disk 60 "sudo dd if=/dev/zero of=/dev/$disk bs=1M count=1 oflag=direct 2>&1"
  { [ "$M3_RC" -ne 0 ] && printf '%s' "$M3_STDOUT" | grep -q 'Input/output error'; } || m3_add "a direct write with the error on: rc=$M3_RC '$M3_STDOUT'"
  m3_in disk 60 "sudo dd if=/dev/$disk bs=1M count=1 iflag=direct status=none | cmp - /tmp/known"
  [ "$M3_RC" -eq 0 ] || m3_add "reading back with the error on: rc=$M3_RC"
  run_cli_timeout 60 target fault "$M3_ENV" --name disk --disk-error 2 --clear --json
  [ "$RC" -eq 0 ] || m3_add "--disk-error 2 --clear rc=$RC $(m3_code)"
  m3_in disk 60 "sudo dd if=/dev/zero of=/dev/$disk bs=1M count=1 oflag=direct status=none"
  [ "$M3_RC" -eq 0 ] || m3_add "a direct write after --clear: rc=$M3_RC"
  # The main disk: what the target makes of it is recorded, not judged.
  run_cli_timeout 60 target fault "$M3_ENV" --name disk --disk-error 0 --json
  m3_in disk 90 "sudo sh -c 'echo x >/var/tmp/m3-x; sync' 2>&1; sleep 3; findmnt -no OPTIONS /; sudo dmesg | grep -i -E 'I/O error|remount|read-only' | tail -n 3"
  printf '%s\n' "$M3_STDOUT" >"$M3_DIR/out/main-disk-error.txt"
  run_cli_timeout 60 target fault "$M3_ENV" --name disk --disk-error 0 --clear --json
  m3_down disk
  m3_done "empty disk $disk: direct writes fail with Input/output error, reads give the known content, --clear writes again; main disk: $(head -n 1 "$M3_DIR/out/main-disk-error.txt" | head -c 80)"
}

# Item 6: memory taken back from a full target, and a balloon without a
# driver: fault_not_applied, released, the steps after it run.
r206() {
  m3_need || return 0
  m3_clean
  M3_PROBLEMS=""
  m3_check_run 900 m3/mem.yaml
  [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || m3_add "with a driver: $(jqr '.data.result.verdict' "$OUT") steps $(m3_steps)"
  local actual
  actual=$(jq -r '[.data.result.runs[0].steps[] | select(.kind == "fault")][0].fault.readback | last // empty' "$OUT" 2>/dev/null)
  m3_verify 900 m3/nob.yaml
  M3_NOB_JOB=$(jqr '.data.job // empty' "$OUT")
  [ "$(jqr '.data.result.verdict' "$OUT")" = inconclusive ] || m3_add "without a driver the verdict is $(jqr '.data.result.verdict' "$OUT")"
  m3_q '[.data.result.runs[0].steps[] | select(.kind == "fault")][0].reason == "fault_not_applied"' \
    || m3_add "the memory step: $(m3_steps)"
  m3_q '.data.result.runs[0].steps[-1].verdict == "pass"' || m3_add "the step after it: $(m3_steps)"
  if [ -n "$M3_LAST_EV" ]; then
    run_cli_timeout 60 evidence show "$M3_LAST_EV" --json
    m3_q '[.. | objects | select(has("released")) | .released | select(. != null)][0] | .before_mb == 2048 and .after_mb == 2048' \
      || m3_add "evidence $M3_LAST_EV does not record the release at 2048 MiB before and after: $(jq -c '[.. | objects | select(has("released")) | .released]' "$OUT" 2>/dev/null | head -c 200)"
  else
    m3_add "no evidence"
  fi
  m3_done "with a driver: 512 MiB reached ($actual), the hog killed, cleared, 1500 MiB again; without: fault_not_applied, released at 2048/2048, next step ran ($M3_LAST_EV)"
}

# Item 7: a clock that starts in 2030 and keeps running, across a stop and
# a turn of the clock; clock as the first step of a definition.
r207() {
  m3_need || return 0
  m3_clean
  M3_PROBLEMS=""
  local start=1893456000 t0 now first later before after
  t0=$(date -u +%s)
  m3_up clock m3/t-clock.yaml || { fail "$M3_WHY"; return 0; }
  now=$(date -u +%s)
  m3_in clock 60 "date -u +%s"; first=$M3_STDOUT
  { [ -n "$first" ] && [ "$first" -ge "$start" ] && [ "$first" -le $((start + now - t0 + 60)) ]; } \
    || m3_add "after the first boot the target reads $first, expected 2030-01-01 plus the $((now - t0)) s it took"
  sleep 180
  m3_in clock 60 "date -u +%s"; later=$M3_STDOUT
  { [ -n "$later" ] && [ $((later - first)) -ge 170 ] && [ $((later - first)) -le 200 ]; } || m3_add "three minutes later it reads $later ($((later - first)) s on)"
  m3_in clock 60 "date -u +%s"; before=$M3_STDOUT
  run_cli_timeout 90 target down "$M3_ENV" --name clock --keep --json
  sleep 30
  m3_up clock || { fail "$M3_WHY"; return 0; }
  m3_in clock 60 "date -u +%s"; after=$M3_STDOUT
  { [ -n "$after" ] && [ "$after" -ge $((before + 30)) ]; } || m3_add "after 30 s off it reads $after, before it was $before"
  run_cli_timeout 90 target down "$M3_ENV" --name clock --keep --json
  run_cli_timeout 60 target fault "$M3_ENV" --name clock --clock-by 31536000 --json
  [ "$RC" -eq 0 ] || m3_add "fault --clock-by rc=$RC $(m3_code)"
  m3_up clock || { fail "$M3_WHY"; return 0; }
  m3_in clock 60 "date -u +%Y"; [ "$M3_STDOUT" = 2031 ] || m3_add "after --by 31536000 the year is '$M3_STDOUT'"
  m3_down clock
  m3_check_run 600 m3/clock-first.yaml
  [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || m3_add "clock as the first step: $(jqr '.data.result.verdict' "$OUT") $(m3_steps)"
  m3_done "2030 at boot, +$((later - first)) s in three minutes, +$((after - before)) s across 30 s off, 2031 after --by; clock first in a definition: pass"
}

# ------------------------------------------------ verdicts of two (8, 13)

# Item 8 and item 1's port assertions.
r208() {
  m3_need || return 0
  m3_clean
  M3_PROBLEMS=""
  m3_check_run 900 m3/pass.yaml
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || m3_add "pass.yaml: rc=$RC $(m3_steps)"
  m3_q '[.data.result.runs[0].steps[] | select(.probe != null) | .probe.outcome] == ["open", "refused"]' \
    || m3_add "the port assertions: $(jq -c '[.data.result.runs[0].steps[] | select(.probe != null) | .probe]' "$OUT" 2>/dev/null)"
  m3_check_run 900 m3/fail.yaml
  { [ "$RC" -eq 1 ] && m3_q '.data.result.verdict == "fail" and .data.result.runs[0].steps[-1].reason == "not_run"'; } || m3_add "fail.yaml: rc=$RC $(m3_steps)"
  m3_check_run 900 m3/exited.yaml
  { [ "$RC" -eq 2 ] && m3_q '.data.result.reason == "target_exited" and .data.result.runs[0].steps[-1].reason == "not_run"'; } || m3_add "exited.yaml: rc=$RC $(jqr '.data.result.reason' "$OUT") $(m3_steps)"
  local file
  for file in bad-clock no-target; do
    run_cli_timeout 60 check run "$M3_ENV" --file "m3/$file.yaml" --json
    [ "$(m3_code)" = SYSEMBLE_INVALID_ARGUMENT ] || m3_add "$file.yaml: rc=$RC $(m3_code)"
  done
  m3_done "pass (port 22 open, 9 refused), fail then not_run, a target that powers itself off: target_exited then not_run; clock out of place and a step without target refused"
}

# Item 13: addressing, what a self-test leaves, replacing it, and not
# replacing what an agent made.
r209() {
  m3_need || return 0
  M3_PROBLEMS=""
  # The self-tests of R208 left their two targets and lan (the last one,
  # exited.yaml, with the client powered off).
  run_cli_timeout 60 target list "$M3_ENV" --json
  m3_q '[.data.targets[].name] | sort == ["client", "server"]' || m3_add "after the self-test: $(m3_show "$OUT")"
  run_cli_timeout 60 target status "$M3_ENV" --json
  { [ "$(m3_code)" = SYSEMBLE_INVALID_ARGUMENT ] && jqr '.error.message' "$OUT" | grep -q server && jqr '.error.message' "$OUT" | grep -q client; } \
    || m3_add "status without --name: rc=$RC $(m3_code) $(jqr '.error.message' "$OUT" | head -c 160)"
  run_cli_timeout 60 target status "$M3_ENV" --name server --json
  local first; first=$(jqr '.data.started_at // empty' "$OUT")
  [ "$RC" -eq 0 ] || m3_add "status --name server rc=$RC"
  m3_check_run 900 m3/pass.yaml
  [ "$RC" -eq 0 ] || m3_add "the second self-test rc=$RC $(m3_steps)"
  run_cli_timeout 60 target status "$M3_ENV" --name server --json
  [ "$(jqr '.data.started_at // empty' "$OUT")" != "$first" ] || m3_add "the second self-test did not replace the server (started at $first both times)"
  m3_down client
  m3_up client "$M3_FIX/targets/client.yaml" || m3_add "$M3_WHY"
  m3_check_run 120 m3/pass.yaml
  { [ "$(m3_code)" = SYSEMBLE_BUSY ] && jqr '.error.next // empty' "$OUT" | grep -q -- '--name client'; } \
    || m3_add "with an agent's client: rc=$RC $(m3_code) next=$(jqr '.error.next // empty' "$OUT")"
  m3_clean
  m3_done "status without --name lists the names; the self-test's targets stay and are replaced by the next; an agent's client makes the self-test BUSY"
}

# Item 15: networks and targets after the workspace restarts.
r210() {
  m3_need || return 0
  m3_clean
  M3_PROBLEMS=""
  run_cli_timeout 60 net create "$M3_ENV" lan --subnet "$M3_SUBNET" --attach --json
  m3_up server "$M3_FIX/targets/server.yaml" || { fail "$M3_WHY"; return 0; }
  m3_up client "$M3_FIX/targets/client.yaml" || { fail "$M3_WHY"; return 0; }
  m3_in client 60 "ping -c 2 -W 2 $M3_SERVER"; [ "$M3_RC" -eq 0 ] || m3_add "before: client cannot ping the server"
  # Stopping the workspace cuts the power of its targets. What a target has
  # not written to its disk is lost, as with target down --keep: a target
  # stopped soon after its first boot comes back without the SSH host keys
  # it made (M2 contract L13 item 12). Written first.
  m3_in server 60 "sync"; [ "$M3_RC" -eq 0 ] || m3_add "sync in the server ($M3_RC)"
  m3_in client 60 "sync"; [ "$M3_RC" -eq 0 ] || m3_add "sync in the client ($M3_RC)"
  run_cli_timeout 240 env down "$M3_ENV" --json
  [ "$RC" -eq 0 ] || m3_add "env down rc=$RC $(m3_code)"
  run_cli_timeout 400 env up --name "$M3_ENV" --repo "$M3_REPO" --cpus 4 --memory-mb 6144 --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "env up again rc=$RC $(m3_code): $(m3_show "$OUT")"; return 0; }
  run_cli_timeout 60 net list "$M3_ENV" --json
  m3_q --arg w "$M3_HOSTING" '.data.networks | length == 1 and .[0].net == "lan" and .[0].workspace_address == $w' || m3_add "net list after the restart: $(m3_show "$OUT")"
  m3_up server || { fail "$M3_WHY"; return 0; }
  m3_up client || { fail "$M3_WHY"; return 0; }
  m3_in client 60 "ping -c 3 -W 2 $M3_SERVER"
  if [ "$M3_RC" -ne 0 ]; then
    local said; said=$(jqr '.error.message // empty' "$OUT" | head -c 160)
    run_cli_timeout 60 target status "$M3_ENV" --name client --json
    local state; state=$(jqr '.data.state // .error.code' "$OUT")
    run_cli_timeout 60 target serial "$M3_ENV" --name client --tail 8 --json
    m3_add "after: client cannot ping the server (rc=$M3_RC $said; client $state; serial: $(jqr '.data.text // empty' "$OUT" | tail -n 8 | tr '\n' '|' | head -c 400))"
  fi
  m3_in server 60 "ping -c 3 -W 2 $M3_HOSTING"; [ "$M3_RC" -eq 0 ] || m3_add "after: server cannot ping the workspace"
  run_cli_timeout 60 env exec "$M3_ENV" --json -- sudo -n ping -c 3 -W 2 "$M3_CLIENT"
  [ "$RC" -eq 0 ] || m3_add "after: the workspace cannot ping the client"
  m3_clean
  m3_done "after a stop and start of the workspace lan is still registered; up without a definition brings both back; they reach each other and the workspace"
}

# The speed target: the fixed cost of a verdict with two targets.
r211() {
  m3_need || return 0
  m3_clean
  m3_verify 900 m3/pass.yaml
  [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || { fail "pass.yaml as a verdict: $(jqr '.data.result.verdict' "$OUT") $(m3_steps)"; return 0; }
  local job; job=$(jqr '.data.job // empty' "$OUT")
  [ -n "$job" ] || { fail "the verdict's answer names no job"; return 0; }
  # The job's own times: when it started and finished (as R119 does).
  run_cli_timeout 60 job status "$job" --json
  local parts; parts=$(m2_tool overhead "$OUT" 2>&1) || { fail "$parts"; return 0; }
  set -- $parts
  if awk -v t="$3" 'BEGIN { exit !(t <= 45) }'; then
    pass "fixed cost of a verdict with two targets: $3 s (before the first step $1 s, after the last $2 s; target 45)"
  else
    fail "fixed cost of a verdict with two targets: $3 s, over the 45 s target (before $1 s, after $2 s)"
  fi
}

# ---------------------------------------------------------- --long (9-14)

# Item 9: the scenario, with the right migration and with the broken one.
r220() {
  m3_need || return 0
  m3_long "the scenario starts a verifier twice" || return 0
  m3_clean
  M3_PROBLEMS=""
  m3_verify 1500 "$M3_FIX/checks/scenario.yaml"
  [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || m3_add "with the right migration: $(jqr '.data.result.verdict' "$OUT") ($(m3_why "$M3_LAST_EV"))"
  local good=$M3_LAST_EV migrate="$M3_REPO/$M3_FIX/kv/migrate.py"
  cp "$migrate" "$M3_DIR/migrate.py.good"
  sed 's/^SKIP_DASH = False$/SKIP_DASH = True/' "$M3_DIR/migrate.py.good" >"$migrate"
  run_cli_timeout 300 env exec "$M3_ENV" --json -- sh -c "cd /work && sh $M3_FIX/build.sh /work/cloud.qcow2"
  m3_verify 1500 "$M3_FIX/checks/scenario.yaml"
  [ "$(jqr '.data.result.verdict' "$OUT")" = fail ] || m3_add "with the migration of commit 5: $(jqr '.data.result.verdict' "$OUT") ($(m3_why "$M3_LAST_EV"))"
  # It must fail where the scenario looks at the keys, not anywhere else.
  case "$(m3_why "$M3_LAST_EV")" in 16:assert/client/fail*) ;; *) m3_add "with the migration of commit 5 it failed elsewhere: $(m3_why "$M3_LAST_EV")" ;; esac
  local bad=$M3_LAST_EV
  cp "$M3_DIR/migrate.py.good" "$migrate"
  run_cli_timeout 300 env exec "$M3_ENV" --json -- sh -c "cd /work && sh $M3_FIX/build.sh /work/cloud.qcow2"
  m3_done "the scenario passes with the right migration ($good) and fails with the broken one ($bad)"
}

# The most a matrix cell or a bisection step spent outside its verdict (and,
# for a step, its build), in ms, from the job's result in $OUT (contract N14's
# speed target, revision 4). Empty when the result has no times.
m3_outside() {
  jq -r --arg k "$1" '[.data.result[$k][]? | select(.not_started == null) | (.elapsed_ms - (.build_ms // 0) - .verdict_ms)] | max // empty' "$OUT" 2>/dev/null
}

# Item 10: a matrix of four, one cell that does not fit.
r221() {
  m3_need || return 0
  m3_long "a matrix starts four verifiers" || return 0
  M3_PROBLEMS=""
  local scenario="$M3_REPO/$M3_FIX/checks/scenario.yaml"
  { cat "$scenario"; printf 'matrix:\n  server.memory_mb: [512, 1024]\n  server.firmware: [bios, uefi]\n'; } >"$M3_REPO/m3/matrix.yaml"
  { cat "$scenario"; printf 'matrix:\n  server.memory_mb: [512, 60000]\n'; } >"$M3_REPO/m3/matrix-big.yaml"
  m3_verify 4000 m3/matrix.yaml
  local job; job=$(jqr '.data.job // empty' "$OUT")
  m3_q '.data.result.cells | length == 4 and all(.evidence != null)' || m3_add "four cells: $(jq -c '[.data.result.cells[]? | {cell, verdict, evidence, not_started}]' "$OUT" 2>/dev/null)"
  local outside; outside=$(m3_outside cells)
  if [ -z "$outside" ]; then
    m3_add "the cells say nothing of their times"
  elif [ "$outside" -gt 10000 ]; then
    m3_add "a cell spent $outside ms outside its verdict (target 10000)"
  fi
  printf '     per cell [elapsed, verdict] ms %s\n' "$(jq -c '[.data.result.cells[]? | [.elapsed_ms, .verdict_ms]]' "$OUT" 2>/dev/null)"
  # With the right migration the scenario passes (item 9) whatever the
  # cell: a cell that does not says why.
  local cell_ev
  for cell_ev in $(jq -r '.data.result.cells[]? | select(.verdict != "pass") | .evidence // empty' "$OUT" 2>/dev/null); do
    m3_add "cell with $cell_ev did not pass: $(m3_why "$cell_ev")"
  done
  run_cli_timeout 60 evidence list --job "$job" --json
  m3_q '.data.evidence | length == 4' || m3_add "evidence list --job $job: $(jq '.data.evidence | length' "$OUT" 2>/dev/null) entries"
  m3_verify 2500 m3/matrix-big.yaml
  m3_q '[.data.result.cells[] | .not_started] == [null, "budget"]' || m3_add "a cell that does not fit: $(jq -c '[.data.result.cells[]? | {cell, verdict, not_started}]' "$OUT" 2>/dev/null)"
  m3_done "four cells, four pieces of evidence, all found by --job; a cell beyond the budget is recorded as budget, the other ran; at most ${outside:-?} ms of a cell outside its verdict"
}

# Item 11: bisection on the small repository, three ways.
r222() {
  m3_need || return 0
  m3_long "a bisection starts a verifier for each step" || return 0
  M3_PROBLEMS=""
  local name try repo commits first fifth sixth eighth job outside worst=0
  # The verifier of the scenario and the bisection's own workspace must fit
  # beside each other; the segment's workspace is not needed from here on.
  run_cli_timeout 240 env down "$M3_ENV" --json
  for try in plain broken; do
    repo="$M3_DIR/bisect-$try"
    if [ "$try" = broken ]; then
      sh "$ROOT/$M3_FIX/make-bisect-repo.sh" "$repo" --break-build 6 >"$M3_DIR/out/commits-$try" 2>&1
    else
      sh "$ROOT/$M3_FIX/make-bisect-repo.sh" "$repo" >"$M3_DIR/out/commits-$try" 2>&1
    fi
    first=$(sed -n 1p "$M3_DIR/out/commits-$try"); fifth=$(sed -n 5p "$M3_DIR/out/commits-$try")
    sixth=$(sed -n 6p "$M3_DIR/out/commits-$try"); eighth=$(sed -n 8p "$M3_DIR/out/commits-$try")
    [ -n "$eighth" ] || { m3_add "$try: the repository was not made: $(m3_show "$M3_DIR/out/commits-$try")"; continue; }
    cp -c "$M3_CLOUD" "$repo/cloud.qcow2" 2>/dev/null || cp "$M3_CLOUD" "$repo/cloud.qcow2"
    name="m3bis-$try"
    run_cli_timeout 400 env up --name "$name" --repo "$repo" --cpus 2 --memory-mb 2048 --wait=300 --json
    [ "$RC" -eq 0 ] || { m3_add "$try: workspace rc=$RC $(m3_code)"; continue; }
    run_cli_timeout 7000 bisect "$name" --good "$first" --bad "$eighth" --build "sh $M3_FIX/build.sh /work/cloud.qcow2" --file "$M3_FIX/checks/scenario.yaml" --wait=6900 --json
    job=$(jqr '.data.job // empty' "$OUT")
    outside=$(m3_outside steps)
    if [ -z "$outside" ]; then
      m3_add "$try: the steps say nothing of their times"
    elif [ "$outside" -gt "$worst" ]; then
      worst=$outside
    fi
    printf '     %s: per step [elapsed, build, verdict] ms %s\n' "$try" "$(jq -c '[.data.result.steps[]? | [.elapsed_ms, .build_ms, .verdict_ms]]' "$OUT" 2>/dev/null)"
    if ! m3_q --arg c "$fifth" '.data.result.status == "found" and .data.result.first_bad == $c'; then
      local why="" ev
      for ev in $(jqr '.data.result.steps[].evidence // empty' "$OUT" | head -n 2); do why="$why $ev: $(m3_why "$ev");"; done
      m3_add "$try: $(jqr '.data.result.status' "$OUT") first_bad $(jqr '.data.result.first_bad' "$OUT" | cut -c1-12), wanted ${fifth:0:12};$why"
    fi
    if [ "$try" = broken ]; then
      m3_q --arg c "$sixth" '[.data.result.steps[] | select(.commit == $c) | .class] == ["skipped"]' \
        || m3_add "broken: the sixth commit is not recorded as skipped once"
    fi
    for ev in $(jqr '.data.result.steps[].evidence // empty' "$OUT"); do
      run_cli_timeout 120 evidence verify "$ev" --json
      [ "$RC" -eq 0 ] || m3_add "$try: evidence verify $ev rc=$RC"
    done
    [ ! -e "$repo/.sysemble/bisect/$job" ] || m3_add "$try: .sysemble/bisect/$job is still there"
    [ -z "$(git -C "$repo" status --porcelain 2>/dev/null)" ] || m3_add "$try: git status is not clean"
    if [ "$try" = plain ]; then
      run_cli_timeout 3000 bisect "$name" --good "$eighth" --bad "$first" --build "true" --file "$M3_FIX/checks/scenario.yaml" --wait=2900 --json
      # Given the wrong way round, the bad end is not a descendant: refused.
      [ "$(jqr '.error.code // .data.result.status' "$OUT")" = SYSEMBLE_INVALID_ARGUMENT ] || m3_add "the ends swapped: $(m3_show "$OUT" 200)"
      run_cli_timeout 7000 bisect "$name" --good "$fifth" --bad "$eighth" --build "sh $M3_FIX/build.sh /work/cloud.qcow2" --file "$M3_FIX/checks/scenario.yaml" --wait=6900 --json
      [ "$(jqr '.data.result.status' "$OUT")" = endpoints_invalid ] || m3_add "a bad good end: $(jqr '.data.result.status' "$OUT")"
    fi
    run_cli_timeout 300 env rm "$name" --json
  done
  [ "$worst" -le 10000 ] || m3_add "a step spent $worst ms outside its build and verdict (target 10000)"
  m3_done "at most $worst ms of a step outside its build and verdict (target 10000); found the fifth commit; with the sixth not building, found the fifth and skipped the sixth; ends that are not good and bad: refused or endpoints_invalid; every step's evidence verifies; nothing left in the repository"
}

# Item 12: the filters against what this segment registered, and the index
# rebuilt from nothing and from a damaged line.
r223() {
  m3_need || return 0
  m3_long "the history check reads everything registered" || return 0
  M3_PROBLEMS=""
  run_cli_timeout 60 evidence list --json
  local all; all=$(jq '.data.evidence | length' "$OUT" 2>/dev/null)
  cp "$OUT" "$M3_DIR/out/all.json"
  run_cli_timeout 60 evidence list --verdict pass --json
  local want; want=$(jq '[.data.evidence[] | select(.verdict == "pass" and .problem == null)] | length' "$M3_DIR/out/all.json")
  [ "$(jq '.data.evidence | length' "$OUT")" = "$want" ] || m3_add "--verdict pass: $(jq '.data.evidence | length' "$OUT") of $want"
  local index="$SYSEMBLE_HOME/index/evidence.jsonl"
  host_stop; rm -f "$index"; host_start 1
  run_cli_timeout 60 evidence list --json
  jq -S '.data.evidence' "$OUT" | cmp -s - <(jq -S '.data.evidence' "$M3_DIR/out/all.json") || m3_add "after removing the index the list differs"
  host_stop; [ -f "$index" ] && sed -i '' '1s/.*/{"broken/' "$index"; host_start 1
  run_cli_timeout 60 evidence list --json
  jq -S '.data.evidence' "$OUT" | cmp -s - <(jq -S '.data.evidence' "$M3_DIR/out/all.json") || m3_add "after damaging a line the list differs"
  m3_done "$all pieces of evidence; --verdict pass selects $want as the list says; the same list after the index was removed and after a line was damaged"
}

# Item 14: the M1 and M2 checks of this very run, on the new command line.
r224() {
  m3_long "the M1 and M2 checks with --long" || return 0
  if [ "$NO_M2" -eq 1 ] || [ "$M3_ONLY" -eq 1 ]; then skip "the M1 and M2 checks did not run in this run"; return 0; fi
  case "$FAILED_IDS" in
    *R0*|*R1*) fail "M1 or M2 checks failed in this run:$FAILED_IDS" ;;
    *) pass "the M1 and M2 checks of this run (including 20 power cuts on three-part disks) passed" ;;
  esac
}

# ---------------------------------------------------------------- the run


# Closed verifier on the current image: it must have no display.
r225() {
  m3_need || return 0
  M3_PROBLEMS=""
  local runners="$SYSEMBLE_HOME/runners" before rid="" job line ip key
  before=$(ls "$runners" 2>/dev/null | sort | tr '\n' ' ')
  run_cli_timeout 60 verify "$M3_ENV" --file m3/pass.yaml --json
  job=$(jqr '.data.job // empty' "$OUT")
  [ -n "$job" ] || { fail "R225 check run did not give a job: $(m3_show "$OUT" 400)"; return 0; }
  for _ in $(seq 1 240); do
    rid=$(ls "$runners" 2>/dev/null | sort | tr '\n' ' ')
    rid=$(comm -13 <(printf '%s\n' "$before" | tr ' ' '\n' | sed '/^$/d' | sort) <(printf '%s\n' "$rid" | tr ' ' '\n' | sed '/^$/d' | sort) | head -1)
    [ -n "$rid" ] && break
    sleep 0.5
  done
  [ -n "$rid" ] || { m3_add "no new runner directory appeared"; }
  line=""
  for _ in $(seq 1 20); do
    line=$(pgrep -fl 'sysemble-vm' 2>/dev/null | grep -E -- '--mode[= ]runner' | head -1)
    [ -n "$line" ] || line=$(ps -ef 2>/dev/null | grep -E 'sysemble-vm.*serve' | grep -E -- '--mode[= ]runner' | grep -v grep | head -1)
    [ -n "$line" ] && break
    sleep 0.5
  done
  [ -n "$line" ] || m3_add "no runner helper command line found (rid=$rid, dirs=$(ls "$runners" 2>/dev/null | tr '\n' ' '), ps=$(ps -ef 2>/dev/null | grep -E 'runner|sysemble-vm' | grep -v grep | head -c 200))"
  printf '%s' "$line" | grep -q -- '--display' && m3_add "runner helper has --display: $line"
  if [ -n "$rid" ]; then
    ip=""
    for _ in $(seq 1 20); do ip=$(find "$runners/$rid" -name ip.txt -print -quit 2>/dev/null | xargs -r cat 2>/dev/null); [ -n "$ip" ] && break; sleep 0.5; done
    key="$SYSEMBLE_HOME/keys/runtime_ed25519"
    if [ -n "$ip" ] && [ -f "$key" ]; then
      local inside
      inside=$(ssh -i "$key" -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=no \
        -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 "dev@$ip" \
        "sh -c 'echo cmdline=\$(cat /proc/cmdline); echo xorg=\$(pgrep -x Xorg | wc -l); echo dri=\$([ -e /dev/dri ] && echo yes || echo no); echo fb=\$([ -e /sys/class/graphics/fb0 ] && echo yes || echo no); echo cond=\$(systemctl show sysemble-desktop.service -p ConditionResult 2>/dev/null | cut -d= -f2)'" 2>&1)
      printf '%s' "$inside" | grep -q 'sysemble.display' && m3_add "runner cmdline has sysemble.display: $(printf '%s' "$inside" | head -c 250)"
      printf '%s' "$inside" | grep -qx 'xorg=0' || m3_add "runner Xorg=$(printf '%s' "$inside" | sed -n 's/^xorg=//p')"
      printf '%s' "$inside" | grep -qx 'dri=no' || m3_add "runner /dev/dri=$(printf '%s' "$inside" | sed -n 's/^dri=//p')"
      printf '%s' "$inside" | grep -qx 'fb=no' || m3_add "runner fb0=$(printf '%s' "$inside" | sed -n 's/^fb=//p')"
      printf '%s' "$inside" | grep -qx 'cond=no' || m3_add "runner desktop ConditionResult=$(printf '%s' "$inside" | sed -n 's/^cond=//p')"
    else
      m3_add "could not enter the runner: ip=${ip:-none} key=$([ -f "$key" ] && echo present || echo missing)"
    fi
  fi
  run_cli_timeout 700 job wait "$job" --timeout 600 --json
  local jrc=$?
  [ "$jrc" -eq 0 ] || m3_add "verify job rc=$jrc: $(m3_show "$OUT" 500)"
  [ "$(jqr '.data.result.verdict // empty' "$OUT")" = pass ] || m3_add "verdict=$(jqr '.data.result.verdict // empty' "$OUT") reason=$(jqr '.data.result.reason // empty' "$OUT")"
  [ -z "$rid" ] || [ ! -d "$runners/$rid" ] || m3_add "runner directory $rid remains"
  m3_done "R225 runner helper has no --display; guest cmdline has no sysemble.display; no Xorg, /dev/dri, fb0; desktop ConditionResult=no; verdict pass"
}

# The same verdict definition under the default image and 0.4.1. The closed
# verifier takes the runtime's default image, not the workspace's, so the
# 0.4.1 side needs a second host whose default is 0.4.1. This check stops the
# segment's own workspace on the way: keep it the last one of the segment.
r226() {
  m3_need || return 0
  m3_long "two-host cross-image verdict" || return 0
  # The 0.4.1 image is a build product kept by hand, not in the repository.
  [ -f "$OLD_IMAGE_DIR/sysemble-vm.json" ] || { skip "two-host cross-image verdict: needs the 0.4.1 image at $OLD_IMAGE_DIR"; return 0; }
  M3_PROBLEMS=""
  local ev05 ev04 job
  run_cli_timeout 900 verify "$M3_ENV" --file m3/pass.yaml --wait=800 --json
  [ "$RC" -eq 0 ] || { fail "R226 0.5 verdict failed: $(m3_show "$OUT" 400)"; return 0; }
  ev05=$(jqr '.data.result.evidence // empty' "$OUT")
  [ -n "$ev05" ] || { fail "R226 0.5 run has no evidence"; return 0; }
  # Stop the 0.5 workspace before the second host starts its own machine.
  run_cli_timeout 120 env down "$M3_ENV" --json >/dev/null 2>&1 || true
  # A second host with its own home and with the 0.4.1 image as its default.
  local save_home="$SYSEMBLE_HOME" save_socket="$SOCKET" save_log="$HOST_LOG" save_pid="$HOST_PID"
  local save_root="${SYSEMBLE_TEST_IMAGE_ROOT:-}" save_default="${SYSEMBLE_TEST_DEFAULT_IMAGE:-}"
  local home04="$M3_DIR/home04" root04="$M3_DIR/image-root04"
  mkdir -p "$home04" "$root04"
  ln -sfn "$OLD_IMAGE_DIR" "$root04/0.4.1"
  export SYSEMBLE_HOME="$home04"
  SOCKET="$home04/run/api.sock"
  HOST_LOG="$M3_DIR/host04.log"
  if ! host_start_at "$home04" "$HOST_LOG" "sysemble-vm:0.4.1" "$root04"; then
    fail "R226 second host did not start: $(m3_show "$HOST_LOG" 400)"
    export SYSEMBLE_HOME="$save_home"; SOCKET="$save_socket"; HOST_LOG="$save_log"; HOST_PID="$save_pid"
    SYSEMBLE_TEST_IMAGE_ROOT="$save_root"; SYSEMBLE_TEST_DEFAULT_IMAGE="$save_default"
    return 0
  fi
  SOCKET=$(awk '/^ready /{print $2; exit}' "$HOST_LOG")
  run_cli_timeout 400 env up --name m3-041 --repo "$M3_REPO" --wait=300 --json
  if [ "$RC" -ne 0 ]; then
    fail "R226 0.4.1 workspace did not start on the second host: $(m3_show "$OUT" 400)"
    host_stop; chmod -R u+w "$home04" 2>/dev/null || true; rm -rf -- "$home04" "$root04"
    export SYSEMBLE_HOME="$save_home"; SOCKET="$save_socket"; HOST_LOG="$save_log"; HOST_PID="$save_pid"
    SYSEMBLE_TEST_IMAGE_ROOT="$save_root"; SYSEMBLE_TEST_DEFAULT_IMAGE="$save_default"
    return 0
  fi
  run_cli_timeout 900 verify m3-041 --file m3/pass.yaml --wait=800 --json
  if [ "$RC" -ne 0 ]; then
    fail "R226 0.4.1 verdict failed: $(m3_show "$OUT" 400)"
    run_cli_timeout 120 env rm m3-041 --json >/dev/null 2>&1 || true
    host_stop; chmod -R u+w "$home04" 2>/dev/null || true; rm -rf -- "$home04" "$root04"
    export SYSEMBLE_HOME="$save_home"; SOCKET="$save_socket"; HOST_LOG="$save_log"; HOST_PID="$save_pid"
    SYSEMBLE_TEST_IMAGE_ROOT="$save_root"; SYSEMBLE_TEST_DEFAULT_IMAGE="$save_default"
    return 0
  fi
  ev04=$(jqr '.data.result.evidence // empty' "$OUT")
  if [ -z "$ev04" ]; then
    fail "R226 0.4.1 run has no evidence"
    run_cli_timeout 120 env rm m3-041 --json >/dev/null 2>&1 || true
    host_stop; chmod -R u+w "$home04" 2>/dev/null || true; rm -rf -- "$home04" "$root04"
    export SYSEMBLE_HOME="$save_home"; SOCKET="$save_socket"; HOST_LOG="$save_log"; HOST_PID="$save_pid"
    SYSEMBLE_TEST_IMAGE_ROOT="$save_root"; SYSEMBLE_TEST_DEFAULT_IMAGE="$save_default"
    return 0
  fi
  # Read the 0.4.1 evidence while its host is still current; after switching
  # home back, e1 would name the other host's first evidence.
  mkdir -p "$ROOT/target/reports/h3a-e2e"
  local full05="$ROOT/target/reports/h3a-e2e/r226-05-inputs-full.json"
  local full04="$ROOT/target/reports/h3a-e2e/r226-04-inputs-full.json"
  local v05 v04
  run_cli_timeout 60 evidence show "$ev04" --json
  jq -S '.data.manifest.inputs' "$OUT" >"$full04"
  v04=$(jqr '.data.manifest.verdict // empty' "$OUT")
  run_cli_timeout 120 env rm m3-041 --json >/dev/null 2>&1 || true
  host_stop
  chmod -R u+w "$home04" 2>/dev/null || true
  rm -rf -- "$home04" "$root04"
  export SYSEMBLE_HOME="$save_home"; SOCKET="$save_socket"; HOST_LOG="$save_log"; HOST_PID="$save_pid"
  SYSEMBLE_TEST_IMAGE_ROOT="$save_root"; SYSEMBLE_TEST_DEFAULT_IMAGE="$save_default"
  run_cli_timeout 60 evidence show "$ev05" --json
  jq -S '.data.manifest.inputs' "$OUT" >"$full05"
  v05=$(jqr '.data.manifest.verdict // empty' "$OUT")
  local bi05 bi04 sh05 sh04 disk05 disk04
  bi05=$(jq -r '.base_image // empty' "$full05"); bi04=$(jq -r '.base_image // empty' "$full04")
  sh05=$(jq -r '.base_image_sha256 // empty' "$full05"); sh04=$(jq -r '.base_image_sha256 // empty' "$full04")
  disk05=$(jq -r '.disk.sha256 // empty' "$IMAGE_DIR/sysemble-vm.json")
  disk04=$(jq -r '.disk.sha256 // empty' "$OLD_IMAGE_DIR/sysemble-vm.json")
  [ "$bi05" = "sysemble-vm:0.5.0" ] || m3_add "0.5 base_image=[$bi05], expected sysemble-vm:0.5.0"
  [ "$bi04" = "sysemble-vm:0.4.1" ] || m3_add "0.4.1 base_image=[$bi04], expected sysemble-vm:0.4.1"
  [ "$sh05" = "$disk05" ] || m3_add "0.5 base_image_sha256=[$sh05], manifest disk.sha256=[$disk05]"
  [ "$sh04" = "$disk04" ] || m3_add "0.4.1 base_image_sha256=[$sh04], manifest disk.sha256=[$disk04]"
  [ "$sh05" != "$sh04" ] || m3_add "both base images have the same sha256=[$sh05]"
  local keys05 keys04 files05 files04 removed05 removed04 cmp05 cmp04 keydiff
  keys05=$(jq -r '. | keys_unsorted[]' "$full05" | sort)
  keys04=$(jq -r '. | keys_unsorted[]' "$full04" | sort)
  keydiff=$(comm -3 <(printf '%s\n' "$keys05") <(printf '%s\n' "$keys04") | tr '\n' ' ')
  [ -z "$keydiff" ] || m3_add "top-level input keys differ: $keydiff"
  files05=$(jq '.files | length' "$full05"); files04=$(jq '.files | length' "$full04")
  removed05=$(jq --arg s "$sh05" '[.files[] | select(.sha256 == $s)] | length' "$full05")
  removed04=$(jq --arg s "$sh04" '[.files[] | select(.sha256 == $s)] | length' "$full04")
  cmp05="$M3_DIR/out/r226-05-compare.json"; cmp04="$M3_DIR/out/r226-04-compare.json"
  jq -S --arg s "$sh05" 'del(.base_image,.base_image_sha256) | .files |= map(select(.sha256 != $s))' "$full05" >"$cmp05"
  jq -S --arg s "$sh04" 'del(.base_image,.base_image_sha256) | .files |= map(select(.sha256 != $s))' "$full04" >"$cmp04"
  cmp -s "$cmp05" "$cmp04" || m3_add "non-base inputs differ: $(diff -u "$cmp05" "$cmp04" | head -30 | tr '\n' ' ')"
  [ "$v05" = "$v04" ] || m3_add "verdicts differ: 0.5=$v05 0.4.1=$v04"
  m3_done "R226 base images 0.5=$bi05/$sh05 (manifest $disk05), 0.4.1=$bi04/$sh04 (manifest $disk04); differing keys=base_image,base_image_sha256; files $files05/$files04, same non-base $((files05-removed05))/$((files04-removed04)), base-image file entries $removed05/$removed04; verdicts $v05=$v04"
}

m3_check() { # id description function
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP))
  check "$@"
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

m3_wanted() {
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in *,R2[0-9][0-9],*) return 0 ;; esac
  return 1
}

m3_segment_run() {
  m3_wanted || return 0
  printf '\n--- M3 segment (contract M3 N14) ---\n'
  local started; started=$(now_ms)
  ID=R200; r200
  m3_check R201 "two targets on a network" r201
  m3_check R202 "nothing outside the network" r202
  m3_check R203 "link conditions" r203
  m3_check R204 "unplug and plug" r204
  m3_check R205 "write errors" r205
  m3_check R206 "memory pressure" r206
  m3_check R207 "clock" r207
  m3_check R208 "verdicts of two targets" r208
  m3_check R209 "addressing and what a self-test leaves" r209
  m3_check R210 "after the workspace restarts" r210
  m3_check R211 "speed: fixed cost of a verdict with two targets" r211
  m3_check R220 "scenario" r220
  m3_check R221 "matrix" r221
  m3_check R222 "bisection" r222
  m3_check R223 "history" r223
  m3_check R224 "no regression" r224
  m3_check R225 "closed verifier has no display" r225
  m3_check R226 "verdict inputs match across images" r226
  m3_end
  M3_SECONDS=$(( ($(now_ms) - started) / 1000 ))
  printf 'M3 segment took %s s\n' "$M3_SECONDS"
}
