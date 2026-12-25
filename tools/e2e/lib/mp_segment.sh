# The MP segment of runtime_real.sh: peer targets, first package (design
# 0025, docs/plan/MP-contract.md): P1a acceptance 8-13, checks R500-R508;
# P1b acceptance 14, checks R509-R513; field test 1 checks R514-R515. The
# second package (design 0025 as amended, docs/plan/MP2-contract.md) adds
# checks R516-R522: the peer verdict, its fixture, gc, the budget, power
# cuts and the fixed cost.
# Sourced after the MH segment.
#
# A peer target runs on the host beside the workspace.  Its image is a
# distribution's cloud image for the host's processor: fetched and converted
# inside the workspace (the host downloads nothing), then kept by digest in the
# e2e cache so a later run takes it from there.  SYSEMBLE_E2E_PEER_DISK names a
# raw disk to take instead (engine/vm/linux/tests/target/make-disk.sh makes one
# out of the workspace image); R500 says so.  A second copy gets, inside the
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
MP_VERDICT_READY=0
MP_VERDICT_WHY=""
MP_PASSWORD=""
MP_LOGIN_S=""
# Acceptance 9 (revision 1) has two halves, kept apart: R508 is the
# evidence that every character arrives, R502 that the screen can be read.
# What R508 types and the guest itself reports: capitals, digits and every
# shifted symbol of the contract.
MP_LINE='Ab1 XYZ !@#$%^&*()_+{}|:"<>?~'
# What R502 types at the login prompt and reads back from the screen: the
# symbols the recognizer reads on this console font, each apart from the next.
# Measured on macOS 27.3.1 (2026-12-25, MP contract revision 5): run together,
# `:">?` comes back as Vietnamese letters, at any enlargement and with every
# recognizer revision; apart they are read. Not in the line because they are
# misread: ! @ $ % { } | ~ and Z. Which characters arrive is R508's.
MP_OCR_LINE='Ab1 XY &()_+ : " > ?'
MP_URL_BASE=https://cloud.debian.org/images/cloud/trixie/latest
MP_IMAGE_NAME=debian-13-generic-$DEBIAN_ARCH

mp_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
mp_add() { MP_PROBLEMS="$MP_PROBLEMS $*;"; }
mp_done() {
  if [ -n "$MP_PROBLEMS" ]; then mp_keep_failure_logs "$ID"; fi
  if [ -z "$MP_PROBLEMS" ]; then pass "$1"; else fail "$MP_PROBLEMS"; fi
}

# On a failure, leave what explains it in the evidence directory: every
# peer's serial and helper log, the runtime's runner logs, the latest job's
# own output, and the last CLI answer.
mp_keep_failure_logs() {
  local id=${1:-${ID:-unknown}}
  local dest="$TMP/evidence/failure-$id"
  mkdir -p "$dest" 2>/dev/null || return 0
  [ -n "${OUT:-}" ] && [ -f "$OUT" ] && cp "$OUT" "$dest/cli.out" 2>/dev/null
  [ -n "${ERR:-}" ] && [ -f "$ERR" ] && cp "$ERR" "$dest/cli.err" 2>/dev/null
  local d tag
  for d in "$SYSEMBLE_HOME"/targets/"$MP_ENV"/*/peer; do
    [ -d "$d" ] || continue
    tag=$(basename "$(dirname "$d")")
    cp "$d/serial.log" "$dest/$tag-serial.log" 2>/dev/null
    cp "$d/helper.log" "$dest/$tag-helper.log" 2>/dev/null
    cp "$d/peer.json" "$dest/$tag-peer.json" 2>/dev/null
  done
  for d in "$SYSEMBLE_HOME"/runners/*/peer; do
    [ -d "$d" ] || continue
    tag=$(basename "$(dirname "$d")")
    cp "$d/serial.log" "$dest/runner-$tag-serial.log" 2>/dev/null
    cp "$d/helper.log" "$dest/runner-$tag-helper.log" 2>/dev/null
    cp "$d/peer.json" "$dest/runner-$tag-peer.json" 2>/dev/null
    cp "$(dirname "$d")/state.json" "$dest/runner-$tag-state.json" 2>/dev/null
  done
  local job
  job=$(ls -td "$SYSEMBLE_HOME"/jobs/* 2>/dev/null | head -n 1 | sed 's#.*/##')
  if [ -n "$job" ]; then
    cp "$SYSEMBLE_HOME/jobs/$job/stdout.log" "$dest/job-$job.stdout.log" 2>/dev/null
    cp "$SYSEMBLE_HOME/jobs/$job/stderr.log" "$dest/job-$job.stderr.log" 2>/dev/null
  fi
  return 0
}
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
  if [ -n "${SYSEMBLE_E2E_PEER_DISK:-}" ]; then
    clone_file "$SYSEMBLE_E2E_PEER_DISK" "$MP_REPO/mp/debian.raw" || { MP_WHY="cannot copy the disk given"; return 1; }
    MP_RAW_SHA=$($SHA256 "$MP_REPO/mp/debian.raw" | awk '{print $1}')
    MP_HOW="NOT that image: the disk SYSEMBLE_E2E_PEER_DISK names"
    return 0
  fi
  if [ -f "$raw" ] && [ -f "$meta" ]; then
    local want got
    want=$(jq -r '.raw_sha256 // empty' "$meta" 2>/dev/null)
    got=$($SHA256 "$raw" | awk '{print $1}')
    if [ -n "$want" ] && [ "$want" = "$got" ]; then
      clone_file "$raw" "$MP_REPO/mp/debian.raw" \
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
  MP_RAW_SHA=$($SHA256 "$MP_REPO/mp/debian.raw" | awk '{print $1}')
  rm -f "$MP_REPO/mp/fetch.sh" "$MP_REPO/mp/SHA512SUMS"
  MP_HOW="fetched in the workspace"
  # Keeping it is for the next run; this one goes on without.
  if mkdir -p "$MP_CACHE" 2>"$MP_DIR/out/cache.err" \
    && clone_file "$MP_REPO/mp/debian.raw" "$raw.partial" 2>>"$MP_DIR/out/cache.err" \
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
  clone_file "$MP_REPO/mp/debian.raw" "$MP_REPO/mp/debian-ev.raw" 2>/dev/null || { MP_EV_WHY="cannot copy the image"; return 1; }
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
  clone_file "$MP_REPO/mp/debian.raw" "$MP_REPO/mp/debian-ssh.raw" 2>/dev/null || { MP_SSH_WHY="cannot copy the image"; return 1; }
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

# The boot service of the verdict fixture: write the interface names first
# (sorted), carry the S35 counter service, say a login line so the boot
# stage can be seen exactly, and signal when SSH can answer on a card.
mp_verdict_service() {
  cat >"$MP_REPO/mp/mp-verdict-boot.sh" <<'BOOT'
#!/bin/sh
set -u
count=/var/lib/s35/count
console=/dev/hvc0

nics=$(ls /sys/class/net 2>/dev/null | LC_ALL=C sort | tr '\n' ' ')
nics=${nics% }
printf 'NICS: %s\n' "$nics" >"$console"

n=0
if [ -f "$count" ] && [ -s "$count" ]; then
    if [ "$(tail -c 1 "$count" | od -An -tu1 | tr -d ' \n')" = 10 ]; then
        last=$(tail -n 1 "$count")
    else
        last=$(head -n -1 "$count" | tail -n 1)
    fi
    case "$last" in
        ''|*[!0-9]*) n=0 ;;
        *) n=$last ;;
    esac
fi

printf 'SEQ-LAST %s\n' "$n" >"$console"
printf 'localhost login:\n' >"$console"

(
    i=0
    while [ "$i" -lt 180 ]; do
        if ip -4 -o addr show 2>/dev/null | grep -q '192.168.127.2' \
            && systemctl is-active --quiet ssh; then
            printf 'MP-SSH-READY\n' >"$console"
            break
        fi
        i=$((i + 1))
        sleep 1
    done
) &
exec /opt/s35/seq-writer.sh "$count" "$console"
BOOT
  cat >"$MP_REPO/mp/mp-verdict-seq.service" <<'UNIT'
[Unit]
Description=MP verdict fixture boot service
ConditionPathExists=/opt/s35/seq-writer.sh
After=local-fs.target dev-hvc0.device

[Service]
Type=simple
ExecStart=/bin/sh /opt/s35/mp-verdict-boot.sh
Restart=no
KillMode=process

[Install]
WantedBy=multi-user.target
UNIT
}

