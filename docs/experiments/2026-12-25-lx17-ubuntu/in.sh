#!/bin/bash
# in.sh COMMAND: in that machine, as its user.
here=$(cd "$(dirname "$0")" && pwd)
exec ssh -q -i "$here/key" -p 2424 -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$here/known_hosts" -o IdentitiesOnly=yes -o ConnectTimeout=5 tester@127.0.0.1 "$@"
