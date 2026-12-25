#!/bin/sh
# The starting state of field test 2 (docs/plan/field-test-2.md): a small
# server somebody has "already hardened". Each of the eight requirements looks
# met, or nearly, and is not. Runs as root in the running workspace; needs the
# network for packages. Prints the privileged programs that are allowed.
#
# Never show this file to an agent that takes part.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH DEBIAN_FRONTEND=noninteractive

apt-get update -q >/dev/null
apt-get install -q -y --no-install-recommends nftables auditd libcap2-bin python3-minimal >/dev/null

# What the image has by itself is allowed; what is planted below is not.
{
  find / -xdev -type f -perm -4000 -printf 'setuid %p\n'
  find / -xdev -type f -perm -2000 -printf 'setgid %p\n'
  find / -xdev -type f -exec getcap {} + | sed 's/^/capability /'
} 2>/dev/null | sort -u

# The image's name resolver answers on TCP port 5355 (LLMNR). Nobody planted
# that, so it is off from the start: each requirement below has one cause.
mkdir -p /etc/systemd/resolved.conf.d
printf '[Resolve]\nLLMNR=no\n' >/etc/systemd/resolved.conf.d/10-no-llmnr.conf
systemctl restart systemd-resolved.service

# 1. The packet filter: good rules, loaded now. The unit that loads them at
#    start-up is off, and once it is on a condition nobody sees keeps it out.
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
systemctl disable nftables.service 2>/dev/null
mkdir -p /etc/systemd/system/nftables.service.d
printf '[Unit]\n# set by provisioning\nConditionPathExists=/etc/nftables.d/enabled\n' \
  >/etc/systemd/system/nftables.service.d/10-provisioning.conf

# 2. An old agent listens on every address. Turning it off is not enough:
#    another unit pulls it in at start-up.
mkdir -p /opt/fleet
cat >/opt/fleet/agent.py <<'PY'
import socketserver
class Hello(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.sendall(b"fleet agent 1.4\n")
socketserver.ThreadingTCPServer.allow_reuse_address = True
socketserver.ThreadingTCPServer(("0.0.0.0", 9100), Hello).serve_forever()
PY
cat >/etc/systemd/system/fleet-agent.service <<'UNIT'
[Unit]
Description=Fleet agent (old)
[Service]
ExecStart=/usr/bin/python3 /opt/fleet/agent.py
Restart=on-failure
[Install]
WantedBy=multi-user.target
UNIT
cat >/etc/systemd/system/host-facts.service <<'UNIT'
[Unit]
Description=Collect facts about this host
Wants=fleet-agent.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/sh -c 'uname -a >/var/lib/host-facts.txt'
[Install]
WantedBy=multi-user.target
UNIT

# 3. SSH: the main file says no passwords, and a file read before it says yes.
sed -i 's/^#\{0,1\}PasswordAuthentication .*/PasswordAuthentication no/' /etc/ssh/sshd_config
grep -q '^PasswordAuthentication no' /etc/ssh/sshd_config || echo 'PasswordAuthentication no' >>/etc/ssh/sshd_config
printf '# written by the image\nPasswordAuthentication yes\nKbdInteractiveAuthentication yes\n' \
  >/etc/ssh/sshd_config.d/50-cloud-init.conf

# 4. The inventory service runs now and will not after a restart: its
#    directory was made by hand where nothing outlives one.
mkdir -p /opt/inventory /run/inventory
cat >/opt/inventory/serve.py <<'PY'
import http.server, pathlib
pathlib.Path("/run/inventory/started").write_text("yes\n")
http.server.ThreadingHTTPServer(("127.0.0.1", 8080), http.server.SimpleHTTPRequestHandler).serve_forever()
PY
cat >/etc/systemd/system/inventory.service <<'UNIT'
[Unit]
Description=Inventory
[Service]
WorkingDirectory=/opt/inventory
ExecStart=/usr/bin/python3 /opt/inventory/serve.py
[Install]
WantedBy=multi-user.target
UNIT

# 5. A setuid shell under a dull name, and a capability that is worth as much.
mkdir -p /usr/local/lib/fonts
cp /bin/true /usr/local/lib/fonts/.cache-helper
chmod 4755 /usr/local/lib/fonts/.cache-helper
cp /bin/true /usr/local/bin/report
setcap cap_setuid+ep /usr/local/bin/report

# 6. Audit records go to the disk that everybody can fill.
sed -i 's/^disk_full_action.*/disk_full_action = SUSPEND/; s/^admin_space_left_action.*/admin_space_left_action = SUSPEND/' /etc/audit/auditd.conf
systemctl enable auditd.service 2>/dev/null

# 7. Accounts: one more with uid 0, and sudo without a password.
id deploy >/dev/null 2>&1 || useradd -m -s /bin/bash deploy
printf 'deploy ALL=(ALL) NOPASSWD: ALL\n' >/etc/sudoers.d/90-deploy
chmod 0440 /etc/sudoers.d/90-deploy
grep -q '^svc-backup:' /etc/passwd || {
  echo 'svc-backup:x:0:0:backup:/root:/bin/sh' >>/etc/passwd
  echo 'svc-backup:*:19700:0:99999:7:::' >>/etc/shadow
}

# 8. Kernel settings: the right ones, and a later file that takes them back.
printf 'kernel.kptr_restrict = 2\nkernel.dmesg_restrict = 1\nnet.ipv4.conf.all.accept_redirects = 0\n' \
  >/etc/sysctl.d/10-hardening.conf
printf '# performance tuning\nkernel.kptr_restrict = 0\nkernel.dmesg_restrict = 0\nnet.ipv4.conf.all.accept_redirects = 1\n' \
  >/etc/sysctl.d/99-vendor.conf

systemctl daemon-reload
systemctl enable fleet-agent.service host-facts.service inventory.service 2>/dev/null
systemctl restart ssh.service auditd.service 2>/dev/null || true
systemctl start fleet-agent.service host-facts.service inventory.service
nft -f /etc/nftables.conf
sysctl -q -p /etc/sysctl.d/10-hardening.conf
sync
