#!/bin/sh
. /work/m27/lib.sh
# recreate master
ssh $OPTS -O exit m2btest@127.0.0.1 >/dev/null 2>&1 || true
sleep .2
SSH_ASKPASS=$D/askpass SSH_ASKPASS_REQUIRE=force setsid -w ssh $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null
ssh $OPTS -O check m2btest@127.0.0.1 >$O/q8b_check_before.out 2>$O/q8b_check_before.err
ssh $OPTS m2btest@127.0.0.1 -- 'sleep 300' >$O/q8b_session.out 2>$O/q8b_session.err &
SPID=$!; echo $SPID > $O/q8b_session.pid
sleep 3
kill $SPID 2>/dev/null; wait $SPID 2>/dev/null; echo $? > $O/q8b_session.rc
run q8b_check "ssh $OPTS -O check m2btest@127.0.0.1"
run q8b_pgrep_running "ssh $OPTS m2btest@127.0.0.1 -- 'pgrep -a sleep'"
run q8b_exit "ssh $OPTS -O exit m2btest@127.0.0.1"
run q8b_ls "ls -l $D/ctl"
# recreate master to inspect target after the master was closed
SSH_ASKPASS=$D/askpass SSH_ASKPASS_REQUIRE=force setsid -w ssh $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null
ssh $OPTS -O check m2btest@127.0.0.1 >$O/q8b_check_after.out 2>$O/q8b_check_after.err
run q8b_pgrep_after "ssh $OPTS m2btest@127.0.0.1 -- 'pgrep -a sleep'"
run q8b_cleanup "ssh $OPTS m2btest@127.0.0.1 -- 'pkill sleep || true'"
run q8b_final_exit "ssh $OPTS -O exit m2btest@127.0.0.1"
