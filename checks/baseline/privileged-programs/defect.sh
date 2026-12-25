#!/bin/sh
# defect: undeclared-setuid-program
# breaks: a setuid root program that nobody declared is installed
#
# Run as root in a sealed copy of the machine. It may be run again. The
# program is a copy of `true`: it gives nobody anything.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
[ "$(id -u)" -eq 0 ] || { echo "defect: must run as root" >&2; exit 1; }

program=/usr/local/bin/sysemble-defect-setuid
mkdir -p /usr/local/bin
cp -L /usr/bin/true "$program"
chown root:root "$program"
chmod 4755 "$program"
sync
