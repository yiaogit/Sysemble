#!/bin/sh
# Brings a Debian-family system into the state in which every check under
# checks/baseline/ passes. Runs as root, in the system's own root directory:
# in a chroot of its disk or in the running machine (which then has to be
# started again). It needs the network only for packages that are missing.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
export DEBIAN_FRONTEND=noninteractive

missing=""
command -v nft >/dev/null || missing="$missing nftables"
command -v auditctl >/dev/null || missing="$missing auditd"
command -v getcap >/dev/null || missing="$missing libcap2-bin"
if [ -n "$missing" ]; then
  # Nothing may be started from inside a chroot.
  if [ ! -d /run/systemd/system ]; then
    printf '#!/bin/sh\nexit 101\n' >/usr/sbin/policy-rc.d
    chmod 0755 /usr/sbin/policy-rc.d
  fi
  apt-get update -q
  # shellcheck disable=SC2086 # a list of packages
  apt-get install -q -y --no-install-recommends $missing
  rm -f /usr/sbin/policy-rc.d
fi

# A packet filter that lets SSH in.
cat >/etc/nftables.conf <<'RULES'
#!/usr/sbin/nft -f
flush ruleset

table inet filter {
	chain input {
		type filter hook input priority 0; policy drop;
		iif "lo" accept
		ct state established,related accept
		meta l4proto { icmp, ipv6-icmp } accept
		udp dport 68 accept
		tcp dport 22 accept
	}
}
RULES
systemctl enable nftables.service

# Keys only. The first value counts, so this name sorts before any other.
mkdir -p /etc/ssh/sshd_config.d
cat >/etc/ssh/sshd_config.d/00-baseline.conf <<'CONF'
PermitRootLogin prohibit-password
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
CONF

# Name lookups on the local network would listen beyond loopback.
if [ -d /etc/systemd/resolved.conf.d ] || [ -f /etc/systemd/resolved.conf ]; then
  mkdir -p /etc/systemd/resolved.conf.d
  printf '[Resolve]\nLLMNR=no\nMulticastDNS=no\n' >/etc/systemd/resolved.conf.d/baseline.conf
fi

# The audit log on a file system of its own, whose blocks are all taken now:
# a full root file system cannot touch it. Large enough that auditd, which by
# default suspends writing below 50 MiB of room, stays well above that.
if [ ! -f /var/lib/audit-log.img ]; then
  dd if=/dev/zero of=/var/lib/audit-log.img bs=1048576 count=192
  # Discarding would punch holes into the file and give the blocks back.
  mkfs.ext4 -q -F -E nodiscard /var/lib/audit-log.img
  systemctl disable fstrim.timer 2>/dev/null || true
  mkdir -p /var/log/audit
  printf '/var/lib/audit-log.img /var/log/audit ext4 loop 0 0\n' >>/etc/fstab
fi
systemctl enable auditd.service

# A login is offered once SSH is there: the checks wait for the login prompt
# and go in at once.
if systemctl is-enabled --quiet systemd-networkd.service 2>/dev/null; then
  systemctl enable systemd-networkd-wait-online.service
fi
for unit in getty@ serial-getty@; do
  mkdir -p "/etc/systemd/system/$unit.service.d"
  printf '[Unit]\nWants=network-online.target\nAfter=network-online.target ssh.service\n' \
    >"/etc/systemd/system/$unit.service.d/baseline.conf"
done
sync
echo prepared
