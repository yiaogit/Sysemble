#!/usr/bin/env bash
# Static checks of the checker machine's recipe: no container, no network.
# bash 3.2+ and python3.
set -u
HERE=$(cd "$(dirname "$0")/.." && pwd -P)
ROOT=$(cd "$HERE/../../.." && pwd -P)
TMP=$(mktemp -d) || exit 1
trap 'rm -rf "$TMP"' EXIT
PASS=0 FAIL=0
ok() { PASS=$((PASS + 1)); printf 'PASS %s\n' "$1"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL %s\n' "$1"; }
expect() { # name rc-expected text-expected command...
  local name=$1 rc=$2 text=$3 got said
  shift 3
  said=$("$@" 2>&1); got=$?
  case "$said" in
    *"$text"*) [ "$got" -eq "$rc" ] && { ok "$name"; return; } ;;
  esac
  bad "$name: rc=$got, said: $said"
}

for script in build-checker.sh in-container-build.sh; do
  bash -n "$HERE/$script" && [ -x "$HERE/$script" ] && ok "$script parses and is executable" || bad "$script"
done
sh -n "$HERE/init" && [ -x "$HERE/init" ] && ok "init parses and is executable" || bad "init"

# The two halves name the same things.
rust="$ROOT/crates/sysemble-runtime/src/target/peer/checker"
grep -q "IMAGE_VERSION: &str = \"$(cat "$HERE/version")\"" "$rust/image.rs" && ok "one version" || bad "version"
port=$(sed -n 's/^pub const LINK_PORT: u16 = \([0-9]*\);/\1/p' "$rust/mod.rs")
grep -q -e "--listen 192.168.127.2:$port " "$HERE/init" && ok "one port" || bad "port [$port]"
protocol=$(sed -n 's/^pub const PROTOCOL: u64 = \([0-9]*\);/\1/p' "$rust/mod.rs")
grep -q "^PROTOCOL=$protocol\$" "$HERE/in-container-build.sh" \
  && grep -q "^pub const PROTOCOL: u64 = $protocol;" "$ROOT/crates/sysemble-guest/src/target/checker.rs" \
  && ok "one protocol" || bad "protocol [$protocol]"

build="$HERE/build-checker.sh"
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
manifest = {"schema": 1, "name": "sysemble-checker", "version": version, "protocol": 2, "arch": "arm64",
            "disk": {"path": "checker.img", "size_bytes": len(disk), "sha256": ""}}
exec(change if change.startswith("disk[") else "")
manifest["disk"]["sha256"] = hashlib.sha256(disk).hexdigest()
exec("" if change.startswith("disk[") else change)
open(os.path.join(directory, "checker.img"), "wb").write(disk)
json.dump(manifest, open(os.path.join(directory, "sysemble-checker.json"), "w"))
PY
}
make_image ""
expect "a good image" 0 "OK sysemble-checker" bash "$build" --verify "$TMP/image"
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
make_image 'manifest["disk"]["sha256"] = "0" * 64'
expect "another disk" 1 "not the one the manifest names" bash "$build" --verify "$TMP/image"
make_image 'disk[512:520] = bytes(8)'
expect "no partition table" 1 "no partition table" bash "$build" --verify "$TMP/image"
expect "no image" 1 "cannot be read" bash "$build" --verify "$TMP/none"

printf '\n%d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
