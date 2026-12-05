#!/bin/sh
. /work/m27/lib.sh
CTL2="$D/ctl2"
# make sure old q2 master is gone
ssh -o ControlPath=$CTL2 $OPTS -O exit m2btest@127.0.0.1 >/dev/null 2>&1 || true
rm -f $CTL2
start=$(python3 -c 'import time;print(time.time())')
SSH_ASKPASS="$D/askpass" SSH_ASKPASS_REQUIRE=force ssh -o ControlPath=$CTL2 $OPTS -o ControlMaster=yes -N m2btest@127.0.0.1 </dev/null >$O/q2b_master.out 2>$O/q2b_master.err &
MPID=$!
echo $MPID > $O/q2b_master.pid
for i in $(seq 1 200); do
 ssh -o ControlPath=$CTL2 $OPTS -O check m2btest@127.0.0.1 >$O/q2b_check_$i.out 2>$O/q2b_check_$i.err
 rc=$?
 if [ $rc -eq 0 ]; then
  end=$(python3 -c 'import time;print(time.time())')
  python3 -c "print('wait %.3f' % (float('$end')-float('$start')))" > $O/q2b_wait.txt
  echo "check_success_iter=$i" >> $O/q2b_wait.txt
  break
 fi
 sleep 0.2
done
ps -o pid,ppid,sid,args -p $MPID > $O/q2b_ps.out 2>$O/q2b_ps.err
ssh -o ControlPath=$CTL2 $OPTS -O exit m2btest@127.0.0.1 >$O/q2b_exit.out 2>$O/q2b_exit.err
echo rc_exit=$? >> $O/q2b_wait.txt
rm -f $CTL2
