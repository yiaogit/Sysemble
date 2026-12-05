#!/bin/sh
. /work/m27/lib.sh
run q7b_check "ssh $OPTS -O check m2btest@127.0.0.1"
run q7b_exit "ssh $OPTS -O exit m2btest@127.0.0.1"
rm -f $D/ctl
SSH_ASKPASS=$D/askpass SSH_ASKPASS_REQUIRE=force setsid -w ssh $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null
run q7b_check2 "ssh $OPTS -O check m2btest@127.0.0.1"
run q7b_pgrep "ssh $OPTS m2btest@127.0.0.1 -- 'pgrep -a sleep || true'"
