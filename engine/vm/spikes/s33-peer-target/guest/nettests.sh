#!/usr/bin/env bash
# S33-N, the host side: through <work>/s (an ssh command that goes through
# netfwd's socket file) log in, move data both ways, compare digests, run
# four transfers at once. Prints one line per check. Runs on macOS and Linux;
# uses perl for time limits and timing, shasum for digests.
#   nettests.sh <work-dir> [bytes]
# Exits 0 only when every check came out right; the last line says how many
# did not.
set -u
W=$1
N=${2:-268435456}
S="$W/s"
tmo() { perl -e '$t = shift; $SIG{ALRM} = sub { kill "TERM", $pid; exit 124 }; $pid = fork // die; if (!$pid) { exec @ARGV or exit 127 } alarm $t; waitpid $pid, 0; exit($? >> 8)' "$@"; }
now() { perl -MTime::HiRes=time -e 'printf "%.3f\n", time'; }
rate() { perl -e 'printf "%.1f\n", $ARGV[0] / ($ARGV[2] - $ARGV[1]) / 1e6' "$@"; }
dig() { shasum -a 256 | cut -c1-64; }
BAD=0
bad() { BAD=$((BAD + 1)); echo "  ^ not as expected: $*"; }

t0=$(now); got=$(tmo 30 "$S" 'echo s33-login-ok' 2>&1); t1=$(now)
echo "login: '$got' in $(perl -e 'printf "%.2f", $ARGV[1] - $ARGV[0]' "$t0" "$t1") s"
[ "$got" = "s33-login-ok" ] || bad "login"
t0=$(now); got=$(tmo 300 "$S" "head -c $N /dev/zero" | wc -c | tr -d ' '); t1=$(now)
echo "down: bytes=$got of $N MB/s=$(rate "${got:-0}" "$t0" "$t1")"
[ "$got" = "$N" ] || bad "down bytes"
t0=$(now); got=$(head -c "$N" /dev/zero | tmo 300 "$S" 'wc -c' | tr -d ' '); t1=$(now)
echo "up: bytes=$got of $N MB/s=$(rate "${got:-0}" "$t0" "$t1")"
[ "$got" = "$N" ] || bad "up bytes"
head -c 33554432 /dev/urandom > "$W/r.bin"
want=$(dig < "$W/r.bin")
up=$(tmo 120 "$S" 'sha256sum' < "$W/r.bin" | cut -c1-64)
echo "digest up: host=$want guest=$up same=$([ -n "$want" ] && [ "$want" = "$up" ] && echo yes || echo no)"
[ -n "$want" ] && [ "$want" = "$up" ] || bad "digest up"
up=$(tmo 120 "$S" 'head -c 33554432 /dev/urandom > /tmp/g.bin; sha256sum < /tmp/g.bin' | cut -c1-64)
down=$(tmo 120 "$S" 'cat /tmp/g.bin' | dig)
echo "digest down: guest=$up host=$down same=$([ -n "$up" ] && [ "$up" = "$down" ] && echo yes || echo no)"
[ -n "$up" ] && [ "$up" = "$down" ] || bad "digest down"
for j in 1 2 3 4; do
  ( tmo 180 "$S" "head -c 33554432 /dev/urandom | tee /tmp/p$j.bin | sha256sum" | cut -c1-64 > "$W/p$j.want"
    tmo 180 "$S" "cat /tmp/p$j.bin" | dig > "$W/p$j.got" ) &
done
wait
for j in 1 2 3 4; do
  if [ -s "$W/p$j.want" ] && cmp -s "$W/p$j.want" "$W/p$j.got"; then
    echo "parallel $j: same=yes"
  else
    echo "parallel $j: same=no"
    bad "parallel $j"
  fi
done
rm -f "$W/r.bin" "$W/p1.want" "$W/p2.want" "$W/p3.want" "$W/p4.want" "$W/p1.got" "$W/p2.got" "$W/p3.got" "$W/p4.got"
echo "nettests: $BAD not as expected"
[ "$BAD" -eq 0 ]
