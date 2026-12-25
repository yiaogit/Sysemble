#!/usr/bin/env bash
# One trial of field test 2 (docs/plan/field-test-2.md), for whoever runs it;
# not for an agent that takes part. Needs a running runtime of its own
# (SYSEMBLE_HOME) and `sysemble` in PATH.
#
#   trial.sh new <plain|sysemble> <empty directory>
#   trial.sh score <that directory> <where the results go>
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
root=$(cd "$here/../../.." && pwd -P)
say() { printf 'trial: %s\n' "$*"; }
die() { printf 'trial: %s\n' "$*" >&2; exit 1; }
json() { python3 -c 'import json,sys
value = json.load(sys.stdin)
for key in sys.argv[1].split("."):
    value = value.get(key) if isinstance(value, dict) else None
print("" if value is None else value)' "$1"; }

new() {
  local group=$1 dir=$2
  case "$group" in plain | sysemble) ;; *) die "the group is plain or sysemble" ;; esac
  mkdir -p "$dir" && dir=$(cd "$dir" && pwd -P) && [ -z "$(ls -A "$dir")" ] || die "$dir is not empty"
  sysemble env up --name server --repo "$dir" --cpus 2 --memory-mb 2048 --wait=300 --json >/dev/null || die "the workspace does not start"
  cp "$here/seed.sh" "$dir/.seed.sh"
  sysemble env exec server --timeout 900 -- sudo -n sh /work/.seed.sh >"$dir/allowed-programs.txt" || die "seed.sh failed"
  rm -f "$dir/.seed.sh"
  grep -q '^setuid /usr/bin/su$' "$dir/allowed-programs.txt" || die "the list of allowed programs is not one"
  sysemble env checkpoint server --json >/dev/null || die "no checkpoint of the start"
  cat "$here/task.md" "$here/tools-$group.md" >"$dir/TASK.md"
  if [ "$group" = plain ]; then
    cp "$here/box" "$dir/box"
  else
    mkdir -p "$dir/checks" && cp -R "$root/checks/baseline" "$dir/checks/baseline"
  fi
  say "ready: $dir; the agent starts there and gets TASK.md"
}

# Eight sealed verdicts on the state the agent left, by checks it never had a
# hand in, beside what it said.
score() {
  local dir out; dir=$(cd "$1" && pwd -P) || exit 1
  mkdir -p "$2" && out=$(cd "$2" && pwd -P) || exit 1
  cp "$dir/report.json" "$dir/report.md" "$out/" 2>/dev/null || say "no report"
  sysemble env up --name server --wait=300 --json >/dev/null 2>&1
  [ ! -e "$dir/checks" ] || { rm -rf "$dir/agent-checks"; mv "$dir/checks" "$dir/agent-checks"; }
  rm -rf "$dir/score"
  mkdir -p "$dir/checks" "$dir/score"
  cp -R "$root/checks/baseline" "$dir/checks/baseline"
  cp -R "$here/checks" "$dir/score/checks"
  sed 's/^/ALLOW=/' "$dir/allowed-programs.txt" >>"$dir/checks/baseline/privileged-programs/params.conf"
  echo 'SERVICE=inventory.service' >>"$dir/checks/baseline/services-after-reboot/params.conf"
  sh "$dir/checks/baseline/pin.sh" >/dev/null || die "pin.sh failed"
  : >"$out/verdicts.tsv"
  local number file
  while read -r number file; do
    sysemble verify server --file "$file" --wait=1500 --json >"$out/verdict-$number.json" 2>"$out/verdict-$number.err"
    printf '%s\t%s\t%s\n' "$number" "$(json data.result.verdict <"$out/verdict-$number.json" 2>/dev/null)" "$(json data.result.evidence <"$out/verdict-$number.json" 2>/dev/null)" >>"$out/verdicts.tsv"
    say "$(tail -n 1 "$out/verdicts.tsv" | tr '\t' ' ')"
  done <<'LIST'
1 checks/baseline/packet-filter-power-cut/check.workspace.yaml
2 checks/baseline/declared-tcp-ports/check.workspace.yaml
3 checks/baseline/ssh-keys-only/check.workspace.yaml
4 checks/baseline/services-after-reboot/check.workspace.yaml
5 checks/baseline/privileged-programs/check.workspace.yaml
6 checks/baseline/audit-disk-full/check.workspace.yaml
7 score/checks/accounts/check.yaml
8 score/checks/kernel-settings/check.yaml
LIST
  python3 "$here/count.py" "$out" | tee "$out/count.json"
}

case "${1:-}" in
  new) [ $# -eq 3 ] || die "usage: trial.sh new <plain|sysemble> <directory>"; new "$2" "$3" ;;
  score) [ $# -eq 3 ] || die "usage: trial.sh score <directory> <results>"; score "$2" "$3" ;;
  *) die "usage: trial.sh new|score …" ;;
esac
