#!/bin/bash
# S22 (memory pressure and clock jumps) and the real-guest check of
# ../s21-disk-full/write-fault.py. Runs INSIDE a workspace, as its login user.
#
#   CLOUD=/work/<path>/cloud.qcow2 bash s22.sh [step0|balloon|small|clock|all]
#
# Everything it sees goes to raw/ next to this script, one file per
# observation, plus raw/log.txt with the time of every step. The guests are
# reached over SSH with a key made here (no password anywhere). Before each
# experiment every emulator this script started is stopped, so ports and
# sockets are never shared between experiments.
#
# Needs in the workspace: qemu-system-x86_64, qemu-img, python3, ssh,
# mkfs.vfat and mcopy (installs dosfstools and mtools with apt if missing).
set -u
# mkfs.vfat lives in /usr/sbin, which a login user's PATH may not have.
export PATH="$PATH:/usr/sbin:/sbin"

HERE=$(cd "$(dirname "$0")" && pwd)
RAW=$HERE/raw
W=${S22_SCRATCH:-/var/tmp/s22}
CLOUD=${CLOUD:?set CLOUD to the cloud image}
FAULT=$HERE/../s21-disk-full/write-fault.py
mkdir -p "$RAW" "$W"

log() { printf '%s %s\n' "$(date -u +%H:%M:%S.%3N)" "$*" | tee -a "$RAW/log.txt"; }
save() { # file command...: run, keep stdout and stderr, note the exit code
  local file=$1
  shift
  "$@" >"$RAW/$file" 2>&1
  local rc=$?
  printf '[exit %s]\n' "$rc" >>"$RAW/$file"
  log "$file: exit $rc"
  return $rc
}

need_tools() {
  command -v mkfs.vfat >/dev/null && command -v mcopy >/dev/null && return 0
  log "installing dosfstools and mtools"
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q dosfstools mtools >"$RAW/apt.txt" 2>&1
}

key() {
  [ -f "$W/key" ] || ssh-keygen -q -t ed25519 -N '' -f "$W/key"
}

# seed NAME [EXTRA_USER_DATA_LINES]
seed() {
  local name=$1 extra=${2:-}
  local dir=$W/seed-$name
  rm -rf "$dir" && mkdir -p "$dir"
  cat >"$dir/user-data" <<EOF
#cloud-config
hostname: s22-$name
users:
  - name: s22
    sudo: ALL=(ALL) NOPASSWD:ALL
    shell: /bin/bash
    ssh_authorized_keys:
      - $(cat "$W/key.pub")
$extra
EOF
  printf 'instance-id: s22-%s-%s\nlocal-hostname: s22-%s\n' "$name" "$(date +%s%N)" "$name" >"$dir/meta-data"
  rm -f "$W/seed-$name.img"
  truncate -s 8M "$W/seed-$name.img" &&
    mkfs.vfat -n CIDATA "$W/seed-$name.img" >/dev/null &&
    mcopy -i "$W/seed-$name.img" "$dir/user-data" "$dir/meta-data" :: &&
    mdir -b -i "$W/seed-$name.img" :: | grep -q -i 'user-data' && return 0
  log "seed $name: the configuration disk could not be made"
  return 1
}

stop_all() {
  local pid
  for pid in $(pgrep -u "$(id -u)" -f '^qemu-system-x86_64 '); do kill "$pid" 2>/dev/null; done
  for _ in $(seq 1 50); do pgrep -u "$(id -u)" -f '^qemu-system-x86_64 ' >/dev/null || break; sleep 0.2; done
  for pid in $(pgrep -u "$(id -u)" -f '^qemu-system-x86_64 '); do kill -9 "$pid" 2>/dev/null; done
  rm -f "$W"/qmp-*.sock
}

