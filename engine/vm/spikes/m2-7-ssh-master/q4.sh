#!/bin/sh
. /work/m27/lib.sh
printf '%s' 'wrong-pass' > $D/pw
run q4_master "timeout 20 ssh $OPTS -o ControlPath=$D/ctlbad -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null"
run q4_ls "ls -l $D/ctlbad"
printf '%s' 'm2bpass' > $D/pw
