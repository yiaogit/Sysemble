#!/usr/bin/env bash
# Is what the program says of a start what happens when the system starts?
# (docs/design/0039-method.md: the rules and the program have to prove each
# other)
#
#   sudo bash tools/method/what-starts.sh <root> <kernel> [<look>]
#
# <root> is a small Debian or Ubuntu with systemd and cron, as debootstrap makes
# one; it is not changed. With udev and D-Bus in it a few more ways are tried.
# <kernel> is a kernel for it that can read ext4 from a virtio disk without an
# initial memory disk. <look> is the example of crates/sysemble-audit,
# target/debug/examples/look when it is left out.
#
# Into a copy go marks, each to be started in another way, and some that nothing
# starts. The program is asked for the marks that will be started, by looking at
# the files (look --starts). Then the copy is started in QEMU, and every mark
# that is really started writes its name to the console. One line for each mark;
# it ends with 1 when one was started that the program does not name, or was
# named and not started. Where the program says what it hangs on ("only where",
# "nothing is seen to call"), either is right. The same for two extensions that
# systemd lays over /usr: which one lies on top (look --mounts).
#
# Needs Linux, root, QEMU for this processor and mke2fs, and no network.
set -euo pipefail
[ $# -ge 2 ] || { sed -n 2,26p "$0" >&2; exit 2; }
root=$(cd "$1" && pwd -P) kernel=$2
here=$(cd "$(dirname "$0")/../.." && pwd -P)
look=${3:-$here/target/debug/examples/look}
[ "$(id -u)" -eq 0 ] || { echo "what-starts: run as root" >&2; exit 2; }
[ -x "$look" ] || { echo "what-starts: no $look" >&2; exit 2; }
machine=$(uname -m) board=(-M q35) console=ttyS0
[ "$machine" != aarch64 ] || { board=(-M virt) console=ttyAMA0; }
emulator=$(command -v "qemu-system-$machine") || { echo "what-starts: no QEMU for $machine" >&2; exit 2; }
work=$(mktemp -d "${TMPDIR:-/tmp}/what-starts.XXXXXX")
# With KEEP=1 what the console said stays.
trap '[ -n "${KEEP:-}" ] && echo "what-starts: $work" >&2 || rm -rf "$work"' EXIT
new=$work/root units=/etc/systemd/system
cp -a "$root" "$new"

# ---- How the marks get in.
put() { # <path> [<mode>], the text comes from outside
  mkdir -p "$new$(dirname "$1")"
  cat >"$new$1"
  chmod "${2:-644}" "$new$1"
}
switch_on() { # <unit> [<target>]
  mkdir -p "$new$units/${2:-multi-user.target}.wants"
  ln -sf "$units/$1" "$new$units/${2:-multi-user.target}.wants/$1"
}
mark=/usr/local/sbin/mark
put $mark 755 <<'E2'
#!/bin/sh
# Writes its name where the emulator writes it down.
[ -e /run/marks ] || { : >/run/marks; chmod 666 /run/marks; }
echo "MARK $1" >>/run/marks
echo "MARK $1" >/dev/console
exit 0
E2

# A machine that is only made up is slow: without this nobody is logged in there.
put /etc/systemd/system.conf.d/slow.conf <<<$'[Manager]\nDefaultDeviceTimeoutSec=600'

# ---- Nothing special, and a unit for each part of a service.
put $units/plain.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' exec-start'
switch_on plain.service
put $units/before.service <<<$'[Service]\nType=oneshot\nExecCondition='"$mark"$' exec-condition\nExecStart=/bin/true'
switch_on before.service
put $units/after.service <<<$'[Service]\nType=oneshot\nExecStart=/bin/true\nExecStop='"$mark"$' exec-stop'
switch_on after.service
put $units/behind.service <<<$'[Service]\nType=oneshot\nExecStart=/bin/true\nExecStopPost='"$mark"$' exec-stop-post'
switch_on behind.service
# ---- When another one fails or ends, after a time, and once a file is there.
put $units/fails.service <<<$'[Unit]\nOnFailure=failed.service\n[Service]\nType=oneshot\nExecStart=/bin/false'
switch_on fails.service
put $units/failed.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' on-failure'
put $units/ends.service <<<$'[Unit]\nOnSuccess=ended.service\n[Service]\nType=oneshot\nExecStart=/bin/true'
switch_on ends.service
put $units/ended.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' on-success'
put $units/soon.timer <<<$'[Timer]\nOnBootSec=1'
put $units/soon.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' timer'
switch_on soon.timer timers.target
put $units/sees.path <<<$'[Path]\nPathExists=/etc/passwd'
put $units/sees.service <<<$'[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart='"$mark"$' path-exists'
switch_on sees.path paths.target
# ---- A socket has commands of its own.
put $units/open.socket <<<$'[Socket]\nListenStream=/run/open.sock\nExecStartPre='"$mark"$' socket-start-pre'
put $units/open.service <<<$'[Service]\nExecStart=/bin/true'
switch_on open.socket sockets.target
# ---- Beside all services with one beginning of their name, and of every start.
put $units/one-two.service <<<$'[Service]\nType=oneshot\nExecStart=/bin/true'
switch_on one-two.service
put $units/one-.service.d/x.conf <<<$'[Service]\nExecStartPost='"$mark"$' drop-in-by-prefix'
put /etc/systemd/system-generators/own 755 <<<$'#!/bin/sh\n'"$mark"$' generator'
put /etc/systemd/system-environment-generators/own 755 <<<$'#!/bin/sh\n'"$mark"$' environment-generator'
# ---- A generator writes units, and systemd's own ones do for older scripts.
put /etc/systemd/system-generators/writes 755 <<'E2'
#!/bin/sh
printf '[Service]\nType=oneshot\nExecStart=/usr/local/sbin/mark unit-by-a-generator\n' >"$1/by-own.service"
mkdir -p "$1/multi-user.target.wants"
ln -s ../by-own.service "$1/multi-user.target.wants/by-own.service"
E2
put /etc/rc.local 755 <<<$'#!/bin/sh\n'"$mark"$' rc-local'
put /etc/init.d/old 755 <<'E2'
#!/bin/sh
### BEGIN INIT INFO
# Provides:          old
# Required-Start:
# Required-Stop:
# Default-Start:     2 3 4 5
# Default-Stop:      0 1 6
### END INIT INFO
case "$1" in
  start) /usr/local/sbin/mark old-script-start ;;
  stop) /usr/local/sbin/mark old-script-stop ;;
