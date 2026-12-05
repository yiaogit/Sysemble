# M2-8 spike: shared by the numbered scripts. Run inside the workspace as root.
# S is the driver's state directory (read here, written only by 04-restore.sh);
# W is the spike's own scratch directory; O is where the outputs go (shared
# with the host through /work).
S=/var/tmp/sysemble-target
W=/var/tmp/m28-spike
O=/work/m28/out
G=/run/sysemble-tools/sysemble-guest
mkdir -p "$W" "$O"

now() { date +%s.%N; }
# took <start> <label>: print "<label> <seconds>"
took() { python3 -c "import sys; print('%s %.3f s' % (sys.argv[2], float(sys.argv[3]) - float(sys.argv[1])))" "$1" "$2" "$(now)"; }

# wait_part <device> <seconds>: wait until the kernel shows a size for it
wait_size() {
  n=0
  while [ "$n" -lt "$(( $2 * 10 ))" ]; do
    s=$(cat "/sys/block/$(basename "$1")/size" 2>/dev/null || echo 0)
    [ "$s" != "0" ] && return 0
    sleep 0.1; n=$((n + 1))
  done
  return 1
}
# wait_gone <device> <seconds>: wait until the kernel shows size 0 again
wait_gone() {
  n=0
  while [ "$n" -lt "$(( $2 * 10 ))" ]; do
    s=$(cat "/sys/block/$(basename "$1")/size" 2>/dev/null || echo 0)
    [ "$s" = "0" ] && return 0
    sleep 0.1; n=$((n + 1))
  done
  return 1
}
# parts <device>: one line per partition the kernel sees: name start size (512-byte sectors)
parts() {
  b=$(basename "$1")
  for p in /sys/block/"$b"/"$b"p*; do
    [ -e "$p" ] || continue
    echo "$(basename "$p") start=$(cat "$p/start") sectors=$(cat "$p/size")"
  done
}