# start NAME PORT MEMORY_MB [extra emulator arguments...]
# NEW_OVERLAY=0 keeps the overlay of an earlier run (for "power back on").
# MGMT=restrict cuts the guest off from everything but the port forward.
start() {
  local name=$1 port=$2 mem=$3
  shift 3
  if [ "${NEW_OVERLAY:-1}" = 1 ]; then
    rm -f "$W/ov-$name.qcow2"
    qemu-img create -q -f qcow2 -b "$CLOUD" -F qcow2 "$W/ov-$name.qcow2"
  fi
  local net="user,id=mgmt,hostfwd=tcp:127.0.0.1:$port-:22"
  [ "${MGMT:-}" = restrict ] && net="user,id=mgmt,restrict=on,hostfwd=tcp:127.0.0.1:$port-:22"
  qemu-system-x86_64 -machine q35 -accel tcg,thread=multi -cpu max -smp 1 -m "$mem" \
    -blockdev "driver=file,node-name=f0,filename=$W/ov-$name.qcow2" \
    -blockdev driver=qcow2,node-name=ov,file=f0 \
    -blockdev driver=raw,node-name=sel,file=ov \
    -device virtio-blk-pci,drive=sel,bootindex=0 \
    -drive "file=$W/seed-$name.img,format=raw,if=virtio,readonly=on" \
    -netdev "$net" -device virtio-net-pci,netdev=mgmt \
    -display none -serial "file:$RAW/serial-$name.log" \
    -qmp "unix:$W/qmp-$name.sock,server=on,wait=off" \
    -pidfile "$W/pid-$name" -daemonize "$@" 2>>"$RAW/start-$name.txt"
  local rc=$?
  log "start $name port=$port mem=$mem extra=[$*]: exit $rc"
  return $rc
}

g() { # port command...: run in the guest
  local port=$1
  shift
  timeout 60 ssh -i "$W/key" -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o ConnectTimeout=10 -o LogLevel=ERROR s22@127.0.0.1 "$@"
}

wait_ssh() { # port name: up to 400 s; gives up early if the guest's ssh keeps failing
  local port=$1 name=$2 t0 failed
  t0=$(date +%s)
  while [ $(($(date +%s) - t0)) -lt 400 ]; do
    if g "$port" true 2>/dev/null; then
      log "ssh on $port after $(($(date +%s) - t0)) s"
      return 0
    fi
    failed=$(grep -c 'Failed to start.*ssh' "$RAW/serial-$name.log" 2>/dev/null)
    if [ "${failed:-0}" -ge 3 ]; then
      log "ssh on $port: the guest's ssh service failed to start $failed times (see serial-$name.log)"
      return 1
    fi
    sleep 3
  done
  log "ssh on $port: not reachable after 400 s"
  return 1
}

qmp() { # name json...: send each command, print what went and what came back
  python3 - "$W/qmp-$1.sock" "${@:2}" <<'PY'
import json, socket, sys
sock = socket.socket(socket.AF_UNIX)
sock.connect(sys.argv[1])
stream = sock.makefile("rw")
def read():
    while True:
        message = json.loads(stream.readline())
        if "event" in message:
            print("event", json.dumps(message))
            continue
        return message
read()
for text in ['{"execute": "qmp_capabilities"}'] + sys.argv[2:]:
    stream.write(text + "\n")
    stream.flush()
    print(">>", text)
    print("<<", json.dumps(read()))
PY
}

# ------------------------------------------------------------------ step 0

