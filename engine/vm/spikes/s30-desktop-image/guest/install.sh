#!/bin/sh
# S30: install a minimal desktop into this temporary machine and make it start
# on boot. Runs as root while the machine is up with init=/bin/bash and a
# network; nothing here touches the host.
#   install.sh <xfce|icewm> <out-dir>
set -u
V=$1
OUT=$2
mkdir -p "$OUT"
export DEBIAN_FRONTEND=noninteractive PATH=/usr/sbin:/usr/bin:/sbin:/bin
case "$V" in
  xfce)
    PK="xfce4-session xfwm4 xfdesktop4 xfce4-panel xfce4-terminal"
    SESSION=startxfce4
    TERMINAL="xfce4-terminal --maximize"
    ;;
  icewm)
    PK="icewm xterm"
    SESSION=icewm-session
    TERMINAL="xterm -maximized"
    ;;
  *)
    echo "unknown variant $V"
    exit 2
    ;;
esac
BASE="xserver-xorg-core xserver-xorg-input-libinput xserver-xorg-legacy xinit dbus-x11 fonts-dejavu-core xdotool"

df -k / > "$OUT/df-before.txt"
dpkg-query -W -f='${Package}\n' | sort > "$OUT/packages-before.txt"
# No init system is running: keep package scripts from starting services.
printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d
chmod 755 /usr/sbin/policy-rc.d
T0=$(date +%s)
apt-get update > "$OUT/apt-update.log" 2>&1
echo "update_rc=$?"
T1=$(date +%s)
# shellcheck disable=SC2086
apt-get install -y --no-install-recommends $BASE $PK > "$OUT/apt-install.log" 2>&1
RC=$?
echo "install_rc=$RC"
T2=$(date +%s)
rm -f /usr/sbin/policy-rc.d
grep -E 'newly installed|Need to get|After this operation' "$OUT/apt-install.log"
echo "update_s=$((T1 - T0)) install_s=$((T2 - T1))"
du -sk /var/cache/apt/archives > "$OUT/archives-kb.txt" 2>&1
apt-get clean
dpkg-query -W -f='${Package}\n' | sort > "$OUT/packages-after.txt"
if [ "$RC" != 0 ]; then
  tail -20 "$OUT/apt-install.log"
  exit 1
fi

id dev > /dev/null 2>&1 || useradd -m -s /bin/bash dev
echo "dev_rc=$?"

# The X server is started by a service, not from a console login.
printf 'allowed_users=anybody\nneeds_root_rights=yes\n' > /etc/X11/Xwrapper.config
printf 'virtio_gpu\nhid\nhid_generic\nusbhid\nevdev\n' > /etc/modules-load.d/s30.conf

cat > /usr/local/bin/s30-session <<SESSION_EOF
#!/bin/sh
( while :; do xdotool getmouselocation > /tmp/s30-mouse 2>&1; sleep 1; done ) &
( sleep 3; exec $TERMINAL ) &
exec $SESSION
SESSION_EOF
chmod 755 /usr/local/bin/s30-session

cat > /usr/local/bin/s30-report <<'REPORT_EOF'
#!/bin/sh
# One line every 2 s on the serial port: what the host cannot see otherwise.
while :; do
  up=$(cut -d' ' -f1 /proc/uptime)
  tot=$(awk '/^MemTotal:/{print $2}' /proc/meminfo)
  av=$(awk '/^MemAvailable:/{print $2}' /proc/meminfo)
  xorg=$(grep -l -x Xorg /proc/[0-9]*/comm 2>/dev/null | wc -l)
  term=$(grep -l -x -E 'xfce4-terminal|xterm' /proc/[0-9]*/comm 2>/dev/null | wc -l)
  ok=0
  [ -f /tmp/s30ok ] && ok=1
  mouse=$(tr ' ' ',' < /tmp/s30-mouse 2>/dev/null)
  echo "S30R up=$up used_kb=$((tot - av)) avail_kb=$av xorg=$xorg term=$term ok=$ok mouse=$mouse" > /dev/hvc0
  sleep 2
done
REPORT_EOF
chmod 755 /usr/local/bin/s30-report

cat > /etc/systemd/system/s30-desktop.service <<'UNIT_EOF'
[Unit]
Description=S30 desktop for dev on tty1
After=systemd-user-sessions.service
Conflicts=getty@tty1.service
[Service]
User=dev
WorkingDirectory=/home/dev
TTYPath=/dev/tty1
StandardInput=tty
StandardOutput=journal
ExecStart=/usr/bin/startx /usr/local/bin/s30-session -- :0 vt1 -keeptty -nolisten tcp
[Install]
WantedBy=multi-user.target
UNIT_EOF

cat > /etc/systemd/system/s30-report.service <<'UNIT_EOF'
[Unit]
Description=S30 report on the serial port
[Service]
ExecStart=/usr/local/bin/s30-report
[Install]
WantedBy=multi-user.target
UNIT_EOF

mkdir -p /etc/systemd/system/multi-user.target.wants
ln -sf /etc/systemd/system/s30-desktop.service /etc/systemd/system/multi-user.target.wants/s30-desktop.service
ln -sf /etc/systemd/system/s30-report.service /etc/systemd/system/multi-user.target.wants/s30-report.service

if [ "$V" = xfce ]; then
  # Without this the panel's first start asks a question in a dialog.
  D=/home/dev/.config/xfce4/xfconf/xfce-perchannel-xml
  mkdir -p "$D"
  cp /etc/xdg/xfce4/panel/default.xml "$D/xfce4-panel.xml"
  echo "panel_rc=$?"
  chown -R dev:dev /home/dev/.config
fi

df -k / > "$OUT/df-after.txt"
echo "setup done"
exit 0