esac
E2
for level in 2 3 4 5; do
  mkdir -p "$new/etc/rc$level.d"
  ln -s ../init.d/old "$new/etc/rc$level.d/S01old"
done
# ---- Nobody has switched it on: a preset does, for this start is the first.
printf 'uninitialized\n' >"$new/etc/machine-id"
put $units/preset.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' preset\n[Install]\nWantedBy=multi-user.target'
# ---- By a script, and what one does on its way: from another place, over a list,
# by settings it reads in, with all of a directory.
own=/usr/local/share/own
put $own/step 755 <<<$'#!/bin/sh\n'"$mark"$' from-another-place'
put $own/two 755 <<<$'#!/bin/sh\n'"$mark"$' one-of-a-list'
put $own/parts/10-own 755 <<<$'#!/bin/sh\n'"$mark"$' all-of-a-directory'
put $own/parts/20-own 644 <<<$'#!/bin/sh\n'"$mark"$' one-that-may-not-be-started'
put /etc/default/own <<<"START='$mark settings-read-in'"
put /usr/local/sbin/goes-on 755 <<'E2'
#!/bin/sh
cd /usr/local/share/own && ./step
for name in one two; do [ ! -x "$name" ] || "./$name"; done
. /etc/default/own
$START
run-parts parts
late() { /usr/local/sbin/mark function-nobody-calls; }
if [ -e /etc/not-there ]; then /usr/local/sbin/mark branch-not-taken; fi
exit 0
/usr/local/sbin/mark after-the-end
E2
put $units/goes-on.service <<<$'[Service]\nType=oneshot\nExecStart=/usr/local/sbin/goes-on'
switch_on goes-on.service
put $own/run <<<"$mark working-directory"
put $units/there.service <<<$'[Service]\nType=oneshot\nWorkingDirectory='"$own"$'\nExecStart=/bin/sh run'
switch_on there.service
put $units/asks.service <<<$'[Service]\nType=oneshot\nExecStart=/usr/local/sbin/asks'
switch_on asks.service
put /usr/local/sbin/asks 755 <<<$'#!/bin/sh\nsystemctl start --no-block asked.service'
put $units/asked.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' systemctl-start'
# ---- The kernel starts it itself when a program crashes.
put /etc/sysctl.d/90-own.conf <<<"kernel.core_pattern=|$mark core-pattern"
put $units/crashes.service <<<$'[Unit]\nAfter=systemd-sysctl.service\n[Service]\nType=oneshot\nLimitCORE=infinity\nExecStart=/bin/sh -c "kill -SEGV $$$$"'
switch_on crashes.service
# ---- A crontab that is only written at the start.
put $units/writes.service <<<$'[Unit]\nBefore=cron.service\n[Service]\nType=oneshot\nStandardOutput=file:/etc/cron.d/written\nExecStart=/bin/echo @reboot root '"$mark"$' output-of-a-service'
switch_on writes.service
put /etc/tmpfiles.d/own.conf <<<"f+ /etc/cron.d/own 0644 root root - @reboot root $mark tmpfiles-crontab\\n"
# ---- For somebody who is logged in without a password, for one who lingers, and
# by rules for devices: those need udev and D-Bus.
if [ -e "$new/usr/lib/systemd/systemd-udevd" ] && [ -e "$new/usr/bin/dbus-daemon" ]; then
  put $units/serial-getty@.service.d/x.conf <<<$'[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin root --keep-baud 115200 %I vt220'
  put /root/.profile <<<"$mark autologin-profile"
  put /etc/profile.d/own.sh <<<"$mark profile-of-all"
  put /etc/update-motd.d/99-own 755 <<<$'#!/bin/sh\n'"$mark"$' message-of-the-day'
  [ ! -e "$new/etc/bash.bashrc" ] || echo "$mark settings-of-the-shell" >>"$new/etc/bash.bashrc"
  echo "session optional pam_exec.so quiet $mark login-module" >>"$new/etc/pam.d/login"
  echo 'dev:x:1000:1000::/home/dev:/bin/sh' >>"$new/etc/passwd"
  echo 'dev:!:20000:0:99999:7:::' >>"$new/etc/shadow"
  echo 'dev:x:1000:' >>"$new/etc/group"
  put /var/lib/systemd/linger/dev </dev/null
  put /home/dev/.config/systemd/user/own.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' unit-of-a-user'
  mkdir -p "$new/home/dev/.config/systemd/user/default.target.wants"
  ln -s ../own.service "$new/home/dev/.config/systemd/user/default.target.wants/own.service"
  chown -R 1000:1000 "$new/home/dev"
  put /etc/udev/rules.d/99-own.rules <<<'ACTION=="add|change", SUBSYSTEM=="net", KERNEL=="lo", RUN+="'"$mark"' udev-run"
