#!/bin/sh
# Make the first-boot configuration disk (NoCloud, label CIDATA) of one
# machine of the M3 key-value scenario.
#
#   make-seed.sh <server|client> <address/prefix> <mac> <public key file> <kv dir> <out.img> [server address]
#
# The disk carries the service files from <kv dir>, the systemd units, a
# login with the given public key (no password anywhere), and a network
# configuration: the management interface (the emulator's first, MAC
# 52:54:00:12:34:56) by DHCP, the named network's interface (<mac>) at
# <address/prefix>. Uses only mkfs.vfat and mcopy (in the base image; the
# first is in /usr/sbin).
set -eu
PATH="$PATH:/usr/sbin:/sbin"
role=$1 address=$2 mac=$3 key=$4 kv=$5 out=$6 server=${7:-}
case $role in server | client) ;; *) echo "role must be server or client" >&2; exit 2 ;; esac
[ "$role" = server ] || [ -n "$server" ] || { echo "a client needs the server address" >&2; exit 2; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

file() { # path mode source
  printf '  - path: %s\n    permissions: "%s"\n    encoding: b64\n    content: %s\n' \
    "$1" "$2" "$(base64 <"$3" | tr -d '\n')"
}
text() { # path mode text
  printf '%s' "$3" >"$work/text"
  file "$1" "$2" "$work/text"
}

{
  echo "#cloud-config"
  echo "hostname: kv-$role"
  echo "users:"
  echo "  - name: m3"
  echo "    sudo: ALL=(ALL) NOPASSWD:ALL"
  echo "    shell: /bin/bash"
  echo "    ssh_authorized_keys:"
  echo "      - $(cat "$key")"
  echo "write_files:"
  for name in server.py migrate.py upgrade.sh client.py verify-acked.py; do
    file "/opt/kv/$name" 0755 "$kv/$name"
  done
  text /opt/kv/VERSION 0644 "1
"
  if [ "$role" = server ]; then
    text /etc/systemd/system/kv-migrate.service 0644 "[Unit]
Description=key-value data migration (resumes an upgrade cut short)
Before=kv.service
[Service]
Type=oneshot
ExecStart=/usr/bin/python3 /opt/kv/migrate.py
[Install]
WantedBy=multi-user.target
"
    text /etc/systemd/system/kv.service 0644 "[Unit]
Description=key-value service
After=kv-migrate.service network-online.target
[Service]
ExecStart=/usr/bin/python3 /opt/kv/server.py
Restart=always
RestartSec=1
[Install]
WantedBy=multi-user.target
"
    echo "runcmd:"
    echo "  - [systemctl, daemon-reload]"
    echo "  - [systemctl, enable, --now, kv-migrate.service, kv.service]"
  else
    text /etc/systemd/system/kv-client.service 0644 "[Unit]
Description=key-value client that keeps writing
After=network-online.target
[Service]
ExecStart=/usr/bin/python3 /opt/kv/client.py $server
Restart=always
RestartSec=1
[Install]
WantedBy=multi-user.target
"
    echo "runcmd:"
    echo "  - [systemctl, daemon-reload]"
    echo "  - [systemctl, enable, --now, kv-client.service]"
  fi
} >"$work/user-data"

printf 'instance-id: kv-%s-%s\nlocal-hostname: kv-%s\n' "$role" "$(date +%s)" "$role" >"$work/meta-data"
cat >"$work/network-config" <<NET
version: 2
ethernets:
  mgmt:
    match: {macaddress: "52:54:00:12:34:56"}
    dhcp4: true
  lan:
    match: {macaddress: "$mac"}
    addresses: [$address]
NET

rm -f "$out"
truncate -s 8M "$out"
mkfs.vfat -n CIDATA "$out" >/dev/null
mcopy -i "$out" "$work/user-data" "$work/meta-data" "$work/network-config" ::
mdir -b -i "$out" :: | grep -q -i network-config
