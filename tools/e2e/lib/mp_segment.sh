# The MP segment of runtime_real.sh: peer targets, first package (design
# 0025, docs/plan/MP-contract.md): P1a acceptance 8-13, checks R500-R508;
# P1b acceptance 14, checks R509-R513; field test 1 checks R514-R515.
# Sourced after the MH segment.
#
# A peer target runs on the host beside the workspace.  Its image is a
# distribution's arm64 cloud image: fetched and converted inside the
# workspace (the host downloads nothing), then kept by digest in the e2e
# cache so a later run takes it from there.  A second copy gets, inside the
# workspace, a root login on the serial console and a small program that
# prints what the pointer device reports: P1a has no way into a peer target
# but its screen and its serial port.  A third copy gets a key for root, a
# password account, host keys and DHCP on its network card, for P1b's way
# in over SSH.  A failure says what was actually read; no expectation is
# relaxed to what the runtime does.

MP_ENV=""
MP_DIR=""
MP_REPO=""
MP_READY=0
MP_PROBLEMS=""
MP_SESSION=mp
MP_CACHE=""
MP_RAW_SHA=""
MP_EV_READY=0
MP_EV_WHY=""
MP_SSH_READY=0
MP_SSH_WHY=""
MP_PASSWORD=""
MP_LOGIN_S=""
# Acceptance 9 (revision 1) has two halves, kept apart: R508 is the
# evidence that every character arrives, R502 that the screen can be read.
# What R508 types and the guest itself reports: capitals, digits and every
# shifted symbol of the contract.
MP_LINE='Ab1 XYZ !@#$%^&*()_+{}|:"<>?~'
# What R502 types at the login prompt and reads back from the screen: the
# same without what the recognizer is known to misread on this console font
# (MP R502, 2026-12-14: Z as 2, ! as ?, @ as e, # as u, % as /, * as x, {
# as 0, | as I, ~ as ", and ^ and } not read at all; $ and < read right in
# one run and as S and ‹ in the next). Which characters arrive is R508's.
MP_OCR_LINE='Ab1 XY &()_+:">?'
MP_URL_BASE=https://cloud.debian.org/images/cloud/trixie/latest
MP_IMAGE_NAME=debian-13-generic-arm64

mp_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
mp_add() { MP_PROBLEMS="$MP_PROBLEMS $*;"; }
mp_done() { if [ -z "$MP_PROBLEMS" ]; then pass "$1"; else fail "$MP_PROBLEMS"; fi; }
mp_code() { jqr '.error.code // empty' "$OUT"; }
mp_value() { jqr "$1" "$OUT" 2>/dev/null; }
mp_peer_dir() { printf '%s/targets/%s/%s/peer' "$SYSEMBLE_HOME" "$MP_ENV" "$1"; }

# One request through the socket, its last frame in $OUT (the CLI has no
# words for everything a check needs, such as typing to the serial port).
mp_call() { # method params
  CLI_SEQ=$((CLI_SEQ + 1))
  OUT="$TMP/evidence/cli-$CLI_SEQ.out"
  socket_call "$1" "$2" "$MP_SESSION" >"$OUT" 2>"$TMP/evidence/cli-$CLI_SEQ.err"
  RC=$?
}

mp_begin() {
  host_stop
  local suffix
  suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  MP_ENV="mp-$suffix"
  MP_DIR="$TMP/mp"
  MP_REPO="$MP_DIR/repo"
  # Inside the repository's build directory: whoever runs the suite can
  # write there (the directory beside the repository may not be writable).
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  mkdir -p "$MP_DIR/home/images" "$MP_REPO/mp" "$MP_DIR/out" || return 1
  export SYSEMBLE_HOME="$MP_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$MP_ENV" --repo "$MP_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(mp_value '.data.result.state')" = ready ] || return 1
  return 0
}

