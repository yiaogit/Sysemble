#!/usr/bin/env bash
# Privileged Linux integration tests for sysemble-guest (acceptance rows 11 and
# part of 9 and 12).
#
# Run from anywhere on a host with Docker (arm64, Apple silicon):
#
#   crates/sysemble-guest/tests/linux-privileged.sh
#
# It requires target/guest/aarch64/sysemble-guest (build it with
# tools/build-guest.sh) or SYSEMBLE_GUEST_BIN pointing at a Linux arm64 binary,
# then starts a privileged arm64 debian:trixie-slim container and runs this same
# file inside it. The container needs:
#   * --privileged for loop devices and FIFREEZE;
#   * network access to apt-get install e2fsprogs and util-linux;
#   * about 1 GiB of scratch space under /tmp (inside the container).
#
# Everything is created under /tmp inside the container; the repository is not
# touched and nothing is left running or mounted when the script exits.

set -uo pipefail

if [[ "${1:-}" != "--in-container" ]]; then
    repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
    script_path="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
    binary="${SYSEMBLE_GUEST_BIN:-$repo_root/target/guest/aarch64/sysemble-guest}"
    if [[ "$binary" != /* ]]; then
        binary="$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")"
    fi
    if [[ ! -x "$binary" ]]; then
        echo "linux-privileged: error: $binary is missing; run tools/build-guest.sh first" >&2
        exit 2
    fi
    if ! command -v docker >/dev/null 2>&1; then
        echo "linux-privileged: error: Docker is required" >&2
        exit 2
    fi
    echo "linux-privileged: starting a privileged arm64 Debian container"
    exec docker run --rm --privileged --platform linux/arm64 \
        -v "$binary":/usr/local/bin/sysemble-guest:ro \
        -v "$script_path":/usr/local/bin/linux-privileged.sh:ro \
        debian:trixie-slim \
        bash /usr/local/bin/linux-privileged.sh --in-container
fi

# ---------------------------------------------------------------------------
# Inside the privileged container.
# ---------------------------------------------------------------------------

BIN="${SYSEMBLE_GUEST_BIN:-/usr/local/bin/sysemble-guest}"
WORK=/tmp/sysemble-guest-privileged
PASS=0
FAIL=0

pass() { printf 'PASS  %s\n' "$*"; PASS=$((PASS + 1)); }
fail() { printf 'FAIL  %s\n' "$*"; FAIL=$((FAIL + 1)); }
note() { printf 'note  %s\n' "$*"; }

cleanup() {
    for pid in ${HOLD_PIDS:-}; do
        kill -KILL "$pid" >/dev/null 2>&1 || true
    done
    # A killed freeze process cannot run its own thaw; leave the filesystem
    # thawed so the container can be removed.
    fsfreeze -u /mnt/freeze >/dev/null 2>&1 || true
    for mount_point in /mnt/freeze /mnt/old /mnt/new /mnt/plainro /mnt/plainro-noload; do
        umount -l "$mount_point" >/dev/null 2>&1 || true
    done
    for device in ${LOOP_DEVICES:-}; do
        losetup -d "$device" >/dev/null 2>&1 || true
    done
}
trap cleanup EXIT

# Wait until a file contains a pattern, up to a deadline (bounded polling).
poll_file() {
    local file=$1 pattern=$2 deadline=$3
    local end=$((SECONDS + deadline))
    while ((SECONDS < end)); do
        if grep -q -- "$pattern" "$file" 2>/dev/null; then
            return 0
        fi
        sleep 0.05
    done
    return 1
}

poll_pid_gone() {
    local pid=$1 deadline=$2
    local end=$((SECONDS + deadline))
    while ((SECONDS < end)); do
        if ! kill -0 "$pid" 2>/dev/null; then
            return 0
        fi
        sleep 0.05
    done
    return 1
}

poll_pid_stopped() {
    local pid=$1 deadline=$2
    local end=$((SECONDS + deadline))
    while ((SECONDS < end)); do
        if grep -q '^State:.*T' "/proc/$pid/status" 2>/dev/null; then
            return 0
        fi
        sleep 0.02
    done
    return 1
}

guest_mounts() {
    grep -c 'sysemble-guest-diff' /proc/mounts 2>/dev/null || true
}

leftover_mount_dirs() {
    local count=0
    for directory in /tmp/sysemble-guest-diff-*; do
        [[ -d "$directory" ]] || continue
        count=$((count + 1))
    done
    printf '%s\n' "$count"
}

make_ext4() {
    local image=$1 size=$2
    truncate -s "$size" "$image" || return 1
    mkfs.ext4 -q -F "$image" || return 1
}

attach_loop() {
    local image=$1
    local device
    device="$(losetup --find --show "$image")" || return 1
    LOOP_DEVICES="${LOOP_DEVICES:-} $device"
    printf '%s\n' "$device"
}

detach_loop() {
    local device=$1
    losetup -d "$device" >/dev/null 2>&1 || true
}

echo "== environment"
if ! command -v mkfs.ext4 >/dev/null 2>&1; then
    if ! DEBIAN_FRONTEND=noninteractive apt-get update -qq >/dev/null 2>&1; then
        echo "FAIL  cannot run apt-get update (network needed for e2fsprogs)" >&2
        exit 1
    fi
    if ! DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
        e2fsprogs util-linux >/dev/null 2>&1; then
        echo "FAIL  cannot install e2fsprogs/util-linux" >&2
        exit 1
    fi
fi
for tool in mkfs.ext4 mount umount losetup e2fsck dumpe2fs setpriv timeout tar; do
    command -v "$tool" >/dev/null 2>&1 || fail "required tool missing: $tool"
done
[[ -x "$BIN" ]] || { echo "FAIL  $BIN is not executable"; exit 1; }
"$BIN" --version >/dev/null || fail "$BIN does not run"
mkdir -p "$WORK" /mnt/old /mnt/new /mnt/freeze
note "binary: $($BIN --version)"

# ---------------------------------------------------------------------------
# Row 11: compare two loop-mounted ext4 images, one with an unreplayed journal.
# ---------------------------------------------------------------------------
echo "== row 11: block devices"
rm -f "$WORK"/old.img "$WORK"/new.img "$WORK"/dirty.img
make_ext4 "$WORK/old.img" 48M
mount -t ext4 -o loop "$WORK/old.img" /mnt/old
printf 'old\n' > /mnt/old/file.txt
printf 'same\n' > /mnt/old/keep.txt
mkdir -p /mnt/old/dir
printf 'nested\n' > /mnt/old/dir/nested.txt
printf 'bytes\n' > /mnt/old/keep.txt
mknod /mnt/old/chardev c 1 5 || fail "mknod in the image"
# Name that is not valid UTF-8.
printf 'bad\n' > "$(printf '/mnt/old/bad-\377-name')" || fail "non-UTF-8 file name"
sync
umount /mnt/old

cp "$WORK/old.img" "$WORK/new.img"
mount -t ext4 -o loop "$WORK/new.img" /mnt/new
printf 'new\n' > /mnt/new/file.txt
printf 'added\n' > /mnt/new/added.txt
printf 'bad changed\n' > "$(printf '/mnt/new/bad-\377-name')"
rm -f /mnt/new/chardev
printf 'now regular\n' > /mnt/new/chardev
mkdir -p /mnt/new/newdir
sync
# Copy the image while it is still mounted: the copy carries a dirty ext4
# superblock (and possibly an unreplayed journal). Comparing it read-only must
# work, which is exactly what `ro,noload` is for.
cp "$WORK/new.img" "$WORK/dirty.img"
umount /mnt/new

state="$(dumpe2fs -h "$WORK/dirty.img" 2>/dev/null | grep -i 'Filesystem state' | head -1)"
note "copied-while-mounted image: ${state:-<unknown state>}"
if printf '%s' "$state" | grep -q 'not clean'; then
    pass "row 11: copied-while-mounted image has a dirty superblock"
else
    note "could not confirm a dirty superblock; the mount check below is still valid"
fi
e2fsck -fn "$WORK/dirty.img" >/dev/null 2>&1
note "e2fsck -fn on the dirty copy returned $? (metadata check; journal replay is checked below)"
# Direct proof that the copied-while-mounted image has an unreplayed journal:
# run e2fsck in repair mode on a throw-away copy and look for the journal replay.
cp "$WORK/dirty.img" "$WORK/recovery.img"
e2fsck -fy "$WORK/recovery.img" >"$WORK/fsck.out" 2>&1 || true
if grep -qi 'recovering journal' "$WORK/fsck.out"; then
    pass "row 11: the copied-while-mounted image needs journal replay"
else
    fail "row 11: e2fsck did not report a journal replay for the copied-while-mounted image"
fi
rm -f "$WORK/recovery.img"

# A read-only mount *without* noload must fail: the copy was taken while the
# filesystem was mounted, so its journal needs replay and a read-only mount
# cannot do that. This is the evidence that the image really is "unreplayed".
mkdir -p /mnt/plainro /mnt/plainro-noload
if mount -t ext4 -o ro,loop "$WORK/dirty.img" /mnt/plainro >/dev/null 2>&1; then
    umount /mnt/plainro >/dev/null 2>&1 || true
    fail "row 11: the copied-while-mounted image mounted read-only without noload (no journal to replay?)"
else
    pass "row 11: a plain read-only mount of the copied-while-mounted image fails (journal needs replay)"
fi
if mount -t ext4 -o ro,noload,loop "$WORK/dirty.img" /mnt/plainro-noload >/dev/null 2>&1; then
    umount /mnt/plainro-noload >/dev/null 2>&1 || true
    pass "row 11: the same image mounts with ro,noload"
else
    fail "row 11: ro,noload mount of the copied-while-mounted image failed"
fi

old_loop="$(attach_loop "$WORK/old.img")" || fail "could not attach a loop device to old.img"
dirty_loop="$(attach_loop "$WORK/dirty.img")" || fail "could not attach a loop device to dirty.img"
old_hash_before="$(sha256sum "$WORK/old.img" | cut -d' ' -f1)"
dirty_hash_before="$(sha256sum "$WORK/dirty.img" | cut -d' ' -f1)"
output="$WORK/diff.json"
"$BIN" diff --old "$old_loop" --new "$dirty_loop" --json >"$output" 2>"$WORK/diff.err"
diff_status=$?
detach_loop "$old_loop"
detach_loop "$dirty_loop"
old_hash_after="$(sha256sum "$WORK/old.img" | cut -d' ' -f1)"
dirty_hash_after="$(sha256sum "$WORK/dirty.img" | cut -d' ' -f1)"
if [[ "$old_hash_before" == "$old_hash_after" && "$dirty_hash_before" == "$dirty_hash_after" ]]; then
    pass "row 11: both images are byte-identical after the comparison (read-only)"
else
    fail "row 11: an image changed while it was being compared"
fi
if [[ $diff_status -eq 0 ]]; then
    pass "row 11: diff of two ext4 images succeeded"
else
    fail "row 11: diff exited $diff_status: $(cat "$WORK/diff.err")"
fi
check_json() {
    local name=$1 pattern=$2
    if grep -q -- "$pattern" "$output"; then
        pass "row 11: $name"
    else
        fail "row 11: $name (pattern not found: $pattern)"
    fi
}
check_json_absent() {
    local name=$1 pattern=$2
    if grep -q -- "$pattern" "$output"; then
        fail "row 11: $name (unexpected pattern: $pattern)"
    else
        pass "row 11: $name"
    fi
}
check_json "added file reported" '"path": "/added.txt"'
check_json "modified file content reported" '"path": "/file.txt"'
check_json_absent "directory creation is not reported as a file change" '"path": "/newdir"'
check_json "device node became a regular file (type change)" '"reasons": \['
check_json "non-UTF-8 path has a hex form" '"path_hex": "2f6261642dff2d6e616d65"'
if grep -q '"before": {' "$output" && grep -q '"kind": "char_device"' "$output"; then
    pass "row 11: the char device from the old image is described as char_device"
else
    fail "row 11: char device type change missing from the JSON"
fi
if [[ "$(guest_mounts)" == "0" ]]; then
    pass "row 11: no temporary mount left after diff"
else
    fail "row 11: $(guest_mounts) mount(s) left after diff"
fi
if [[ "$(leftover_mount_dirs)" == "0" ]]; then
    pass "row 11: no temporary mount point left after diff"
else
    fail "row 11: $(leftover_mount_dirs) temporary mount point(s) left after diff"
fi

# --- an unrecognised filesystem is reported, not guessed -----------------
echo "== row 11: unrecognised filesystem"
truncate -s 8M "$WORK/notafs.img"
bad_loop="$(attach_loop "$WORK/notafs.img")"
good_loop="$(attach_loop "$WORK/old.img")"
"$BIN" diff --old "$good_loop" --new "$bad_loop" --json >"$WORK/bad.json" 2>"$WORK/bad.err"
bad_status=$?
detach_loop "$bad_loop"
detach_loop "$good_loop"
if [[ $bad_status -eq 6 ]]; then
    pass "row 11: an unrecognised filesystem exits 6"
else
    fail "row 11: an unrecognised filesystem exited $bad_status (expected 6)"
fi
if grep -q 'cannot identify the filesystem' "$WORK/bad.err"; then
    pass "row 11: the unrecognised filesystem error says what was found"
else
    fail "row 11: unrecognised filesystem error: $(cat "$WORK/bad.err")"
fi
if [[ "$(guest_mounts)" == "0" && "$(leftover_mount_dirs)" == "0" ]]; then
    pass "row 11: the first mount was removed after the second mount failed"
else
    fail "row 11: leftovers after a failed mount ($(guest_mounts) mounts, $(leftover_mount_dirs) dirs)"
fi

# --- SIGTERM while mounts are active -------------------------------------
echo "== row 11: SIGTERM during a block-device diff"
rm -f "$WORK"/big-old.img "$WORK"/big-new.img
make_ext4 "$WORK/big-old.img" 260M
mount -t ext4 -o loop "$WORK/big-old.img" /mnt/old
dd if=/dev/zero of=/mnt/old/big.bin bs=1M count=180 status=none
umount /mnt/old
cp "$WORK/big-old.img" "$WORK/big-new.img"

big_old_loop="$(attach_loop "$WORK/big-old.img")"
big_new_loop="$(attach_loop "$WORK/big-new.img")"
terminated=0
for attempt in 1 2 3; do
    "$BIN" diff --old "$big_old_loop" --new "$big_new_loop" --full --json \
        >"$WORK/sig.json" 2>"$WORK/sig.err" &
    pid=$!
    mounted=0
    end=$((SECONDS + 20))
    while ((SECONDS < end)); do
        if [[ "$(guest_mounts)" != "0" ]]; then
            mounted=1
            break
        fi
        if ! kill -0 "$pid" 2>/dev/null; then
            break
        fi
        sleep 0.01
    done
    if [[ $mounted -eq 1 ]] && kill -STOP "$pid" 2>/dev/null; then
        if poll_pid_stopped "$pid" 5; then
            kill -TERM "$pid" 2>/dev/null || true
            kill -CONT "$pid" 2>/dev/null || true
            if poll_pid_gone "$pid" 20; then
                wait "$pid" 2>/dev/null
                status=$?
                if [[ $status -eq 143 ]]; then
                    pass "row 11: SIGTERM exits 143 (attempt $attempt)"
                    terminated=1
                    break
                else
                    fail "row 11: SIGTERM exit status $status (expected 143)"
                    terminated=1
                    break
                fi
            else
                kill -KILL "$pid" 2>/dev/null || true
                fail "row 11: process did not exit after SIGTERM"
            fi
        else
            kill -KILL "$pid" 2>/dev/null || true
            note "attempt $attempt: could not stop the process before it finished"
        fi
    else
        wait "$pid" 2>/dev/null
        note "attempt $attempt: diff finished before the signal could be sent (status $?)"
    fi
done
if [[ $terminated -eq 0 ]]; then
    fail "row 11: could not deliver SIGTERM while mounts were active"
fi
detach_loop "$big_old_loop"
detach_loop "$big_new_loop"
if [[ "$(guest_mounts)" == "0" && "$(leftover_mount_dirs)" == "0" ]]; then
    pass "row 11: nothing left mounted or created after SIGTERM"
else
    fail "row 11: leftovers after SIGTERM ($(guest_mounts) mounts, $(leftover_mount_dirs) dirs)"
fi

# ---------------------------------------------------------------------------
# Row 12: freeze / thaw on a loop-mounted ext4 (never the container root).
# ---------------------------------------------------------------------------
echo "== row 12: freeze"
rm -f "$WORK/freeze.img"
make_ext4 "$WORK/freeze.img" 32M
mount -t ext4 -o loop "$WORK/freeze.img" /mnt/freeze || fail "mount freeze image"
printf 'before\n' > /mnt/freeze/existing.txt

# Start a writer that should block on the frozen filesystem. Returns 0 if it
# is still running after a bounded wait (so the write is blocked), 1 if it
# finished (the write was not blocked). The writer is *not* killed: a writer
# killed while waiting on a frozen filesystem can leave the kernel's freeze
# wait queue wedged, so we let it finish after the thaw instead.
BLOCK_PID=
BLOCK_FILE=
start_blocked_write() {
    BLOCK_FILE="/mnt/freeze/probe-$RANDOM"
    # Close the inherited fifo write end (fd 3): otherwise the writer keeps the
    # freeze process's stdin open and the stdin-eof case can never happen.
    ( printf probe > "$BLOCK_FILE" ) 3>&- &
    BLOCK_PID=$!
    local end=$((SECONDS + 2))
    while ((SECONDS < end)); do
        if ! kill -0 "$BLOCK_PID" 2>/dev/null; then
            BLOCK_PID=
            BLOCK_FILE=
            return 1
        fi
        sleep 0.05
    done
    return 0
}

finish_blocked_write() {
    local name=$1
    if [[ -z "${BLOCK_PID:-}" ]]; then
        fail "row 12: $name (no blocked writer)"
        return
    fi
    if wait_for_pid "$BLOCK_PID" 10; then
        wait "$BLOCK_PID" 2>/dev/null
        local status=$?
        if [[ $status -eq 0 && -f "$BLOCK_FILE" ]]; then
            pass "row 12: $name"
        else
            fail "row 12: $name (writer status $status)"
        fi
    else
        fail "row 12: $name (the writer did not finish after the thaw)"
        kill -KILL "$BLOCK_PID" 2>/dev/null || true
    fi
    BLOCK_PID=
    BLOCK_FILE=
}

write_works() {
    local name=$1
    if printf probe > /mnt/freeze/probe-after 2>/dev/null; then
        pass "row 12: $name"
    else
        fail "row 12: $name"
    fi
}

wait_for_pid() {
    local pid=$1 deadline=$2
    local end=$((SECONDS + deadline))
    while ((SECONDS < end)); do
        if ! kill -0 "$pid" 2>/dev/null; then
            return 0
        fi
        sleep 0.05
    done
    return 1
}

# --- 12a: the timer thaws -------------------------------------------------
# stdin is held open with a fifo: with /dev/null it would see EOF immediately
# and thaw before the timer, which is correct behaviour but not what this case
# tests.
rm -f "$WORK/in0"
mkfifo "$WORK/in0"
"$BIN" freeze --thaw-after-ms 3000 --path /mnt/freeze \
    <"$WORK/in0" >"$WORK/auto.out" 2>"$WORK/auto.err" &
pid=$!
HOLD_PIDS="$pid"
exec 3>"$WORK/in0"
if poll_file "$WORK/auto.out" '^frozen$' 20; then
    pass "row 12: freeze printed frozen"
else
    fail "row 12: freeze never printed frozen"
fi
if start_blocked_write; then
    pass "row 12: a write is blocked while frozen"
else
    fail "row 12: a write was not blocked while frozen"
fi
if wait_for_pid "$pid" 15; then
    wait "$pid" 2>/dev/null
    status=$?
    if [[ $status -eq 0 ]]; then
        pass "row 12: timeout thaw exits 0"
    else
        fail "row 12: timeout thaw exited $status"
    fi
else
    fail "row 12: freeze did not exit after --thaw-after-ms"
    kill -KILL "$pid" 2>/dev/null || true
fi
HOLD_PIDS=
exec 3>&-
if grep -q '"reason":"timeout"' "$WORK/auto.err" && grep -q '"thaw_ok":true' "$WORK/auto.err"; then
    pass "row 12: summary says timeout and thaw_ok"
else
    fail "row 12: summary line wrong: $(cat "$WORK/auto.err")"
fi
finish_blocked_write "the blocked write completed after the automatic thaw"
write_works "writes work after the automatic thaw"

# --- 12b: stdin end-of-file thaws immediately ----------------------------
rm -f "$WORK/in"
mkfifo "$WORK/in"
"$BIN" freeze --thaw-after-ms 60000 --path /mnt/freeze \
    <"$WORK/in" >"$WORK/eof.out" 2>"$WORK/eof.err" &
pid=$!
HOLD_PIDS="$pid"
exec 3>"$WORK/in"
if poll_file "$WORK/eof.out" '^frozen$' 20; then
    pass "row 12: freeze printed frozen (stdin test)"
else
    fail "row 12: freeze never printed frozen (stdin test)"
fi
if start_blocked_write; then
    pass "row 12: a write is blocked during the stdin test"
else
    fail "row 12: a write was not blocked during the stdin test"
fi
exec 3>&-
if wait_for_pid "$pid" 10; then
    wait "$pid" 2>/dev/null
    status=$?
    if [[ $status -eq 0 ]]; then
        pass "row 12: closing stdin thaws and exits 0"
    else
        fail "row 12: closing stdin exited $status"
    fi
else
    fail "row 12: freeze did not exit after stdin closed"
    kill -KILL "$pid" 2>/dev/null || true
fi
HOLD_PIDS=
if grep -q '"reason":"stdin-eof"' "$WORK/eof.err"; then
    pass "row 12: summary says stdin-eof"
else
    fail "row 12: summary line wrong: $(cat "$WORK/eof.err")"
fi
finish_blocked_write "the blocked write completed after the stdin-eof thaw"
write_works "writes work after the stdin-eof thaw"

# --- 12c: SIGTERM thaws immediately --------------------------------------
rm -f "$WORK/in2"
mkfifo "$WORK/in2"
"$BIN" freeze --thaw-after-ms 60000 --path /mnt/freeze \
    <"$WORK/in2" >"$WORK/term.out" 2>"$WORK/term.err" &
pid=$!
HOLD_PIDS="$pid"
exec 3>"$WORK/in2"
if poll_file "$WORK/term.out" '^frozen$' 20; then
    pass "row 12: freeze printed frozen (SIGTERM test)"
else
    fail "row 12: freeze never printed frozen (SIGTERM test)"
fi
if start_blocked_write; then
    pass "row 12: a write is blocked during the SIGTERM test"
else
    fail "row 12: a write was not blocked during the SIGTERM test"
fi
kill -TERM "$pid" 2>/dev/null || true
if wait_for_pid "$pid" 10; then
    wait "$pid" 2>/dev/null
    status=$?
    if [[ $status -eq 0 ]]; then
        pass "row 12: SIGTERM thaws and exits 0"
    else
        fail "row 12: SIGTERM exited $status"
    fi
else
    fail "row 12: freeze did not exit after SIGTERM"
    kill -KILL "$pid" 2>/dev/null || true
fi
HOLD_PIDS=
exec 3>&-
if grep -q '"reason":"sigterm"' "$WORK/term.err"; then
    pass "row 12: summary says sigterm"
else
    fail "row 12: summary line wrong: $(cat "$WORK/term.err")"
fi
finish_blocked_write "the blocked write completed after the SIGTERM thaw"
write_works "writes work after the SIGTERM thaw"

# --- 12d: freezing an already frozen filesystem ---------------------------
rm -f "$WORK/in3"
mkfifo "$WORK/in3"
"$BIN" freeze --thaw-after-ms 60000 --path /mnt/freeze \
    <"$WORK/in3" >"$WORK/hold.out" 2>"$WORK/hold.err" &
pid=$!
HOLD_PIDS="$pid"
exec 3>"$WORK/in3"
poll_file "$WORK/hold.out" '^frozen$' 20 || fail "row 12: hold freeze never froze"
"$BIN" freeze --thaw-after-ms 1000 --path /mnt/freeze \
    >"$WORK/second.out" 2>"$WORK/second.err"
status=$?
if [[ $status -ne 0 ]]; then
    pass "row 12: freezing an already frozen filesystem fails (exit $status)"
else
    fail "row 12: freezing an already frozen filesystem succeeded"
fi
if grep -qi 'already frozen' "$WORK/second.err"; then
    pass "row 12: the already-frozen error explains the reason"
else
    fail "row 12: the already-frozen error is unclear: $(cat "$WORK/second.err")"
fi
exec 3>&-
wait_for_pid "$pid" 10 && wait "$pid" 2>/dev/null
HOLD_PIDS=
write_works "writes work after the hold was released"

# --- 12e: unsupported filesystem ----------------------------------------
"$BIN" freeze --thaw-after-ms 1000 --path /proc >"$WORK/unsup.out" 2>"$WORK/unsup.err"
status=$?
if [[ $status -eq 4 ]]; then
    pass "row 12: unsupported filesystem exits 4"
else
    fail "row 12: unsupported filesystem exited $status (expected 4)"
fi
if grep -qi 'does not support freezing' "$WORK/unsup.err"; then
    pass "row 12: unsupported filesystem error is clear"
else
    fail "row 12: unsupported filesystem error: $(cat "$WORK/unsup.err")"
fi

# --- 12f: no permission (as an unprivileged user) ------------------------
if command -v setpriv >/dev/null 2>&1; then
    setpriv --reuid=65534 --regid=65534 --clear-groups \
        "$BIN" freeze --thaw-after-ms 1000 --path /mnt/freeze \
        >"$WORK/perm.out" 2>"$WORK/perm.err"
    status=$?
    if [[ $status -eq 4 ]]; then
        pass "row 12: freeze without permission exits 4"
    else
        fail "row 12: freeze without permission exited $status (expected 4)"
    fi
    if grep -qi 'Operation not permitted' "$WORK/perm.err"; then
        pass "row 12: permission error names the errno"
    else
        fail "row 12: permission error: $(cat "$WORK/perm.err")"
    fi
else
    note "setpriv not available; skipping the no-permission case"
fi

# --- 12g: range checks ---------------------------------------------------
for bad in 99 60001; do
    "$BIN" freeze --thaw-after-ms "$bad" --path /mnt/freeze >/dev/null 2>"$WORK/range.err"
    status=$?
    if [[ $status -eq 2 ]]; then
        pass "row 12: --thaw-after-ms $bad is a usage error (exit 2)"
    else
        fail "row 12: --thaw-after-ms $bad exited $status (expected 2)"
    fi
done

umount /mnt/freeze || fail "could not unmount the freeze image"
if [[ "$(guest_mounts)" == "0" && "$(leftover_mount_dirs)" == "0" ]]; then
    pass "row 12: nothing left mounted after the freeze tests"
else
    fail "row 12: leftovers after the freeze tests"
fi

# ---------------------------------------------------------------------------
echo "== result"
printf 'PASS %d, FAIL %d\n' "$PASS" "$FAIL"
if [[ $FAIL -ne 0 ]]; then
    exit 1
fi
