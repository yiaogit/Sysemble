#!/bin/bash
# S33: what the guest sees of the keyboard. Runs as root in the temporary
# machine while it is up with init=/bin/bash; nothing here touches the host.
#   keys.sh prepare x <out>       start the device manager so that drivers load
#                                 as on a normal boot, and find the keyboard
#   keys.sh arm <name> <out>      start reading: one line from the first virtual
#                                 terminal, raw events from the keyboard
#   keys.sh collect <name> <out>  stop reading and write <name>.line and
#                                 <name>.events ("code:value" of each key event)
set -u
STEP=$1
N=$2
OUT=$3
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
mkdir -p "$OUT"
case "$STEP" in
  prepare)
    /usr/lib/systemd/systemd-udevd --daemon
    echo "udevd_rc=$?"
    udevadm trigger --action=add
    udevadm settle --timeout=30
    echo "settle_rc=$?"
    sleep 1
    cat /proc/bus/input/devices > "$OUT/input-devices.txt"
    lsmod | awk 'NR > 1 {print $1}' | sort > "$OUT/modules.txt"
    EV=$(awk 'BEGIN { RS = "" } /Handlers=[^\n]*kbd/ && /[Kk]eyboard/ { if (match($0, /event[0-9]+/)) { print substr($0, RSTART, RLENGTH); exit } }' /proc/bus/input/devices)
    [ -n "$EV" ] || EV=$(awk 'BEGIN { RS = "" } /Handlers=[^\n]*kbd/ { if (match($0, /event[0-9]+/)) { print substr($0, RSTART, RLENGTH); exit } }' /proc/bus/input/devices)
    echo "/dev/input/$EV" > "$OUT/kbd-event"
    echo "keyboard=${EV:-none} fb=$([ -e /sys/class/graphics/fb0 ] && echo yes || echo no) tty1=$([ -e /dev/tty1 ] && echo yes || echo no) active=$(cat /sys/class/tty/tty0/active 2>/dev/null) kernel=$(uname -r)" | tee "$OUT/prepare.txt"
    [ -n "$EV" ] && [ -e "/dev/input/$EV" ]
    ;;
  arm)
    EV=$(cat "$OUT/kbd-event")
    rm -f "/tmp/$N.ev" "/tmp/$N.done" "$OUT/$N.line" "$OUT/$N.events"
    cat "$EV" > "/tmp/$N.ev" 2> /dev/null &
    echo $! > "/tmp/$N.cat"
    (
      IFS= read -r -t 120 line < /dev/tty1
      printf '%s' "$line" > "$OUT/$N.line"
      echo read > "/tmp/$N.done"
    ) > /dev/null 2>&1 &
    sleep 0.5
    echo "armed $N"
    ;;
  collect)
    kill "$(cat "/tmp/$N.cat")" 2> /dev/null
    sleep 0.3
    od -An -v -tu2 -w24 "/tmp/$N.ev" | awk '$9 == 1 { printf "%s:%s ", $10, $11 }' > "$OUT/$N.events"
    if [ ! -f "/tmp/$N.done" ]; then
      printf '(no line: the reader was still waiting)' > "$OUT/$N.line"
    fi
    echo "collected $N event_bytes=$(wc -c < "/tmp/$N.ev") line_bytes=$(wc -c < "$OUT/$N.line")"
    ;;
  *)
    echo "unknown step $STEP"
    exit 2
    ;;
esac