mp_end() {
  if [ -n "$MP_ENV" ] && [ -n "$HOST_PID" ]; then
    run_cli_timeout 60 target list "$MP_ENV" --json
    local name
    for name in $(jqr '.data.targets[]?.name' "$OUT" 2>/dev/null); do
      cp "$(mp_peer_dir "$name")/serial.log" "$MP_DIR/out/$name-serial.log" 2>/dev/null || true
      run_cli_timeout 90 target down "$MP_ENV" --name "$name" --json >/dev/null 2>&1 || true
    done
    run_cli_timeout 120 env rm "$MP_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  # No helper of a peer target may outlive the runtime (contract item 8).
  if pgrep -f 'sysemble-vm serve --mode target' >/dev/null 2>&1; then
    printf 'MP: a peer target helper is still running after the host stopped\n' >&2
  fi
  [ -n "$MP_DIR" ] && chmod -R u+w "$MP_DIR/home/evidence" "$MP_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

mp_need() {
  [ "$MP_READY" -eq 1 ] && return 0
  skip "the MP setup (R500) did not go through"
  return 1
}

# The raw image: from the cache when it is there and still has the digest
# it was kept under; otherwise fetched and converted in the workspace, then
# kept.
mp_material() {
  local raw="$MP_CACHE/$MP_IMAGE_NAME.raw" meta="$MP_CACHE/$MP_IMAGE_NAME.json"
  MP_WHY=""
  if [ -f "$raw" ] && [ -f "$meta" ]; then
    local want got
    want=$(jq -r '.raw_sha256 // empty' "$meta" 2>/dev/null)
    got=$(shasum -a 256 "$raw" | awk '{print $1}')
    if [ -n "$want" ] && [ "$want" = "$got" ]; then
      cp -c "$raw" "$MP_REPO/mp/debian.raw" 2>/dev/null || cp "$raw" "$MP_REPO/mp/debian.raw" \
        || { MP_WHY="cannot copy the cached image"; return 1; }
      MP_RAW_SHA=$got
      MP_HOW="cached"
      return 0
    fi
  fi
  cat >"$MP_REPO/mp/fetch.sh" <<EOF
#!/bin/sh
# Inside the workspace: fetch, check against the publisher's sums, convert.
set -eu
cd /work/mp
curl -fsSL --retry 3 -o SHA512SUMS "$MP_URL_BASE/SHA512SUMS"
want=\$(awk '\$2 == "$MP_IMAGE_NAME.qcow2" { print \$1 }' SHA512SUMS)
[ -n "\$want" ]
curl -fsSL --retry 3 -o image.qcow2 "$MP_URL_BASE/$MP_IMAGE_NAME.qcow2"
got=\$(sha512sum image.qcow2 | awk '{ print \$1 }')
[ "\$got" = "\$want" ] || { echo "digest mismatch"; exit 5; }
qemu-img convert -O raw image.qcow2 debian.raw
rm -f image.qcow2
echo "qcow2_sha512=\$got"
EOF
  run_cli_timeout 900 env exec "$MP_ENV" --json -- sh /work/mp/fetch.sh
  if [ "$RC" -ne 0 ] || [ ! -s "$MP_REPO/mp/debian.raw" ]; then
    MP_WHY="fetching in the workspace rc=$RC: $(mp_show "$OUT" 400)"
    return 1
  fi
  local sha512
  sha512=$(jqr '.data.stdout // empty' "$OUT" | sed -n 's/^qcow2_sha512=//p')
  MP_RAW_SHA=$(shasum -a 256 "$MP_REPO/mp/debian.raw" | awk '{print $1}')
  rm -f "$MP_REPO/mp/fetch.sh" "$MP_REPO/mp/SHA512SUMS"
  MP_HOW="fetched in the workspace"
  # Keeping it is for the next run; this one goes on without.
  if mkdir -p "$MP_CACHE" 2>"$MP_DIR/out/cache.err" \
    && { cp -c "$MP_REPO/mp/debian.raw" "$raw.partial" 2>>"$MP_DIR/out/cache.err" \
      || cp "$MP_REPO/mp/debian.raw" "$raw.partial" 2>>"$MP_DIR/out/cache.err"; } \
    && mv "$raw.partial" "$raw"; then
    printf '{"url":"%s/%s.qcow2","qcow2_sha512":"%s","raw_sha256":"%s","fetched":"%s"}\n' \
      "$MP_URL_BASE" "$MP_IMAGE_NAME" "$sha512" "$MP_RAW_SHA" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$meta"
  else
    rm -f "$raw.partial"
    MP_HOW="$MP_HOW, not kept: $(mp_show "$MP_DIR/out/cache.err" 160)"
  fi
  return 0
}

# A second copy with a root shell on the serial console and the pointer
# reader, put in by the workspace (it has the tools; the host changes no
# image).
mp_prepare_ev() {
  cp -c "$MP_REPO/mp/debian.raw" "$MP_REPO/mp/debian-ev.raw" 2>/dev/null \
    || cp "$MP_REPO/mp/debian.raw" "$MP_REPO/mp/debian-ev.raw" || { MP_EV_WHY="cannot copy the image"; return 1; }
  cp "$ROOT/tools/e2e/fixtures/mp/mp-events.py" "$MP_REPO/mp/mp-events.py" || { MP_EV_WHY="no reader fixture"; return 1; }
  cat >"$MP_REPO/mp/inject.sh" <<'EOF'
#!/bin/sh
# Inside the workspace, as root: a root shell on hvc0 and the reader.
set -eu
dev=$(losetup -fP --show /work/mp/debian-ev.raw)
trap 'umount /mnt/mp-root 2>/dev/null || true; losetup -d "$dev" 2>/dev/null || true' EXIT
udevadm settle 2>/dev/null || sleep 1
root=""
for part in "$dev"p*; do
  if [ "$(blkid -o value -s TYPE "$part" 2>/dev/null)" = ext4 ]; then root=$part; break; fi
done
[ -n "$root" ] || { echo "no ext4 partition"; exit 4; }
mkdir -p /mnt/mp-root
mount "$root" /mnt/mp-root
mkdir -p /mnt/mp-root/etc/systemd/system/serial-getty@hvc0.service.d
cat > /mnt/mp-root/etc/systemd/system/serial-getty@hvc0.service.d/autologin.conf <<'UNIT'
[Service]
ExecStart=
ExecStart=-/sbin/agetty --autologin root --noclear %I 115200 vt220
UNIT
install -m 0755 /work/mp/mp-events.py /mnt/mp-root/usr/local/bin/mp-events
sync
echo injected
EOF
  run_cli_timeout 180 env exec "$MP_ENV" --json -- sudo -n sh /work/mp/inject.sh
  if [ "$RC" -ne 0 ] || ! jqr '.data.stdout // empty' "$OUT" | grep -q injected; then
    MP_EV_WHY="preparing the copy in the workspace rc=$RC: $(mp_show "$OUT" 400)"
    rm -f "$MP_REPO/mp/debian-ev.raw"
    return 1
  fi
  rm -f "$MP_REPO/mp/inject.sh"
  return 0
}

# A third copy for the way in over SSH (P1b): a key for root (made in the
# workspace, kept in the repository as mp/id), a password account `mp`, host
# keys, and DHCP on the card the runtime gives it.
mp_prepare_ssh() {
  cp -c "$MP_REPO/mp/debian.raw" "$MP_REPO/mp/debian-ssh.raw" 2>/dev/null \
    || cp "$MP_REPO/mp/debian.raw" "$MP_REPO/mp/debian-ssh.raw" || { MP_SSH_WHY="cannot copy the image"; return 1; }
  MP_PASSWORD="mp-$(python3 -c 'import secrets; print(secrets.token_hex(8))')"
  printf 'mp:%s\n' "$MP_PASSWORD" >"$MP_REPO/mp/chpasswd.txt"
  cat >"$MP_REPO/mp/inject-ssh.sh" <<'INJECT'
#!/bin/sh
# Inside the workspace, as root: the ways in over SSH.
set -eu
dev=$(losetup -fP --show /work/mp/debian-ssh.raw)
trap 'umount /mnt/mp-ssh 2>/dev/null || true; losetup -d "$dev" 2>/dev/null || true' EXIT
udevadm settle 2>/dev/null || sleep 1
root=""
for part in "$dev"p*; do
  if [ "$(blkid -o value -s TYPE "$part" 2>/dev/null)" = ext4 ]; then root=$part; break; fi
done
[ -n "$root" ] || { echo "no ext4 partition"; exit 4; }
mkdir -p /mnt/mp-ssh
mount "$root" /mnt/mp-ssh
r=/mnt/mp-ssh
[ -x "$r/usr/sbin/sshd" ] || { echo "no sshd in the image"; exit 5; }
rm -f /work/mp/id /work/mp/id.pub
ssh-keygen -q -t ed25519 -N '' -C mp -f /work/mp/id
install -d -m 0700 "$r/root/.ssh"
install -m 0600 /work/mp/id.pub "$r/root/.ssh/authorized_keys"
for type in ed25519 ecdsa rsa; do
  [ -f "$r/etc/ssh/ssh_host_${type}_key" ] || ssh-keygen -q -t "$type" -N '' -f "$r/etc/ssh/ssh_host_${type}_key"
done
mkdir -p "$r/etc/ssh/sshd_config.d"
printf 'PermitRootLogin prohibit-password\nPasswordAuthentication yes\n' > "$r/etc/ssh/sshd_config.d/01-mp.conf"
chroot "$r" /usr/sbin/useradd -m -s /bin/sh mp
chroot "$r" /usr/sbin/chpasswd < /work/mp/chpasswd.txt
mkdir -p "$r/etc/systemd/network" "$r/etc/systemd/system/multi-user.target.wants"
printf '[Match]\nMACAddress=02:33:00:00:00:02\n\n[Network]\nDHCP=ipv4\n' > "$r/etc/systemd/network/05-mp.network"
ln -sf /lib/systemd/system/systemd-networkd.service "$r/etc/systemd/system/multi-user.target.wants/systemd-networkd.service"
ln -sf /lib/systemd/system/ssh.service "$r/etc/systemd/system/multi-user.target.wants/ssh.service"
sync
echo injected
INJECT
  run_cli_timeout 180 env exec "$MP_ENV" --json -- sudo -n sh /work/mp/inject-ssh.sh
  rm -f "$MP_REPO/mp/chpasswd.txt"
  if [ "$RC" -ne 0 ] || ! jqr '.data.stdout // empty' "$OUT" | grep -q injected; then
    MP_SSH_WHY="preparing the copy in the workspace rc=$RC: $(mp_show "$OUT" 400)"
    rm -f "$MP_REPO/mp/debian-ssh.raw"
    return 1
  fi
  rm -f "$MP_REPO/mp/inject-ssh.sh"
  return 0
}

mp_definitions() {
  cat >"$MP_REPO/mp/peer.yaml" <<'EOF'
apiVersion: sysemble.dev/target/v1
image: mp/debian.raw
arch: aarch64
backend: peer
cpus: 2
memory_mb: 2048
EOF
  sed 's#mp/debian.raw#mp/debian-ev.raw#' "$MP_REPO/mp/peer.yaml" >"$MP_REPO/mp/peer-ev.yaml"
  # More memory than the host's budget has left beside the workspace and
  # one peer target (60% of the host's memory).
  local host_mb budget_mb
  host_mb=$(( $(sysctl -n hw.memsize) / 1048576 ))
  budget_mb=$(( host_mb * 60 / 100 ))
  MP_BIG_MB=$(( budget_mb ))
  sed "s#memory_mb: 2048#memory_mb: $MP_BIG_MB#" "$MP_REPO/mp/peer.yaml" >"$MP_REPO/mp/peer-big.yaml"
  cat >"$MP_REPO/mp/check.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer.yaml
steps:
  - boot: {}
  - wait: {stage: login}
  - assert: {exec: "true"}
EOF
  # P1b: in over SSH with the key, with the password; and with no card.
  sed 's#mp/debian.raw#mp/debian-ssh.raw#' "$MP_REPO/mp/peer.yaml" >"$MP_REPO/mp/peer-ssh.yaml"
  printf 'access:\n  ssh:\n    user: root\n    key: mp/id\n' >>"$MP_REPO/mp/peer-ssh.yaml"
  sed 's#mp/debian.raw#mp/debian-ssh.raw#' "$MP_REPO/mp/peer.yaml" >"$MP_REPO/mp/peer-pw.yaml"
  printf 'access:\n  ssh:\n    user: mp\n    password: "%s"\n' "$MP_PASSWORD" >>"$MP_REPO/mp/peer-pw.yaml"
  sed "s#password: \"$MP_PASSWORD\"#password: \"not-$MP_PASSWORD\"#" "$MP_REPO/mp/peer-pw.yaml" >"$MP_REPO/mp/peer-pw-wrong.yaml"
  { cat "$MP_REPO/mp/peer-ssh.yaml"; printf 'network: none\n'; } >"$MP_REPO/mp/peer-none.yaml"
}

r500() {
  ID=R500
  if ! mp_begin; then fail "a workspace for the MP segment did not start: $(mp_show "$HOST_LOG" 300)"; return 0; fi
  if ! mp_material; then fail "the arm64 image: ${MP_WHY:-unknown}"; return 0; fi
  if mp_prepare_ev; then MP_EV_READY=1; fi
  if mp_prepare_ssh; then MP_SSH_READY=1; fi
  mp_definitions
  MP_READY=1
  local ev="ready"; [ "$MP_EV_READY" -eq 1 ] || ev="not ready ($MP_EV_WHY)"
  local ssh="ready"; [ "$MP_SSH_READY" -eq 1 ] || ssh="not ready ($MP_SSH_WHY)"
  pass "image $MP_IMAGE_NAME ($MP_HOW, raw sha256 ${MP_RAW_SHA:0:12}); $MP_ENV ready; reader copy $ev; SSH copy $ssh"
}

# Acceptance 8: up, the login prompt on the screen, and what status says.
r501() {
  mp_need || return 0
  MP_PROBLEMS=""
  local started; started=$(now_ms)
  run_cli_timeout 150 target up "$MP_ENV" --name pa --file mp/peer.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up pa rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  [ "$(mp_value '.data.backend')" = peer ] || mp_add "up result backend=$(mp_value '.data.backend')"
  run_cli_timeout 150 target wait "$MP_ENV" --name pa --text "login:" --timeout 120 --json
  [ "$RC" -eq 0 ] || { fail "no login prompt on the screen rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  MP_LOGIN_S=$(python3 -c "print(round(($(now_ms) - $started) / 1000, 1))")
  run_cli_timeout 60 target status "$MP_ENV" --name pa --json
  [ "$(mp_value '.data.backend')" = peer ] || mp_add "status backend=$(mp_value '.data.backend')"
  [ "$(mp_value '.data.peer.helper_running')" = true ] || mp_add "helper_running=$(mp_value '.data.peer.helper_running')"
  # P1b: a card unless `network: none`; the address is the guest's to ask
  # for, so it is either not there yet or the one address.
  [ "$(mp_value '.data.peer.network.mode')" = ssh ] || mp_add "network=$(jq -cS '.data.peer.network' "$OUT" 2>/dev/null)"
  case "$(mp_value '.data.peer.network.address')" in null|192.168.127.2) ;; *) mp_add "address=$(mp_value '.data.peer.network.address')" ;; esac
  [ "$(mp_value '.data.display_mode')" = graphics ] || mp_add "display_mode=$(mp_value '.data.display_mode')"
  [ -f "$(mp_peer_dir pa)/disk.img" ] || mp_add "no clone at $(mp_peer_dir pa)/disk.img"
  local mode; mode=$(stat -f %Lp "$(mp_peer_dir pa)" 2>/dev/null)
  [ "$mode" = 700 ] || mp_add "the peer directory has mode $mode, expected 700"
  mp_done "login prompt on the screen ${MP_LOGIN_S}s after up; status backend=peer, helper running, network ssh, graphics"
}

