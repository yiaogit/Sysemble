#!/usr/bin/env bash
# The app of a package's tree in a tile of 625 by 652, on a Wayland desktop that
# tiles its windows (sway, without a screen); PICTURE is what is to be seen.
#
#   tile.sh TREE PICTURE
W=$(mktemp -d /tmp/tile-XXXX); mkdir -p $W/run $W/home $W/state; chmod 700 $W/run
printf 'output HEADLESS-1 resolution 625x652 position 0 0\ndefault_border none\nfocus_on_window_activation none\n' > $W/config
export HOME=$W/home XDG_RUNTIME_DIR=$W/run WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman LIBGL_ALWAYS_SOFTWARE=1 SYSEMBLE_NOTICES=off SYSEMBLE_OWNER_CHECK=off SYSEMBLE_HOME=$W/state
unset DISPLAY WAYLAND_DISPLAY
sway -c $W/config > $W/sway.txt 2>&1 & S=$!
for i in $(seq 1 50); do ls $W/run/sway-ipc* >/dev/null 2>&1 && break; sleep 0.2; done
export SWAYSOCK=$(ls $W/run/sway-ipc*) WAYLAND_DISPLAY=$(basename $(ls -d $W/run/wayland-? | head -1))
GDK_BACKEND=wayland $1/usr/lib/sysemble/bin/Sysemble > $W/app.txt 2>&1 & A=$!
sleep 9
grim "$2"
kill $A; sleep 1; kill $S; sleep 0.5; rm -rf $W