step0() {
  log "=== step 0: write fault on a real guest"
  stop_all
  seed A || return 1
  start A 2301 2048 || return 1
  wait_ssh 2301 A || return 1
  save s0-guest.txt g 2301 'uname -a; findmnt /; lsblk'
  # One small direct write a second, with the time and the result.
  g 2301 "nohup sh -c 'i=0; while :; do i=\$((i+1)); dd if=/dev/zero of=/var/tmp/w bs=4k count=1 oflag=direct conv=notrunc 2>/var/tmp/dd.err; r=\$?; echo \"\$(date -u +%T) \$i rc=\$r \$(tail -n1 /var/tmp/dd.err)\" >>/var/tmp/loop.log; sleep 1; done' >/dev/null 2>&1 &"
  sleep 6
  save s0-loop-before.txt g 2301 'tail -n 5 /var/tmp/loop.log'
  save s0-on28.txt python3 "$FAULT" "$W/qmp-A.sock" on 28
  sleep 10
  save s0-status28.txt python3 "$FAULT" "$W/qmp-A.sock" status
  save s0-off28.txt python3 "$FAULT" "$W/qmp-A.sock" off
  save s0-cont.txt qmp A '{"execute": "cont"}'
  sleep 8
  save s0-status-after-cont.txt python3 "$FAULT" "$W/qmp-A.sock" status
  save s0-loop-after28.txt g 2301 'tail -n 25 /var/tmp/loop.log'
  save s0-on5.txt python3 "$FAULT" "$W/qmp-A.sock" on 5
  sleep 10
  save s0-status5.txt python3 "$FAULT" "$W/qmp-A.sock" status
  save s0-guest5.txt g 2301 'tail -n 12 /var/tmp/loop.log; echo ---; sudo dmesg | tail -n 25; echo ---; findmnt -no OPTIONS /'
  save s0-off5.txt python3 "$FAULT" "$W/qmp-A.sock" off
  sleep 8
  save s0-guest-after5.txt g 2301 'tail -n 10 /var/tmp/loop.log; echo ---; findmnt -no OPTIONS /; echo ---; sudo dmesg | tail -n 10'
  stop_all
}

# ------------------------------------------------------------- memory

ALLOC='import time; b = bytearray(1500 * 1024 * 1024)
for i in range(0, len(b), 4096): b[i] = 1
print("held", flush=True); time.sleep(900)'

balloon() {
  log "=== balloon"
  stop_all
  seed B || return 1
  start B 2302 2048 -device virtio-balloon-pci,id=bal0 || return 1
  wait_ssh 2302 B || return 1
  save b-driver.txt g 2302 'ls /sys/bus/virtio/drivers/; lsmod | grep -i balloon; free -m'
  g 2302 "nohup python3 -c '$ALLOC' >/var/tmp/alloc.log 2>&1 &"
  for _ in $(seq 1 60); do g 2302 'grep -q held /var/tmp/alloc.log' 2>/dev/null && break; sleep 2; done
  save b-held.txt g 2302 'cat /var/tmp/alloc.log; free -m; pgrep -a python3'
  save b-query-before.txt qmp B '{"execute": "query-balloon"}'
  save b-shrink.txt qmp B '{"execute": "balloon", "arguments": {"value": 536870912}}'
  local t
  : >"$RAW/b-during.txt"
  for t in $(seq 1 60); do
    { printf '%s t=%s ' "$(date -u +%T)" "$t"; qmp B '{"execute": "query-balloon"}' | grep '^<<'; } >>"$RAW/b-during.txt" 2>&1
    if [ $((t % 5)) = 0 ]; then
      { echo "-- free at t=$t"; g 2302 'free -m' 2>&1 || echo "guest did not answer"; } >>"$RAW/b-during.txt"
    fi
    sleep 1
  done
  save b-after.txt g 2302 'free -m; echo ---; pgrep -a python3; echo ---; sudo dmesg | grep -i -E "out of memory|killed process|oom" | tail -n 20; echo ---; cat /var/tmp/alloc.log'
  save b-grow.txt qmp B '{"execute": "balloon", "arguments": {"value": 2147483648}}'
  sleep 20
  save b-query-grown.txt qmp B '{"execute": "query-balloon"}'
  g 2302 "nohup python3 -c '$ALLOC' >/var/tmp/alloc2.log 2>&1 &"
  for _ in $(seq 1 60); do g 2302 'grep -q held /var/tmp/alloc2.log' 2>/dev/null && break; sleep 2; done
  save b-again.txt g 2302 'cat /var/tmp/alloc2.log; free -m; sudo dmesg | grep -i -E "out of memory|killed process" | tail -n 5'
  stop_all
}

small() {
  log "=== 512 MiB from the start, no balloon"
  stop_all
  seed C || return 1
  start C 2303 512 || return 1
  wait_ssh 2303 C || return 1
  save c-free.txt g 2303 'free -m'
  g 2303 "nohup python3 -c '$ALLOC' >/var/tmp/alloc.log 2>&1 &"
  sleep 60
  save c-after.txt g 2303 'cat /var/tmp/alloc.log; free -m; pgrep -a python3; sudo dmesg | grep -i -E "out of memory|killed process" | tail -n 20'
  stop_all
}

