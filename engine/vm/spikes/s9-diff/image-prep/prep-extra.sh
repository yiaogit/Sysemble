#!/bin/bash
# Alpine, minimal-BusyBox and edge-case image pairs.
set -euo pipefail
log(){ echo "[$(date +%H:%M:%S)] $*"; }

prep_chroot(){
  local m="$1"
  mount --bind /dev "$m/dev"
  mount -t proc proc "$m/proc"
  mount -t sysfs sys "$m/sys" 2>/dev/null || true
  rm -f "$m/etc/resolv.conf"
  cp /etc/resolv.conf "$m/etc/resolv.conf"
}
unprep_chroot(){
  local m="$1"
  umount "$m/sys" 2>/dev/null || true
  umount "$m/proc" 2>/dev/null || true
  umount "$m/dev" 2>/dev/null || true
}

# ---------------------------------------------------------------- alpine
log "alpine: download minirootfs"
curl -fsSL -o /work/alpine-minirootfs.tar.gz \
  https://dl-cdn.alpinelinux.org/alpine/v3.20/releases/aarch64/alpine-minirootfs-3.20.10-aarch64.tar.gz
truncate -s 512M /work/alpine-before.img
mkfs.ext4 -q -F /work/alpine-before.img
mkdir -p /mnt/alpine
mount -t ext4 -o loop,rw /work/alpine-before.img /mnt/alpine
tar -xzf /work/alpine-minirootfs.tar.gz -C /mnt/alpine --numeric-owner
prep_chroot /mnt/alpine
if [ ! -d /mnt/alpine/etc/runlevels ]; then
  log "alpine: openrc missing, installing into baseline"
  chroot /mnt/alpine /sbin/apk add --no-cache openrc
fi
# one custom init script exists in both checkpoints; only the link changes later
cat > /mnt/alpine/etc/init.d/s9dummy <<'EOS'
#!/sbin/openrc-run
description="S9 dummy service"
command=/bin/true
EOS
chmod 0755 /mnt/alpine/etc/init.d/s9dummy
log "alpine: baseline services: $(ls /mnt/alpine/etc/init.d | tr '\n' ' ')"
unprep_chroot /mnt/alpine
umount /mnt/alpine

cp --sparse=always /work/alpine-before.img /work/alpine-after.img
mount -t ext4 -o loop,rw /work/alpine-after.img /mnt/alpine
prep_chroot /mnt/alpine
log "alpine: apk add tree"
chroot /mnt/alpine /sbin/apk add --no-cache tree
log "alpine: enable service and add user"
mkdir -p /mnt/alpine/etc/runlevels/default
ln -sfn /etc/init.d/s9dummy /mnt/alpine/etc/runlevels/default/s9dummy
printf 's9user:x:1500:1500:s9 user:/home/s9user:/bin/sh\n' >> /mnt/alpine/etc/passwd
printf 's9user:x:1500:\n' >> /mnt/alpine/etc/group
printf 's9user:!:19000:0:99999:7:::\n' >> /mnt/alpine/etc/shadow
mkdir -p /mnt/alpine/home/s9user
chmod 0750 /mnt/alpine/etc/hostname
printf 's9 alpine\n' > /mnt/alpine/etc/sysemble-alpine.conf
unprep_chroot /mnt/alpine
umount /mnt/alpine
log "alpine: done"

# ---------------------------------------------------------------- minimal
log "minimal: create baseline"
truncate -s 256M /work/minimal-before.img
mkfs.ext4 -q -F /work/minimal-before.img
mkdir -p /mnt/minimal
mount -t ext4 -o loop,rw /work/minimal-before.img /mnt/minimal
mkdir -p /mnt/minimal/bin /mnt/minimal/sbin /mnt/minimal/etc/init.d /mnt/minimal/root \
         /mnt/minimal/usr/bin /mnt/minimal/var/log /mnt/minimal/tmp /mnt/minimal/home \
         /mnt/minimal/proc /mnt/minimal/sys /mnt/minimal/dev /mnt/minimal/lib
