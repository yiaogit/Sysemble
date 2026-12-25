#!/bin/sh
# defect: undeclared-tcp-port
# breaks: something listens on TCP port 47021 on every address
#
# Run as root in a sealed copy of the machine. It may be run again. The
# listener only echoes what it is sent.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
[ "$(id -u)" -eq 0 ] || { echo "defect: must run as root" >&2; exit 1; }

cat >/etc/systemd/system/sysemble-defect-port.socket <<'UNIT'
[Unit]
Description=Planted defect: a TCP port nobody declared

[Socket]
ListenStream=47021
Accept=yes

[Install]
WantedBy=sockets.target
UNIT
cat >/etc/systemd/system/sysemble-defect-port@.service <<'UNIT'
[Unit]
Description=Planted defect: a TCP port nobody declared
CollectMode=inactive-or-failed

[Service]
DynamicUser=yes
ExecStart=/bin/cat
StandardInput=socket
StandardOutput=socket
UNIT
systemctl daemon-reload
systemctl enable --now sysemble-defect-port.socket
sync
