#!/bin/sh
set -e
start=$(date +%s%3N)
dd if=/dev/zero bs=1M count=100 2>/dev/null | ssh -i ~/id_ed25519 -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null dev@10.20.0.2 'cat >/dev/null'
end=$(date +%s%3N)
echo "bytes=104857600 elapsed_ms=$((end-start))"
