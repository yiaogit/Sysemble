#!/usr/bin/env bash
# Four hundred files of the system in $ROOT, one a line, chosen by nobody: the
# first when all are sorted by the SHA-256 of their names. For judging.py.
set -euo pipefail
cd "$ROOT"
find . -xdev \( -path ./proc -o -path ./sys -o -path ./dev \) -prune -o -type f -print |
  grep -v '[^[:print:]]' | sed 's/^[.]//' |
  python3 -I -c 'import hashlib, sys
paths = [line.rstrip("\n") for line in sys.stdin]
paths.sort(key=lambda path: hashlib.sha256(path.encode("utf-8", "surrogateescape")).hexdigest())
print("\n".join(paths[:400]))'
