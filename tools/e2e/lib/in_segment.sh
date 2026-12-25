# The IN segment of runtime_real.sh: a system installed from a disc, local
# images, disks that grow (docs/design/0031-install-and-disks.md; section 9:
# S39), checks R860-R869. Sourced after the VS segment; it uses the MP
# segment's helpers.
#
# The disc is Debian's own small one for the host's processor with the answers
# in it, made inside a workspace (tools/e2e/fixtures/in/make-disc.sh: the host
# downloads nothing) and kept for the next run. Its installer asks nothing, has
# no network, leaves no boot loader where every firmware looks, and powers off
# when it is done. Installing is the user's: the requests go through the test
# host's door for the user. No window is put on the screen.

IN_ENV=""
IN_DIR=""
IN_READY=0
IN_INSTALLED=0
IN_IMAGE=0
IN_PROBLEMS=""
IN_SESSION=in
IN_ANSWER=""
IN_NAME=deb
IN_DISC=""
IN_DISC_SHA=""

in_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
in_add() { IN_PROBLEMS="$IN_PROBLEMS $*;"; }
in_done() {
  if [ -z "$IN_PROBLEMS" ]; then pass "$1"; else
    in_keep
    fail "$IN_PROBLEMS"
  fi
}
# What explains a failure, for afterwards.
in_keep() {
  local at="$IN_DIR/home/installs/$IN_NAME/peer" to="$TMP/evidence/failure-$ID"
  mp_keep_failure_logs "$ID"
  cp "$at/serial.log" "$to/install-serial.log" 2>/dev/null
  cp "$at/helper.log" "$to/install-helper.log" 2>/dev/null
  [ ! -f "$IN_ANSWER" ] || cp "$IN_ANSWER" "$to/answer.json" 2>/dev/null
  return 0
}

# One request of the user's; its last frame is $IN_ANSWER.
in_user() { # method params
  IN_ANSWER="$IN_DIR/out/$ID-$1.json"
  socket_call "$1" "$2" "$IN_SESSION" user >"$IN_ANSWER" 2>/dev/null
}
in_value() { jqr "$1" "$IN_ANSWER" 2>/dev/null; }
in_code() { in_value '.error.code // empty'; }
in_name() { printf '{"name":"%s"}' "$IN_NAME"; }
in_state() { in_user install.list "$(in_name)"; in_value '.result.installs[0].state // .error.code'; }
in_until() { # state seconds
  local deadline=$(( $(date +%s) + $2 ))
  while [ "$(in_state)" != "$1" ]; do
    [ "$(date +%s)" -lt "$deadline" ] || return 1
    sleep 2
  done
}
# What the installed system said of its machine at this start, or nothing.
in_said() { # seconds
  local log="$IN_DIR/home/installs/$IN_NAME/peer/serial.log" deadline=$(( $(date +%s) + $1 ))
  while ! grep -aq 'MACHINE-END' "$log" 2>/dev/null; do
    [ "$(date +%s)" -lt "$deadline" ] || return 1
    sleep 1
  done
  tr -d '\r' <"$log" | sed -n '/MACHINE-BEGIN/,/MACHINE-END/p'
}
in_need() { # what: 1 the installation, 2 the image
  IN_PROBLEMS=""
  [ "$IN_READY" -eq 1 ] || { skip "the IN setup (R860) did not go through"; return 1; }
  [ "$IN_INSTALLED" -eq 1 ] || { skip "no system was installed (R862)"; return 1; }
  [ "$1" -lt 2 ] || [ "$IN_IMAGE" -eq 1 ] || { skip "no local image was made (R866)"; return 1; }
}

in_begin() {
  host_stop
  IN_ENV="in-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  IN_DIR="$TMP/in"
  mkdir -p "$IN_DIR/home/images" "$IN_DIR/repo/mp" "$IN_DIR/repo/out" "$IN_DIR/out" || return 1
  # The MP segment is over; its helpers now work on this workspace.
  MP_ENV=$IN_ENV
  MP_DIR=$IN_DIR
  MP_REPO="$IN_DIR/repo"
  MP_SESSION=$IN_SESSION
  export SYSEMBLE_HOME="$IN_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  # Without windows nothing is installed, but this disc asks nothing.
  [ "$HOST_WINDOWS" -eq 1 ] || HOST_OPTIONS=--install-without-window
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$IN_ENV" --repo "$IN_DIR/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.state' "$OUT")" = ready ]
}