mount -t ext4 -o ro,noload,loop /work/alpine-before.img /mnt/alpine
cp -a /mnt/alpine/lib/ld-musl-aarch64.so.1 /mnt/minimal/lib/ 2>/dev/null || true
cp -a /mnt/alpine/lib/libc.musl-aarch64.so.1 /mnt/minimal/lib/ 2>/dev/null || true
cp -a /mnt/alpine/bin/busybox /mnt/minimal/bin/busybox
umount /mnt/alpine
chmod 0755 /mnt/minimal/bin/busybox
ln -s busybox /mnt/minimal/bin/sh
ln -s busybox /mnt/minimal/bin/ls
printf 'root:x:0:0:root:/root:/bin/sh\n' > /mnt/minimal/etc/passwd
printf 'root:x:0:\n' > /mnt/minimal/etc/group
printf 'root:*:19000:0:99999:7:::\n' > /mnt/minimal/etc/shadow
printf 'minimal\n' > /mnt/minimal/etc/hostname
printf 'Welcome to the minimal S9 image\n' > /mnt/minimal/etc/motd
printf '::sysinit:/etc/init.d/rcS\n::askfirst:/bin/sh\n' > /mnt/minimal/etc/inittab
cat > /mnt/minimal/etc/init.d/rcS <<'EOS'
#!/bin/sh
mount -t proc proc /proc 2>/dev/null
mount -t sysfs sys /sys 2>/dev/null
EOS
chmod 0755 /mnt/minimal/etc/init.d/rcS
printf 'hello from minimal\n' > /mnt/minimal/root/hello.txt
cat > /mnt/minimal/usr/bin/hello <<'EOS'
#!/bin/sh
echo hello
EOS
chmod 0755 /mnt/minimal/usr/bin/hello
umount /mnt/minimal

cp --sparse=always /work/minimal-before.img /work/minimal-after.img
mount -t ext4 -o loop,rw /work/minimal-after.img /mnt/minimal
printf 'minimal change\n' > /mnt/minimal/etc/sysemble-min.conf
rm -f /mnt/minimal/root/hello.txt
chmod 0640 /mnt/minimal/etc/hostname
printf 's9user:x:1500:1500:s9 user:/home/s9user:/bin/sh\n' >> /mnt/minimal/etc/passwd
printf 's9user:x:1500:\n' >> /mnt/minimal/etc/group
printf 's9user:!:19000:0:99999:7:::\n' >> /mnt/minimal/etc/shadow
mkdir -p /mnt/minimal/home/s9user
umount /mnt/minimal
log "minimal: done"

# ---------------------------------------------------------------- edge cases
log "edge: create baseline"
truncate -s 128M /work/edge-before.img
mkfs.ext4 -q -F /work/edge-before.img
mkdir -p /mnt/edge
mount -t ext4 -o loop,rw /work/edge-before.img /mnt/edge
mkdir -p /mnt/edge/special /mnt/edge/dir
printf 'same content\n' > /mnt/edge/regular.txt
printf 'touch me, content unchanged\n' > /mnt/edge/touchme.txt
printf 'AAAAAAAAAA\n' > /mnt/edge/hidden.txt
printf 'hardlink original\n' > /mnt/edge/hard-a
ln /mnt/edge/hard-a /mnt/edge/hard-b
printf 'will become a symlink\n' > /mnt/edge/to-symlink
printf 'xattr target\n' > /mnt/edge/xattr.txt
cp /bin/true /mnt/edge/capfile
mkfifo /mnt/edge/fifo
mknod /mnt/edge/special/zero c 1 3
setfattr -n user.test -v hello /mnt/edge/xattr.txt
python3 - <<'PY'
import os, socket
base = b"/mnt/edge/"
for name, data in [(b"space name.txt", b"spaces\n"), (b"newline\nname.txt", b"newline\n"), (b"nonutf8-\xff.txt", b"nonutf8\n")]:
    fd = os.open(base + name, os.O_CREAT | os.O_WRONLY, 0o644)
    os.write(fd, data)
    os.close(fd)
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind("/mnt/edge/socket")
s.close()
PY
umount /mnt/edge

cp --sparse=always /work/edge-before.img /work/edge-after.img
mount -t ext4 -o loop,rw /work/edge-after.img /mnt/edge
printf 'hardlink CHANGED\n' > /mnt/edge/hard-a
rm -f /mnt/edge/hard-b
touch /mnt/edge/touchme.txt
python3 - <<'PY'
import os
p = "/mnt/edge/hidden.txt"
st = os.stat(p)
old = open(p, "rb").read()
assert len(old) > 2
new = b"B" * (len(old) - 1) + b"\n"
assert len(new) == len(old)
open(p, "wb").write(new)
os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
print("hidden: size", len(new), "mtime restored", os.stat(p).st_mtime_ns == st.st_mtime_ns)
PY
rm -f /mnt/edge/to-symlink
ln -s /etc/hostname /mnt/edge/to-symlink
rm -f /mnt/edge/fifo
mknod /mnt/edge/fifo c 1 5
setfattr -n user.test -v world /mnt/edge/xattr.txt
setcap cap_net_raw+ep /mnt/edge/capfile
python3 - <<'PY'
import os
base = b"/mnt/edge/"
for name in [b"space name.txt", b"newline\nname.txt", b"nonutf8-\xff.txt"]:
    os.unlink(base + name)
    fd = os.open(base + name, os.O_CREAT | os.O_WRONLY, 0o644)
    os.write(fd, b"changed " + name + b"\n")
    os.close(fd)
PY
getfattr -d /mnt/edge/xattr.txt || true
getcap /mnt/edge/capfile || true
umount /mnt/edge
log "edge: done"
sync
log "ALL EXTRA PREP DONE"
