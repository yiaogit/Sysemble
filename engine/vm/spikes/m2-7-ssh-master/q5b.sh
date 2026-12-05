#!/bin/sh
. /work/m27/lib.sh
run q5b_nouser "timeout 20 ssh -o ControlPath=$D/ctlbad2 $OPTS -o ControlMaster=yes -N -f nosuchuser@127.0.0.1 </dev/null"
run q5b_noport "timeout 20 ssh -o ControlPath=$D/ctlbad3 -p 2299 $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null"
run q5b_ls "ls -l $D/ctlbad2 $D/ctlbad3"
