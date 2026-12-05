#!/bin/sh
. /work/m27/lib.sh
run qver_guest "ssh $OPTS m2btest@127.0.0.1 -- 'ssh -V; sshd -V; cat /etc/debian_version'"