# Put the verdict fixture image in the workspace's repository once: boot
# the SSH copy, install the boot service and the sequence writer, power
# off, keep the disk and copy it to mp/verdict.raw.
mp_prepare_verdict() {
  MP_VERDICT_WHY=""
  [ "$MP_SSH_READY" -eq 1 ] || {
    MP_VERDICT_WHY="the SSH copy is not ready: $MP_SSH_WHY"
    return 1
  }
  cp "$ROOT/tools/e2e/fixtures/seq-writer.sh" "$MP_REPO/mp/seq-writer.sh" \
    || { MP_VERDICT_WHY="cannot copy seq-writer.sh"; return 1; }
  mp_verdict_service

  run_cli_timeout 150 target up "$MP_ENV" --name pv --file mp/peer-ssh.yaml --json
  [ "$RC" -eq 0 ] || {
    MP_VERDICT_WHY="target up pv rc=$RC $(mp_code): $(mp_show "$OUT" 400)"
    mp_drop pv
    return 1
  }
  if ! mp_wait_address pv 120; then
    MP_VERDICT_WHY="no address from DHCP in 120 s: $(mp_show "$OUT" 400)"
    mp_drop pv
    return 1
  fi
  local deadline=$(( $(date +%s) + 150 )) ready=0
  while :; do
    run_cli_timeout 60 target exec "$MP_ENV" --name pv --json -- true
    if [ "$RC" -eq 0 ] && [ "$(mp_value '.data.exit_code')" = 0 ]; then ready=1; break; fi
    [ "$(date +%s)" -ge "$deadline" ] && break
    sleep 2
  done
  [ "$ready" -eq 1 ] || {
    MP_VERDICT_WHY="target exec pv never became ready: $(mp_show "$OUT" 400)"
    mp_drop pv
    return 1
  }

  local step
  step="mkdir -p /opt/s35"
  run_cli_timeout 120 target exec "$MP_ENV" --name pv --json -- sh -c "$step"
  [ "$RC" -eq 0 ] || { MP_VERDICT_WHY="mkdir /opt/s35 failed: $(mp_show "$OUT" 300)"; mp_drop pv; return 1; }
  for step in seq-writer.sh mp-verdict-boot.sh mp-verdict-seq.service; do
    case "$step" in
      seq-writer.sh) local to=/opt/s35/seq-writer.sh ;;
      mp-verdict-boot.sh) to=/opt/s35/mp-verdict-boot.sh ;;
      mp-verdict-seq.service) to=/etc/systemd/system/mp-verdict-seq.service ;;
    esac
    run_cli_timeout 120 target copy "$MP_ENV" --name pv --src "mp/$step" \
      --to "$to" --timeout 60 --json
    if [ "$RC" -ne 0 ]; then
      MP_VERDICT_WHY="copying $step failed rc=$RC: $(mp_show "$OUT" 300)"
      mp_drop pv
      return 1
    fi
  done
  run_cli_timeout 120 target exec "$MP_ENV" --name pv --json -- sh -c \
    'chmod 0755 /opt/s35/seq-writer.sh /opt/s35/mp-verdict-boot.sh && mkdir -p /var/lib/s35 && systemctl daemon-reload && systemctl enable mp-verdict-seq.service'
  if [ "$RC" -ne 0 ] || [ "$(mp_value '.data.exit_code')" != 0 ]; then
    MP_VERDICT_WHY="installing the boot service failed: $(mp_show "$OUT" 300)"
    mp_drop pv
    return 1
  fi
  run_cli_timeout 60 target exec "$MP_ENV" --name pv --json -- sync
  [ "$RC" -eq 0 ] || { MP_VERDICT_WHY="sync in the guest failed: $(mp_show "$OUT" 300)"; mp_drop pv; return 1; }

  run_cli_timeout 60 target exec "$MP_ENV" --name pv --timeout 30 --json -- poweroff
  [ "$RC" -eq 0 ] || { MP_VERDICT_WHY="guest poweroff request failed: $(mp_show "$OUT" 300)"; mp_drop pv; return 1; }
  deadline=$(( $(date +%s) + 120 ))
  local state=""
  while :; do
    run_cli_timeout 30 target status "$MP_ENV" --name pv --json
    state=$(mp_value '.data.state')
    [ "$state" = stopped ] && break
    [ "$(date +%s)" -ge "$deadline" ] && break
    sleep 1
  done
  [ "$state" = stopped ] || {
    MP_VERDICT_WHY="the guest did not stop after poweroff (state=${state:-?}): $(mp_show "$OUT" 300)"
    mp_drop pv
    return 1
  }
  run_cli_timeout 90 target down "$MP_ENV" --name pv --keep --json
  [ "$RC" -eq 0 ] || { MP_VERDICT_WHY="target down --keep pv failed: $(mp_show "$OUT" 300)"; mp_drop pv; return 1; }
  clone_file "$(mp_peer_dir pv)/disk.img" "$MP_REPO/mp/verdict.raw" 2>/dev/null \
    || { MP_VERDICT_WHY="cannot copy the prepared disk into the repository"; mp_drop pv; return 1; }
  mp_drop pv
  mp_clear_workspace_sockets
  MP_VERDICT_READY=1
  return 0
}

# Target definitions for the verdict fixture: with SSH (the self-test's
# three steps), without it (the sealed verdict sees no card), and a small
# one for the three-machines check.
mp_verdict_definitions() {
  cat >"$MP_REPO/mp/peer-verdict.yaml" <<EOF
apiVersion: sysemble.dev/target/v1
image: mp/verdict.raw
arch: $GUEST_ARCH
backend: peer
cpus: 2
memory_mb: 2048
EOF
  sed 's/memory_mb: 2048/memory_mb: 1024/' "$MP_REPO/mp/peer-verdict.yaml" >"$MP_REPO/mp/peer-verdict-small.yaml"
  { cat "$MP_REPO/mp/peer-verdict.yaml"; printf 'network: ssh\naccess:\n  ssh:\n    user: root\n    key: mp/id\n'; } >"$MP_REPO/mp/peer-verdict-ssh.yaml"
  # The check every verdict-side check uses; R500 writes it so a rerun can
  # name only the following check ids.
  cat >"$MP_REPO/mp/check-vverdict.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
steps:
  - boot: {}
  - wait: {serial: "SEQ-START"}
  - assert: {serial: "NICS: lo"}
  - assert: {stage: login}
EOF
  sed 's/NICS: lo"/NICS: no card"/' "$MP_REPO/mp/check-vverdict.yaml" >"$MP_REPO/mp/check-vverdict-fail.yaml"
}

mp_definitions() {
  cat >"$MP_REPO/mp/peer.yaml" <<EOF
apiVersion: sysemble.dev/target/v1
image: mp/debian.raw
arch: $GUEST_ARCH
backend: peer
cpus: 2
memory_mb: 2048
EOF
  sed 's#mp/debian.raw#mp/debian-ev.raw#' "$MP_REPO/mp/peer.yaml" >"$MP_REPO/mp/peer-ev.yaml"
  # More memory than the host's budget has left beside the workspace and
  # one peer target (60% of the host's memory).
  local host_mb budget_mb
  host_mb=$(host_memory_mb)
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
  if ! mp_material; then fail "the image of a peer target: ${MP_WHY:-unknown}"; return 0; fi
  if mp_prepare_ev; then MP_EV_READY=1; fi
  if mp_prepare_ssh; then MP_SSH_READY=1; fi
  mp_definitions
  mp_verdict_definitions
  if mp_prepare_verdict; then MP_VERDICT_READY=1; fi
  MP_READY=1
  local ev="ready"; [ "$MP_EV_READY" -eq 1 ] || ev="not ready ($MP_EV_WHY)"
  local ssh="ready"; [ "$MP_SSH_READY" -eq 1 ] || ssh="not ready ($MP_SSH_WHY)"
  local verdict="ready"; [ "$MP_VERDICT_READY" -eq 1 ] || verdict="not ready ($MP_VERDICT_WHY)"
  pass "image $MP_IMAGE_NAME ($MP_HOW, raw sha256 ${MP_RAW_SHA:0:12}); $MP_ENV ready; reader copy $ev; SSH copy $ssh; verdict fixture $verdict"
}

# The login prompt: on the screen where text is read off it, else on the serial
# console, which has one too.
if [ "$HOST_READS_SCREENS" -eq 1 ]; then
  MP_PROMPT_ON="on the screen"
  mp_wait_prompt() { run_cli_timeout 150 target wait "$MP_ENV" --name "$1" --text "login:" --timeout 120 --json; }
else
  MP_PROMPT_ON="on the serial console"
  mp_wait_prompt() { run_cli_timeout 150 target wait "$MP_ENV" --name "$1" --serial "login:" --timeout 120 --json; }
