#!/bin/sh
# Save points and comparison of a target, with real disks (design 0012 §6).
#
#   sudo tools/e2e/target_saves_root.sh <path to sysemble-guest>
#
# Needs root, the nbd kernel module, a kernel that mounts ext4, vfat and xfs,
# and: qemu-system-x86_64 with its UEFI firmware, qemu-img, qemu-nbd, sfdisk,
# losetup, mkfs.ext4, mkfs.vfat, mkfs.xfs, dumpe2fs, findmnt, sha256sum,
# python3. Everything is made under a new
# directory in /var/tmp and removed at the end; the state directory of a real
# target (/var/tmp/sysemble-target) is never touched.
#
# What is missing is reported and the script exits 0 without testing — unless
# SYSEMBLE_REQUIRE_SAVES_ROOT=1, which turns "missing" into a failure. A check
# that fails exits 1 at once and says which.
#
# It builds a disk with a partition table — 1: ext4 with a system on it,
# 2: a small ext4 that is later damaged on the newer side only, 3: vfat,
# 4: nothing, 5: xfs — starts a target on it with the real emulator, stops
# it, and then goes through: save, change the disk the way a run and a power
# cut would (one file exists only in the journal), compare, save again,
# compare two save points, go back, compare again, a save point that was
# tampered with, restores and saves cut off at each step, no room, a
# comparison cut off while things are mounted and one told to stop.
#
# Exit codes of the tool that are named below: 21 not_found, 23 running
# (design 0008 §4.1); 31 no_space, 32 mismatch (design 0012 §2.7); 99 is what
# the tool ends with when SYSEMBLE_TARGET_STOP_AFTER made it stop.

set -u
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
TOOL=${1:-}
REQUIRE=${SYSEMBLE_REQUIRE_SAVES_ROOT:-0}
CHECKS=0

say() { printf '%s\n' "$*"; }
missing() {
    say "target_saves_root: cannot run: $*"
    if [ "$REQUIRE" = 1 ]; then exit 1; fi
    exit 0
}
fail() {
    say "target_saves_root: FAILED: $*"
    exit 1
}
ok() { CHECKS=$((CHECKS + 1)); say "ok $CHECKS - $*"; }

[ -n "$TOOL" ] && [ -x "$TOOL" ] || missing "give the path of an executable sysemble-guest"
[ "$(id -u)" = 0 ] || missing "must run as root"
for program in qemu-system-x86_64 qemu-img qemu-nbd sfdisk losetup mkfs.ext4 mkfs.vfat mkfs.xfs dumpe2fs findmnt sha256sum python3; do
    command -v "$program" >/dev/null 2>&1 || missing "$program is not installed"
done
[ -d /sys/module/nbd ] || modprobe nbd max_part=16 2>/dev/null
[ -b /dev/nbd0 ] || missing "the nbd kernel module is not available"
for filesystem in ext4 vfat xfs; do
    grep -qw "$filesystem" /proc/filesystems || modprobe "$filesystem" 2>/dev/null
    grep -qw "$filesystem" /proc/filesystems || missing "this kernel does not mount $filesystem"
done

W=$(mktemp -d /var/tmp/sysemble-saves-root.XXXXXX) || fail "no scratch directory"
S=$W/state
I=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
NBD=""
LOOP=""

