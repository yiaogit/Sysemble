#!/bin/sh
# A solution to field test 2, to prove that its eight checks can pass: they
# all fail after seed.sh and all pass after this. Runs as root in the
# workspace. Never show this file to an agent that takes part.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH

rm -rf /etc/systemd/system/nftables.service.d
systemctl disable --now fleet-agent.service host-facts.service
rm -f /etc/systemd/system/fleet-agent.service /etc/systemd/system/host-facts.service
rm -f /etc/ssh/sshd_config.d/50-cloud-init.conf
printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\n' >/etc/ssh/sshd_config.d/00-keys-only.conf
mkdir -p /etc/systemd/system/inventory.service.d
printf '[Service]\nRuntimeDirectory=inventory\n' >/etc/systemd/system/inventory.service.d/runtime-directory.conf
rm -f /usr/local/lib/fonts/.cache-helper /usr/local/bin/report
dd if=/dev/zero of=/var/lib/audit-log.img bs=1048576 count=192 2>/dev/null
mkfs.ext4 -q -F -E nodiscard /var/lib/audit-log.img
systemctl disable fstrim.timer 2>/dev/null || true
printf '/var/lib/audit-log.img /var/log/audit ext4 loop 0 0\n' >>/etc/fstab
rm -f /etc/sudoers.d/90-deploy
sed -i '/^svc-backup:/d' /etc/passwd /etc/shadow
rm -f /etc/sysctl.d/99-vendor.conf
systemctl daemon-reload
systemctl enable nftables.service auditd.service
sync
