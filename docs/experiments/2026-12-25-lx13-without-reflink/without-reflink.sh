#!/bin/bash
# Checkpoint, restore, reset and compare where no two files can share blocks:
# the workspace's disk is in a directory without copy-on-write, the images and
# the checkpoints are not, so that every clone is refused and becomes a copy.
# Not part of the product.
here="$(cd "$(dirname "$0")" && pwd)"; repo="$(cd "$here/../.." && pwd)"; cd "$repo"
exec 9>>/run/user/1000/sysemble-vm.lock; flock 9
export SYSEMBLE_HOME="$here/home-copy" SYSEMBLE_VM_HELPER="$repo/engine/vm/linux/target/release/sysemble-vm"
export SYSEMBLE_VM_IMAGE_DIR="$repo/engine/vm/image/build"
cli="$repo/target/debug/sysemble"; work="$here/work-copy"
rm -rf "$SYSEMBLE_HOME" "$work"; mkdir -p "$SYSEMBLE_HOME/workspaces" "$work"; chattr +C "$SYSEMBLE_HOME/workspaces"
"$repo/target/debug/sysemble-testhost" --home "$SYSEMBLE_HOME" --trust-client-actor >"$here/copy-host.log" 2>&1 9>&- &
host=$!
for i in $(seq 200); do grep -q '^ready ' "$here/copy-host.log" && break; sleep 0.1; done
say() { printf '\n== %s\n' "$*"; local t=$(date +%s%N); timeout 200 "$cli" "$@" 9>&- 2>&1 | grep -v "^waiting for job"; local rc=${PIPESTATUS[0]}; printf -- '-- rc=%s, %s ms\n' $rc $(( ($(date +%s%N) - t) / 1000000 )); }
in_guest() { timeout 60 "$cli" env exec dev -- sh -c "$1" 9>&-; }
"$cli" env up --name dev --repo "$work" --cpus 2 --memory-mb 2048 --wait=180 --json 9>&- | jq -c '{ok, warnings: .data.result.warnings}'
dev="$SYSEMBLE_HOME/workspaces/dev"
mkdir -p "$dev/checkpoints"; chattr -C "$dev/checkpoints"
lsattr -d "$dev" "$dev/checkpoints" "$dev/vm-disk.img" | sed "s|$here/||"
in_guest 'echo one > /home/dev/state; sync'
in_guest 'setsid sh -c "i=0; while :; do i=\$((i+1)); echo \$i >> /home/dev/ticks; dd if=/dev/urandom of=/home/dev/noise bs=64k count=16 conv=fsync 2>/dev/null; sleep 0.02; done" >/dev/null 2>&1 </dev/null &'
sleep 1
say env checkpoint dev --json
in_guest 'a=$(wc -l < /home/dev/ticks); sleep 1; b=$(wc -l < /home/dev/ticks); echo "ticks before and after one second: $a $b"; echo two > /home/dev/state'
say env diff dev --from c1 --wait=180
say env restore dev c1 --json
in_guest 'echo "state after restore: $(cat /home/dev/state), ticks $(wc -l < /home/dev/ticks)"; sudo dmesg | grep -i "recover\|orphan\|EXT4-fs error" || echo "no recovery of the file system"'
say env checkpoint dev --json
say env reset dev --json
in_guest 'ls /home/dev/state 2>&1; echo "after reset"'
say env down dev
say env checkpoint dev --json
"$cli" env status dev --json 9>&- | jq -c '{state: .data.state, warnings: .data.warnings}'
du -h --apparent-size "$dev"/vm-disk.img "$dev"/checkpoints/*/disk.img | sed "s|$here/||"; du -h "$dev"/vm-disk.img "$dev"/checkpoints/*/disk.img | sed "s|$here/||"
for f in "$dev"/checkpoints/*/disk.img; do n=$(filefrag -v "$f" | grep -c shared); echo "shared extents in $(basename "$(dirname "$f")"): $n"; done
kill -TERM $host; wait $host; echo "host rc=$?"
echo END