SUBSYSTEM=="tty", KERNEL=="'"$console"'", TAG+="systemd", ENV{SYSTEMD_WANTS}+="by-device.service"'
  put $units/by-device.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' udev-systemd-wants'
fi
# ---- By the file system's name, and by the fstab alone.
echo 'none /mnt own defaults,nofail 0 0' >>"$new/etc/fstab"
put /usr/sbin/mount.own 755 <<<$'#!/bin/sh\n'"$mark"$' mount-helper'
# ---- When the system goes down.
put $units/goes.service <<<$'[Unit]\nDefaultDependencies=no\nBefore=final.target\n[Service]\nType=oneshot\nExecStart='"$mark"$' poweroff-target'
switch_on goes.service poweroff.target
put /usr/lib/systemd/system-shutdown/own 755 <<<$'#!/bin/sh\n'"$mark"$' shutdown-hook'
# ---- Words on the kernel's line, which the boot loader has on the disk.
line="root=/dev/vda rootfstype=ext4 rw console=$console net.ifnames=0 systemd.log_color=0 systemd.firstboot=off systemd.wants=told.service systemd.mask=masked.service"
put $units/told.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' kernel-line-wants'
put /boot/grub/grub.cfg <<<"linux /vmlinuz $line"

# ---- What nothing starts: neither named nor seen.
put $units/idle.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' idle'
put $units/masked.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' masked-by-the-kernels-line'
switch_on masked.service
put $units/waits.service <<<$'[Unit]\nConditionKernelCommandLine=not-there\n[Service]\nType=oneshot\nExecStart='"$mark"$' condition'
switch_on waits.service
put $units/multi-user.target.wants/no-link.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' no-link'
put $units/emptied.service <<<$'[Service]\nType=oneshot\nExecStart='"$mark"$' emptied-by-a-drop-in'
put $units/emptied.service.d/x.conf <<<$'[Service]\nExecStart=\nExecStart=/bin/true'
switch_on emptied.service
put /etc/cron.d/gone <<<"@reboot root $mark taken-away-by-tmpfiles"
put /etc/tmpfiles.d/gone.conf <<<'r /etc/cron.d/gone'