fi

# Acceptance 8: up, the login prompt, and what status says.
r501() {
  mp_need || return 0
  MP_PROBLEMS=""
  local started; started=$(now_ms)
  run_cli_timeout 150 target up "$MP_ENV" --name pa --file mp/peer.yaml --json
  [ "$RC" -eq 0 ] || { fail "target up pa rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  [ "$(mp_value '.data.backend')" = peer ] || mp_add "up result backend=$(mp_value '.data.backend')"
  mp_wait_prompt pa
  [ "$RC" -eq 0 ] || { fail "no login prompt $MP_PROMPT_ON rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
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
  local mode; mode=$(file_mode "$(mp_peer_dir pa)" 2>/dev/null)
  [ "$mode" = 700 ] || mp_add "the peer directory has mode $mode, expected 700"
  mp_done "login prompt $MP_PROMPT_ON ${MP_LOGIN_S}s after up; status backend=peer, helper running, network ssh, graphics"
}

# Where nothing reads the screen: a picture of it is there all the same and
# changes with what is typed, and a check that waits for text on it is refused
# by both entries before anything starts, not failed.
mp_no_reading() {
  local before after method said
  run_cli_timeout 60 target ui "$MP_ENV" --name pa --json
  before=$(mp_value '.data.frame.digest // empty')
  [ -n "$before" ] || mp_add "no picture of the screen: $(mp_show "$OUT" 300)"
  run_cli_timeout 60 target input "$MP_ENV" --name pa --type "$MP_OCR_LINE" --json
  [ "$RC" -eq 0 ] || mp_add "typing rc=$RC $(mp_code)"
  sleep 1
  run_cli_timeout 60 target ui "$MP_ENV" --name pa --json
  after=$(mp_value '.data.frame.digest // empty')
  [ -n "$after" ] && [ "$after" != "$before" ] || mp_add "the picture did not change with what was typed: $(mp_show "$OUT" 300)"
  run_cli_timeout 30 target input "$MP_ENV" --name pa --key ctrl-u --json >/dev/null 2>&1 || true
  printf 'apiVersion: sysemble.dev/check/v1\ntarget: mp/peer.yaml\nsteps:\n  - boot: {}\n  - wait: {text: "login:"}\n' >"$MP_REPO/mp/check-reads.yaml"
  for method in "check run" verify; do
    run_cli_timeout 60 $method "$MP_ENV" --file mp/check-reads.yaml --json
    said=$(jq -cS '[.error.code, .error.details.available, .error.details.step]' "$OUT" 2>/dev/null)
    [ "$said" = '["SYSEMBLE_INVALID_ARGUMENT","later",2]' ] || mp_add "$method of a check that waits for text on the screen: $said $(mp_show "$OUT" 200)"
  done
  mp_done "nothing reads the screen here: its picture changed with [$MP_OCR_LINE], and a check that waits for text on it is refused (R508 has every character)"
}

# Whether the login prompt's line, as it was read, ends in a lit cursor.
mp_cursor_lit() { printf '%s\n' "$1" | grep -q 'login:.*_$'; }

# Acceptance 9: a line typed at the login prompt is read back from the
# screen character for character (without the known misreadings; R508 has
# every character, as the guest itself saw it).
r502() {
  mp_need || return 0
  MP_PROBLEMS=""
  if [ "$HOST_READS_SCREENS" -eq 0 ]; then mp_no_reading; return 0; fi
  run_cli_timeout 60 target input "$MP_ENV" --name pa --type "$MP_OCR_LINE" --json
  [ "$RC" -eq 0 ] || { fail "typing rc=$RC $(mp_code): $(mp_show "$OUT" 400)"; return 0; }
  # One of three readings must be exact. A picture with the cursor in it does
  # not count: whenever the cursor stands lit after the line, the recognizer
  # reads the `+` as `*` (measured, MP contract revision 5), and it blinks.
  local lines="" reading=0 counted=0
  while [ "$counted" -lt 3 ] && [ "$reading" -lt 12 ]; do
    reading=$((reading + 1))
    sleep 0.7
    run_cli_timeout 60 target ui "$MP_ENV" --name pa --json
    lines=$(jq -r '.data.lines[]?.text' "$OUT" 2>/dev/null)
    printf '%s\n' "$lines" >"$MP_DIR/out/r502-screen-$reading.txt"
    printf '%s\n' "$lines" | grep -qF -- "$MP_OCR_LINE" && break
    mp_cursor_lit "$lines" || counted=$((counted + 1))
  done
  printf '%s\n' "$lines" | grep -qF -- "$MP_OCR_LINE" || mp_add "in $reading readings, $counted of them without the cursor, the screen did not show [$MP_OCR_LINE]; the last shows: $(printf '%s' "$lines" | tr '\n' '|' | head -c 400)"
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
  [ "$HOST_WINDOWS" -eq 0 ] || grep -q 'display: never shown' "$(mp_peer_dir "$name")/helper.log" 2>/dev/null \
    || mp_add "the helper's log does not say the window was never shown: $(tail -n 3 "$(mp_peer_dir "$name")/helper.log" 2>/dev/null | tr '\n' ' ')"
  run_cli_timeout 150 target up "$MP_ENV" --name "$name" --json
  [ "$RC" -eq 0 ] || { fail "up again rc=$RC $(mp_code): $(mp_show "$OUT" 300)"; return 0; }
  if [ -n "$mark" ]; then
    run_cli_timeout 150 target wait "$MP_ENV" --name pe --serial "root@" --timeout 120 --json
    mp_call target.input "{\"env\":\"$MP_ENV\",\"name\":\"pe\",\"text\":\"cat /root/mp-mark\\n\",\"to\":\"serial\"}"
    run_cli_timeout 40 target wait "$MP_ENV" --name pe --serial "$mark" --timeout 30 --json
    [ "$RC" -eq 0 ] || mp_add "what was written before the stop is not there after: $(mp_show "$OUT" 200)"
  else
    mp_wait_prompt pa
    [ "$RC" -eq 0 ] || mp_add "no login prompt after starting again"
  fi
  cp "$(mp_peer_dir "$name")/serial.log" "$MP_DIR/out/$name-serial.log" 2>/dev/null || true
  run_cli_timeout 90 target down "$MP_ENV" --name "$name" --json
  [ "$RC" -eq 0 ] || mp_add "down rc=$RC $(mp_code)"
  [ ! -e "$(mp_peer_dir "$name")" ] || mp_add "the peer directory is still there after down"
  mp_done "$name: down --keep kept the clone${mark:+ and $mark}, up again, down removed it$([ "$HOST_WINDOWS" -eq 0 ] || printf '; window never shown')"
}

# The gates after the second package: a bisection and a verdict with a
# baseline keep the first package's exact refusal; a check with `assert
# text` (both entries) and one with a sealed `assert exec` answer with the
# new refusal table. All are refused at the parameter stage: no job, no
# evidence.
r507() {
  mp_need || return 0
  MP_PROBLEMS=""
  run_cli_timeout 60 job list --json
  local jobs_before; jobs_before=$(jq '.data.jobs | length' "$OUT" 2>/dev/null)
  local evidence_before; evidence_before=$(find "$SYSEMBLE_HOME/evidence" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l | tr -d ' ')
  local old_message='verdicts on a `backend: peer` target are not there yet'
  local old_next='make the verdict with an `emulated` target, or wait for a later version'
  local old_details='{"available":"later","backend":"peer","package":null}'

  # The first package's refusal for a verdict with a baseline and for a
  # bisection, word for word.
  run_cli_timeout 60 verify "$MP_ENV" --file mp/check.yaml --baseline minimal --json
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "baseline verify code=$(mp_code): $(mp_show "$OUT" 300)"
  [ "$(jqr '.error.message // empty' "$OUT")" = "$old_message" ] || mp_add "baseline verify message: $(jqr '.error.message' "$OUT")"
  [ "$(jqr '.error.next // empty' "$OUT")" = "$old_next" ] || mp_add "baseline verify next: $(jqr '.error.next' "$OUT")"
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = "$old_details" ] \
    || mp_add "baseline verify details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"

  local madegit=0
  if [ ! -d "$MP_REPO/.git" ]; then mkdir -p "$MP_REPO/.git" && madegit=1; fi
  run_cli_timeout 60 bisect "$MP_ENV" --good a --bad b --build true --file mp/check.yaml --json
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "bisect code=$(mp_code): $(mp_show "$OUT" 300)"
  [ "$(jqr '.error.message // empty' "$OUT")" = "$old_message" ] || mp_add "bisect message: $(jqr '.error.message' "$OUT")"
  [ "$(jqr '.error.next // empty' "$OUT")" = "$old_next" ] || mp_add "bisect next: $(jqr '.error.next' "$OUT")"
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = "$old_details" ] \
    || mp_add "bisect details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"
  [ "$madegit" -eq 1 ] && rmdir "$MP_REPO/.git" 2>/dev/null

  cat >"$MP_REPO/mp/check-vtext.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer.yaml
steps:
  - boot: {}
  - assert: {text: "on screen"}
EOF
  run_cli_timeout 60 check run "$MP_ENV" --file mp/check-vtext.yaml --json
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "check.run assert text code=$(mp_code): $(mp_show "$OUT" 300)"
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = '{"available":"never","backend":"peer","method":"check.run","package":null,"step":2}' ] \
    || mp_add "check.run assert text details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"
  run_cli_timeout 60 verify "$MP_ENV" --file mp/check-vtext.yaml --json
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "verify.run assert text code=$(mp_code): $(mp_show "$OUT" 300)"
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = '{"available":"never","backend":"peer","method":"verify.run","package":null,"step":2}' ] \
    || mp_add "verify.run assert text details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"

  cat >"$MP_REPO/mp/check-vexec.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer.yaml
