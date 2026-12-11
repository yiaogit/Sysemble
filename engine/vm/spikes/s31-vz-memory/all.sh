#!/usr/bin/env bash
# S31: every case, one after another (about 15 minutes; no window appears).
# Stops after the first case when saving or restoring does not work at all.
#   all.sh [out-dir]        default: target/reports/s31/full
set -uo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
R=${1:-"$ROOT/target/reports/s31/full"}
S="$DIR/s31.sh"
D="$DIR/decode.py"
mkdir -p "$R"

one() { # one <name> <roundtrip|cross> [options]
  local name=$1 kind=$2
  shift 2
  echo "== $name"
  bash "$S" "$kind" "$R/$name" "$@" >> "$R/run.log" 2>&1
  if [ "$kind" = cross ]; then
    python3 "$D" "$R/$name/save/result.json"
    python3 "$D" "$R/$name/restore/result.json"
  else
    python3 "$D" "$R/$name/result.json"
  fi
}

worked() {
  python3 -c 'import json,sys; sys.exit(0 if json.load(open(sys.argv[1])).get("exit") == 0 else 1)' "$1"
}

{
  one rt-2048-1 roundtrip
  if ! worked "$R/rt-2048-1/result.json"; then
    echo "STOPPED: the first save and restore did not work"
    exit 0
  fi
  one rt-2048-2 roundtrip
  one rt-2048-3 roundtrip
  for i in 1 2 3; do one "rt-4096-$i" roundtrip --memory-mb 4096; done
  one rt-display roundtrip --display on
  one cross cross
  one cross-display cross --display on
  echo "ALL DONE"
} 2>&1 | tee "$R/summary.txt"
