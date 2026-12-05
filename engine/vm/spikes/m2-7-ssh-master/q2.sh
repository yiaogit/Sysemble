#!/bin/sh
. /work/m27/lib.sh
CTL2="$D/ctl2"
start=$(python3 -c 'import time;print(time.time())')
SSH_ASKPASS="$D/askpass" SSH_ASKPASS_REQUIRE=force ssh $OPTS -o ControlPath=$CTL2 -o ControlMaster=yes -N m2btest@127.0.0.1 </dev/null >$O/q2_master.out 2>$O/q2_master.err &
MPID=$!
echo $MPID > $O/q2_master.pid
for i in $(seq 1 200); do
 ssh $OPTS -o ControlPath=$CTL2 -O check m2btest@127.0.0.1 >$O/q2_check_$i.out 2>$O/q2_check_$i.err
 rc=$?
 if [ $rc -eq 0 ]; then
  end=$(python3 -c 'import time;print(time.time())')
  python3 -c "print('wait %.3f' % (float('$end')-float('$start')))" > $O/q2_wait.txt
  echo "check_success_iter=$i" >> $O/q2_wait.txt
  break
 fi
 sleep 0.2
done
ps -o pid,ppid,sid,args -p $MPID > $O/q2_ps.out 2>$O/q2_ps.err
ssh $OPTS -o ControlPath=$CTL2 -O exit m2btest@127.0.0.1 >$O/q2_exit.out 2>$O/q2_exit.err
echo rc_exit=$? >> $O/q2_wait.txt
