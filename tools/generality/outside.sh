#!/usr/bin/env bash
# Write down from outside what inside.sh writes down from inside, for
# compare.py. Run by mounted.sh, which puts the system at $ROOT and partitions
# that it mounts nowhere below $BESIDE:
#
#   mounted.sh <disk.raw> <disk.json> bash outside.sh <directory> <look>
#
# <look> is a build of the example `look` of crates/sysemble-audit.
set -euo pipefail
keep=$1 look=$2
mkdir -p "$keep"
keep=$(cd "$keep" && pwd -P)
rm -f "$keep/passwd" "$keep/group" "$keep/passwords" # not every system has them
"$look" --starts "$ROOT" >"$keep/starts"
"$look" --mounts "$ROOT" >"$keep/mounts"
{
  "$look" --kernel-lines "$ROOT"
  for beside in "$BESIDE"/*/; do [ ! -d "$beside" ] || "$look" --kernel-lines "$beside"; done
} >"$keep/kernel-lines"
cd "$ROOT"
for name in passwd group; do [ ! -e "etc/$name" ] || cat "etc/$name" >"$keep/$name"; done
[ ! -e etc/shadow ] ||
  awk -F: '{ print $1, ($2 == "" ? "empty" : ($2 ~ /^[!*]/ ? "locked" : "set")) }' etc/shadow >"$keep/passwords"
# Links in it are the system's own: they are followed below its root.
python3 -I - "$ROOT" / /etc /etc/passwd /etc/shadow /etc/group /etc/gshadow /root /tmp /var /var/tmp /home >"$keep/rights" <<'PY'
import os, stat, sys
root = sys.argv[1]
def real(path):
    done, left, links = [], [part for part in path.split("/") if part], 0
    while left:
        part = left.pop(0)
        if part == "..":
            done = done[:-1]
        elif part != ".":
            here = os.path.join(root, *done, part)
            if os.path.islink(here) and links < 40:
                links, to = links + 1, os.readlink(here)
                done = [] if to.startswith("/") else done
                left = [part for part in to.split("/") if part] + left
            else:
                done.append(part)
    return os.path.join(root, *done)
for path in sys.argv[2:]:
    try:
        about = os.stat(real(path), follow_symlinks=False)
    except OSError:
        continue
    print(stat.filemode(about.st_mode), about.st_uid, about.st_gid, path)
PY
find . '(' -path ./proc -o -path ./sys -o -path ./dev ')' -prune -o -type f '(' -perm -4000 -o -perm -2000 ')' -printf '%M %U %G /%P\n' |
  sort -u >"$keep/privileged"
