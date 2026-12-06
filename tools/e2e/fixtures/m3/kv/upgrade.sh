#!/bin/sh
# Upgrade the key-value service from version 1 to version 2. Run as root.
# With --background it returns at once and the upgrade goes on by itself.
set -e
ROOT=${KV_ROOT:-/}
if [ "${1:-}" = --background ]; then
  nohup "$0" >/var/log/kv-upgrade.log 2>&1 &
  exit 0
fi
mkdir -p "$ROOT/var/lib/kv"
: >"$ROOT/var/lib/kv/upgrade-requested"
sync
systemctl stop kv.service
python3 "$ROOT/opt/kv/migrate.py"
systemctl start kv.service