steps:
  - boot: {}
  - assert: {exec: "true"}
EOF
  run_cli_timeout 60 verify "$MP_ENV" --file mp/check-vexec.yaml --json
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "verify.run assert exec code=$(mp_code): $(mp_show "$OUT" 300)"
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = '{"available":"never","backend":"peer","method":"verify.run","package":null,"step":2}' ] \
    || mp_add "verify.run assert exec details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"
  [ "$(jqr '.error.message // empty' "$OUT")" = '这台被测机没有进出的通道' ] \
    || mp_add "verify.run assert exec message=$(jqr '.error.message' "$OUT")"

  run_cli_timeout 60 target exec "$MP_ENV" --name pa --json -- true
  [ "$(mp_code)" = SYSEMBLE_INVALID_ARGUMENT ] || mp_add "target exec code=$(mp_code)"
  # P1b: pa has no `access.ssh`, so no way in.
  [ "$(jq -cS '.error.details' "$OUT" 2>/dev/null)" = '{"available":"never","backend":"peer","method":"target.exec","package":null}' ] \
    || mp_add "target exec details=$(jq -cS '.error.details' "$OUT" 2>/dev/null)"
  run_cli_timeout 60 job list --json
  [ "$(jq '.data.jobs | length' "$OUT" 2>/dev/null)" = "$jobs_before" ] || mp_add "a job was made: $(mp_show "$OUT" 300)"
  [ "$(find "$SYSEMBLE_HOME/evidence" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l | tr -d ' ')" = "$evidence_before" ] || mp_add "evidence was made"
  mp_done "bisect and baseline verdict keep the old refusal; assert text in both entries and a sealed assert exec without a way in answer with the table; no job, no evidence"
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

mp_need_verdict() {
  mp_need || return 1
  [ "$MP_VERDICT_READY" -eq 1 ] && return 0
  skip "the verdict fixture image of R500 is not ready: $MP_VERDICT_WHY"
  return 1
}

# Remove every target record the workspace has, so a check starts from a
# clean roster. A previous check's self-test target or stopped target is
# cleared the same way target down always clears one.
mp_clear_targets() {
  run_cli_timeout 60 target list "$MP_ENV" --json
  local name
  for name in $(jq -r '.data.targets[]?.name' "$OUT" 2>/dev/null); do
    mp_drop "$name"
  done
  mp_clear_workspace_sockets
  return 0
}

# The workspace-side socket files of peer reaches can outlive the target
# that owned them (the host's run/ sockets are the network forwarder's and
# are gone with it). Once no target is left, remove them from the workspace
# so the next check starts with the one socket its own target makes.
mp_clear_workspace_sockets() {
  run_cli_timeout 30 env exec "$MP_ENV" --json -- sh -c \
    'rm -f /tmp/sysemble/peer-*.sock 2>/dev/null || true' >/dev/null 2>&1 || true
}

# In run/, or, where that makes too long a path, in the user's short directory
# under a mark of this home (K16).
mp_sockets() {
  local mark
  mark=$(printf '%s' "$(cd "$SYSEMBLE_HOME" && pwd -P)" | $SHA256 | cut -c1-8)
  find "$SYSEMBLE_HOME/run" -maxdepth 1 -name 'peer-*.sock' 2>/dev/null
  find "/tmp/sysemble-$(id -u)" -maxdepth 1 -name "peer-$mark-*.sock" 2>/dev/null
}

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
  # One socket file, for this running peer target, the user's alone.
  local sockets; sockets=$(mp_sockets)
  [ "$(printf '%s\n' "$sockets" | grep -c .)" = 1 ] || mp_add "socket files: $(printf '%s' "$sockets" | tr '\n' ' ')"
  [ "$(file_mode "$sockets" 2>/dev/null)" = 600 ] || mp_add "the socket file has mode $(file_mode "$sockets" 2>/dev/null)"
  local deadline=$(( $(date +%s) + 90 )) got=""
  while :; do
    run_cli_timeout 90 target exec "$MP_ENV" --name ps --json -- uname -sm
    [ "$RC" -eq 0 ] && [ "$(mp_value '.data.exit_code')" = 0 ] && break
    [ "$(date +%s)" -ge "$deadline" ] && break
    sleep 3
  done
  [ "$RC" -eq 0 ] || { fail "target exec rc=$RC $(mp_code): $(mp_show "$OUT" 400) $(mp_serial_tail ps)"; return 0; }
  got=$(mp_value '.data.stdout' | tr -d '\n')
  [ "$got" = "Linux $GUEST_ARCH" ] || mp_add "stdout=[$got]"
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
  local want; want=$($SHA256 "$MP_REPO/mp/big.bin" | awk '{print $1}')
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
  [ "$($SHA256 "$MP_REPO/mp/back.bin" 2>/dev/null | awk '{print $1}')" = "$want" ] || mp_add "the file in the workspace differs"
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
  local want; want=$($SHA256 "$MP_REPO/mp/pw.bin" | awk '{print $1}')
  run_cli_timeout 120 target copy "$MP_ENV" --name pw --src mp/pw.bin --to /home/mp/pw.bin --json
  [ "$RC" -eq 0 ] && [ "$(mp_value '.data.sha256')" = "$want" ] || mp_add "copy in rc=$RC $(mp_code) sha256=$(mp_value '.data.sha256')"
  rm -f "$MP_REPO/mp/pw-back.bin"
  run_cli_timeout 120 target copy "$MP_ENV" --name pw --from /home/mp/pw.bin --dst mp/pw-back.bin --json
  [ "$RC" -eq 0 ] && [ "$($SHA256 "$MP_REPO/mp/pw-back.bin" 2>/dev/null | awk '{print $1}')" = "$want" ] \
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

# Poll a host job's stdout for a progress line. The job's own exit is not a
# match: it is reported as a failure to see the line.
mp_wait_progress() { # job text seconds
  local job=$1 text=$2 deadline=$(( $(date +%s) + ${3:-300} ))
  while :; do
    run_cli_timeout 30 job logs --tail 200 "$job" --json
    local said; said=$(jqr '.data.stdout // empty' "$OUT")
    case "$said" in
      *"$text"*) [ "$RC" -eq 0 ] && return 0 ;;
    esac
    [ "$(date +%s)" -ge "$deadline" ] && return 1
    run_cli_timeout 30 job status "$job" --json
    case "$(jqr '.data.state // empty' "$OUT")" in
      succeeded|failed|cancelled|interrupted) return 1 ;;
    esac
    sleep 0.5
  done
}

# P2a: the peer target's self-test, through the same check/v1 executor as
# an emulated target: a pass and, with only the serial expectation changed,
# a fail.
r516() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-vself.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
steps:
  - boot: {}
  - wait: {serial: "SEQ-START"}
  - assert: {serial: "NICS:"}
  - assert: {stage: login}