# The disc: kept by what it is made from, or made now.
in_disc() {
  local fixtures="$ROOT/tools/e2e/fixtures/in" cache="$ROOT/target/e2e-cache/in" key
  key=$(cat "$fixtures"/* | $SHA256 | cut -c1-16)
  IN_DISC="$cache/disc-$key.iso"
  if [ -s "$IN_DISC" ] && [ "$(cat "$IN_DISC.sha256" 2>/dev/null)" = "$($SHA256 "$IN_DISC" | awk '{print $1}')" ]; then
    IN_HOW="kept from an earlier run"
  else
    mkdir -p "$cache" "$IN_DIR/repo/in" && cp "$fixtures"/* "$IN_DIR/repo/in/" || return 1
    run_cli_timeout 1500 env exec "$IN_ENV" --timeout 1400 --json -- sh /work/in/make-disc.sh /work/in /work/out
    [ "$RC" -eq 0 ] && [ -s "$IN_DIR/repo/out/disc.iso" ] || { IN_HOW="rc=$RC $(in_show "$OUT" 500)"; return 1; }
    mv "$IN_DIR/repo/out/disc.iso" "$IN_DISC" || return 1
    $SHA256 "$IN_DISC" | awk '{print $1}' >"$IN_DISC.sha256"
    IN_HOW="made in the workspace"
  fi
  IN_DISC_SHA=$(cat "$IN_DISC.sha256")
}

in_end() {
  if [ -n "$IN_ENV" ] && [ -n "$HOST_PID" ]; then
    ID=R86x
    mp_clear_targets
    in_user install.abandon "$(in_name)"
    in_user image.rm "$(in_name)"
    run_cli_timeout 120 env rm "$IN_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  HOST_OPTIONS=""
  [ -n "$IN_DIR" ] && chmod -R u+w "$IN_DIR/home/evidence" "$IN_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

r860() {
  ID=R860
  if ! in_begin; then fail "a workspace did not start: $(in_show "$OUT") $(in_show "$HOST_LOG")"; return 0; fi
  if ! in_disc; then fail "no installer disc: ${IN_HOW:-unknown}"; return 0; fi
  IN_READY=1
  pass "an installer disc of $(( $(file_bytes "$IN_DISC") / 1048576 )) MB, $IN_HOW"
}

# Starting is the user's, and an agent sees nothing of it.
r861() {
  IN_PROBLEMS=""
  [ "$IN_READY" -eq 1 ] || { skip "the IN setup (R860) did not go through"; return 0; }
  local params asked
  params=$(jq -cn --arg name "$IN_NAME" --arg iso "$IN_DISC" '{name: $name, iso: $iso, disk_gb: 6, cpus: 4, memory_mb: 2048}')
  asked=$(socket_call install.start "$params" "$IN_SESSION" 2>/dev/null | jq -r '.error.code // "accepted"')
  [ "$asked" = SYSEMBLE_USER_IN_CONTROL ] || in_add "an agent's install.start: $asked"
  in_user install.start "$params"
  [ "$(in_value '.result.state')" = running ] || { in_add "install.start: $(in_show "$IN_ANSWER" 600)"; in_done; return 0; }
  [ "$(in_value '.result.disc.sha256')" = "$IN_DISC_SHA" ] || in_add "the disc's digest: $(in_value '.result.disc.sha256')"
  [ "$(in_value '.result | "\(.network) \(.disk_bytes) \(.disc.attached)"')" = "none 6442450944 true" ] \
    || in_add "status: $(jq -c '.result | {network, disk_bytes, disc}' "$IN_ANSWER")"
  asked=$(socket_call install.list "$(in_name)" "$IN_SESSION" 2>/dev/null | jq -r '.error.code // "accepted"')
  [ "$asked" = SYSEMBLE_USER_IN_CONTROL ] || in_add "an agent's install.list: $asked"
  run_cli_timeout 60 env list --json
  grep -q "\"$IN_NAME\"" "$OUT" && in_add "it is among the workspaces"
  in_done "started by the user, refused to an agent; no network card"
}

# S39: the installer starts from the disc under EFI and installs.
r862() {
  IN_PROBLEMS=""
  [ "$IN_READY" -eq 1 ] || { skip "the IN setup (R860) did not go through"; return 0; }
  [ "$(in_state)" = running ] || { in_add "the installation machine does not run: $(in_show "$IN_ANSWER" 400)"; in_done; return 0; }
  local started; started=$(date +%s)
  if ! in_until stopped 1500; then in_add "the installer was not done after 25 minutes"; in_done; return 0; fi
  [ "$(in_value '.result.installs[0].disks | length')" = 0 ] || in_add "disks: $(in_show "$IN_ANSWER" 400)"
  [ "$($SHA256 "$IN_DISC" | awk '{print $1}')" = "$IN_DISC_SHA" ] || in_add "the disc's file was changed"
  [ -z "$IN_PROBLEMS" ] && IN_INSTALLED=1
  in_done "the installer ran from the disc and powered the machine off after $(( $(date +%s) - started )) s; the disc is unchanged"
}

# The system starts without the disc, by the entry in the variable store.
r863() {
  in_need 1 || return 0
  local said
  in_user install.resume "{\"name\":\"$IN_NAME\",\"disc\":false}"
  [ "$(in_value '.result | "\(.state) \(.disc.attached)"')" = "running false" ] || { in_add "install.resume: $(in_show "$IN_ANSWER" 500)"; in_done; return 0; }
  said=$(in_said 150) || { in_add "the installed system said nothing"; in_done; return 0; }
  printf '%s\n' "$said" | grep -q '^DISK vda 12582912 ro=0' || in_add "the main disk: $said"
  [ "$(printf '%s\n' "$said" | grep -c '^DISK')" = 1 ] || in_add "other disks: $said"
  printf '%s\n' "$said" | grep '^LOADERS' | grep -qi 'EFI/BOOT/' && in_add "a loader where every firmware looks, so this shows nothing of the variable store: $said"
  printf '%s\n' "$said" | grep -q '^CARDS lo $' || in_add "network cards: $said"
  in_done "the installed system starts without the disc, from the entry the installer left ($(printf '%s\n' "$said" | sed -n 's/^BOOT /entry /p'))"
}

# The power button, disks beside the main one, a main disk that grew.
r864() {
  in_need 1 || return 0
  local said started stick="$IN_DIR/stick.img" note="$IN_DIR/note.img" took
  started=$(now_ms)
  said=$(in_said 5 | sed -n 's/^POWER //p')
  in_user install.stop "$(in_name)"
  took=$(( $(now_ms) - started ))
  [ "$(in_value '.result.state')" = stopped ] || { in_add "the power button ($said): $(in_show "$IN_ANSWER" 500)"; in_done; return 0; }
  python3 - "$stick" "$note" <<'PY'
import sys
for path, word in ((sys.argv[1], b"WRITE-TO-ME"), (sys.argv[2], b"ONLY-READ-ME")):
    with open(path, "wb") as f:
        f.truncate(8 << 20)
        f.write(word)
PY
  local before; before=$($SHA256 "$note" | awk '{print $1}')
  in_user install.attach "{\"name\":\"$IN_NAME\",\"size_gb\":1}"; [ -z "$(in_code)" ] || in_add "an empty disk: $(in_show "$IN_ANSWER")"
  in_user install.attach "$(jq -cn --arg n "$IN_NAME" --arg i "$stick" '{name: $n, image: $i, readonly: false}')"; [ -z "$(in_code)" ] || in_add "a stick: $(in_show "$IN_ANSWER")"
  in_user install.attach "$(jq -cn --arg n "$IN_NAME" --arg i "$note" '{name: $n, image: $i, readonly: true}')"; [ -z "$(in_code)" ] || in_add "a read-only stick: $(in_show "$IN_ANSWER")"
  in_user install.grow "{\"name\":\"$IN_NAME\",\"disk_gb\":8}"; [ "$(in_value '.result.disk_bytes')" = 8589934592 ] || in_add "grow: $(in_show "$IN_ANSWER")"
  in_user install.resume "{\"name\":\"$IN_NAME\",\"disc\":true}"
  [ "$(in_value '.result.state')" = running ] || { in_add "resume: $(in_show "$IN_ANSWER" 500)"; in_done; return 0; }
  said=$(in_said 150) || { in_add "the installed system said nothing"; in_done; return 0; }
  printf '%s\n' "$said" | grep -q '^DISK vda 16777216 ro=0' || in_add "the main disk did not grow"
  printf '%s\n' "$said" | grep -q '^DISK vdb 2097152 ro=0' || in_add "no empty disk of 1 GB"
  printf '%s\n' "$said" | grep -q '^DISK s[dr][a-z0-9] 16384 ro=0 WRITE-TO-ME written' || in_add "the writable stick"
  printf '%s\n' "$said" | grep -q '^DISK s[dr][a-z0-9] 16384 ro=1 ONLY-READ-ME' || in_add "the read-only stick"
  printf '%s\n' "$said" | grep '^DISK s' | grep -v ' 16384 ' | grep -q 'ro=1' || in_add "the disc is not there read-only"
  [ -z "$IN_PROBLEMS" ] || in_add "it said: $(printf '%s' "$said" | tr '\n' '|')"
  in_user install.stop "$(in_name)"; [ "$(in_value '.result.state')" = stopped ] || in_add "the power button again: $(in_show "$IN_ANSWER")"
  [ "$(dd if="$stick" bs=4096 skip=1 count=1 2>/dev/null | head -c 20)" = WRITTEN-BY-THE-GUEST ] || in_add "the stick's file does not have what the guest wrote"
  [ "$($SHA256 "$note" | awk '{print $1}')" = "$before" ] || in_add "the read-only stick's file was changed"
  in_done "off by the power button in $took ms; the disk grew from 6 to 8 GB, a 1 GB disk is vdb, both sticks and the disc are there as told"
}

# The runtime killed while the machine runs: the installation is there,
# stopped, and goes on.
r865() {
  in_need 1 || return 0
  in_user install.resume "{\"name\":\"$IN_NAME\",\"disc\":false}"
  in_said 150 >/dev/null || in_add "the system did not start"
  local helper; helper=$(ps -axww -o pid=,args= | grep '[s]ysemble-vm serve' | grep -F "installs/$IN_NAME/" | awk '{print $1}')
  [ -n "$helper" ] || in_add "its helper is not found"
  kill -9 "$HOST_PID"; wait "$HOST_PID" 2>/dev/null; HOST_PID=""
  host_start 1 || { in_add "the runtime did not start again: $(in_show "$HOST_LOG")"; in_done; return 0; }
  [ "$(in_state)" = stopped ] || in_add "after the restart: $(in_show "$IN_ANSWER" 400)"
  [ -z "$helper" ] || ! kill -0 "$helper" 2>/dev/null || in_add "the old helper still runs"
  in_user install.resume "{\"name\":\"$IN_NAME\",\"disc\":false}"
  in_said 150 >/dev/null || in_add "the system does not start again: $(in_show "$IN_ANSWER" 400)"
  # Its workspace was stopped with it: the moment to make its disk larger
  # (design 0031 section 6.4). The later checks need it running.
  local disk before gb
  disk="$IN_DIR/home/workspaces/$IN_ENV/vm-disk.img"
  before=$(file_bytes "$disk")
  gb=$(( before / 1073741824 + 2 ))
  in_user env.grow "{\"env\":\"$IN_ENV\",\"disk_gb\":$gb}"
  [ "$(in_value '.result | "\(.disk_bytes_before) \(.disk_bytes)"')" = "$before $(( gb * 1073741824 ))" ] || in_add "env.grow: $(in_show "$IN_ANSWER")"
  run_cli_timeout 400 env up --name "$IN_ENV" --repo "$IN_DIR/repo" --wait=300 --json
  [ "$RC" -eq 0 ] || in_add "the workspace does not start again: rc=$RC $(in_show "$OUT")"
  run_cli_timeout 120 env exec "$IN_ENV" --json -- sh -c 'sudo -n resize2fs /dev/vda >/dev/null 2>&1; echo "$(cat /sys/block/vda/size) $(df -B1 --output=size / | tail -1)"'
  jqr '.data.stdout // empty' "$OUT" | awk -v want=$(( gb * 2097152 )) -v old="$before" '{ exit !($1 == want && $2 > old) }' \
    || in_add "the workspace's larger disk: wanted $gb GB, it says $(jqr '.data.stdout // empty' "$OUT") sectors and bytes of file system"
  in_done "killed while it ran, the runtime finds the installation stopped and starts it again; the workspace, its disk 2 GB larger, uses all of it"
}

# Finishing: the running machine is powered off, its disk becomes an image.
r866() {
  in_need 1 || return 0
  local disk started
  in_user install.finish "$(in_name)"
  [ "$(in_code)" = SYSEMBLE_INVALID_ARGUMENT ] || in_add "finishing with an empty disk attached: $(in_show "$IN_ANSWER")"
  in_user install.stop "$(in_name)"
  in_user install.list "$(in_name)"
  disk=$(in_value '.result.installs[0].disks[] | select(.kind == "blank") | .id')
  in_user install.detach "{\"name\":\"$IN_NAME\",\"disk\":\"$disk\"}"; [ -z "$(in_code)" ] || in_add "detach: $(in_show "$IN_ANSWER")"
  in_user install.resume "{\"name\":\"$IN_NAME\",\"disc\":false}"
  in_said 150 >/dev/null || in_add "the system does not start: $(in_show "$IN_ANSWER" 400)"
  started=$(now_ms)
  in_user install.finish "$(in_name)"
  [ "$(in_value '.result.reference')" = "local:$IN_NAME" ] || { in_add "finish: $(in_show "$IN_ANSWER" 500)"; in_done; return 0; }
  IN_IMAGE_SHA=$(in_value '.result.sha256')
  started=$(( $(now_ms) - started ))
  [ ! -e "$IN_DIR/home/installs/$IN_NAME" ] || in_add "the installation's directory is still there"
  [ "$($SHA256 "$IN_DIR/home/local-images/$IN_NAME/disk.img" | awk '{print $1}')" = "$IN_IMAGE_SHA" ] || in_add "the image's digest is not its disk's"
  [ -e "$IN_DIR/stick.img" ] && [ -e "$IN_DISC" ] || in_add "a file of the user's is gone"
  IN_IMAGE=1
  in_done "powered off and made into local:$IN_NAME in $started ms"
}

# A peer target from the image, by an agent: it starts by the image's own
# variable store and changes nothing of the image.
r867() {
  in_need 2 || return 0
  mkdir -p "$MP_REPO/in"
  printf 'apiVersion: sysemble.dev/target/v1\nimage: local:%s\narch: %s\nbackend: peer\ncpus: 2\nmemory_mb: 2048\ndisks:\n  - size_gb: 1\n' "$IN_NAME" "$GUEST_ARCH" >"$MP_REPO/in/peer.yaml"
  run_cli_timeout 300 target up "$IN_ENV" --name pi --file in/peer.yaml --json
  [ "$RC" -eq 0 ] || { in_add "target up rc=$RC: $(in_show "$OUT" 600)"; in_done; return 0; }
  run_cli_timeout 180 target wait "$IN_ENV" --name pi --serial "MACHINE-END" --timeout 150 --json
  [ "$RC" -eq 0 ] || in_add "the system of the image does not start: rc=$RC $(in_show "$OUT" 400)"
  local log="$IN_DIR/out/peer-serial.txt"
  run_cli_timeout 60 target serial "$IN_ENV" --name pi --tail 400 --json; jqr '.data.text // empty' "$OUT" | tr -d '\r' >"$log"
  grep -q '^DISK vda 16777216' "$log" && grep -q '^DISK vdb 2097152' "$log" || in_add "its disks: $(grep '^DISK' "$log" | tr '\n' '|')"
  run_cli_timeout 120 target down "$IN_ENV" --name pi --json
  [ "$RC" -eq 0 ] || in_add "target down rc=$RC"
  [ "$($SHA256 "$IN_DIR/home/local-images/$IN_NAME/disk.img" | awk '{print $1}')" = "$IN_IMAGE_SHA" ] || in_add "the image was changed"
  in_done "an agent's peer target starts from local:$IN_NAME with a second disk; the image is unchanged"
}

# A sealed verdict on the image.
r868() {
  in_need 2 || return 0
  printf 'apiVersion: sysemble.dev/target/v1\nimage: local:%s\narch: %s\nbackend: peer\ncpus: 2\nmemory_mb: 2048\n' "$IN_NAME" "$GUEST_ARCH" >"$MP_REPO/in/judged.yaml"
  printf 'apiVersion: sysemble.dev/check/v1\ntarget: in/judged.yaml\nsteps:\n  - boot: {}\n  - wait: {serial: "MACHINE-END", timeout: 180}\n  - assert: {serial: "CARDS lo"}\n' >"$MP_REPO/in/check.yaml"
  run_cli_timeout 900 verify "$IN_ENV" --file in/check.yaml --wait=800 --json
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.verdict' "$OUT")" = pass ] || { in_add "verify rc=$RC: $(in_show "$OUT" 600)"; in_done; return 0; }
  local evidence manifest; evidence=$(jqr '.data.result.evidence' "$OUT")
  manifest=$(find "$IN_DIR/home/evidence" -name manifest.json -path "*$evidence*" | head -1)
  jq -e --arg image "local:$IN_NAME" --arg sha "$IN_IMAGE_SHA" '[.. | strings] | (index($image) != null) and (index($sha) != null)' "$manifest" >/dev/null 2>&1 \
    || in_add "the evidence does not name the image and its digest: $(jq -c '.inputs' "$manifest" 2>/dev/null | cut -c1-400)"
  jq -r '.machine.boot' "$manifest" 2>/dev/null | grep -Eq "$PEER_BOOT_LOCAL" || in_add "machine.boot: $(jq -r '.machine.boot' "$manifest" 2>/dev/null)"
  in_done "a sealed verdict on local:$IN_NAME; the evidence names it, its digest and the variable store's"
}

# What is left, and what the history has.
r869() {
  in_need 2 || return 0
  local params
  params=$(jq -cn --arg iso "$IN_DISC" '{name: "gone", iso: $iso, disk_gb: 4}')
  in_user install.start "$params"; [ "$(in_value '.result.state')" = running ] || in_add "another installation: $(in_show "$IN_ANSWER" 400)"
  in_user install.abandon '{"name":"gone"}'; [ "$(in_value '.result.removed')" = true ] || in_add "abandon: $(in_show "$IN_ANSWER")"
  [ ! -e "$IN_DIR/home/installs/gone" ] || in_add "something of it is left"
  [ "$(ps -axww -o args= | grep '[s]ysemble-vm serve' | grep -cF 'installs/')" = 0 ] || in_add "a helper of an installation runs"
  run_cli_timeout 60 history --limit 500 --json
  jq -r '.data.records[]? | select((.target // "") | startswith("install:")) | "\(.actor) \(.method) \(.summary)"' "$OUT" >"$IN_DIR/out/rows.txt"
  grep -q '^user install.start' "$IN_DIR/out/rows.txt" && grep -q '^user install.finish' "$IN_DIR/out/rows.txt" || in_add "the history: $(head -5 "$IN_DIR/out/rows.txt" | tr '\n' '|')"
  grep -qF "$(dirname "$IN_DISC")" "$IN_DIR/out/rows.txt" && in_add "a path of the user's is in the history"
  in_user image.rm "$(in_name)"; [ "$(in_value '.result.removed')" = true ] || in_add "image.rm: $(in_show "$IN_ANSWER")"
  [ ! -e "$IN_DIR/home/local-images/$IN_NAME" ] || in_add "the image is still there"
  in_done "abandoned without a trace; $(grep -c . "$IN_DIR/out/rows.txt") rows of the user's, none with a path"
}

in_check() {
  local started before
  started=$(now_ms)
  before=$((PASS + FAIL + SKIP))
  if [ "$ONLY_SET" -eq 1 ] && [[ ",$ONLY," == *",IN,"* ]]; then
    ID=$1
    "$3"
  else
    check "$@"
  fi
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

in_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,IN,*|*,R86[0-9],*) return 0 ;;
  esac
  return 1
}

in_segment_run() {
  in_wanted || return 0
  printf '\n--- IN segment (installing from a disc, local images 0031) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  local started; started=$(now_ms)
  r860
  printf '     %-4s took %s s\n' R860 "$(( ($(now_ms) - started) / 1000 ))"
  in_check R861 "an installation started" r861
  in_check R862 "a system installed from the disc" r862
  in_check R863 "started without the disc" r863
  in_check R864 "the power button and other disks" r864
  in_check R865 "the runtime killed" r865
  in_check R866 "made into a local image" r866
  in_check R867 "a peer target from the image" r867
  in_check R868 "a verdict on the image" r868
  in_check R869 "abandoned, removed, in the history" r869
  in_end
  printf 'IN segment took %s s\n' "$(( ($(now_ms) - started) / 1000 ))"
}
