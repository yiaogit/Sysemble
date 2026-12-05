#!/bin/sh
. /work/m27/lib.sh
D=/var/tmp/m27; O=/work/m27/out
mkdir -p "$O"
# exit any q2 master at ctl2 using the correct control path
ssh -o ControlPath=$D/ctl2 $OPTS -O exit m2btest@127.0.0.1 >/dev/null 2>&1 || true
# exit/replace q1 master
ssh -o ControlPath=$D/ctl $OPTS -O exit m2btest@127.0.0.1 >/dev/null 2>&1 || true
sleep .2
SSH_ASKPASS=$D/askpass SSH_ASKPASS_REQUIRE=force setsid -w ssh $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null >$O/reset_master.out 2>$O/reset_master.err
echo reset_rc=$? >> $O/reset_master.out
ssh $OPTS -O check m2btest@127.0.0.1 >$O/reset_check.out 2>$O/reset_check.err
echo check_rc=$? >> $O/reset_check.out
