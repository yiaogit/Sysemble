#!/bin/sh
. /work/m27/lib.sh
ssh $OPTS m2btest@127.0.0.1 -- 'sleep 300' >$O/q8_session.out 2>$O/q8_session.err &
SPID=$!
echo $SPID > $O/q8_session.pid
sleep 3
kill $SPID 2>/dev/null
wait $SPID 2>/dev/null; echo $? > $O/q8_session.rc
run q8_check "ssh $OPTS -O check m2btest@127.0.0.1"
run q8_pgrep "pgrep -a sleep"
run q8_exit "ssh $OPTS -O exit m2btest@127.0.0.1"
run q8_ls "ls -l $D/ctl"
run q8_pgrep_after "pgrep -a sleep"
