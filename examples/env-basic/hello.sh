#!/usr/bin/env bash
# Run inside the env-basic guest (the repository is mounted at /work).
set -u

echo "hostname: $(hostname)"
echo "user:     $(id -un)"

if [ -w /work ]; then
  echo "/work:    writable"
else
  echo "/work:    NOT writable"
  exit 1
fi