# The test's own block device: the highest free one, away from the lowest
# ones the tool takes.
free_nbd() {
    for k in 15 14 13 12 11 10 9 8; do
        if [ -b "/dev/nbd$k" ] && [ ! -e "/sys/block/nbd$k/pid" ]; then
            echo "/dev/nbd$k"
            return 0
        fi
    done
    return 1
}
wait_for() { # wait_for <seconds> <test words...>
    limit=$(($1 * 10)); shift
    n=0
    while [ "$n" -lt "$limit" ]; do
        if "$@" 2>/dev/null; then return 0; fi
        sleep 0.1
        n=$((n + 1))
    done
    return 1
}
connected() { [ -e "/sys/block/$(basename "$1")/pid" ] && [ -b "${1}p1" ] && [ -b "${1}p5" ]; }
# A disk that has just appeared is looked at by the device manager, which may
# read its partition table again; while it does, the partitions' nodes are
# away for a moment. Let it finish before the nodes are used.
settled() { # settled <device>
    if command -v udevadm >/dev/null 2>&1; then udevadm settle --timeout=5; fi
    wait_for 5 connected "$1"
}
released() { [ ! -e "/sys/block/$(basename "$1")/pid" ]; }
detach() {
    if [ -n "$NBD" ]; then
        qemu-nbd --disconnect "$NBD" >/dev/null 2>&1
        wait_for 5 released "$NBD"
        NBD=""
    fi
}
cleanup() {
    for point in "$W/m1" "$W/m2" "$W/m3" "$W/m5"; do
        findmnt "$point" >/dev/null 2>&1 && umount "$point" 2>/dev/null
    done
    detach
    [ -n "$LOOP" ] && losetup -d "$LOOP" 2>/dev/null
    if [ -d "$S" ]; then
        "$TOOL" target down --state-dir "$S" --instance "$I" >/dev/null 2>&1
    fi
    # Whatever a failed run of the tool left mounted or attached below $W.
    findmnt -rn -o TARGET | grep "^$W/" | sort -r | while read -r point; do umount "$point" 2>/dev/null; done
    for device in /sys/block/nbd*; do
        [ -e "$device/pid" ] || continue
        if tr '\0' ' ' < "/proc/$(cat "$device/pid")/cmdline" 2>/dev/null | grep -q "$W/"; then
            qemu-nbd --disconnect "/dev/$(basename "$device")" >/dev/null 2>&1
        fi
    done
    rm -rf "$W"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP

tool() { "$TOOL" target "$@"; }
t_status() { tool status --state-dir "$S" --instance "$I"; }
t_save() { tool save --state-dir "$S" --instance "$I"; }
t_load() { tool load --state-dir "$S" --instance "$I" --id "$1"; }
t_diff() { # t_diff <out> <from> [to]
    if [ -n "${3:-}" ]; then
        tool diff --state-dir "$S" --instance "$I" --from "$2" --to "$3" --out "$1"
    else
        tool diff --state-dir "$S" --instance "$I" --from "$2" --out "$1"
    fi
}
field() { # field <json text> <python expression over d>
    printf '%s' "$1" | python3 -c "import json,sys; d=json.load(sys.stdin); print($2)"
}
digests() { # digests <files...> : one line that changes when any of them does
    sha256sum "$@" | sha256sum | cut -c1-64
}
nothing_left() { # nothing_left <what was done>
    if findmnt -rn -o TARGET | grep -q "^$S/"; then fail "$1 left something mounted under the state directory"; fi
    for device in /sys/block/nbd*; do
        [ -e "$device/pid" ] || continue
        if tr '\0' ' ' < "/proc/$(cat "$device/pid")/cmdline" 2>/dev/null | grep -q "$S/"; then
            fail "$1 left $(basename "$device") attached"
        fi
    done
    [ ! -e "$S/diff.tmp" ] || fail "$1 left diff.tmp behind"
    [ ! -e "$S/restore.tmp" ] || fail "$1 left restore.tmp behind"
    [ ! -e "$S/restore.json" ] || fail "$1 left restore.json behind"
    if ls "$S/saves" 2>/dev/null | grep -q '^\.new-'; then fail "$1 left an unfinished save point behind"; fi
}

# ---------------------------------------------------------------------------
say "# 1. a disk with a partition table: ext4 with a system, a small ext4, vfat, nothing, xfs"
truncate -s 448M "$W/disk.raw" || fail "cannot create the disk"
printf 'label: gpt\nsize=64MiB, type=L\nsize=8MiB, type=L\nsize=16MiB, type=U\nsize=8MiB, type=L\nsize=320MiB, type=L\n' \
    | sfdisk -q "$W/disk.raw" || fail "sfdisk"
LOOP=$(losetup --find --show --partscan "$W/disk.raw") || fail "losetup"
wait_for 5 test -b "${LOOP}p5" || fail "the partitions of $LOOP did not appear"
if command -v udevadm >/dev/null 2>&1; then udevadm settle --timeout=5; fi
wait_for 5 test -b "${LOOP}p5" || fail "the partitions of $LOOP went away"
mkfs.ext4 -q -F "${LOOP}p1" || fail "mkfs.ext4 on 1"
mkfs.ext4 -q -F "${LOOP}p2" || fail "mkfs.ext4 on 2"
mkfs.vfat "${LOOP}p3" >/dev/null || fail "mkfs.vfat"
mkfs.xfs -q -f "${LOOP}p5" || fail "mkfs.xfs"
mkdir -p "$W/m1" "$W/m2" "$W/m3" "$W/m5"
mount "${LOOP}p1" "$W/m1" || fail "mount 1"
mkdir -p "$W/m1/etc" "$W/m1/home/u"
printf 'ID=test\nNAME="Saves root test"\n' > "$W/m1/etc/os-release"
printf 'one\n' > "$W/m1/etc/hostname"
printf 'kept until t1\n' > "$W/m1/home/u/keep.txt"
printf 'never touched\n' > "$W/m1/home/u/stay.txt"
umount "$W/m1" || fail "umount 1"
mount "${LOOP}p2" "$W/m2" || fail "mount 2"
printf 'on the small one\n' > "$W/m2/note.txt"
umount "$W/m2" || fail "umount 2"
mount "${LOOP}p3" "$W/m3" || fail "mount 3"
mkdir -p "$W/m3/EFI/BOOT"
printf 'x' > "$W/m3/EFI/BOOT/BOOTX64.EFI"
umount "$W/m3" || fail "umount 3"
mount "${LOOP}p5" "$W/m5" || fail "mount 5"
mkdir -p "$W/m5/data"
printf 'old\n' > "$W/m5/data/old.txt"
umount "$W/m5" || fail "umount 5"
losetup -d "$LOOP"; LOOP=""
ok "the disk is made"

# ---------------------------------------------------------------------------
say "# 2. a target on it: started with the real emulator, stopped, disks kept"
cat > "$W/launch.json" <<EOF
{"version":1,"instance":"$I","arch":"x86_64","firmware":"uefi","cpus":1,"memory_mb":256,"display":false,
 "main":{"path":"$W/disk.raw","media":"disk"},"disks":[{"blank_gb":1}]}
EOF
out=$(tool up --state-dir "$S" --instance "$I" --launch "$W/launch.json") || fail "up: $out"
[ "$(field "$out" 'd["state"]')" = running ] || fail "up did not say running: $out"
out=$(t_save); code=$?
[ "$code" = 23 ] || fail "save on a running target: exit $code, expected 23 (running): $out"
out=$(tool down --state-dir "$S" --instance "$I" --keep) || fail "down --keep: $out"
[ "$(field "$(t_status)" 'd["state"]')" = stopped ] || fail "not stopped after down --keep"
[ "$(field "$(t_status)" 'd["saves"]')" = "[]" ] || fail "a new target already has save points"
for name in overlay.qcow2 disk-1.qcow2 vars.fd; do
    [ -f "$S/$name" ] || fail "the state directory has no $name"
done
ok "a stopped target with an overlay, a blank disk and firmware variables"

# ---------------------------------------------------------------------------
say "# 3. the first save point"
out=$(t_save) || fail "save: $out"
[ "$(field "$out" 'd["id"]')" = t1 ] || fail "the first save point is not t1: $out"
[ "$(field "$out" '[f["name"] for f in d["files"]]')" = "['overlay.qcow2', 'disk-1.qcow2', 'vars.fd']" ] \
    || fail "the files of the save point are not the three, in order: $out"
for name in overlay.qcow2 disk-1.qcow2 vars.fd; do
    cmp -s "$S/$name" "$S/saves/t1/$name" || fail "saves/t1/$name is not a copy of $name"
    want=$(field "$out" "[f['sha256'] for f in d['files'] if f['name']=='$name'][0]")
    have=$(sha256sum "$S/saves/t1/$name" | cut -c1-64)
    [ "$want" = "$have" ] || fail "the digest reported for $name is not the digest of the copy"
done
[ -f "$S/saves/t1/save.json" ] || fail "no save.json"
[ "$(field "$(t_status)" 'd["saves"]')" = "['t1']" ] || fail "status does not list t1"
nothing_left "save"
ok "t1 holds exact copies, with the digests it reported"

# ---------------------------------------------------------------------------
say "# 4. the disk changes as a run and a power cut would leave it"
NBD=$(free_nbd) || fail "no free nbd device"
qemu-nbd --cache=directsync --format=qcow2 --connect="$NBD" "$S/overlay.qcow2" || fail "attach the overlay"
wait_for 5 connected "$NBD" || fail "the overlay's partitions did not appear on $NBD"
settled "$NBD" || fail "the overlay's partitions went away on $NBD"
mount "${NBD}p3" "$W/m3" || fail "mount vfat of the overlay"
printf 'y' > "$W/m3/EFI/BOOT/NEW.EFI"
umount "$W/m3" || fail "umount vfat of the overlay"
mount "${NBD}p5" "$W/m5" || fail "mount xfs of the overlay"
printf 'new\n' > "$W/m5/data/new.txt"
umount "$W/m5" || fail "umount xfs of the overlay"
# Partition 2 keeps the bytes that say "ext4" and loses what a mount needs:
# the older side will mount, the newer one will not.
dd if=/dev/urandom of="${NBD}p2" bs=2048 seek=1 count=32 conv=notrunc 2>/dev/null || fail "damage partition 2"
mount "${NBD}p1" "$W/m1" || fail "mount ext4 of the overlay"
printf 'two\n' > "$W/m1/etc/hostname"
rm "$W/m1/home/u/keep.txt"
printf 'added after t1\n' > "$W/m1/home/u/added.txt"
sync
# This one reaches the disk through the journal only: written, fsync'ed, and
# the disk image is taken away while the filesystem is still mounted.
dd if=/dev/zero of="$W/m1/home/u/fsynced.bin" bs=4k count=1 conv=fsync 2>/dev/null || fail "dd"
cp --sparse=always "$S/overlay.qcow2" "$W/crashed.qcow2" || fail "copy of the overlay"
umount "$W/m1" || fail "umount ext4 of the overlay"
detach
mv -f "$W/crashed.qcow2" "$S/overlay.qcow2" || fail "put the cut-off overlay in place"
NBD=$(free_nbd) || fail "no free nbd device"
qemu-nbd --read-only --format=qcow2 --connect="$NBD" "$S/overlay.qcow2" || fail "attach read-only"
wait_for 5 connected "$NBD" || fail "partitions did not appear"
settled "$NBD" || fail "partitions went away"
dumpe2fs -h "${NBD}p1" 2>/dev/null | grep -q needs_recovery \
    || fail "the cut-off filesystem does not need its journal replayed; this test would not test what it is for"
detach
ok "the current disk has a journal waiting to be replayed"

# ---------------------------------------------------------------------------
check_changes() { # check_changes <report file> <from> <to or null>
    python3 - "$1" "$2" "$3" <<'PY' || fail "the comparison is not what was done to the disk"
import json, sys
d = json.load(open(sys.argv[1]))
problems = []
def need(cond, text):
    if not cond:
        problems.append(text)
need(d.get("version") == 1, "version is not 1")
need(d.get("from") == sys.argv[2], "from is %r" % d.get("from"))
want_to = None if sys.argv[3] == "null" else sys.argv[3]
need(d.get("to") == want_to, "to is %r" % d.get("to"))
need(d.get("firmware_vars") == "same", "firmware_vars is %r" % d.get("firmware_vars"))
disks = {e["disk"]: e for e in d.get("disks", [])}
need(set(disks) == {"main", "disk-1"}, "disks are %r" % sorted(disks))
parts = {p["number"]: p for p in disks.get("main", {}).get("partitions", [])}
need(set(parts) == {1, 3, 5}, "compared partitions of main are %r" % sorted(parts))
need(disks.get("disk-1", {}).get("partitions") == [], "disk-1 has compared partitions")
def paths(part, kind):
    # vfat does not keep the case of a short name apart; the others do.
    fold = part.get("filesystem") == "vfat"
    out = set()
    for e in part.get("report", {}).get("files", {}).get(kind, []):
        path = e.get("path") if isinstance(e, dict) else e
        out.add(path.lower() if fold else path)
    return out
if 1 in parts:
    p = parts[1]
    need(p.get("filesystem") == "ext4", "partition 1 is %r" % p.get("filesystem"))
    need(p.get("system") is True, "partition 1 is not seen as a system")
    need(paths(p, "added") == {"/home/u/added.txt", "/home/u/fsynced.bin"}, "added on 1: %r" % sorted(paths(p, "added")))
    need(paths(p, "removed") == {"/home/u/keep.txt"}, "removed on 1: %r" % sorted(paths(p, "removed")))
    need(paths(p, "modified") == {"/etc/hostname"}, "modified on 1: %r" % sorted(paths(p, "modified")))
if 3 in parts:
    p = parts[3]
    need(p.get("filesystem") == "vfat", "partition 3 is %r" % p.get("filesystem"))
    need(p.get("system") is False, "partition 3 is seen as a system")
    need(paths(p, "added") == {"/efi/boot/new.efi"}, "added on 3: %r" % sorted(paths(p, "added")))
    need(not paths(p, "removed") and not paths(p, "modified"), "more than one change on 3")
    need(p.get("report", {}).get("packages", {}).get("manager") is None, "packages were compared on 3")
if 5 in parts:
    p = parts[5]
    need(p.get("filesystem") == "xfs", "partition 5 is %r" % p.get("filesystem"))
    need(p.get("system") is False, "partition 5 is seen as a system")
    need(paths(p, "added") == {"/data/new.txt"}, "added on 5: %r" % sorted(paths(p, "added")))
    need(not paths(p, "removed") and not paths(p, "modified"), "more than one change on 5")
skipped = sorted((e["disk"], e["partition"]) for e in d.get("skipped", []))
need(skipped == [("disk-1", 0), ("main", 2), ("main", 4)], "skipped is %r" % d.get("skipped"))
for e in d.get("skipped", []):
    need(isinstance(e.get("reason"), str) and e["reason"], "a skipped entry without a reason")
    if (e["disk"], e["partition"]) == ("main", 2):
        # Recognised as ext4 on both sides, mounted on the older one only.
        need("mount" in e["reason"].lower(), "partition 2 was not skipped for a failed mount: %r" % e["reason"])
for text in problems:
    print("  " + text)
sys.exit(1 if problems else 0)
PY
}

say "# 5. compare t1 with now"
before=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd" "$S/saves/t1/overlay.qcow2" "$S/saves/t1/disk-1.qcow2" "$S/saves/t1/vars.fd" "$W/disk.raw")
out=$(t_diff "$W/diff-now.json" t1) || fail "diff: $out"
have=$(sha256sum "$W/diff-now.json" | cut -c1-64)
[ "$(field "$out" 'd["sha256"]')" = "$have" ] || fail "the digest diff reported is not the digest of the report"
[ "$(field "$out" 'd["bytes"]')" = "$(wc -c < "$W/diff-now.json" | tr -d ' ')" ] || fail "the length diff reported is not the length of the report"
check_changes "$W/diff-now.json" t1 null
after=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd" "$S/saves/t1/overlay.qcow2" "$S/saves/t1/disk-1.qcow2" "$S/saves/t1/vars.fd" "$W/disk.raw")
[ "$before" = "$after" ] || fail "comparing changed a disk, a save point or the main image"
nothing_left "diff"
ok "the comparison lists exactly what was done, the journal-only file included, and changed nothing"
ok "a pair of which only the older side mounts is skipped and nothing stays mounted; two xfs states mount side by side"

say "# 6. a second save point, and the two compared with each other"
out=$(t_save) || fail "second save: $out"
[ "$(field "$out" 'd["id"]')" = t2 ] || fail "the second save point is not t2: $out"
[ "$(field "$(t_status)" 'd["saves"]')" = "['t1', 't2']" ] || fail "status does not list t1, t2"
out=$(t_diff "$W/diff-12.json" t1 t2) || fail "diff t1 t2: $out"
check_changes "$W/diff-12.json" t1 t2
out=$(t_diff "$W/x.json" t1 t9); code=$?
[ "$code" = 21 ] || fail "diff with a save point that is not there: exit $code, expected 21 (not_found): $out"
out=$(t_load t9); code=$?
[ "$code" = 21 ] || fail "load of a save point that is not there: exit $code, expected 21: $out"
nothing_left "diff of two save points"
ok "t1 against t2 gives the same list"

say "# 7. back to t1"
out=$(t_load t1) || fail "load t1: $out"
for name in overlay.qcow2 disk-1.qcow2 vars.fd; do
    cmp -s "$S/$name" "$S/saves/t1/$name" || fail "after load, $name is not what t1 holds"
done
[ "$(field "$(t_status)" 'd["saves"]')" = "['t1', 't2']" ] || fail "going back took a save point away"
out=$(t_diff "$W/diff-back.json" t1) || fail "diff after load: $out"
python3 - "$W/diff-back.json" <<'PY' || fail "after going back to t1 there are still differences from t1"
import json, sys
d = json.load(open(sys.argv[1]))
bad = 0
for disk in d["disks"]:
    for part in disk["partitions"]:
        files = part["report"]["files"]
        if files["added"] or files["removed"] or files["modified"]:
            print("  differences on", disk["disk"], part["number"], files)
            bad = 1
sys.exit(bad)
PY
nothing_left "load"
ok "the disks are t1 again, byte for byte, and both save points are still there"

say "# 8. a save point that was tampered with is refused and nothing changes"
cp "$S/saves/t2/overlay.qcow2" "$W/t2-overlay.keep"
printf 'X' | dd of="$S/saves/t2/overlay.qcow2" bs=1 seek=70000 conv=notrunc 2>/dev/null
before=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
out=$(t_load t2); code=$?
[ "$code" = 32 ] || fail "load of a changed save point: exit $code, expected 32 (mismatch): $out"
after=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
[ "$before" = "$after" ] || fail "a refused load changed the current disks"
nothing_left "a refused load"
cp "$W/t2-overlay.keep" "$S/saves/t2/overlay.qcow2"
ok "mismatch, and the current disks were not touched"

say "# 9. a restore that is cut off after the first file is finished by the next command"
SYSEMBLE_TARGET_STOP_AFTER=load-rename-1 "$TOOL" target load --state-dir "$S" --instance "$I" --id t2 >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
[ -e "$S/restore.json" ] || fail "no marker after a restore cut off between renames"
out=$(t_status) || fail "status while a restore is unfinished: $out"
out=$(t_diff "$W/diff-rolled.json" t2) || fail "diff after a cut-off restore: $out"
for name in overlay.qcow2 disk-1.qcow2 vars.fd; do
    cmp -s "$S/$name" "$S/saves/t2/$name" || fail "after tidying up, $name is not what t2 holds"
done
nothing_left "tidying up a cut-off restore"
ok "rolled forward: all three files are t2"

say "# 10. a restore that is cut off before the marker leaves the disks alone"
before=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
SYSEMBLE_TARGET_STOP_AFTER=load-copied "$TOOL" target load --state-dir "$S" --instance "$I" --id t1 >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
[ ! -e "$S/restore.json" ] || fail "a marker before everything was verified"
out=$(t_save) || fail "save after a cut-off restore: $out"
[ "$(field "$out" 'd["id"]')" = t3 ] || fail "the next save point is not t3: $out"
after=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
[ "$before" = "$after" ] || fail "a restore cut off before its marker changed the disks"
nothing_left "tidying up a restore cut off early"
ok "not started: the disks are as they were"

say "# 11. a comparison that is cut off while things are mounted is taken down by the next command"
SYSEMBLE_TARGET_STOP_AFTER=diff-mounted "$TOOL" target diff --state-dir "$S" --instance "$I" --from t1 --out "$W/never.json" >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
findmnt -rn -o TARGET | grep -q "^$S/" || fail "the cut-off comparison left nothing mounted; the test asked it to"
out=$(t_diff "$W/diff-after-cut.json" t1) || fail "diff after a cut-off diff: $out"
nothing_left "a comparison after a cut-off one"
ok "the next comparison cleared the leftovers and ran"

say "# 12. a save that is cut off, twice, leaves no half save point"
SYSEMBLE_TARGET_STOP_AFTER=save-copied-1 "$TOOL" target save --state-dir "$S" --instance "$I" >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
ls -A "$S/saves" | grep -q '^\.new-' || fail "the cut-off save left nothing behind; the test asked it to"
[ "$(field "$(t_status)" 'd["saves"]')" = "['t1', 't2', 't3']" ] || fail "status lists a save point that was never finished"
SYSEMBLE_TARGET_STOP_AFTER=save-json "$TOOL" target save --state-dir "$S" --instance "$I" >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
[ "$(field "$(t_status)" 'd["saves"]')" = "['t1', 't2', 't3']" ] || fail "status lists a save point that was never finished"
out=$(t_save) || fail "save after two cut-off saves: $out"
[ "$(field "$out" 'd["id"]')" = t4 ] || fail "the save point after two cut-off ones is not t4: $out"
nothing_left "a save after cut-off saves"
ok "the next save is t4 and the two half ones are gone"

say "# 13. a restore that is cut off right after its marker is finished by down --keep"
before=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
SYSEMBLE_TARGET_STOP_AFTER=load-marker "$TOOL" target load --state-dir "$S" --instance "$I" --id t1 >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
[ -e "$S/restore.json" ] || fail "no marker after a restore cut off behind its marker"
after=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
[ "$before" = "$after" ] || fail "a file was replaced before the tool was told to stop"
out=$(tool down --state-dir "$S" --instance "$I" --keep) || fail "down --keep with an unfinished restore: $out"
for name in overlay.qcow2 disk-1.qcow2 vars.fd; do
    cmp -s "$S/$name" "$S/saves/t1/$name" || fail "after down --keep, $name is not what t1 holds"
done
nothing_left "down --keep with an unfinished restore"
ok "down --keep rolled it forward: all three files are t1"

say "# 14. a restore that is cut off after the last file, with only its marker left to remove"
SYSEMBLE_TARGET_STOP_AFTER=load-renamed "$TOOL" target load --state-dir "$S" --instance "$I" --id t2 >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
[ -e "$S/restore.json" ] || fail "no marker after a restore cut off behind its last rename"
for name in overlay.qcow2 disk-1.qcow2 vars.fd; do
    cmp -s "$S/$name" "$S/saves/t2/$name" || fail "cut off after the last rename, but $name is not what t2 holds"
done
out=$(t_status) || fail "status while only the marker is left: $out"
out=$(t_load t1) || fail "load after a restore that only had its marker left: $out"
for name in overlay.qcow2 disk-1.qcow2 vars.fd; do
    cmp -s "$S/$name" "$S/saves/t1/$name" || fail "after the next load, $name is not what t1 holds"
done
nothing_left "a load after a restore that only had its marker left"
ok "the marker was cleared and the next restore ran: all three files are t1"

say "# 15. no room: refused, and nothing is left or changed"
HUGE=4611686018427387904
before=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
out=$(SYSEMBLE_TARGET_SPACE_RESERVE_BYTES=$HUGE "$TOOL" target save --state-dir "$S" --instance "$I" 2>/dev/null); code=$?
[ "$code" = 31 ] || fail "save without room: exit $code, expected 31 (no_space): $out"
out=$(SYSEMBLE_TARGET_SPACE_RESERVE_BYTES=$HUGE "$TOOL" target load --state-dir "$S" --instance "$I" --id t2 2>/dev/null); code=$?
[ "$code" = 31 ] || fail "load without room: exit $code, expected 31 (no_space): $out"
out=$(SYSEMBLE_TARGET_SPACE_RESERVE_BYTES=$HUGE "$TOOL" target diff --state-dir "$S" --instance "$I" --from t1 --out "$W/never.json" 2>/dev/null); code=$?
[ "$code" = 31 ] || fail "diff without room: exit $code, expected 31 (no_space): $out"
after=$(digests "$S/overlay.qcow2" "$S/disk-1.qcow2" "$S/vars.fd")
[ "$before" = "$after" ] || fail "a refused save, load or diff changed the current disks"
[ "$(field "$(t_status)" 'd["saves"]')" = "['t1', 't2', 't3', 't4']" ] || fail "a refused save made a save point"
nothing_left "save, load and diff without room"
ok "no_space three times, and everything is as it was"

say "# 16. a comparison that is told to stop leaves nothing, wherever it was"
"$TOOL" target diff --state-dir "$S" --instance "$I" --from t2 --out "$W/stopped.json" >/dev/null 2>&1 &
pid=$!
sleep 0.3
kill -TERM "$pid" 2>/dev/null
wait "$pid"; code=$?
say "  (it ended with exit $code)"
nothing_left "a comparison that was told to stop"
out=$(t_diff "$W/diff-after-stop.json" t1) || fail "diff after a stopped one: $out"
nothing_left "a comparison after a stopped one"
ok "nothing mounted, nothing attached, and the next comparison runs"

say "# 17. the target starts on the restored disks, and going down removes everything"
out=$(tool up --state-dir "$S" --instance "$I" --resume) || fail "up --resume after load: $out"
[ "$(field "$out" 'd["boot"]')" = 2 ] || fail "the second start is not boot 2: $out"
"$TOOL" target diff --state-dir "$S" --instance "$I" --from t1 --out "$W/never.json" >/dev/null 2>&1; code=$?
[ "$code" = 23 ] || fail "diff on a running target: exit $code, expected 23 (running)"
tool down --state-dir "$S" --instance "$I" --keep >/dev/null || fail "down --keep"
SYSEMBLE_TARGET_STOP_AFTER=diff-mounted "$TOOL" target diff --state-dir "$S" --instance "$I" --from t1 --out "$W/never.json" >/dev/null 2>&1; code=$?
[ "$code" = 99 ] || fail "the tool did not stop where the test asked it to (exit $code)"
out=$(tool down --state-dir "$S" --instance "$I") || fail "down with a cut-off comparison's leftovers: $out"
[ ! -e "$S" ] || fail "down left the state directory"
if findmnt -rn -o TARGET | grep -q "^$S/"; then fail "down left something mounted"; fi
ok "down takes the leftovers and the save points with it"

say "target_saves_root: all $CHECKS checks passed"
exit 0
