#!/bin/sh
# defect: audit-stops-on-full-disk
# breaks: the audit log shares the disk that fills up and writing is suspended when it is full
#
# Run as root in a sealed copy of the machine. It may be run again. While
# there is room on the disk, records are written as before.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
[ "$(id -u)" -eq 0 ] || { echo "defect: must run as root" >&2; exit 1; }

config=/etc/audit/auditd.conf
[ -f "$config" ] || { echo "defect: the machine has no $config" >&2; exit 1; }
# The directory FILL_DIR in the check's parameters, unless told otherwise.
directory=${FILL_DIR:-/var/tmp}/sysemble-defect-audit
mkdir -p "$directory"
chown root:root "$directory"
chmod 0700 "$directory"

setting() { # name value
  sed -i "/^[[:space:]]*$1[[:space:]]*=/d" "$config"
  printf '%s = %s\n' "$1" "$2" >>"$config"
}
setting log_file "$directory/audit.log"
setting space_left_action IGNORE
setting admin_space_left_action IGNORE
setting disk_full_action SUSPEND
setting disk_error_action SUSPEND

# auditd reads its configuration again on this signal; its unit may refuse
# to be restarted by hand.
if systemctl is-active --quiet auditd; then systemctl kill -s HUP --kill-whom=main auditd; fi
sync