# ---------------------------------------------------------------- clock

clock() {
  log "=== clock"
  stop_all
  seed D || return 1
  start D 2304 1024 -rtc base=2030-01-01T00:00:00 || return 1
  wait_ssh 2304 D || return 1
  save k-start.txt g 2304 'date -u; timedatectl'
  sleep 180
  save k-after3min.txt g 2304 'date -u; timedatectl; timedatectl timesync-status 2>&1; journalctl -u systemd-timesyncd --no-pager | tail -n 20'
  # The real-time clock device, found by walking the object tree.
  save k-qom.txt python3 - "$W/qmp-D.sock" <<'PY'
import json, socket, sys
sock = socket.socket(socket.AF_UNIX); sock.connect(sys.argv[1]); stream = sock.makefile("rw")
def call(command, **arguments):
    message = {"execute": command}
    if arguments: message["arguments"] = arguments
    stream.write(json.dumps(message) + "\n"); stream.flush()
    while True:
        answer = json.loads(stream.readline())
        if "event" not in answer: return message, answer
stream.readline(); call("qmp_capabilities")
found, todo, seen = [], ["/machine"], set()
while todo:
    path = todo.pop()
    if path in seen: continue
    seen.add(path)
    _, answer = call("qom-list", path=path)
    for item in answer.get("return", []):
        kind = item.get("type", "")
        if kind.startswith("child<"):
            child = path.rstrip("/") + "/" + item["name"]
            todo.append(child)
            if "rtc" in kind.lower(): found.append((child, kind))
print("rtc objects:", found)
for path, _ in found:
    for line in (call("qom-list", path=path), call("qom-get", path=path, property="date"),
                 call("qom-set", path=path, property="date",
                      value={"tm_year": 135, "tm_mon": 5, "tm_mday": 1, "tm_hour": 0, "tm_min": 0, "tm_sec": 0})):
        print(">>", json.dumps(line[0])); print("<<", json.dumps(line[1]))
PY
  save k-date-s.txt g 2304 'sudo date -u -s "2031-06-01 00:00:00"; date -u'
  stop_all

  log "=== clock, no way out for the guest, then a power cut"
  seed E || return 1
  MGMT=restrict start E 2305 1024 -rtc base=2030-01-01T00:00:00 || return 1
  wait_ssh 2305 E || return 1
  save k2-start.txt g 2305 'date -u; timedatectl'
  sleep 120
  save k2-after2min.txt g 2305 'date -u; timedatectl timesync-status 2>&1 | head -n 12'
  save k2-cut.txt sh -c "kill -9 \$(cat '$W/pid-E'); date -u"
  sleep 30
  NEW_OVERLAY=0 MGMT=restrict start E 2305 1024 -rtc base=2030-01-01T00:00:00 || return 1
  wait_ssh 2305 E || return 1
  save k2-after-cut.txt g 2305 'date -u; uptime; journalctl --list-boots --no-pager | tail -n 3'
  stop_all
}

main() {
  log "=== s22.sh $* on $(hostname), $(qemu-system-x86_64 --version | head -n 1)"
  need_tools
  key
  # A configuration disk that cannot be made means no guest will ever be
  # reachable: stop here instead of waiting 400 s per experiment.
  if ! seed probe; then
    log "=== stopped: no configuration disk (mkfs.vfat: $(command -v mkfs.vfat || echo missing), mcopy: $(command -v mcopy || echo missing))"
    exit 3
  fi
  mdir -i "$W/seed-probe.img" :: >"$RAW/seed-check.txt" 2>&1
  case "${1:-all}" in
    step0) step0 ;;
    balloon) balloon ;;
    small) small ;;
    clock) clock ;;
    all) step0; balloon; small; clock ;;
    *) echo "usage: CLOUD=... s22.sh [step0|balloon|small|clock|all]" >&2; exit 2 ;;
  esac
  stop_all
  log "=== done"
}

main "$@"
