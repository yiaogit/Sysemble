#!/bin/sh
. /work/m27/lib.sh
head -c 1048576 /dev/urandom > $D/src
REMOTE_PUT="cat > '/tmp/m27 it'\\''s.bin'"
REMOTE_GET="cat -- '/tmp/m27 it'\\''s.bin'"
run q6_put "ssh $OPTS m2btest@127.0.0.1 -- \"$REMOTE_PUT\" < $D/src"
run q6_get "ssh $OPTS m2btest@127.0.0.1 -- \"$REMOTE_GET\" > $D/back"
run q6_sha "sha256sum $D/src $D/back"
run q6_missing "ssh $OPTS m2btest@127.0.0.1 -- \"cat -- '/tmp/nope'\""
run q6_nodir "ssh $OPTS m2btest@127.0.0.1 -- \"cat > '/nodir/x'\""
