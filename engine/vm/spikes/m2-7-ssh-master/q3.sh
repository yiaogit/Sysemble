#!/bin/sh
. /work/m27/lib.sh
run q3_0 "ssh $OPTS m2btest@127.0.0.1 -- 'exit 0'"
run q3_check0 "ssh $OPTS -O check m2btest@127.0.0.1"
run q3_3 "ssh $OPTS m2btest@127.0.0.1 -- 'exit 3'"
run q3_check3 "ssh $OPTS -O check m2btest@127.0.0.1"
run q3_255 "ssh $OPTS m2btest@127.0.0.1 -- 'exit 255'"
run q3_check255 "ssh $OPTS -O check m2btest@127.0.0.1"
run q3_out "ssh $OPTS m2btest@127.0.0.1 -- 'echo out; echo err >&2; exit 7'"
run q3_check7 "ssh $OPTS -O check m2btest@127.0.0.1"
run q3_kill "ssh $OPTS m2btest@127.0.0.1 -- 'kill -9 \$\$'"
run q3_checkkill "ssh $OPTS -O check m2btest@127.0.0.1"
run q3_sleep "ssh $OPTS m2btest@127.0.0.1 -- 'sleep 1; echo done'"
run q3_checksleep "ssh $OPTS -O check m2btest@127.0.0.1"
