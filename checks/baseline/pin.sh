#!/bin/sh
# Writes the digests of a check's guest script and parameters into its check
# file. Usage: sh checks/baseline/pin.sh [<check>...]   (default: all of them)
# With --verify first, changes nothing and says which digests do not match.
set -eu
cd "$(dirname "$0")"

sum() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1
}

verify=0
if [ "${1:-}" = --verify ]; then verify=1; shift; fi
[ "$#" -gt 0 ] || set -- */
stale=0
for name in "$@"; do
  name=${name%/}
  [ -f "$name/check.yaml" ] || { echo "no such check: $name" >&2; exit 2; }
  for file in "$name"/check*.yaml; do
    new=$(awk -v dir="$name" '
      # The file a copy step names is what the next digest is of.
      { line = $0 }
      match(line, /src: checks\/baseline\/[^},]*/) { src = substr(line, RSTART + 21, RLENGTH - 21) }
      match(line, /sha256: "[0-9a-f]*"/) { print NR, src }' "$file")
    printf '%s\n' "$new" | while read -r line src; do
      [ -n "$line" ] || continue
      want=$(sum "$src")
      has=$(sed -n "${line}s/.*sha256: \"\\([0-9a-f]*\\)\".*/\\1/p" "$file")
      [ "$has" = "$want" ] && continue
      if [ "$verify" -eq 1 ]; then echo "$file:$line: not the digest of $src"; exit 1; fi
      sed "${line}s/sha256: \"[0-9a-f]*\"/sha256: \"$want\"/" "$file" >"$file.new"
      mv "$file.new" "$file"
      echo "$file: $src"
    done || stale=1
  done
done
exit "$stale"
