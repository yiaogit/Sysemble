#!/bin/bash
# Prepare S9 image variants inside the privileged container.
set -euo pipefail
log(){ echo "[$(date +%H:%M:%S)] $*"; }

umount_chroot(){
  local m="$1"
  umount "$m/sys" 2>/dev/null || true
  umount "$m/proc" 2>/dev/null || true
  umount "$m/dev" 2>/dev/null || true
  umount "$m" 2>/dev/null || true
}
prepare_chroot(){
  local m="$1"
  mount --bind /dev "$m/dev"
  mount -t proc proc "$m/proc"
  mount -t sysfs sys "$m/sys"
  rm -f "$m/etc/resolv.conf"
  cp /etc/resolv.conf "$m/etc/resolv.conf"
}
apt_run(){
  chroot "$1" /usr/bin/env DEBIAN_FRONTEND=noninteractive APT::Sandbox::User=root "${@:2}"
}

# ---------------------------------------------------------------- small change
log "small: copy image"
cp --sparse=always /work/base.img /work/small.img
mkdir -p /mnt/small
mount -t ext4 -o loop,rw /work/small.img /mnt/small
prepare_chroot /mnt/small

log "small: apt-get update"
apt_run /mnt/small apt-get update -qq
log "small: install tree"
apt_run /mnt/small apt-get install -y -qq --no-install-recommends tree

log "small: apply hand changes"
# 2. modify an existing config file
printf '\nPermitRootLogin no\n' >> /mnt/small/etc/ssh/sshd_config
# 3. new file
printf 's9 test config\n' > /mnt/small/etc/sysemble-test.conf
# 4. delete an existing file
rm -f /mnt/small/etc/debian_version
# 5. chmod an existing file (0644 -> 0640)
chmod 0640 /mnt/small/etc/hostname
# 6. enable a service that was not enabled (systemctl enable equivalent)
ln -sfn /usr/lib/systemd/system/getty@.service /mnt/small/etc/systemd/system/getty.target.wants/getty@tty2.service
# 7. add a user (no home directory, so only account files change)
chroot /mnt/small /usr/sbin/useradd -U -M -u 1500 -s /bin/bash s9user
chroot /mnt/small id s9user
umount_chroot /mnt/small
log "small: done"

# ---------------------------------------------------------------- large change
log "large: copy image"
cp --sparse=always /work/base.img /work/large.img
mkdir -p /mnt/large
mount -t ext4 -o loop,rw /work/large.img /mnt/large
prepare_chroot /mnt/large
log "large: apt-get update"
apt_run /mnt/large apt-get update -qq
log "large: install build-essential python3 python3-dev cmake"
apt_run /mnt/large apt-get install -y -qq --no-install-recommends build-essential python3 python3-dev cmake
umount_chroot /mnt/large
log "large: done"

# ---------------------------------------------------------------- boot noise
log "boot: copy image"
cp --sparse=always /work/base.img /work/boot.img
mkdir -p /mnt/boot
mount -t ext4 -o loop,rw /work/boot.img /mnt/boot
python3 /host/mutate-boot.py /mnt/boot
umount /mnt/boot
log "boot: done"

sync
log "ALL PREP DONE"
