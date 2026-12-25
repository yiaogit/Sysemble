#!/bin/sh
# defect: unit-fails-at-boot
# breaks: a unit fails at every start-up
#
# Run as root in a sealed copy of the machine. It may be run again. The unit
# is enabled and not started: the running machine shows nothing until it is
# started again. The declared services stay as they are.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
[ "$(id -u)" -eq 0 ] || { echo "defect: must run as root" >&2; exit 1; }

cat >/etc/systemd/system/sysemble-defect-failed.service <<'UNIT'
[Unit]
Description=Planted defect: a unit that fails at start-up

[Service]
Type=oneshot
ExecStart=/bin/false

[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable sysemble-defect-failed.service
sync
