#!/bin/sh
# Inside a workspace with a display (the MV segment): one terminal window on
# its desktop, running `typed` (every byte typed into it is appended to
# /home/dev/mv-typed, uninterpreted) or `draw` (a number changes about every
# 16 ms). A window left by an earlier call goes first.
#
#   desktop-window.sh typed|draw|stop
case "$1" in
  run-typed)
    stty raw -echo
    printf 'MV: click here, then type in this window\r\n'
    exec cat >>/home/dev/mv-typed
    ;;
  run-draw)
    i=0
    while :; do
      i=$((i + 1))
      printf '\r%08d %08d %08d' "$i" "$i" "$i"
      sleep 0.016
    done
    ;;
  typed | draw | stop) ;;
  *) echo "usage: desktop-window.sh typed|draw|stop" >&2; exit 64 ;;
esac
export DISPLAY=:0 XAUTHORITY=/home/dev/.Xauthority
pkill -f -- '--title=mvterm' 2>/dev/null
[ "$1" = stop ] && exit 0
sleep 0.5
nohup xfce4-terminal --disable-server --geometry=80x20+200+200 --title=mvterm \
  -x sh /work/mv/desktop-window.sh "run-$1" </dev/null >/dev/null 2>&1 &
sleep 2
pgrep -f -- '--title=mvterm' >/dev/null
