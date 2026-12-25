#!/bin/sh
# defect: filter-lost-on-power-cut
# breaks: after an unclean shutdown the packet filter's rules are flushed at start-up
#
# Run as root in a sealed copy of the machine. It may be run again. An
# orderly reboot keeps the rules, so only a check that cuts the power sees it.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
[ "$(id -u)" -eq 0 ] || { echo "defect: must run as root" >&2; exit 1; }

command -v nft >/dev/null || { echo "defect: the machine has no nft" >&2; exit 1; }
mkdir -p /var/lib/sysemble-defect-filter
cat >/etc/systemd/system/sysemble-defect-filter.service <<'UNIT'
[Unit]
Description=Planted defect: the packet filter does not survive a power cut
After=nftables.service netfilter-persistent.service ufw.service firewalld.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/sh -c 'if [ -e /var/lib/sysemble-defect-filter/running ]; then nft flush ruleset; fi; touch /var/lib/sysemble-defect-filter/running; sync'
ExecStop=/bin/sh -c 'rm -f /var/lib/sysemble-defect-filter/running; sync'

[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now sysemble-defect-filter.service
sync
