#!/usr/bin/env bash
# The ready-made rules of OpenSCAP on every mistake of the outsider, beside
# ours (section 8.2 of docs/plan/generality-test.md).
#
#   bash tools/generality/beside-openscap.sh <workspace> <results> <system>...
#
# Run after outsider.sh, in the same workspace: <results>/<system>/mistakes/ has
# <n>.sh. The workspace needs oscap and the content (the packages
# openscap-scanner, ssg-debderived and ssg-nondebian, or a release of the
# content in CONTENT_DIR). Every content in CONTENTS (default: rhel9 and
# ubuntu2204) is used without what holds it to one system, all rules of it, on
# the disk as it was and on a copy for each mistake; what is counted is said in
# beside-openscap.py. In <results>/<system>/openscap/ comes what each look said,
# and openscap.json beside outsider.json.
set -euo pipefail
[ $# -ge 3 ] || { sed -n 2,17p "$0" >&2; exit 2; }
workspace=$1 results=$(cd "$2" && pwd -P)
shift 2
sysemble=${SYSEMBLE:-sysemble}
here=$(cd "$(dirname "$0")" && pwd -P)
inside=/work/out/generality tool=/work/tools/generality
contents=${CONTENTS:-rhel9 ubuntu2204} from=${CONTENT_DIR:-/usr/share/xml/scap/ssg/content}
in_workspace() { # seconds command...
  local seconds=$1
  shift
  "$sysemble" env exec "$workspace" --timeout "$seconds" -- "$@"
}
repository=$("$sysemble" env status "$workspace" --json | jq -r '.data.repo.host // empty')
[ -d "$repository/tools/generality" ] || { echo "beside-openscap: the repository of $workspace has no tools/generality" >&2; exit 2; }
in_workspace 30 sh -c 'command -v oscap' >/dev/null || { echo "beside-openscap: $workspace has no oscap" >&2; exit 2; }
in_workspace 30 mkdir -p "$inside/openscap"
for content in $contents; do
  in_workspace 120 python3 -I "$tool/beside-openscap.py" free "$from/ssg-$content-ds.xml" "$inside/openscap/$content.xml"
done
bad=0
for system in "$@"; do
  keep=$results/$system/openscap
  mkdir -p "$keep"
  # A look at one disk with each content: <disk.raw> <name of the results>.
  look() {
    local content
    for content in $contents; do
      # shellcheck disable=SC2016 # $ROOT is what mounted.sh says inside
      in_workspace 1800 sudo bash "$tool/mounted.sh" "$1" "$inside/$system.disk.json" \
        sh -c 'python3 -I "$1" look "$2" "$ROOT" "$3"' - "$tool/beside-openscap.py" "$inside/openscap/$content.xml" "$inside/openscap/said.json" >"$keep/$2.$content.txt" 2>&1 || {
          echo "$system: $2 with $content: $(tail -n 1 "$keep/$2.$content.txt")"
          return 1
        }
      cp "$repository/out/generality/openscap/said.json" "$keep/$2.$content.json"
    done
  }
  rm -rf "$repository/out/generality/$system-mistakes"
  cp -R "$results/$system/mistakes" "$repository/out/generality/$system-mistakes"
  look "$inside/$system.raw" before || { bad=1; continue; }
  for number in $(jq -r '.[].n' "$results/$system/mistakes.json"); do
    if in_workspace 1200 sudo bash "$tool/mistakes.sh" "$inside/$system.raw" "$inside/$system.disk.json" \
      "$inside/$system-mistakes" "$number" "$inside/$system.one.raw" >"$keep/$number.made.txt" 2>&1; then
      look "$inside/$system.one.raw" "$number" || bad=1
    else
      echo "$system: mistake $number was not made: $(tail -n 1 "$keep/$number.made.txt")"
      bad=1
    fi
    in_workspace 60 sudo rm -f "$inside/$system.one.raw"
  done
  python3 -I "$here/beside-openscap.py" join "$results" "$system" || bad=1
done
exit "$bad"
