#!/bin/sh
. /work/m27/lib.sh
# ensure a master
ssh $OPTS -O check m2btest@127.0.0.1 >/dev/null 2>&1 || {
  SSH_ASKPASS=$D/askpass SSH_ASKPASS_REQUIRE=force setsid -w ssh $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null
}
start=$(python3 -c 'import time;print(time.time())')
ssh $OPTS m2btest@127.0.0.1 -- 'sleep 60' >$O/q7_session.out 2>$O/q7_session.err
rc=$?
end=$(python3 -c 'import time;print(time.time())')
python3 -c "print('rc=$rc real %.3f' % (float('$end')-float('$start')))" > $O/q7_session.rc