# Acceptance 9: a line typed at the login prompt is read back from the
# screen character for character (without the known misreadings; R508 has
# every character, as the guest itself saw it).
r502() {
  mp_need || return 0
  MP_PROBLEMS=""
  run_cli_timeout 60 target input "$MP_ENV" --name pa --type "$MP_OCR_LINE" --json
  [ "$RC" -eq 0 ] || { fail "typing rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  # The recognizer does not read the same picture the same way every time
  # (the cursor blinks, too): up to three readings, one of which must be
  # exact.
  local lines="" reading
  for reading in 1 2 3; do
    sleep 1
    run_cli_timeout 60 target ui "$MP_ENV" --name pa --json
    lines=$(jq -r '.data.lines[]?.text' "$OUT" 2>/dev/null)
    printf '%s\n' "$lines" >"$MP_DIR/out/r502-screen-$reading.txt"
    printf '%s\n' "$lines" | grep -qF -- "$MP_OCR_LINE" && break
  done
  printf '%s\n' "$lines" | grep -qF -- "$MP_OCR_LINE" || mp_add "in three readings the screen did not show [$MP_OCR_LINE]; the last shows: $(printf '%s' "$lines" | tr '\n' '|' | head -c 400)"
  # Leave the prompt empty for what follows.
  run_cli_timeout 30 target input "$MP_ENV" --name pa --key ctrl-u --json >/dev/null 2>&1 || true
  mp_done "typed [$MP_OCR_LINE] and read it back from the screen (reading $reading)"
}

# Acceptance 13, by memory: refused before anything is made, the message
# saying by how much.
r503() {
  mp_need || return 0
  MP_PROBLEMS=""
  run_cli_timeout 60 target up "$MP_ENV" --name pb --file mp/peer-big.yaml --json
  [ "$(mp_code)" = SYSEMBLE_BUDGET_EXCEEDED ] || mp_add "code=$(mp_code), expected SYSEMBLE_BUDGET_EXCEEDED: $(mp_show "$OUT" 300)"
  local message; message=$(jqr '.error.message // empty' "$OUT")
  printf '%s' "$message" | grep -q 'would become' || mp_add "message without how much: $message"
  printf '%s' "$message" | grep -q 'take memory too' || mp_add "message without the note on other programs: $message"
  [ ! -e "$SYSEMBLE_HOME/targets/$MP_ENV/pb" ] || mp_add "a record of pb was made"
  mp_done "memory_mb $MP_BIG_MB refused by memory: ${message:0:160}"
}

# Acceptance 10: the pointer, as the guest's input device reports it.
r504() {
  mp_need || return 0
  if [ "$MP_EV_READY" -ne 1 ]; then skip "R504: the reader copy is not ready: $MP_EV_WHY"; return 0; fi
  MP_PROBLEMS=""
  run_cli_timeout 150 target up "$MP_ENV" --name pe --file mp/peer-ev.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up pe rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  run_cli_timeout 150 target wait "$MP_ENV" --name pe --serial "root@" --timeout 120 --json
  [ "$RC" -eq 0 ] || { fail "no root shell on the serial port rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  mp_call target.input "{\"env\":\"$MP_ENV\",\"name\":\"pe\",\"text\":\"mp-events 20\\n\",\"to\":\"serial\"}"
  run_cli_timeout 60 target wait "$MP_ENV" --name pe --serial "MP-EV-READY" --timeout 30 --json
  [ "$RC" -eq 0 ] || { fail "the reader did not start: $(mp_show "$OUT" 400)"; return 0; }
  local w=1280 h=800 cx=640 cy=400
  run_cli_timeout 120 target input "$MP_ENV" --name pe \
    --pointer "move:0,0" --pointer "move:$((w-1)),0" --pointer "move:0,$((h-1))" \
    --pointer "move:$((w-1)),$((h-1))" --pointer "move:$cx,$cy" \
    --pointer "click:$cx,$cy" --pointer scroll:2 --json
  [ "$RC" -eq 0 ] || { fail "pointer actions rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  run_cli_timeout 60 target wait "$MP_ENV" --name pe --serial "MP-EV-END" --timeout 40 --json
  [ "$RC" -eq 0 ] || mp_add "the reader did not end: $(mp_show "$OUT" 200)"
  run_cli_timeout 30 target serial "$MP_ENV" --name pe --tail 400 --json
  jqr '.data.text // empty' "$OUT" >"$MP_DIR/out/r504-serial.txt"
  local verdict
  verdict=$(python3 "$ROOT/tools/e2e/fixtures/mp/mp-events-check.py" "$MP_DIR/out/r504-serial.txt" "$w" "$h")
  case "$verdict" in OK*) ;; *) mp_add "$verdict" ;; esac
  mp_done "corners, middle, click and wheel as the guest saw them: ${verdict:0:200}"
}

# Acceptance 9, every character: the line typed on the keyboard, as the
# guest's first console received it, reported on the serial console. (The
# markers are written split in the commands, so that the console's echo of
# a command is not taken for its output.)
r508() {
  mp_need || return 0
  if [ "$MP_EV_READY" -ne 1 ]; then skip "R508: needs the reader copy of R504"; return 0; fi
  MP_PROBLEMS=""
  mp_call target.input "{\"env\":\"$MP_ENV\",\"name\":\"pe\",\"text\":\"systemctl stop getty@tty1.service; sleep 1; cat /dev/tty1 > /tmp/typed & P=\$!; echo MP-TTY-RE\\\"\\\"ADY\\n\",\"to\":\"serial\"}"
  run_cli_timeout 60 target wait "$MP_ENV" --name pe --serial "MP-TTY-READY" --timeout 30 --json
  [ "$RC" -eq 0 ] || { fail "the first console was not taken: $(mp_show "$OUT" 400)"; return 0; }
  run_cli_timeout 60 target input "$MP_ENV" --name pe --type "$MP_LINE" --json
  [ "$RC" -eq 0 ] || mp_add "typing rc=$RC $(mp_code)"
  run_cli_timeout 30 target input "$MP_ENV" --name pe --key enter --json
  sleep 1
  mp_call target.input "{\"env\":\"$MP_ENV\",\"name\":\"pe\",\"text\":\"kill \$P; echo MP-TYPED \$(od -An -tx1 /tmp/typed | tr -d ' \\\\n'); echo MP-TYPED-E\\\"\\\"ND\\n\",\"to\":\"serial\"}"
  run_cli_timeout 60 target wait "$MP_ENV" --name pe --serial "MP-TYPED-END" --timeout 30 --json
  run_cli_timeout 30 target serial "$MP_ENV" --name pe --tail 200 --json
  local got want
  got=$(jqr '.data.text // empty' "$OUT" | sed -n 's/^MP-TYPED \([0-9a-f]*\).*/\1/p' | tail -n 1)
  want=$(printf '%s\n' "$MP_LINE" | od -An -tx1 | tr -d ' \n')
  [ -n "$got" ] && [ "$got" = "$want" ] || mp_add "the guest received $got, expected $want ([$MP_LINE] and a line end)"
  mp_done "[$MP_LINE] arrived at the guest's console byte for byte"
}

# Acceptance 13, by number: a third peer target in the workspace.
r505() {
  mp_need || return 0
  if [ "$MP_EV_READY" -ne 1 ]; then skip "R505: needs the second peer target of R504"; return 0; fi
  MP_PROBLEMS=""
  run_cli_timeout 60 target up "$MP_ENV" --name pc --file mp/peer.yaml --json
  [ "$(mp_code)" = SYSEMBLE_BUDGET_EXCEEDED ] || mp_add "code=$(mp_code), expected SYSEMBLE_BUDGET_EXCEEDED: $(mp_show "$OUT" 300)"
  jqr '.error.message // empty' "$OUT" | grep -q 'already has 2 peer targets' || mp_add "message: $(jqr '.error.message' "$OUT")"
  [ ! -e "$SYSEMBLE_HOME/targets/$MP_ENV/pc" ] || mp_add "a record of pc was made"
  mp_done "a third peer target refused by number"
}

# Acceptance 11: stopped and started again, the clone and what was written
# to it stay; removed, the clone is gone. Acceptance 8: the window was
# never on the screen.
r506() {
  mp_need || return 0
  MP_PROBLEMS=""
  local name=pa mark=""
  if [ "$MP_EV_READY" -eq 1 ]; then
    name=pe
    mark="mp-mark-$(python3 -c 'import secrets; print(secrets.token_hex(4))')"
    mp_call target.input "{\"env\":\"$MP_ENV\",\"name\":\"pe\",\"text\":\"echo $mark > /root/mp-mark; sync\\n\",\"to\":\"serial\"}"
    sleep 2
  fi
  run_cli_timeout 90 target down "$MP_ENV" --name "$name" --keep --json
  [ "$RC" -eq 0 ] || mp_add "down --keep rc=$RC $(mp_code)"
  [ -f "$(mp_peer_dir "$name")/disk.img" ] || mp_add "the clone is gone after down --keep"
  grep -q 'display: never shown' "$(mp_peer_dir "$name")/helper.log" 2>/dev/null \
    || mp_add "the helper's log does not say the window was never shown: $(tail -n 3 "$(mp_peer_dir "$name")/helper.log" 2>/dev/null | tr '\n' ' ')"
  run_cli_timeout 150 target up "$MP_ENV" --name "$name" --json
  [ "$RC" -eq 0 ] || { fail "up again rc=$RC $(mp_code): $(mp_show "$OUT" 300)"; return 0; }
  if [ -n "$mark" ]; then
    run_cli_timeout 150 target wait "$MP_ENV" --name pe --serial "root@" --timeout 120 --json
    mp_call target.input "{\"env\":\"$MP_ENV\",\"name\":\"pe\",\"text\":\"cat /root/mp-mark\\n\",\"to\":\"serial\"}"
    run_cli_timeout 40 target wait "$MP_ENV" --name pe --serial "$mark" --timeout 30 --json
    [ "$RC" -eq 0 ] || mp_add "what was written before the stop is not there after: $(mp_show "$OUT" 200)"
  else
    run_cli_timeout 150 target wait "$MP_ENV" --name pa --text "login:" --timeout 120 --json
    [ "$RC" -eq 0 ] || mp_add "no login prompt after starting again"
  fi
  cp "$(mp_peer_dir "$name")/serial.log" "$MP_DIR/out/$name-serial.log" 2>/dev/null || true
  run_cli_timeout 90 target down "$MP_ENV" --name "$name" --json
  [ "$RC" -eq 0 ] || mp_add "down rc=$RC $(mp_code)"
  [ ! -e "$(mp_peer_dir "$name")" ] || mp_add "the peer directory is still there after down"
  mp_done "$name: down --keep kept the clone${mark:+ and $mark}, up again, down removed it; window never shown"
}

# Acceptance 12 (and item 5 on the real host): refused at the parameter
# stage, no job, no evidence.
r507() {
  mp_need || return 0
  MP_PROBLEMS=""
  run_cli_timeout 60 job list --json
  local jobs_before; jobs_before=$(jq '.data.jobs | length' "$OUT" 2>/dev/null)
  local evidence_before; evidence_before=$(find "$SYSEMBLE_HOME/evidence" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l | tr -d ' ')
  run_cli_timeout 60 verify "$MP_ENV" --file mp/check.yaml --json
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "verify code=$(mp_code): $(mp_show "$OUT" 300)"
  jqr '.error.message // empty' "$OUT" | grep -q 'backend: peer' || mp_add "verify message: $(jqr '.error.message' "$OUT")"
  run_cli_timeout 60 check run "$MP_ENV" --file mp/check.yaml --json
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "check run code=$(mp_code): $(mp_show "$OUT" 300)"
  jqr '.error.message // empty' "$OUT" | grep -q 'backend: peer' || mp_add "check run message: $(jqr '.error.message' "$OUT")"
  run_cli_timeout 60 target exec "$MP_ENV" --name pa --json -- true
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "target exec code=$(mp_code)"
  # P1b: pa has no `access.ssh`, so no way in.
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = '{"available":"never","backend":"peer","method":"target.exec","package":null}' ] \
    || mp_add "target exec details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"
  run_cli_timeout 60 job list --json
  [ "$(jq '.data.jobs | length' "$OUT" 2>/dev/null)" = "$jobs_before" ] || mp_add "a job was made: $(mp_show "$OUT" 300)"
  [ "$(find "$SYSEMBLE_HOME/evidence" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l | tr -d ' ')" = "$evidence_before" ] || mp_add "evidence was made"
  mp_done "verify, check run and target exec refused at the parameter stage; no job, no evidence"
}

# P1b (acceptance 14): until the guest has its address from the runtime's
# DHCP, as status says it.
mp_wait_address() { # name seconds
  local deadline=$(( $(date +%s) + $2 ))
  while :; do
    run_cli_timeout 30 target status "$MP_ENV" --name "$1" --json
    [ "$(mp_value '.data.peer.network.address')" = 192.168.127.2 ] && return 0
    [ "$(date +%s)" -ge "$deadline" ] && return 1
    sleep 2
  done
}

mp_need_ssh() {
  mp_need || return 1
  [ "$MP_SSH_READY" -eq 1 ] && return 0
  skip "the SSH copy of R500 is not ready: $MP_SSH_WHY"
  return 1
}

mp_sockets() { find "$SYSEMBLE_HOME/run" -maxdepth 1 -name 'peer-*.sock' 2>/dev/null; }

# A peer target removed, its serial log kept first in out/ for whoever reads
# a failure.
mp_drop() {
  cp "$(mp_peer_dir "$1")/serial.log" "$MP_DIR/out/$1-serial.log" 2>/dev/null || true
  run_cli_timeout 90 target down "$MP_ENV" --name "$1" --json >/dev/null 2>&1 || true
}

# The end of a peer target's serial log, for a failure line.
mp_serial_tail() {
  printf '[serial of %s: %s]' "$1" "$(tail -n 8 "$(mp_peer_dir "$1")/serial.log" 2>/dev/null | tr -d '\r' | tr '\n' '|' | head -c 400)"
}

# Acceptance 14: with a key, the address from DHCP, a command.
r509() {
  mp_need_ssh || return 0
  MP_PROBLEMS=""
  # Room for two: pa goes (pe went in R506).
  mp_drop pa
  local started; started=$(now_ms)
  run_cli_timeout 150 target up "$MP_ENV" --name ps --file mp/peer-ssh.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up ps rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  mp_wait_address ps 120 || { fail "no address from DHCP in 120 s: $(jq -cS '.data.peer' "$OUT" 2>/dev/null) $(mp_serial_tail ps)"; return 0; }
  local address_s; address_s=$(python3 -c "print(round(($(now_ms) - $started) / 1000, 1))")
  # One socket file in run/, for this running peer target, the user's alone.
  local sockets; sockets=$(mp_sockets)
  [ "$(printf '%s\n' "$sockets" | grep -c .)" = 1 ] || mp_add "socket files in run/: $(printf '%s' "$sockets" | tr '\n' ' ')"
  [ "$(stat -f %Lp "$sockets" 2>/dev/null)" = 600 ] || mp_add "the socket file has mode $(stat -f %Lp "$sockets" 2>/dev/null)"
  local deadline=$(( $(date +%s) + 90 )) got=""
  while :; do
    run_cli_timeout 90 target exec "$MP_ENV" --name ps --json -- uname -sm
    [ "$RC" -eq 0 ] && [ "$(mp_value '.data.exit_code')" = 0 ] && break
    [ "$(date +%s)" -ge "$deadline" ] && break
    sleep 3
  done
  [ "$RC" -eq 0 ] || { fail "target exec rc=$RC $(mp_code): $(mp_show "$OUT" 400) $(mp_serial_tail ps)"; return 0; }
  got=$(mp_value '.data.stdout' | tr -d '\n')
  [ "$got" = "Linux aarch64" ] || mp_add "stdout=[$got]"
  # The socket file forwarded into the workspace, in a directory that is the
  # workspace user's alone.
  run_cli_timeout 60 env exec "$MP_ENV" --json -- sh -c 'stat -c %a /tmp/sysemble; ls /tmp/sysemble | grep -c "^peer-.*\.sock$"'
  local seen; seen=$(jqr '.data.stdout // empty' "$OUT" | tr -s ' \n' ' ' | sed 's/^ //; s/ $//')
  [ "$seen" = "700 1" ] || mp_add "the workspace's side: [$seen] (expected the directory 700 and one socket file)"
  mp_done "address 192.168.127.2 ${address_s}s after up; target exec: [$got]"
}

# Acceptance 14: 32 MiB each way, the digests the same on both sides.
r510() {
  mp_need_ssh || return 0
  MP_PROBLEMS=""
  head -c 33554432 /dev/urandom >"$MP_REPO/mp/big.bin"
  local want; want=$(shasum -a 256 "$MP_REPO/mp/big.bin" | awk '{print $1}')
  local started; started=$(now_ms)
  run_cli_timeout 300 target copy "$MP_ENV" --name ps --src mp/big.bin --to /root/big.bin --timeout 240 --json
  [ "$RC" -eq 0 ] || { fail "copy in rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  local in_s; in_s=$(python3 -c "print(round(($(now_ms) - $started) / 1000, 1))")
  [ "$(mp_value '.data.bytes')" = 33554432 ] || mp_add "copy in bytes=$(mp_value '.data.bytes')"
  [ "$(mp_value '.data.sha256')" = "$want" ] || mp_add "copy in sha256=$(mp_value '.data.sha256')"
  run_cli_timeout 90 target exec "$MP_ENV" --name ps --json -- sha256sum /root/big.bin
  [ "$(mp_value '.data.stdout' | awk '{print $1}')" = "$want" ] || mp_add "in the target: $(mp_value '.data.stdout')"
  rm -f "$MP_REPO/mp/back.bin"
  started=$(now_ms)
  run_cli_timeout 300 target copy "$MP_ENV" --name ps --from /root/big.bin --dst mp/back.bin --timeout 240 --json
  [ "$RC" -eq 0 ] || { fail "copy out rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  local out_s; out_s=$(python3 -c "print(round(($(now_ms) - $started) / 1000, 1))")
  [ "$(mp_value '.data.sha256')" = "$want" ] || mp_add "copy out sha256=$(mp_value '.data.sha256')"
  [ "$(shasum -a 256 "$MP_REPO/mp/back.bin" 2>/dev/null | awk '{print $1}')" = "$want" ] || mp_add "the file in the workspace differs"
  rm -f "$MP_REPO/mp/big.bin" "$MP_REPO/mp/back.bin"
  mp_done "32 MiB in ${in_s}s and out ${out_s}s, sha256 ${want:0:12} on both sides"
}

# Acceptance 14: from the guest nothing gets out, and status counts it.
r511() {
  mp_need_ssh || return 0
  MP_PROBLEMS=""
  run_cli_timeout 30 target status "$MP_ENV" --name ps --json
  local out0 gw0; out0=$(mp_value '.data.peer.network.dropped_outbound'); gw0=$(mp_value '.data.peer.network.dropped_to_gateway')
  local tries='for t in 192.168.127.1/80 192.168.127.1/53 1.1.1.1/443 10.0.2.2/22; do timeout 4 bash -c "exec 3<>/dev/tcp/${t}" 2>/dev/null && echo "OPEN $t" || echo "closed $t"; done; getent hosts deb.debian.org >/dev/null && echo "OPEN dns" || echo "closed dns"'
  run_cli_timeout 120 target exec "$MP_ENV" --name ps --timeout 60 --json -- sh -c "$tries"
  [ "$RC" -eq 0 ] || { fail "target exec rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  local said; said=$(mp_value '.data.stdout')
  printf '%s' "$said" | grep -q OPEN && mp_add "got out: $(printf '%s' "$said" | grep OPEN | tr '\n' ' ')"
  [ "$(printf '%s\n' "$said" | grep -c '^closed')" = 5 ] || mp_add "answers: $(printf '%s' "$said" | tr '\n' '|')"
  run_cli_timeout 30 target status "$MP_ENV" --name ps --json
  local out1 gw1; out1=$(mp_value '.data.peer.network.dropped_outbound'); gw1=$(mp_value '.data.peer.network.dropped_to_gateway')
  [ "$out1" -gt "$out0" ] 2>/dev/null || mp_add "dropped_outbound $out0 -> $out1"
  [ "$gw1" -gt "$gw0" ] 2>/dev/null || mp_add "dropped_to_gateway $gw0 -> $gw1"
  mp_done "gateway ports, an address elsewhere and a name all closed; dropped_outbound $out0->$out1, dropped_to_gateway $gw0->$gw1"
}

# Acceptance 14 (revision 2): in with a password, the same image.
r512() {
  mp_need_ssh || return 0
  MP_PROBLEMS=""
  run_cli_timeout 150 target up "$MP_ENV" --name pw --file mp/peer-pw.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up pw rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  # Whatever happens below, pw goes again: R513 needs the room.
  mp_wait_address pw 120 || { fail "no address from DHCP in 120 s"; mp_drop pw; return 0; }
  local deadline=$(( $(date +%s) + 90 ))
  while :; do
    run_cli_timeout 90 target exec "$MP_ENV" --name pw --json -- id -un
    [ "$RC" -eq 0 ] && break
    [ "$(date +%s)" -ge "$deadline" ] && break
    sleep 3
  done
  [ "$RC" -eq 0 ] || { fail "target exec rc=$RC $(mp_code): $(mp_show "$OUT" 400) $(mp_serial_tail pw)"; mp_drop pw; return 0; }
  [ "$(mp_value '.data.stdout' | tr -d '\n')" = mp ] || mp_add "id -un=[$(mp_value '.data.stdout')]"
  # A file each way, as the account with the password.
  head -c 1048576 /dev/urandom >"$MP_REPO/mp/pw.bin"
  local want; want=$(shasum -a 256 "$MP_REPO/mp/pw.bin" | awk '{print $1}')
  run_cli_timeout 120 target copy "$MP_ENV" --name pw --src mp/pw.bin --to /home/mp/pw.bin --json
  [ "$RC" -eq 0 ] && [ "$(mp_value '.data.sha256')" = "$want" ] || mp_add "copy in rc=$RC $(mp_code) sha256=$(mp_value '.data.sha256')"
  rm -f "$MP_REPO/mp/pw-back.bin"
  run_cli_timeout 120 target copy "$MP_ENV" --name pw --from /home/mp/pw.bin --dst mp/pw-back.bin --json
  [ "$RC" -eq 0 ] && [ "$(shasum -a 256 "$MP_REPO/mp/pw-back.bin" 2>/dev/null | awk '{print $1}')" = "$want" ] \
    || mp_add "copy out rc=$RC $(mp_code)"
  rm -f "$MP_REPO/mp/pw.bin" "$MP_REPO/mp/pw-back.bin"
  # The password is in no record or log of the runtime's (the definition it
  # keeps, `target.yaml`, owner-only, is where it is read from, as for an
  # emulated target; the disk is the guest's).
  local found
  found=$(grep -rlF --exclude=target.yaml --exclude=disk.img --exclude='*.fd' --exclude='*.png' -- "$MP_PASSWORD" \
    "$SYSEMBLE_HOME/oplog" "$SYSEMBLE_HOME/targets" "$SYSEMBLE_HOME/run" "$HOST_LOG" 2>/dev/null | head -n 3 | tr '\n' ' ')
  [ -z "$found" ] || mp_add "the password is in: $found"
  cp "$(mp_peer_dir pw)/serial.log" "$MP_DIR/out/pw-serial.log" 2>/dev/null || true
  run_cli_timeout 90 target down "$MP_ENV" --name pw --json >/dev/null 2>&1 || mp_add "down pw rc=$RC"
  # A wrong password does not get in.
  run_cli_timeout 150 target up "$MP_ENV" --name pw --file mp/peer-pw-wrong.yaml --json
  if [ "$RC" -eq 0 ] && mp_wait_address pw 120; then
    sleep 10
    run_cli_timeout 90 target exec "$MP_ENV" --name pw --json -- id -un
    [ "$RC" -ne 0 ] || mp_add "a wrong password got in: $(mp_show "$OUT" 200)"
    local refused; refused=$(mp_code)
  else
    mp_add "up with the wrong password rc=$RC"
  fi
  cp "$(mp_peer_dir pw)/serial.log" "$MP_DIR/out/pw-wrong-serial.log" 2>/dev/null || true
  run_cli_timeout 90 target down "$MP_ENV" --name pw --json >/dev/null 2>&1 || true
  mp_done "as mp with the password: a command, 1 MiB each way; the password in no record; a wrong one refused (${refused:-?})"
}

# Acceptance 14: `network: none` has no way in, and no socket file.
r513() {
  mp_need_ssh || return 0
  MP_PROBLEMS=""
  run_cli_timeout 150 target up "$MP_ENV" --name pn --file mp/peer-none.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up pn rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  run_cli_timeout 30 target status "$MP_ENV" --name pn --json
  [ "$(jq -cS '.data.peer.network' "$OUT" 2>/dev/null)" = "$(printf '%s' '{"mode":"none","address":null,"dropped_outbound":0,"dropped_to_gateway":0}' | jq -cS .)" ] \
    || mp_add "network=$(jq -cS '.data.peer.network' "$OUT" 2>/dev/null)"
  run_cli_timeout 60 target exec "$MP_ENV" --name pn --json -- true
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "exec code=$(mp_code)"
  [ "$(jqr '.error.message // empty' "$OUT")" = "this target has no way in or out" ] || mp_add "message=$(jqr '.error.message' "$OUT")"
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = '{"available":"never","backend":"peer","method":"target.exec","package":null}' ] \
    || mp_add "details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"
  # ps still has its socket file; pn has none.
  [ "$(mp_sockets | grep -c .)" = 1 ] || mp_add "socket files: $(mp_sockets | tr '\n' ' ')"
  mp_drop pn
  mp_drop ps
  [ -z "$(mp_sockets)" ] || mp_add "a socket file is left after both went down: $(mp_sockets | tr '\n' ' ')"
  mp_done "network none: no card, exec refused for good, no socket file; none left at the end"
}

# Field test 1 (FT1-4): a stopped workspace still answers target.status from
# the record, and says that the answer is the record's last state.
r514() {
  mp_need_ssh || return 0
  MP_PROBLEMS=""
  run_cli_timeout 150 target up "$MP_ENV" --name pk --file mp/peer-none.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up pk rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  run_cli_timeout 90 target down "$MP_ENV" --name pk --keep --json
  [ "$RC" -eq 0 ] || { fail "target down --keep pk rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  run_cli_timeout 120 env down "$MP_ENV" --json
  [ "$RC" -eq 0 ] || { fail "env down rc=$RC: $(mp_show "$OUT" 400)"; return 0; }
  run_cli_timeout 30 target status "$MP_ENV" --name pk --json
  [ "$RC" -eq 0 ] || { fail "target status in a stopped workspace rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  [ "$(mp_value '.data.state')" = stopped ] || mp_add "state=$(mp_value '.data.state')"
  [ "$(jq -c '.data.stages' "$OUT" 2>/dev/null)" = "[]" ] || mp_add "stages=$(jq -c '.data.stages' "$OUT" 2>/dev/null)"
  [ "$(mp_value '.data.access')" = null ] || mp_add "access=$(mp_value '.data.access')"
  [ "$(mp_value '.data.last_frame_at')" = null ] || mp_add "last_frame_at=$(mp_value '.data.last_frame_at')"
  [ "$(jq -r '.data.warnings | length' "$OUT" 2>/dev/null)" = 1 ] || mp_add "warnings=$(jq -c '.data.warnings' "$OUT" 2>/dev/null)"
  # The workspace is needed again for R515.
  run_cli_timeout 330 env up --name "$MP_ENV" --repo "$MP_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] || mp_add "env up again rc=$RC: $(mp_show "$OUT" 200)"
  mp_done "target.status in a stopped workspace: stopped, no stages, access and last frame empty, with a warning"
}

# Field test 1 (FT1-3): target.up --file on a stopped target names both ways.
r515() {
  mp_need_ssh || return 0
  MP_PROBLEMS=""
  run_cli_timeout 60 target list "$MP_ENV" --json
  local state
  state=$(jq -r '.data.targets[]? | select(.name == "pk") | .state' "$OUT" 2>/dev/null | head -n 1)
  if [ "$state" != "stopped" ]; then
    if [ -n "$state" ]; then
      run_cli_timeout 90 target down "$MP_ENV" --name pk --json >/dev/null 2>&1 || true
    fi
    run_cli_timeout 150 target up "$MP_ENV" --name pk --file mp/peer-none.yaml --json
    [ "$RC" -eq 0 ] || { fail "target up pk rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
    run_cli_timeout 90 target down "$MP_ENV" --name pk --keep --json
    [ "$RC" -eq 0 ] || { fail "target down --keep pk rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  fi
  run_cli_timeout 60 target up "$MP_ENV" --name pk --file mp/peer-none.yaml --json
  [ "$(mp_code)" = SYSEMBLE_BUSY ] || { fail "target up --file on a stopped target: code=$(mp_code) $(mp_show "$OUT" 300)"; return 0; }
  local message next
  message=$(jqr '.error.message // empty' "$OUT")
  next=$(jqr '.error.next // empty' "$OUT")
  printf '%s' "$message" | grep -qF 'target up' || mp_add "message has no target up: $message"
  printf '%s' "$message" | grep -qF 'target down' || mp_add "message has no target down: $message"
  printf '%s' "$message" | grep -qF '不带 `file`' || mp_add "message does not say without file: $message"
  printf '%s' "$next" | grep -qF 'target up' || mp_add "next has no target up: $next"
  printf '%s' "$next" | grep -qF 'target down' || mp_add "next has no target down: $next"
  printf '%s' "$next" | grep -qF '不带 `file`' || mp_add "next does not say without file: $next"
  printf '%s' "$next" | grep -qF "sysemble target up $MP_ENV --name pk" || mp_add "next has no plain target up command: $next"
  mp_done "target up --file on a stopped target: BUSY names target up without file and target down to replace it"
}

mp_check() {
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP))
  check "$@"
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

mp_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,MP,*|*,R5[0-9][0-9],*) return 0 ;;
  esac
  return 1
}

mp_segment_run() {
  mp_wanted || return 0
  printf '\n--- MP segment (peer targets 0025, first package P1a and P1b) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  local started; started=$(now_ms)
  r500
  printf '     %-4s took %s s\n' R500 "$(( ($(now_ms) - started) / 1000 ))"
  mp_check R501 "peer target up to its login prompt" r501
  mp_check R502 "typing read back from the screen" r502
  mp_check R503 "memory budget refusal" r503
  mp_check R504 "pointer as the guest sees it" r504
  mp_check R508 "every character as the guest received it" r508
  mp_check R505 "third peer target refused" r505
  mp_check R506 "stop, start again, remove" r506
  mp_check R507 "verdicts and exec refused" r507
  mp_check R509 "in over SSH with a key" r509
  mp_check R510 "32 MiB each way" r510
  mp_check R511 "nothing gets out" r511
  mp_check R512 "in over SSH with a password" r512
  mp_check R513 "network none" r513
  mp_check R514 "target status for a stopped workspace" r514
  mp_check R515 "target up --file on a stopped target" r515
  mp_end
}
