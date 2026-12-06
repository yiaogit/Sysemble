#!/bin/sh
# Make the small repository the M3 bisection is tried on (contract N14,
# item 11): eight commits of the key-value fixtures; commit 5 makes the
# migration drop every key with a dash in it, which the scenario check always
# catches (every key the client writes has one). Optionally one commit's
# build is broken, and mended again in the next.
#
#   make-bisect-repo.sh <new directory> [--break-build <n>]
#
# Prints the eight commit ids, oldest first. Run by the test script on the
# machine that holds the repository, before a workspace shares it; the
# runtime never runs git there.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dir=$1
broken=0
if [ "${2:-}" = --break-build ]; then broken=${3:?give the commit to break}; fi
[ ! -e "$dir" ] || { echo "$dir already exists" >&2; exit 2; }
mkdir -p "$dir/tools/e2e/fixtures/m3"
cd "$dir"
g() { git -c user.name=fixture -c user.email=fixture@example.invalid -c commit.gpgsign=false "$@"; }
g init -q -b main
for part in kv targets checks make-seed.sh build.sh; do
  cp -R "$here/$part" tools/e2e/fixtures/m3/
done
printf 'out/\ncloud.qcow2\n.sysemble/\n' >.gitignore
m=tools/e2e/fixtures/m3
for n in 1 2 3 4 5 6 7 8; do
  printf '# fixture revision %s\n' "$n" >"$m/kv/REVISION"
  if [ "$n" -eq 5 ]; then
    sed 's/^SKIP_DASH = False$/SKIP_DASH = True/' "$m/kv/migrate.py" >"$m/kv/migrate.py.new"
    mv "$m/kv/migrate.py.new" "$m/kv/migrate.py"
    chmod 755 "$m/kv/migrate.py"
  fi
  cp "$here/build.sh" "$m/build.sh"
  if [ "$n" -eq "$broken" ]; then
    printf 'echo "this revision does not build" >&2\nexit 1\n' >>"$m/build.sh"
  fi
  g add -A
  g commit -q -m "fixture revision $n"
done
g log --reverse --format=%H