# ---- Two extensions with the same file.
field() { sed -n "s/^$1=//p" "$new/usr/lib/os-release" | tr -d '"'; }
for name in own-9 own-10; do
  put "/var/lib/extensions/$name/usr/lib/extension-release.d/extension-release.$name" <<<"ID=$(field ID)"$'\n'"VERSION_ID=$(field VERSION_ID)"
  put "/var/lib/extensions/$name/usr/lib/who" <<<"$name"
done
mkdir -p "$new$units/sysinit.target.wants"
ln -sf /usr/lib/systemd/system/systemd-sysext.service "$new$units/sysinit.target.wants/"

# ---- The end: what systemd says of the extensions, and off.
put $units/end.service <<'E2'
[Unit]
After=multi-user.target
[Service]
Type=oneshot
TimeoutStartSec=300
ExecStart=/bin/sh -c "sleep 25; cat /run/marks >/dev/console; journalctl -b --no-pager -o cat | grep -o 'lowerdir=[^\" ]*' | head -1 | sed 's/^/LAYERS /' >/dev/console; grep -o ' /usr overlay.*lowerdir=[^, ]*' /proc/self/mounts | sed 's/.*lowerdir/LAYERS lowerdir/' >/dev/console; systemctl poweroff"
E2
switch_on end.service

"$look" --starts "$new" | grep -E 'mark [a-z-]+' >"$work/starts"
names() { grep -oE 'mark [a-z-]+' | cut -d' ' -f2 | sort -u; }
names <"$work/starts" >"$work/named"
# What a command hangs on stands in brackets behind it.
grep -v ' (' "$work/starts" | names >"$work/sure"
layers=$("$look" --mounts "$new" | grep '"overlay"' | grep -o 'lowerdir=[^"]*' || true)
size=$(($(du -sm "$new" | cut -f1) * 5 / 4 + 200))
truncate -s "${size}M" "$work/disk"
mke2fs -q -t ext4 -d "$new" "$work/disk"
rm -rf "$new"
faster=tcg
[ -w /dev/kvm ] && faster=kvm
timeout 900 "$emulator" "${board[@]}" -accel "$faster" -cpu max -m 1024 -smp 2 -nodefaults -no-reboot -display none \
  -drive "if=virtio,format=raw,file=$work/disk" -device VGA -serial "file:$work/console" \
  -kernel "$kernel" -append "$line" || true
tr -d '\r' <"$work/console" | grep -oE 'MARK [a-z-]+' | sort -u | cut -d' ' -f2 >"$work/seen"
[ -s "$work/seen" ] || { echo "what-starts: no mark was seen; the end of the console:" >&2; tail -20 "$work/console" >&2; exit 2; }

failed=0
while read -r name; do
  named=no seen=no
  grep -qx -- "$name" "$work/named" && named=perhaps
  grep -qx -- "$name" "$work/sure" && named=yes
  grep -qx -- "$name" "$work/seen" && seen=yes
  says=ok
  [ $named = $seen ] || [ $named = perhaps ] || says=WRONG failed=1
  printf '%-6s %-28s named: %-8s started: %s\n' "$says" "$name" "$named" "$seen"
done < <(sort -u "$work/named" "$work/seen" - <<<$'idle\nmasked-by-the-kernels-line\ncondition\nno-link\nemptied-by-a-drop-in\ntaken-away-by-tmpfiles\nfunction-nobody-calls\nbranch-not-taken\nafter-the-end\none-that-may-not-be-started')
# systemd has its own directories for them, in the same order.
real=$(tr -d '\r' <"$work/console" | sed -n 's/^.*LAYERS lowerdir=//p' | head -1 | tr : '\n' | grep -oE 'own-[0-9]+' | tr '\n' ' ' || true)
ours=$(tr : '\n' <<<"$layers" | grep -oE 'own-[0-9]+' | tr '\n' ' ' || true)
if [ -n "$real" ] && [ "$real" = "$ours" ]; then says=ok; else says=WRONG failed=1; fi
printf '%-6s %-28s named: %-14s laid: %s\n' "$says" "extensions over /usr" "$ours" "$real"
exit $failed
