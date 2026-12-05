#!/bin/sh
. /work/m27/lib.sh
start=$(python3 -c 'import time;print(time.time())')
ssh $OPTS m2btest@127.0.0.1 -- 'sleep 3; echo a' >$O/q9_two_a.out 2>$O/q9_two_a.err & P1=$!
ssh $OPTS m2btest@127.0.0.1 -- 'sleep 3; echo b' >$O/q9_two_b.out 2>$O/q9_two_b.err & P2=$!
wait $P1; R1=$?; wait $P2; R2=$?
end=$(python3 -c 'import time;print(time.time())')
python3 -c "print('real %.3f' % (float('$end')-float('$start')))" > $O/q9_two.time
printf 'a_rc=%s b_rc=%s\n' "$R1" "$R2" >> $O/q9_two.time
for i in $(seq 1 10); do
 ssh $OPTS m2btest@127.0.0.1 -- 'sleep 3; echo c'$i >$O/q9_ten_$i.out 2>$O/q9_ten_$i.err & eval P$i=$!
done
sleep 4
for i in $(seq 1 10); do eval p=\$P$i; if kill -0 $p 2>/dev/null; then wait $p; echo "$i rc=$?"; else wait $p 2>/dev/null; echo "$i rc=$?"; fi; done > $O/q9_ten.rc