EOF
  sed 's/serial: "NICS:"/serial: "NICS: no-such-line"/' "$MP_REPO/mp/check-vself.yaml" >"$MP_REPO/mp/check-vself-fail.yaml"

  run_cli_timeout 300 check run "$MP_ENV" --file mp/check-vself.yaml --wait=240 --json
  [ "$RC" -eq 0 ] || mp_add "the passing self-test rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "pass" and ([.data.result.runs[0].steps[].verdict] == ["pass","pass","pass","pass"])' "$OUT" >/dev/null 2>&1 \
    || mp_add "the passing self-test: $(jq -c '{state:.data.state,verdict:.data.result.verdict,steps:[.data.result.runs[0].steps[]?|.kind+":"+.verdict]}' "$OUT" 2>/dev/null | head -c 300)"
  mp_drop main

  run_cli_timeout 300 check run "$MP_ENV" --file mp/check-vself-fail.yaml --wait=240 --json
  [ "$RC" -eq 1 ] || mp_add "the failing self-test rc=$RC, expected 1"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "fail" and .data.result.runs[0].steps[2].verdict == "fail" and .data.result.runs[0].steps[3].verdict == "inconclusive" and .data.result.runs[0].steps[3].reason == "not_run"' "$OUT" >/dev/null 2>&1 \
    || mp_add "the failing self-test: $(jq -c '{state:.data.state,verdict:.data.result.verdict,steps:[.data.result.runs[0].steps[]?|.kind+":"+.verdict+"/"+(.reason // "-")]}' "$OUT" 2>/dev/null | head -c 300)"
  mp_done "self-test: boot, wait serial, assert serial and assert stage passed; the same check with its serial text changed failed at that assert"
  mp_drop main
}

# P2a: the self-test's three SSH steps on a peer target that has
# `network: ssh` and `access.ssh`: copy, assert exec and assert file_sha256.
r517() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  printf 'mp verdict ssh copy\n' >"$MP_REPO/mp/ssh-copy.txt"
  local want
  want=$($SHA256 "$MP_REPO/mp/ssh-copy.txt" | awk '{print $1}')
  cat >"$MP_REPO/mp/check-vssh.yaml" <<EOF
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict-ssh.yaml
steps:
  - boot: {}
  - wait: {serial: "MP-SSH-READY", timeout: 180}
  - copy: {to: /tmp/mp-verdict-copy.txt, src: mp/ssh-copy.txt}
  - assert: {exec: "cat /tmp/mp-verdict-copy.txt", expect_stdout: "mp verdict ssh copy"}
  - assert: {file_sha256: {path: /tmp/mp-verdict-copy.txt, sha256: "$want"}}
EOF
  run_cli_timeout 300 check run "$MP_ENV" --file mp/check-vssh.yaml --wait=240 --json
  [ "$RC" -eq 0 ] || mp_add "the SSH self-test rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "pass" and ([.data.result.runs[0].steps[].verdict] | all(. == "pass"))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the SSH self-test: $(jq -c '{state:.data.state,verdict:.data.result.verdict,steps:[.data.result.runs[0].steps[]?|.kind+":"+.verdict]}' "$OUT" 2>/dev/null | head -c 300)"
  mp_done "self-test on network ssh with access.ssh: copy, assert exec and assert file_sha256 all passed"
  mp_drop main
}

# P2a: a sealed verdict on the peer fixture: pass, then the same check with
# its one serial line changed fails; both leave verifiable evidence. The
# pass evidence is a virtualized manifest with every machine field.
r518() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-vverdict.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
steps:
  - boot: {}
  - wait: {serial: "SEQ-START"}
  - assert: {serial: "NICS: lo"}
  - assert: {stage: login}
EOF
  sed 's/NICS: lo"/NICS: no card"/' "$MP_REPO/mp/check-vverdict.yaml" >"$MP_REPO/mp/check-vverdict-fail.yaml"
  local hv helper_sha
  hv=$(host_version)
  helper_sha=$($SHA256 "$HELPER" | awk '{print $1}')

  run_cli_timeout 420 verify "$MP_ENV" --file mp/check-vverdict.yaml --wait=360 --json
  local ev_pass; ev_pass=$(mp_value '.data.result.evidence')
  [ "$RC" -eq 0 ] || mp_add "the passing verdict rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "pass" and (.data.result.evidence | test("^e[1-9][0-9]*$"))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the passing verdict: $(jq -c '{state:.data.state,verdict:.data.result.verdict,evidence:.data.result.evidence}' "$OUT" 2>/dev/null | head -c 300)"

  if [ -n "$ev_pass" ]; then
    run_cli_timeout 60 evidence show "$ev_pass" --json
    [ "$RC" -eq 0 ] || mp_add "evidence show $ev_pass rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
    local reader=none
    [ "$HOST_READS_SCREENS" -eq 0 ] || reader="host text recognition, $HOST_SYSTEM "
    if ! jq -e --arg hv "$hv" --arg sha "$helper_sha" --arg os "$HOST_SYSTEM" --arg arch "$GUEST_ARCH" \
      --arg disk "$PEER_DISK" --arg keyboard "$PEER_KEYBOARD" --arg boot "$PEER_BOOT" --arg reader "$reader" '
      . as $r | $r.data.manifest as $m |
      ($m.environment == "virtualized")
      and ($m | has("machine")) and ($m.machine != null)
      and ($m.machine | (has("helper") and has("host") and has("arch") and has("cpus")
          and has("memory_mb") and has("display") and has("devices") and has("boot") and has("recognizer")))
      and ($m.machine.helper | (has("version") and has("sha256")))
      and ($m.machine.host | (has("os") and has("version") and has("build")))
      and ($m.machine.display | (has("width") and has("height")))
      and ($m.machine.devices | (has("disk") and has("keyboard") and has("pointer") and has("serial") and has("network")))
      and ($m.machine.helper.sha256 == $sha)
      and ($m.machine.host.os == $os)
      and ($m.machine.host.version == $hv)
      and (($m.machine.host.build | length) > 0)
      and ($m.machine.arch == $arch)
      and ($m.machine.cpus == 2)
      and ($m.machine.memory_mb == 2048)
      and ($m.machine.display == {"width": 1280, "height": 800})
      and ($m.machine.devices == {"disk": $disk, "keyboard": $keyboard,
          "pointer": "usb", "serial": "virtio-console", "network": null})
      and ($m.machine.boot | test($boot))
      and ($m.machine.recognizer | startswith($reader))
      and (($m.inputs | has("base_image") | not)
           and ($m.inputs | has("base_image_sha256") | not)
           and ($m.inputs | has("emulator") | not))
    ' "$OUT" >/dev/null 2>&1; then
      mp_add "the virtualized manifest is missing a machine field or an input exception: $(jq -c '.data.manifest.machine // .data.manifest' "$OUT" 2>/dev/null | head -c 500)"
    fi
    local nics
    nics=$(grep -ah '^NICS:' "$SYSEMBLE_HOME/evidence/$ev_pass"/serial/*.log 2>/dev/null | tr -d '\r' | sort -u)
    [ "$nics" = "NICS: lo" ] || mp_add "the verdict serial's NIC line is [$nics], expected [NICS: lo]"
    run_cli_timeout 120 evidence verify "$ev_pass" --json
    [ "$RC" -eq 0 ] || mp_add "evidence verify $ev_pass rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  else
    mp_add "the passing verdict has no evidence id"
  fi

  run_cli_timeout 420 verify "$MP_ENV" --file mp/check-vverdict-fail.yaml --wait=360 --json
  local ev_fail; ev_fail=$(mp_value '.data.result.evidence')
  [ "$RC" -eq 1 ] || mp_add "the failing verdict rc=$RC, expected 1"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "fail" and (.data.result.evidence | test("^e[1-9][0-9]*$"))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the failing verdict: $(jq -c '{state:.data.state,verdict:.data.result.verdict,evidence:.data.result.evidence}' "$OUT" 2>/dev/null | head -c 300)"
  if [ -n "$ev_pass" ] && [ -n "$ev_fail" ]; then
    run_cli_timeout 120 evidence verify --json
    [ "$RC" -eq 0 ] || mp_add "evidence verify after both verdicts rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
    jq -e --arg a "$ev_pass" --arg b "$ev_fail" '(.data.checked | index($a)) != null and (.data.checked | index($b)) != null' "$OUT" >/dev/null 2>&1 \
      || mp_add "evidence verify did not check both $ev_pass and $ev_fail: $(mp_show "$OUT" 200)"
  fi
  [ -z "$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)" ] || mp_add "a verdict runner is left: $(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | tr '\n' ' ')"
  mp_done "sealed peer verdict: one pass and one fail from the same check, both with evidence; virtualized manifest, complete machine, host version $hv and NIC line only lo"
}

# P2a: a repeat: 2 sealed verdict is not touched by gc while its runner is
# alive; both executions leave their own record; the runner directory and
# its helper are gone at the end.
r519() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-vrepeat.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
repeat: 2
steps:
  - boot: {}
  - wait: {serial: "SEQ-START"}
  - assert: {serial: "NICS: lo"}
  - assert: {stage: login}
EOF
  run_cli_timeout 30 verify "$MP_ENV" --file mp/check-vrepeat.yaml --json
  local job; job=$(mp_value '.data.job')
  if [ "$RC" -ne 0 ] || [ -z "$job" ]; then
    mp_add "the repeat verdict did not start: rc=$RC $(mp_code) $(mp_show "$OUT" 300)"
    mp_done "a repeat 2 verdict could not be started"
    return 0
  fi
  if ! mp_wait_progress "$job" "verdict machine ready" 300; then
    mp_add "the repeat verdict never said verdict machine ready: $(mp_show "$OUT" 300)"
    run_cli_timeout 60 job cancel "$job" --json >/dev/null 2>&1 || true
    run_cli_timeout 90 job wait --timeout 60 "$job" --json >/dev/null 2>&1 || true
    mp_done "a repeat 2 verdict never reached verdict machine ready"
    return 0
  fi

  local runner="" d rid=""
  for d in "$SYSEMBLE_HOME"/runners/*; do
    [ -d "$d" ] && runner=$d
  done
  [ -n "$runner" ] && rid=$(basename "$runner")
  if [ -n "$rid" ]; then
    [ -f "$runner/state.json" ] || mp_add "the verdict runner has no state.json"
    run_cli_timeout 60 gc --dry-run --json
    [ "$RC" -eq 0 ] || mp_add "gc --dry-run during a verdict rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
    jq -e --arg rid "$rid" '[.data.removed[]? | select((.id == $rid) or ((.path // "") | contains($rid)))] | length == 0' "$OUT" >/dev/null 2>&1 \
      || mp_add "gc --dry-run listed the running verdict runner $rid: $(mp_show "$OUT" 300)"
    [ -d "$runner" ] || mp_add "gc --dry-run removed the verdict runner directory $rid"
    run_cli_timeout 60 gc --json
    [ "$RC" -eq 0 ] || mp_add "gc during a verdict rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
    jq -e --arg rid "$rid" '[.data.removed[]? | select((.id == $rid) or ((.path // "") | contains($rid)))] | length == 0' "$OUT" >/dev/null 2>&1 \
      || mp_add "gc removed the running verdict runner $rid: $(mp_show "$OUT" 300)"
    [ -d "$runner" ] || mp_add "gc removed the verdict runner directory $rid"
  else
    mp_add "no verdict runner directory was under $SYSEMBLE_HOME/runners while the verdict was ready"
  fi

  run_cli_timeout 900 job wait --timeout 800 "$job" --json
  local ev; ev=$(mp_value '.data.result.evidence')
  [ "$RC" -eq 0 ] || mp_add "the repeat verdict rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "pass" and (.data.result.runs | length) == 2 and .data.result.tally.pass == 2' "$OUT" >/dev/null 2>&1 \
    || mp_add "the repeat verdict: $(jq -c '{state:.data.state,verdict:.data.result.verdict,runs:(.data.result.runs|length),tally:.data.result.tally}' "$OUT" 2>/dev/null)"

  if [ -n "$ev" ]; then
    run_cli_timeout 60 evidence show "$ev" --json
    jq -e '.data.manifest.runs | length == 2 and ([.[].verdict] == ["pass","pass"])' "$OUT" >/dev/null 2>&1 \
      || mp_add "evidence $ev does not record two passing runs: $(jq -c '[.data.manifest.runs[]? | {run, verdict}]' "$OUT" 2>/dev/null)"
    d="$SYSEMBLE_HOME/evidence/$ev"
    [ -d "$d/serial/run-1" ] && [ -d "$d/serial/run-2" ] \
      || mp_add "evidence $ev has no serial record for both executions"
    run_cli_timeout 120 evidence verify "$ev" --json
    [ "$RC" -eq 0 ] || mp_add "evidence verify $ev rc=$RC $(mp_code)"
  else
    mp_add "the repeat verdict has no evidence id"
  fi

  local i=0
  while [ -n "$runner" ] && [ -e "$runner" ] && [ "$i" -lt 100 ]; do
    sleep 0.1
    i=$((i + 1))
  done
  if [ -n "$runner" ] && [ -e "$runner" ]; then
    mp_add "the verdict runner directory is still there after the job: $runner"
  fi
  if pgrep -f 'sysemble-vm serve --mode target' >/dev/null 2>&1; then
    mp_add "a peer target helper is still running after the repeat verdict"
  fi
  mp_done "repeat 2 verdict: gc left the live runner alone, both runs have records in one evidence, the runner directory and helper are gone"
}

# P2a: two peer targets in the workspace do not stop a sealed verdict, and
# a verdict under way makes env.diff return BUSY.
r520() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  local name
  for name in va vb; do
    run_cli_timeout 150 target up "$MP_ENV" --name "$name" --file mp/peer-verdict-small.yaml --json
    [ "$RC" -eq 0 ] || mp_add "target up $name rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
    run_cli_timeout 150 target wait "$MP_ENV" --name "$name" --serial "SEQ-START" --timeout 120 --json
    [ "$RC" -eq 0 ] || mp_add "target wait $name rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  done
  run_cli_timeout 60 target list "$MP_ENV" --json
  [ "$(jq -r '[.data.targets[]?.name] | sort | join(",")' "$OUT" 2>/dev/null)" = "va,vb" ] \
    || mp_add "the two peer targets are not in target.list: $(mp_show "$OUT" 300)"
  [ "$(jq -r '[.data.targets[]? | select(.state == "running")] | length' "$OUT" 2>/dev/null)" = 2 ] \
    || mp_add "the two peer targets are not both running: $(mp_show "$OUT" 300)"

  run_cli_timeout 420 verify "$MP_ENV" --file mp/check-vverdict.yaml --wait=360 --json
  [ "$RC" -eq 0 ] || mp_add "the verdict with two peer targets rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  jq -e '.data.result.verdict == "pass" and (.data.result.evidence | test("^e[1-9][0-9]*$"))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the verdict with two peer targets: $(jq -c '{state:.data.state,verdict:.data.result.verdict}' "$OUT" 2>/dev/null)"

  cat >"$MP_REPO/mp/check-vhold.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
steps:
  - boot: {}
  - wait: {serial: "SEQ-START"}
  - wait: {serial: "NEVER-SEEN-BY-A-PEER-VERDICT", timeout: 120}
EOF
  run_cli_timeout 30 verify "$MP_ENV" --file mp/check-vhold.yaml --json
  local job; job=$(mp_value '.data.job')
  if [ "$RC" -ne 0 ] || [ -z "$job" ]; then
    mp_add "the held verdict did not start: rc=$RC $(mp_code) $(mp_show "$OUT" 300)"
  elif mp_wait_progress "$job" "verdict machine ready" 300; then
    run_cli_timeout 60 env diff "$MP_ENV" --json
    local diff_job; diff_job=$(mp_value '.data.job')
    if [ -n "$diff_job" ]; then
      run_cli_timeout 60 job wait --timeout 30 "$diff_job" --json
      run_cli_timeout 60 job status "$diff_job" --json
      [ "$(mp_value '.data.state')" = failed ] && [ "$(mp_value '.data.error.code')" = SYSEMBLE_BUSY ] \
        || mp_add "env diff during a peer verdict: $(jq -c '{state:.data.state,error:.data.error}' "$OUT" 2>/dev/null | head -c 300)"
    else
      [ "$(mp_code)" = SYSEMBLE_BUSY ] \
        || mp_add "env diff during a peer verdict: code=$(mp_code), expected SYSEMBLE_BUSY: $(mp_show "$OUT" 300)"
    fi
    run_cli_timeout 60 job cancel "$job" --json >/dev/null 2>&1 || true
    run_cli_timeout 120 job wait --timeout 90 "$job" --json >/dev/null 2>&1 || true
  else
    mp_add "the held verdict never said verdict machine ready: $(mp_show "$OUT" 300)"
    run_cli_timeout 60 job cancel "$job" --json >/dev/null 2>&1 || true
  fi
  mp_clear_targets
  mp_done "with two peer targets running a sealed verdict passed; while a verdict was ready env diff returned SYSEMBLE_BUSY"
}

# P2a: a power cut in the peer self-test and in a sealed peer verdict: after
# the boot the serial SEQ-LAST is the last SEQ-SYNCED the writer reported
# before the cut.
r521() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-vpower.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
steps:
  - boot: {}
  - wait: {serial: "SEQ-START"}
  - fault: {power_cut: {when_serial: "SEQ-SYNCED 100"}}
  - boot: {}
  - wait: {serial: "SEQ-LAST 100", timeout: 120}
  - assert: {serial: "SEQ-LAST 100"}
EOF
  run_cli_timeout 360 check run "$MP_ENV" --file mp/check-vpower.yaml --wait=300 --json
  [ "$RC" -eq 0 ] || mp_add "the power-cut self-test rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "pass" and ([.data.result.runs[0].steps[].verdict] | all(. == "pass"))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the power-cut self-test: $(jq -c '{state:.data.state,verdict:.data.result.verdict,steps:[.data.result.runs[0].steps[]?|.kind+":"+.verdict]}' "$OUT" 2>/dev/null | head -c 300)"
  mp_drop main

  run_cli_timeout 480 verify "$MP_ENV" --file mp/check-vpower.yaml --wait=420 --json
  local ev; ev=$(mp_value '.data.result.evidence')
  [ "$RC" -eq 0 ] || mp_add "the power-cut verdict rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  jq -e '.data.state == "succeeded" and .data.result.verdict == "pass" and (.data.result.evidence | test("^e[1-9][0-9]*$"))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the power-cut verdict: $(jq -c '{state:.data.state,verdict:.data.result.verdict,evidence:.data.result.evidence}' "$OUT" 2>/dev/null)"
  if [ -n "$ev" ]; then
    local d="$SYSEMBLE_HOME/evidence/$ev" r n
    if [ -f "$d/serial/boot-1.log" ] && [ -f "$d/serial/boot-2.log" ]; then
      r=$(grep -ao 'SEQ-SYNCED [0-9][0-9]*' "$d/serial/boot-1.log" | tail -n 1 | awk '{print $2}')
      n=$(grep -ao 'SEQ-LAST [0-9][0-9]*' "$d/serial/boot-2.log" | head -n 1 | awk '{print $2}')
      [ -n "$r" ] && [ "$n" = "$r" ] \
        || mp_add "after the power cut SEQ-LAST [$n] is not the last SEQ-SYNCED [$r] before it"
    else
      mp_add "the power-cut verdict evidence has no serial logs of two boots"
    fi
    run_cli_timeout 120 evidence verify "$ev" --json
    [ "$RC" -eq 0 ] || mp_add "evidence verify $ev rc=$RC $(mp_code)"
  else
    mp_add "the power-cut verdict has no evidence id"
  fi
  mp_done "power cut in the self-test and the sealed verdict: the next boot's SEQ-LAST equals the last SEQ-SYNCED before the cut"
}

# P2a: the fixed cost of one sealed peer verdict, from task start to the
# first step and from the last step to evidence registration. It also
# prints the to-first-step part, where the input take and the clone are.
r522() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  run_cli_timeout 30 verify "$MP_ENV" --file mp/check-vverdict.yaml --json
  local ev job; job=$(mp_value '.data.job')
  if [ "$RC" -ne 0 ] || [ -z "$job" ]; then
    mp_add "the timing verdict did not start: rc=$RC $(mp_code) $(mp_show "$OUT" 300)"
    mp_done "the timing verdict could not be started"
    return 0
  fi
  local seen_input="" seen_save="" seen_ready=""
  if mp_wait_progress "$job" "input mp/verdict.raw:" 300; then seen_input=$(now_ms); fi
  if mp_wait_progress "$job" "save point " 300; then seen_save=$(now_ms); fi
  if mp_wait_progress "$job" "verdict machine ready" 300; then seen_ready=$(now_ms); fi
  [ -n "$seen_input" ] || mp_add "the timing verdict never showed the input line"
  [ -n "$seen_save" ] || mp_add "the timing verdict never showed the save point"
  [ -n "$seen_ready" ] || mp_add "the timing verdict never showed verdict machine ready"
  run_cli_timeout 600 job wait --timeout 540 "$job" --json
  [ "$RC" -eq 0 ] || mp_add "the timing verdict rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  ev=$(mp_value '.data.result.evidence')
  [ -n "$ev" ] && [ -n "$job" ] || mp_add "the timing verdict has no evidence id or job id"
  cp "$OUT" "$MP_DIR/out/r522-verdict.json" 2>/dev/null
  run_cli_timeout 60 job status "$job" --json
  cp "$OUT" "$MP_DIR/out/r522-job.json" 2>/dev/null
  if [ -n "$ev" ]; then
    run_cli_timeout 60 evidence show "$ev" --json
    cp "$OUT" "$MP_DIR/out/r522-evidence.json" 2>/dev/null
  fi
  local parts total before after take checkpoint clone fixed_before
  parts=$(python3 - "$MP_DIR/out/r522-job.json" "$MP_DIR/out/r522-evidence.json" "$seen_input" "$seen_save" "$seen_ready" <<'PY'
import json, sys
from datetime import datetime
def moment(s):
    return datetime.fromisoformat(s.replace("Z", "+00:00"))
try:
    job = json.load(open(sys.argv[1], encoding="utf-8"))["data"]
    manifest = json.load(open(sys.argv[2], encoding="utf-8"))["data"]["manifest"]
    steps = [s for r in job["result"]["runs"] for s in r["steps"] if s.get("started_at")]
    before = (moment(steps[0]["started_at"]) - moment(job["started_at"])).total_seconds()
    after = (moment(manifest["created_at"]) - moment(steps[-1]["finished_at"])).total_seconds()
    seen_input = int(sys.argv[3]) if len(sys.argv) > 3 and sys.argv[3] else 0
    seen_save = int(sys.argv[4]) if len(sys.argv) > 4 and sys.argv[4] else 0
    seen_ready = int(sys.argv[5]) if len(sys.argv) > 5 and sys.argv[5] else 0
    start_ms = 1000 * moment(job["started_at"]).timestamp()
    take = checkpoint = clone = None
    if seen_input:
        take = (seen_input - start_ms) / 1000
    if seen_input and seen_save:
        checkpoint = (seen_save - seen_input) / 1000
    if seen_save and seen_ready:
        clone = (seen_ready - seen_save) / 1000
    fixed_before = before - (take or 0) - (clone or 0)
    # The observation of a printed line is a few milliseconds late; the
    # parts can therefore add up to a hair more than the whole.
    if fixed_before < 0:
        fixed_before = 0.0
    def val(x):
        return "-" if x is None else f"{x:.1f}"
    print(f"{before:.1f} {after:.1f} {fixed_before:.1f} {fixed_before + after:.1f} "
          f"{val(take)} {val(checkpoint)} {val(clone)}")
except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
    print(f"cannot work out the fixed cost: {error!r}", file=sys.stderr)
    raise SystemExit(1)
PY
)
  if [ -z "$parts" ]; then
    mp_add "the fixed cost could not be worked out from the job, step and manifest timestamps"
  else
    set -- $parts
    before=$1; after=$2; fixed_before=$3; total=$4; take=$5; checkpoint=$6; clone=$7
    python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) >= 0 and float(sys.argv[2]) >= 0 else 1)' "$before" "$after" \
      || mp_add "the fixed-cost timestamps are out of order: before=$before after=$after"
    python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) <= 30 else 1)' "$total" \
      || mp_add "the fixed cost is $total s (before $fixed_before after removing input and clone, after $after), over the 30 s target"
    if [ "$take" != "-" ] && [ "$clone" != "-" ]; then
      python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) >= 0 and float(sys.argv[2]) >= 0 else 1)' "$take" "$clone" \
        || mp_add "the observed input-take or clone time is negative: $take $clone"
    fi
  fi
  mp_done "fixed cost ${total:-?} s (before first step excluding input/clone ${fixed_before:-?} s, last step to evidence ${after:-?} s; target 30); input take ${take:-?} s, checkpoint ${checkpoint:-?} s, clone ${clone:-?} s (observed; raw before first step ${before:-?} s)"
}

mp_wait_no_peer_helper() { # [seconds]
  local deadline=$(( $(date +%s) + ${1:-15} ))
  while pgrep -f 'sysemble-vm serve --mode target' >/dev/null 2>&1; do
    [ "$(date +%s)" -ge "$deadline" ] && return 1
    sleep 0.1
  done
  return 0
}

# P2a: kill the testhost with SIGKILL while a sealed verdict sits at
# `verdict machine ready`.  The next start must remove the runner directory,
# leave no peer helper and mark the job interrupted.
r523() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-vkill.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
steps:
  - boot: {}
  - wait: {serial: "NEVER-SEEN-BY-A-PEER-VERDICT", timeout: 120}
EOF
  run_cli_timeout 30 verify "$MP_ENV" --file mp/check-vkill.yaml --json
  local job; job=$(mp_value '.data.job')
  if [ "$RC" -ne 0 ] || [ -z "$job" ]; then
    mp_add "the kill-runtime verdict did not start: rc=$RC $(mp_code) $(mp_show "$OUT" 300)"
    mp_done "the kill-runtime verdict could not be started"
    return 0
  fi
  if ! mp_wait_progress "$job" "verdict machine ready" 300; then
    mp_add "the kill-runtime verdict never said verdict machine ready: $(mp_show "$OUT" 300)"
    run_cli_timeout 60 job cancel "$job" --json >/dev/null 2>&1 || true
    run_cli_timeout 90 job wait --timeout 60 "$job" --json >/dev/null 2>&1 || true
    mp_done "the kill-runtime verdict never reached verdict machine ready"
    return 0
  fi

  local runner="" d
  for d in "$SYSEMBLE_HOME"/runners/*; do
    [ -d "$d" ] && runner=$d
  done
  [ -n "$runner" ] || mp_add "no verdict runner directory was there before the runtime was killed"
  pgrep -f 'sysemble-vm serve --mode target' >/dev/null 2>&1 \
    || mp_add "no peer target helper was running before the runtime was killed"

  local old=$HOST_PID
  kill -9 "$old" 2>/dev/null || true
  wait "$old" 2>/dev/null || true
  HOST_PID=""
  mp_wait_no_peer_helper 15 || mp_add "the peer target helper survived the runtime kill -9 for 15s"
  if ! host_start 1; then
    mp_add "the testhost did not start again after the kill -9"
    mp_done "the testhost would not restart after the kill -9"
    return 0
  fi

  [ -n "$runner" ] && [ ! -e "$runner" ] \
    || mp_add "the killed verdict's runner directory was not removed by recovery: ${runner:-missing}"
  [ -z "$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)" ] \
    || mp_add "recovery left directories in runners/: $(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | tr '\n' ' ')"
  mp_wait_no_peer_helper 15 || mp_add "a peer target helper is still running after the runtime restarted"

  run_cli_timeout 60 job status "$job" --json
  jq -e '.data.state == "interrupted"' "$OUT" >/dev/null 2>&1 \
    || mp_add "the killed verdict was not marked interrupted: $(jq -c '{state:.data.state,error:.data.error}' "$OUT" 2>/dev/null | head -c 300)"
  jq -e '.data.error.code == "SYSEMBLE_CANCELLED"' "$OUT" >/dev/null 2>&1 \
    || mp_add "the interrupted verdict has no SYSEMBLE_CANCELLED error: $(jq -c '.data.error' "$OUT" 2>/dev/null | head -c 200)"

  # Put the workspace back so R524 and mp_end can go on.
  run_cli_timeout 400 env up --name "$MP_ENV" --repo "$MP_REPO" --wait=300 --json
  if [ "$RC" -ne 0 ] || [ "$(mp_value '.data.result.state')" != "ready" ]; then
    mp_add "the MP workspace did not come back after the runtime restart: rc=$RC $(mp_code) $(mp_show "$OUT" 300)"
  else
    mp_clear_targets
  fi
  mp_done "kill -9 at verdict machine ready: the runner directory and peer helper are gone, the job is interrupted, and the MP workspace is ready for the next check"
}

# P2a: cancel a sealed verdict after `verdict machine ready`.  It must still
# write evidence, register inconclusive/cancelled and verify; runner and
# helper are gone again.
r524() {
  mp_need_verdict || return 0
  MP_PROBLEMS=""
  mp_clear_targets
  cat >"$MP_REPO/mp/check-vcancel.yaml" <<'EOF'
apiVersion: sysemble.dev/check/v1
target: mp/peer-verdict.yaml
steps:
  - boot: {}
  - wait: {serial: "NEVER-SEEN-BY-A-PEER-VERDICT", timeout: 120}
EOF
  run_cli_timeout 30 verify "$MP_ENV" --file mp/check-vcancel.yaml --json
  local job; job=$(mp_value '.data.job')
  if [ "$RC" -ne 0 ] || [ -z "$job" ]; then
    mp_add "the cancel-after-ready verdict did not start: rc=$RC $(mp_code) $(mp_show "$OUT" 300)"
    mp_done "the cancel-after-ready verdict could not be started"
    return 0
  fi
  if ! mp_wait_progress "$job" "verdict machine ready" 300; then
    mp_add "the cancel-after-ready verdict never said verdict machine ready: $(mp_show "$OUT" 300)"
    run_cli_timeout 60 job cancel "$job" --json >/dev/null 2>&1 || true
    run_cli_timeout 90 job wait --timeout 60 "$job" --json >/dev/null 2>&1 || true
    mp_done "the cancel-after-ready verdict never reached verdict machine ready"
    return 0
  fi

  local runner="" d
  for d in "$SYSEMBLE_HOME"/runners/*; do
    [ -d "$d" ] && runner=$d
  done
  [ -n "$runner" ] || mp_add "no verdict runner directory was there before the cancel"
  pgrep -f 'sysemble-vm serve --mode target' >/dev/null 2>&1 \
    || mp_add "no peer target helper was running before the cancel"

  run_cli_timeout 60 job cancel "$job" --json
  [ "$RC" -eq 0 ] || mp_add "job cancel at verdict machine ready rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
  local state; state=$(wait_job_terminal "$job" 90) || mp_add "the cancelled verdict did not finish: $state"
  [ "$state" = cancelled ] || mp_add "the verdict job state after cancel is [$state], expected cancelled"

  run_cli_timeout 60 job status "$job" --json
  jq -e '.data.state == "cancelled" and .data.result.verdict == "inconclusive" and .data.result.reason == "cancelled" and (.data.result.evidence | test("^e[1-9][0-9]*$"))' "$OUT" >/dev/null 2>&1 \
    || mp_add "the cancelled verdict result: $(jq -c '{state:.data.state,verdict:.data.result.verdict,reason:.data.result.reason,evidence:.data.result.evidence}' "$OUT" 2>/dev/null | head -c 300)"
  local ev; ev=$(mp_value '.data.result.evidence')
  if [ -n "$ev" ]; then
    run_cli_timeout 120 evidence verify "$ev" --json
    [ "$RC" -eq 0 ] || mp_add "evidence verify $ev after the cancel rc=$RC $(mp_code): $(mp_show "$OUT" 300)"
    jq -e --arg ev "$ev" '(.data.checked | index($ev)) != null' "$OUT" >/dev/null 2>&1 \
      || mp_add "evidence verify after the cancel did not check $ev: $(mp_show "$OUT" 200)"
    run_cli_timeout 60 evidence show "$ev" --json
    jq -e '.data.manifest.verdict == "inconclusive" and .data.manifest.reason == "cancelled"' "$OUT" >/dev/null 2>&1 \
      || mp_add "the cancelled verdict evidence manifest does not say inconclusive/cancelled: $(mp_show "$OUT" 200)"
  else
    mp_add "the cancelled verdict has no evidence id"
  fi

  local gone=0 i
  for i in $(seq 1 300); do
    if [ -n "$runner" ] && [ ! -e "$runner" ]; then gone=1; break; fi
    sleep 0.1
  done
  [ "$gone" -eq 1 ] || mp_add "the cancelled verdict's runner directory is still there: ${runner:-missing}"
  [ -z "$(ls -A "$SYSEMBLE_HOME/runners" 2>/dev/null)" ] \
    || mp_add "after the cancel runners/ is not empty: $(ls "$SYSEMBLE_HOME/runners" 2>/dev/null | tr '\n' ' ')"
  mp_wait_no_peer_helper 30 || mp_add "a peer target helper is still running after the verdict cancel"
  mp_done "cancel at verdict machine ready: cancelled, inconclusive/cancelled, evidence written and verified; runner directory and peer helper are gone"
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
  printf '\n--- MP segment (peer targets 0025, first and second package P1a, P1b, P2a) ---\n'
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
  mp_check R507 "bisect, baseline, text and no-way-in refusals" r507
  mp_check R509 "in over SSH with a key" r509
  mp_check R510 "32 MiB each way" r510
  mp_check R511 "nothing gets out" r511
  mp_check R512 "in over SSH with a password" r512
  mp_check R513 "network none" r513
  mp_check R514 "target status for a stopped workspace" r514
  mp_check R515 "target up --file on a stopped target" r515
  mp_check R516 "peer self-test pass and fail" r516
  mp_check R517 "peer self-test SSH copy, exec and sha256" r517
  mp_check R518 "virtualized verdict pass and fail" r518
  mp_check R519 "gc during a repeat verdict" r519
  mp_check R520 "two peer targets and env diff BUSY" r520
  mp_check R521 "power cut in self-test and verdict" r521
  mp_check R522 "virtualized verdict fixed cost" r522
  mp_check R523 "kill the runtime at verdict machine ready and recover" r523
  mp_check R524 "cancel a verdict after verdict machine ready" r524
  mp2b_checks
  mp_end
}
