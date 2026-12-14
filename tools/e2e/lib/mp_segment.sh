# The MP segment of runtime_real.sh: peer targets, first package, P1a
# (design 0025, docs/plan/MP-contract.md acceptance 8-13), checks
# R500-R508.  Sourced after the MH segment.
#
# A peer target runs on the host beside the workspace.  Its image is a
# distribution's arm64 cloud image: fetched and converted inside the
# workspace (the host downloads nothing), then kept by digest in the e2e
# cache so a later run takes it from there.  A second copy gets, inside the
# workspace, a root login on the serial console and a small program that
# prints what the pointer device reports: P1a has no way into a peer target
# but its screen and its serial port.  A failure says what was actually
# read; no expectation is relaxed to what the runtime does.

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
}

r500() {
  ID=R500
  if ! mp_begin; then fail "a workspace for the MP segment did not start: $(mp_show "$HOST_LOG" 300)"; return 0; fi
  if ! mp_material; then fail "the arm64 image: ${MP_WHY:-unknown}"; return 0; fi
  mp_definitions
  if mp_prepare_ev; then MP_EV_READY=1; fi
  MP_READY=1
  local ev="ready"; [ "$MP_EV_READY" -eq 1 ] || ev="not ready ($MP_EV_WHY)"
  pass "image $MP_IMAGE_NAME ($MP_HOW, raw sha256 ${MP_RAW_SHA:0:12}); $MP_ENV ready; reader copy $ev"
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
  [ "$(jq -cS '.data.peer.network' "$OUT" 2>/dev/null)" = "$(printf '%s' '{"mode":"none","address":null,"dropped_outbound":0,"dropped_to_gateway":0}' | jq -cS .)" ] \
    || mp_add "network=$(jq -cS '.data.peer.network' "$OUT" 2>/dev/null)"
  [ "$(mp_value '.data.display_mode')" = graphics ] || mp_add "display_mode=$(mp_value '.data.display_mode')"
  [ -f "$(mp_peer_dir pa)/disk.img" ] || mp_add "no clone at $(mp_peer_dir pa)/disk.img"
  local mode; mode=$(stat -f %Lp "$(mp_peer_dir pa)" 2>/dev/null)
  [ "$mode" = 700 ] || mp_add "the peer directory has mode $mode, expected 700"
  mp_done "login prompt on the screen ${MP_LOGIN_S}s after up; status backend=peer, helper running, no network, graphics"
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
  [ "$(jq -c '.error.details' "$OUT" 2>/dev/null)" = '{"available":"later","backend":"peer","method":"target.exec","package":"P1b"}' ] \
    || mp_add "target exec details=$(jq -c '.error.details' "$OUT" 2>/dev/null)"
  run_cli_timeout 60 job list --json
  [ "$(jq '.data.jobs | length' "$OUT" 2>/dev/null)" = "$jobs_before" ] || mp_add "a job was made: $(mp_show "$OUT" 300)"
  [ "$(find "$SYSEMBLE_HOME/evidence" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l | tr -d ' ')" = "$evidence_before" ] || mp_add "evidence was made"
  mp_done "verify, check run and target exec refused at the parameter stage; no job, no evidence"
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
  printf '\n--- MP segment (peer targets 0025, first package P1a) ---\n'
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
  mp_end
}
