#!/usr/bin/env bash
# Static checks of the disk reader's recipe: no container, no network.
# bash 3.2+ and python3.
set -u
HERE=$(cd "$(dirname "$0")/.." && pwd -P)
ROOT=$(cd "$HERE/../../.." && pwd -P)
TMP=$(mktemp -d) || exit 1
trap 'rm -rf "$TMP"' EXIT
PASS=0 FAIL=0
ok() { PASS=$((PASS + 1)); printf 'PASS %s\n' "$1"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL %s\n' "$1"; }
is() { # name got expected
  if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: [$2], not [$3]"; fi
}
expect() { # name rc-expected text-expected command...
  local name=$1 rc=$2 text=$3 got said
  shift 3
  said=$("$@" 2>&1); got=$?
  case "$said" in
    *"$text"*) [ "$got" -eq "$rc" ] && { ok "$name"; return; } ;;
  esac
  bad "$name: rc=$got, said: $said"
}

for script in build-reader.sh in-container-build.sh add-openscap.sh tests/base-from-packages.sh tests/try-in-qemu.sh; do
  if bash -n "$HERE/$script" && [ -x "$HERE/$script" ]; then ok "$script parses and is executable"; else bad "$script"; fi
done
if sh -n "$HERE/init" && [ -x "$HERE/init" ]; then ok "init parses and is executable"; else bad "init"; fi
if command -v shellcheck >/dev/null 2>&1; then
  expect "shellcheck has nothing to say" 0 "" shellcheck "$HERE"/*.sh "$HERE/tests/base-from-packages.sh" \
    "$HERE/tests/try-in-qemu.sh" "$HERE/tests/reader_test.sh"
  expect "nor about init" 0 "" shellcheck -s sh "$HERE/init"
fi

# The halves name the same things: the job's version is the protocol's, and
# init calls the tool as it wants to be called.
job="$ROOT/crates/sysemble-audit/src/job.rs"
protocol=$(sed -n 's/^pub const JOB_VERSION: u32 = \([0-9]*\);/\1/p' "$job")
is "one protocol" "$(sed -n 's/^PROTOCOL=//p' "$HERE/in-container-build.sh")" "$protocol"
expect "the same in --verify" 0 "" grep -q "(\"protocol\", $protocol)" "$HERE/build-reader.sh"
runtime=$(grep -rl --include=image.rs sysemble-reader "$ROOT/crates/sysemble-runtime/src" 2>/dev/null | head -n 1)
if [ -n "$runtime" ]; then
  expect "one version" 0 "" grep -q "IMAGE_VERSION: &str = \"$(cat "$HERE/version")\"" "$runtime"
fi
usage=$(sed -n 's/^const USAGE: &str = "usage: sysemble-guest \(.*\)";/\1/p' "$ROOT/crates/sysemble-guest/src/disk/mod.rs")
called=$(sed -n 's/^.*chroot \/root \/bin\/sysemble-guest //p' "$HERE/init")
is "init calls the tool as it says" "$(printf '%s' "$called" | sed 's#/dev/vd[bc]#<DEVICE>#g')" "$usage"

# A report names the way to an image with OpenSCAP; it has to be there.
expect "the way to OpenSCAP is as the report says" 0 "" \
  grep -q 'engine/vm/reader/build-reader.sh --with-openscap' "$ROOT/crates/sysemble-guest/src/disk/scap.rs"
expect "and as the script says" 0 "--with-openscap" bash "$HERE/build-reader.sh" --help

# Which drivers are loaded, and in which order.
kernel="$TMP/kernel"
mkdir "$kernel"
printf '%s\n' 'kernel/fs/ext4/ext4.ko.xz: kernel/fs/jbd2/jbd2.ko.xz kernel/lib/crc16.ko.xz' \
  'kernel/fs/jbd2/jbd2.ko.xz:' 'kernel/lib/crc16.ko.xz:' 'kernel/crypto/crc32c_generic.ko.xz:' \
  'kernel/arch/arm64/crypto/crc32-ce.ko.xz: kernel/lib/crc16.ko.xz' \
  'kernel/fs/nls/nls_iso8859-1.ko.xz:' >"$kernel/modules.dep"
printf '%s\n' 'kernel/drivers/block/virtio_blk.ko' >"$kernel/modules.builtin"
printf '%s\n' '# comment' 'softdep ext4 pre: crc32c' 'softdep crc32c_generic pre: ext4' >"$kernel/modules.softdep"
printf '%s\n' 'alias fs-ext4 ext4' 'alias crc32c crc32c_generic' 'alias crc32c crc32_ce' >"$kernel/modules.alias"
drivers() { python3 "$HERE/drivers.py" "$kernel" "$@" | tr '\n' ';'; }
is "a driver behind all it needs, also what it asks for by name" "$(drivers ext4)" \
  "module ext4;load kernel/lib/crc16.ko.xz;load kernel/fs/jbd2/jbd2.ko.xz;load kernel/crypto/crc32c_generic.ko.xz;load kernel/arch/arm64/crypto/crc32-ce.ko.xz;load kernel/fs/ext4/ext4.ko.xz;"
is "built in, missing, and a name with a dash" "$(drivers virtio_blk f2fs nls_iso8859_1)" \
  "built-in virtio_blk;missing f2fs;module nls_iso8859_1;load kernel/fs/nls/nls_iso8859-1.ko.xz;"

# The exchange disk, as the harness writes it.
python3 "$HERE/tests/exchange.py" job "$TMP/exchange"
is "the job's mark" "$(head -c 15 "$TMP/exchange" | tr -d '\n')" "sysemble-job-1"
expect "a disk without an answer" 1 "no answer was written" python3 "$HERE/tests/exchange.py" answer "$TMP/exchange"

build="$HERE/build-reader.sh"
expect "--help" 0 "Usage:" bash "$build" --help
expect "an unknown argument" 2 "unknown argument" bash "$build" --nonsense
expect "an option without its value" 2 "requires a value" bash "$build" --out

make_image() { # manifest-change (python)
  rm -rf "$TMP/image"; mkdir "$TMP/image"
  python3 - "$TMP/image" "$(cat "$HERE/version")" "$1" <<'PY'
import hashlib, json, os, sys
directory, version, change = sys.argv[1:4]
disk = bytearray(8192)
disk[512:520] = b"EFI PART"
manifest = {"schema": 1, "name": "sysemble-reader", "version": version, "protocol": 1, "arch": "arm64",
            "filesystems": ["ext4", "vfat"],
            "disk": {"path": "reader.img", "size_bytes": len(disk), "sha256": ""}}
exec(change if change.startswith("disk[") else "")
manifest["disk"]["sha256"] = hashlib.sha256(disk).hexdigest()
exec("" if change.startswith("disk[") else change)
open(os.path.join(directory, "reader.img"), "wb").write(disk)
json.dump(manifest, open(os.path.join(directory, "sysemble-reader.json"), "w"))
PY
}
make_image ""
expect "a good image" 0 "without OpenSCAP" bash "$build" --verify "$TMP/image"
make_image 'manifest["arch"] = "amd64"'
if [ "$(uname -s)" = Darwin ]; then
  expect "one a Mac cannot start" 1 "arch is 'amd64', not 'arm64'" bash "$build" --verify "$TMP/image"
else
  expect "a good image for x86_64" 0 ", amd64, " bash "$build" --verify "$TMP/image"
fi
make_image 'manifest["arch"] = "riscv64"'
expect "another architecture" 1 "arch is 'riscv64'" bash "$build" --verify "$TMP/image"
make_image 'manifest["version"] = "0.0.1"'
expect "another version" 1 "version is" bash "$build" --verify "$TMP/image"
make_image 'manifest["filesystems"] = ["vfat"]'
expect "one that reads no ext4" 1 "without ext4" bash "$build" --verify "$TMP/image"
make_image 'manifest.update(openscap="1.4.6", content={"name": "guide", "version": "0.1.83"})'
expect "one with OpenSCAP" 0 "OpenSCAP 1.4.6 with guide 0.1.83" bash "$build" --verify "$TMP/image"
make_image 'manifest["openscap"] = "1.4.6"'
expect "one with OpenSCAP and no rules" 1 "and not both" bash "$build" --verify "$TMP/image"
make_image 'manifest["disk"]["sha256"] = "0" * 64'
expect "another disk" 1 "not the one the manifest names" bash "$build" --verify "$TMP/image"
make_image 'disk[512:520] = bytes(8)'
expect "no partition table" 1 "no partition table" bash "$build" --verify "$TMP/image"
expect "no image" 1 "cannot be read" bash "$build" --verify "$TMP/none"

printf '\n%d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
