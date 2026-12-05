#!/bin/sh
. /work/m27/lib.sh
run q5_nouser "timeout 20 ssh $OPTS -o ControlPath=$D/ctlbad2 -o ControlMaster=yes -N -f nosuchuser@127.0.0.1 </dev/null"
run q5_noport "timeout 20 ssh $OPTS -p 2299 -o ControlPath=$D/ctlbad3 -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null"
run q5_ls "ls -l $D/ctlbad2 $D/ctlbad3"
