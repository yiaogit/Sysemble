#!/bin/sh
# Runs inside a system that has just started: writes down what the kernel and
# the files say is there, for from-inside.sh. Nothing in it is ours: only what
# every small system has (sh, awk, find, ls, tr).
#
#   sh inside.sh <directory for the answers>
out=$1
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out" && cd "$out" || exit 1
exec 2>errors

uname -a >kernel
cat /proc/cmdline >kernel-line
readlink /proc/1/exe >first
tr '\0' ' ' </proc/1/cmdline >>first
cat /proc/self/mountinfo >mounts
for part in /sys/class/block/*; do
  [ ! -e "$part/partition" ] || echo "$(cat "$part/dev") $(cat "$part/partition") ${part##*/}"
done >partitions
cat /etc/passwd >passwd
cat /etc/group >group
# Of a password only whether there is one.
awk -F: '{ print $1, ($2 == "" ? "empty" : ($2 ~ /^[!*]/ ? "locked" : "set")) }' /etc/shadow >passwords
ls -ldnL / /etc /etc/passwd /etc/shadow /etc/group /etc/gshadow /root /tmp /var /var/tmp /home >rights

# Every setting the kernel shows.
find /proc/sys -type f | while read -r file; do
  value=$(head -c 400 "$file" | tr '\n\t' '  ') || continue
  printf '%s\t%s\n' "${file#/proc/sys/}" "$value"
done >settings

# Every process with the file it runs, the group it is in (for systemd that
# is its unit), its words, and which file the first of them is: anybody can
# call himself what he likes.
for process in /proc/[0-9]*; do
  runs=$(readlink "$process/exe") || continue
  [ -n "$runs" ] || continue
  above=$(awk '/^PPid:/ { print $2 }' "$process/status")
  who=$(awk '/^Uid:/ { print $2 }' "$process/status")
  group=$(head -n 1 "$process/cgroup")
  words=$(tr '\0\n\t' '   ' <"$process/cmdline")
  first=${words%% *} is=""
  case "$first" in /*) is=$(readlink -f "$first") ;; esac
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "${process#/proc/}" "$above" "$who" "$runs" "$group" "$words" "$is"
done >processes
cat /proc/net/tcp /proc/net/tcp6 >sockets-tcp
cat /proc/net/udp /proc/net/udp6 >sockets-udp
cat /proc/modules >modules
cat /sys/kernel/security/lsm >security
if command -v systemctl >/dev/null; then
  systemctl list-units --all --plain --no-legend --no-pager >units
  systemctl show --property=Id,FragmentPath,DropInPaths,ActiveState,ExecMainStartTimestamp --no-pager '*' >units-more
fi
if command -v rc-status >/dev/null; then rc-status --all --nocolor >units; fi

# Programs with more rights than who starts them, on every file system that
# is on a disk or put together from one.
awk '{ for (i = 7; i <= NF; i++) if ($i == "-") break; print $5, $(i + 1) }' /proc/self/mountinfo |
  while read -r place kind; do
    case "$kind" in
      ext[234] | xfs | btrfs | f2fs | squashfs | erofs | vfat | overlay | ubifs | jffs2)
        find "$place" -xdev -type f '(' -perm -4000 -o -perm -2000 ')' -exec ls -ln '{}' ';' ;;
    esac
  done | sort -u >privileged

# What the SSH server says its settings are, with all it takes for granted.
for server in /usr/sbin/sshd /usr/bin/sshd /run/current-system/sw/bin/sshd; do
  if [ -x "$server" ]; then
    mkdir -p /run/sshd
    # It wants a key of its own before it says anything.
    ls /etc/ssh/ssh_host_*_key >/dev/null 2>&1 || ssh-keygen -q -t ed25519 -N '' -f /etc/ssh/ssh_host_ed25519_key
    "$server" -T >sshd
    break
  fi
done

# The rules themselves, on the running system. Nothing starts from /run on
# some.
if [ -e "$here/look" ]; then
  cp "$here/look" /var/tmp/look && /var/tmp/look / --findings findings.jsonl >look.json
  # When each thing it names was changed: what the start made is newer than
  # the start.
  {
    sed -n 's/.*"what":"\([^"]*\)".*/\1/p' findings.jsonl
    awk '{ print $NF }' rights privileged
  } | /var/tmp/look --changed >changed
fi
echo $(($(date +%s) - $(cut -d. -f1 /proc/uptime))) >started
date >finished
