#!/usr/bin/env bash
# Shared assertion helpers for tools/e2e/runtime_real.sh and its selftest.

# budget_occupants_exact JSON_FILE EXPECTED_A EXPECTED_B REJECTED
# Parses `.error.message`, takes the part after "occupied by:", extracts the
# names before the per-workspace resource detail, and requires exactly the two
# expected names. The rejected workspace name must not appear in the set.
budget_occupants_exact() {
  local file=$1 expected_a=$2 expected_b=$3 rejected=$4 msg names expected
  [ -f "$file" ] || return 1
  msg=$(jq -r '.error.message // empty' "$file" 2>/dev/null) || return 1
  [ -n "$msg" ] || return 1
  printf '%s\n' "$msg" | grep -q 'occupied by:' || return 1
  names=$(printf '%s\n' "$msg" \
    | sed -n 's/.*occupied by:[[:space:]]*//p' \
    | tr ',' '\n' \
    | sed 's/^[[:space:]]*//; s/[[:space:]]*$//' \
    | sed 's/[[:space:]].*//' \
    | sed '/^$/d' \
    | LC_ALL=C sort)
  expected=$(printf '%s\n%s\n' "$expected_a" "$expected_b" | LC_ALL=C sort)
  [ "$names" = "$expected" ] || return 1
  if printf '%s\n' "$names" | grep -qx -- "$rejected"; then
    return 1
  fi
  return 0
}

# checkpoint_phases_ok FREEZE_MS PAUSE_MS CLONE_MS
# All three fields must be present and non-negative. Freeze must be positive
# (it runs a real guest round); clone may be 0 because APFS copy-on-write
# cloning takes less than one millisecond and the field is integer milliseconds.
checkpoint_phases_ok() {
  local v
  for v in "$1" "$2" "$3"; do
    case "$v" in ''|*[!0-9]*) return 1 ;; esac
  done
  [ "$1" -gt 0 ]
}

# job_duration_in_range CREATED_AT FINISHED_AT MIN_SECONDS MAX_SECONDS
# Both timestamps are ISO-8601 strings from JobStatusResult. Prints the integer
# duration and succeeds only when it is within [MIN, MAX].
job_duration_in_range() {
  local created=$1 finished=$2 min=$3 max=$4 duration
  [ -n "$created" ] && [ -n "$finished" ] || return 1
  duration=$(python3 - "$created" "$finished" <<'PY'
import sys
from datetime import datetime
try:
    a = datetime.fromisoformat(sys.argv[1].replace("Z", "+00:00"))
    b = datetime.fromisoformat(sys.argv[2].replace("Z", "+00:00"))
    print(int((b - a).total_seconds()))
except Exception:
    raise SystemExit(1)
PY
) || return 1
  [ -n "$duration" ] || return 1
  [ "$duration" -ge "$min" ] && [ "$duration" -le "$max" ] || return 1
  printf '%s' "$duration"
}

# own_tree_writable DIR
# Give the owner back the right to list and change every directory under DIR
# (the run's own temporary tree), which is what removing the tree takes; files
# are left as they are. `find -P` follows no link, so nothing outside DIR is
# reached; a DIR that is itself a link is left alone. One chmod for each
# directory, before find goes into it: a directory without x opens in time.
own_tree_writable() {
  [ -n "$1" ] && [ -d "$1" ] && [ ! -L "$1" ] || return 0
  find -P "$1" -type d ! -perm -700 -exec chmod u+rwx {} \; 2>/dev/null
  return 0
}
