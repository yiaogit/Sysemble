#!/bin/sh
# Runs in the installer at its end, with the new system at /target. The
# checks have no way into an installation machine, so the system says on its
# serial console, at every start, what they look at; and it has a root shell
# there, for when it is a peer target.
set -e
mkdir -p /target/etc/systemd/system/serial-getty@hvc0.service.d
cat >/target/etc/systemd/system/serial-getty@hvc0.service.d/autologin.conf <<'UNIT'
[Service]
ExecStart=
ExecStart=-/sbin/agetty --autologin root --noclear %I 115200 vt220
UNIT
cat >/target/usr/local/sbin/say-machine <<'SAY'
#!/bin/sh
# A stick that asks for it (its first bytes say so) is written to. Removable
# disks come up a few seconds after the rest: look once nothing has been added
# for three.
before=""
while now=$(ls /sys/block | tr '\n' ' '); [ "$now" != "$before" ]; do
  before=$now
  sleep 3
done
{
  echo "MACHINE-BEGIN"
  for disk in /sys/block/vd? /sys/block/sd? /sys/block/sr?; do
    [ -e "$disk" ] || continue
    name=${disk##*/}
    word=$(dd if="/dev/$name" bs=16 count=1 2>/dev/null | tr -cd 'A-Z-')
    if [ "$word" = "WRITE-TO-ME" ]; then
      printf 'WRITTEN-BY-THE-GUEST' | dd of="/dev/$name" bs=4096 seek=1 conv=notrunc 2>/dev/null \
        && sync && word="$word written" || word="$word refused"
    fi
    echo "DISK $name $(cat "$disk/size") ro=$(cat "$disk/ro") $word"
  done
  echo "CARDS $(ls /sys/class/net | tr '\n' ' ')"
  echo "BOOT $(efibootmgr 2>/dev/null | sed -n 's/^BootCurrent: //p')"
  echo "POWER logind=$(systemctl is-active systemd-logind.service) dbus=$(systemctl is-active dbus.socket) button=$(grep -c 'Name="Power Button"' /proc/bus/input/devices)"
  echo "LOADERS $(cd /boot/efi && find . -name '*.efi' | sort | tr '\n' ' ')"
  echo "MACHINE-END"
} >/dev/hvc0
SAY
chmod 0755 /target/usr/local/sbin/say-machine
cat >/target/etc/systemd/system/say-machine.service <<'UNIT'
[Unit]
After=boot-efi.mount serial-getty@hvc0.service
[Service]
Type=oneshot
ExecStart=/usr/local/sbin/say-machine
[Install]
WantedBy=multi-user.target
UNIT
in-target systemctl enable serial-getty@hvc0.service say-machine.service
