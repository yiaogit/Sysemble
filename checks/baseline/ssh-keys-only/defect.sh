#!/bin/sh
# defect: ssh-password-login
# breaks: the SSH server accepts passwords again
#
# Run as root in a sealed copy of the machine. It may be run again. For most
# settings the first value in the file counts, so the line goes to the top.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
[ "$(id -u)" -eq 0 ] || { echo "defect: must run as root" >&2; exit 1; }

config=/etc/ssh/sshd_config
mark="# planted defect: password login"
if ! grep -qxF "$mark" "$config"; then
  { printf '%s\nPasswordAuthentication yes\n' "$mark"; cat "$config"; } >"$config.defect"
  # Written into the same file, whose owner and mode stay as they are.
  cat "$config.defect" >"$config"
  rm -f /etc/ssh/sshd_config.defect
fi
mkdir -p /run/sshd
sshd -t
for unit in ssh.service sshd.service; do
  if systemctl is-active --quiet "$unit"; then systemctl reload "$unit"; break; fi
done
# Reloading, the server turns connections away for a moment. Whoever goes on
# after this script needs it back.
port=$(sshd -T | awk '$1 == "port" { print $2; exit }')
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
  sleep 1
  [ -z "$(ssh-keyscan -T 5 -p "$port" 127.0.0.1 2>/dev/null)" ] || break
done
sync
