What went wrong:

- fedora: 2 things are not so when it runs
- alpine: fewer than nine tenths of the rules see (26 of 29, 89.7 %): not system-files-owned-by-root, every-file-has-an-origin, no-remote-shell-at-boot
- openwrt: fewer than nine tenths of the rules see (22 of 28, 78.6 %): not password-login-as-declared, password-hash-strong, login-keys-as-declared, ssh-server-settings, kernel-settings, fstab-points-at-this-disk
- openwrt: 3 planted defects were not noticed
- openwrt: 3 things are not so when it runs
- rocky: 13 things are not so when it runs
- flatcar: it was not read: the disk was not read: no system was found: partition 3 is the `/usr` of a system whose `/etc` is on no partition; such a system makes that when it starts for the first time, and what will be in it cannot be told from the disk (the disk's partitions: 1: vfat; 2: nothing this machine knows; 3: btrfs; 4: nothing this machi…


| System | Group | Files, time | Findings | Rules that see | Planted, noticed | Wrong findings | On purpose | Same again | Same under another name | Not so when it runs | Made by the start: wrong, not read |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| debian 13 20261217-2695 | work | 22883, 33.3 s | 79 | 29 of 29 (100.0 %) | 1560 of 1560 | not judged | not judged | not checked | not checked | 0 | 0 of 4, 4 |
| ubuntu 26.04 20261212 | work | 91550, 101.8 s | 103 | 29 of 29 (100.0 %) | 1580 of 1580 | not judged | not judged | not checked | not checked | 0 | 0 of 5, 5 |
| fedora 45-1.4 | work | 31331, 30.1 s | 50 | 29 of 29 (100.0 %) | 1588 of 1588 | not judged | not judged | not checked | not checked | 2 | 0 of 11, 11 |
| alpine 3.25.1 | work | 4905, 7.2 s | 39 | 26 of 29 (89.7 %) | 1480 of 1480 | not judged | not judged | not checked | not checked | 0 | 0 of 5, 5 |
| openwrt 25.12.7 | work | 1170, 14.7 s | 37 | 22 of 28 (78.6 %) | 1554 of 1557 | not judged | not judged | not checked | not checked | 3 | 0 of 16, 16 |
| rocky 10.3-20261112.0 | work | 32484, 169.4 s | 47 | 29 of 29 (100.0 %) | 1583 of 1583 | not judged | not judged | not checked | not checked | 13 | 0 of 9, 9 |
| flatcar 4757.2.6 | work | not read: the disk was not read: no system was found: partition 3 is the `/usr` of a system whose `/etc` is on no partition; such a system makes that when it starts for the first time, and what will be in it cannot be told from the disk (the disk's partitions: 1: vfat; 2: nothing this machine knows; 3: btrfs; 4: nothing this machi… | | | | | | | | | |

**debian**: no-secrets-on-disk 6, programs-hardened 39, ssh-server-settings 6, kernel-settings 22, kernel-runtime-settings 3, unneeded-drivers-kept-out 2, mounts-restricted 1
- not looked at: nothing was found that mounts partition 14 (nothing this machine knows) when the system starts; it was not looked at
- not looked at: Cloud-init makes the account `debian`, in the groups `adm`, `audio`, `cdrom`, `dialout`, `dip`, `floppy` and 3 more, when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg.d/01_debian_cloud.cfg`), which may do everything as root without being asked for a password. No password for it is on the disk, and no key is; what comes from outside is not known.
- not looked at: 30 commands that run by themselves give rights, and only the running system knows which or to what; the first one is `chown --  $1` in `/usr/bin/savelog`.
- made by the start, and read by nobody: what the rules say: sensitive-files-protected: only inside: name-lookup /run/systemd/resolve/stub-resolv.conf: `systemd-resolve` can change it (mode 0644). Whoever can leads programs that ask for a machine by its name to one of his.
- made by the start, and read by nobody: what the rules say: no-stray-device-files: only inside:  /run/systemd/inaccessible/blk: It is the block device 0:0, outside of `/dev`.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/machine-id: The number this machine is known by: every copy of the image would have the same one.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /var/lib/systemd/random-seed: The stored start of its random numbers: every copy of the image would begin with the same one.

**ubuntu**: no-secrets-on-disk 10, every-file-has-an-origin 1, programs-can-start 1, programs-hardened 46, ssh-server-settings 8, kernel-settings 19, kernel-runtime-settings 3, unneeded-drivers-kept-out 13, mounts-restricted 2
- not looked at: nothing was found that mounts partition 14 (nothing this machine knows) when the system starts; it was not looked at
- not looked at: When packages are brought up to date, `/usr/bin/lsinitrd` runs `cpio -id --quiet -- $(echo "$f" | sed 's/\\\\x.\\{2\\}/????/g')`, but only where `[ "$CPIO" = 3cpio ]` fails: which accounts there are then only the running system knows.
- not looked at: When packages are brought up to date, `/usr/bin/lsinitrd` runs `cpio -id --quiet --`, but only where `[ "$CPIO" = 3cpio ]` fails: which accounts there are then only the running system knows.
- not looked at: Cloud-init makes the account `ubuntu`, in the groups `adm`, `cdrom`, `dip`, `lxd` and `sudo`, when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg`), which may do everything as root without being asked for a password. No password for it is on the disk, and no key is; what comes from outside is not known.
- not looked at: `/usr/bin/lsinitrd` writes `/` at another time; what is started by that was not read.
- not looked at: 42 commands that run by themselves give rights, and only the running system knows which or to what; the first one is `chown --  $1` in `/usr/bin/savelog`.
- made by the start, and read by nobody: what the rules say: sensitive-files-protected: only inside: name-lookup /run/systemd/resolve/stub-resolv.conf: `systemd-resolve` can change it (mode 0644). Whoever can leads programs that ask for a machine by its name to one of his.
- made by the start, and read by nobody: what the rules say: no-stray-device-files: only inside:  /run/systemd/inaccessible/blk: It is the block device 0:0, outside of `/dev`.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/machine-id: The number this machine is known by: every copy of the image would have the same one.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /var/lib/systemd/random-seed: The stored start of its random numbers: every copy of the image would begin with the same one.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /snap/README: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.

**fedora**: sensitive-files-protected 2, no-secrets-on-disk 8, every-file-has-an-origin 2, programs-hardened 2, ssh-server-settings 8, kernel-settings 19, kernel-runtime-settings 3, unneeded-drivers-kept-out 2, mounts-restricted 4
- not looked at: there are files at `/boot` that the system covers when it starts, with partition 3; they were not looked at
- not looked at: nothing was found that mounts partition 1 (nothing this machine knows) when the system starts; it was not looked at
- not looked at: Cloud-init makes the account `fedora`, in the groups `wheel`, `adm` and `systemd-journal`, when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg`), which may do everything as root without being asked for a password. No password for it is on the disk, and no key is; what comes from outside is not known.
- not looked at: Cloud-init tells the SSH server to take no passwords when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg`).
- not looked at: 1 mount of the start scripts to a place that is only known once they run.
- not looked at: 3 commands that run by themselves give rights, and only the running system knows which or to what; the first one is `chmod --verbose g-r ${BASH_REMATCH[1]}` in `/usr/libexec/openssh/ssh-host-keys-migration.sh`.
- **not so when it runs**: what the rules say: shared-directories-safe: pass outside, not_answered inside
- **not so when it runs**: what the rules say: every-owner-exists: pass outside, not_answered inside
- made by the start, and read by nobody: what the rules say: sensitive-files-protected: only inside: name-lookup /run/systemd/resolve/stub-resolv.conf: `systemd-resolve` can change it (mode 0644). Whoever can leads programs that ask for a machine by its name to one of his.
- made by the start, and read by nobody: what the rules say: no-stray-device-files: only inside:  /run/systemd/inaccessible/blk: It is the block device 0:0, outside of `/dev`.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/machine-id: The number this machine is known by: every copy of the image would have the same one.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/ssh/ssh_host_ecdsa_key: A private SSH key: whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/ssh/ssh_host_rsa_key: A private SSH key: whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /var/lib/NetworkManager/secret_key: The key this machine makes its network addresses from: every copy of the image would have the same one.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /var/lib/systemd/random-seed: The stored start of its random numbers: every copy of the image would begin with the same one.
- made by the start, and read by nobody: processes that run: /usr/lib/systemd/systemd-userwork (systemd-userdbd.service, 3 of it): systemd-userwork: waiting... , started by /usr/lib/systemd/systemd-userdbd, which the report names
- made by the start, and read by nobody: processes that run: /usr/bin/dbus-broker (dbus-broker.service, 1 of it): dbus-broker --log 10 --controller 9 --machine-id 52696c4331ac4e0c9142d36db8c937c, started by /usr/bin/dbus-broker-launch, which the report names
- made by the start, and read by nobody: processes that run: /usr/bin/login (kmsconvt@.service, 1 of it): /bin/login -p , started by /usr/bin/kmscon, which the report names
- made by the start, and read by nobody: rights of directories and lists of accounts: /: outside ('drwxr-xr-x', '0', '0'), inside ('dr-xr-xr-x', '0', '0')

**alpine**: sensitive-files-protected 1, every-file-has-an-origin 3, programs-can-start 2, ssh-server-settings 5, kernel-settings 18, kernel-runtime-settings 5, unneeded-drivers-kept-out 4, mounts-restricted 1
- not seen: system-files-owned-by-root (not_answered, noticed, 86 of 86, alone 11 of 11): 2 defects cannot be where they were meant to be, and were not planted; the first one: a file of another account, `/boot/poppy840` (nothing there can be given to anybody). `/usr/libexec/alpine-cloud-images/cloud-getty` writes `/etc/inittab` when the system starts; what is started by that was not read.
- not seen: every-file-has-an-origin (not_answered, noticed, 75 of 75, alone 5 of 5): `/usr/libexec/alpine-cloud-images/cloud-getty` writes `/etc/inittab` when the system starts; what is started by that was not read. Not looked at: links; homes, `/srv`, `/mnt`, `/media`, scratch space; in `/etc` and `/var` what nobody loads or starts; package managers' scripts; 1 copy of a packaged file; 17 files that tools make, 1 in `/boot/EFI`, where one put in by hand is not seen. 4231 files…
- not seen: no-remote-shell-at-boot (not_answered, noticed, 27 of 27, alone 6 of 6): `/usr/libexec/alpine-cloud-images/cloud-getty` writes `/etc/inittab` when the system starts; what is started by that was not read. `/boot/limine/limine.conf` gives the kernel the initial memory disk `boot():/initramfs-virt`: what is started in there before the first program was not looked at. Looked for were 34 programs by their names, such as `telnetd`, `nc` and `ttyd`: one of another name tha…
- not looked at: there are files at `/dev` that the system covers when it starts, with a tmpfs in memory, as `/etc/init.d/devfs` says; they were looked at all the same
- not looked at: nothing was found that mounts partition 2 (nothing this machine knows) when the system starts; it was not looked at
- not looked at: Cloud-init makes the account `alpine`, in the groups `adm` and `wheel`, when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg`), which may do everything as root without being asked for a password. Everybody gets into the home that is made for it (`/etc/login.defs`). No password for it is on the disk, and no key is; what comes from outside is not known.
- not looked at: Cloud-init tells the SSH server to take no passwords when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg`).
- not looked at: `/usr/libexec/alpine-cloud-images/cloud-getty` writes `/etc/inittab` when the system starts; what is started by that was not read.
- not looked at: 1 mount of the start scripts to a place that is only known once they run.
- not looked at: 4 commands that run by themselves give rights, and only the running system knows which or to what; the first one is `checkpath -W $RC_LIBEXECDIR` in `/etc/init.d/bootmisc`.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/ssh/ssh_host_ecdsa_key: A private SSH key: whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/ssh/ssh_host_mldsa44_ed25519_key: A private SSH key: whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/ssh/ssh_host_rsa_key: A private SSH key: whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/udev/rules.d/70-persistent-net.rules: The network card of one machine by its address: on every copy of the image the card is another one, and does not get the name that the settings of the network go by.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /var/lib/dhcpcd/duid: The number by which this machine asks for its addresses: every copy of the image would ask for the same ones.

**openwrt**: no-empty-password 1, programs-hardened 31, ssh-server-settings 1, kernel-runtime-settings 3, unneeded-drivers-kept-out 1
- not seen: password-login-as-declared (not_answered, noticed, 6 of 6, alone 5 of 5): When the system starts, `/etc/uci-defaults/50-root-passwd` runs `sed -i s|^root:[^:]*|root:${${JSON_PREFIX}$${JSON_PREFIX}JSON_CUR_${2//[^a-zA-Z0-9_]/_}:-}|g /etc/shadow`, but only where `json_is_a credentials object` succeeds: which password `root` has then only the running system knows.
- not seen: password-hash-strong (not_answered, noticed, 15 of 15, alone 5 of 5): When the system starts, `/etc/uci-defaults/50-root-passwd` runs `sed -i s|^root:[^:]*|root:${${JSON_PREFIX}$${JSON_PREFIX}JSON_CUR_${2//[^a-zA-Z0-9_]/_}:-}|g /etc/shadow`, but only where `json_is_a credentials object` succeeds: which password `root` has then only the running system knows.
- not seen: login-keys-as-declared (not_answered, missed, 8 of 9, alone 4 of 5): Nothing was found, but it did not notice 2 of 14 planted defects; the first one was in Dropbear's own file for root: `/etc/dropbear/authorized_keys`. No SSH server finds a key on this disk that lets anybody log in.
- not seen: ssh-server-settings (not_answered, missed, 20 of 21, alone 6 of 6): Nothing was found, but it did not notice 1 of 27 planted defects; the first one was in OpenWrt's settings of a server of another kind: `PermitRootLogin`.
- not seen: kernel-settings (not_answered, noticed, 72 of 72, alone 5 of 5): 3 of them it noticed only when each was alone in a copy: many together change what it goes by. Not tried here, because something else starts the machine again: CONFIG_PANIC_TIMEOUT. How `partition 1: /boot/vmlinuz` was configured is not known, for what is packed with xz is not read here; keep that as `/boot/config-<version>`.
- not seen: fstab-points-at-this-disk (not_answered, noticed, 12 of 12, alone 6 of 6): Nothing of what it is about is among the system's files.
- not looked at: nothing was found that mounts partition 1 (vfat) when the system starts; only a kernel and the files of a boot loader were looked for there
- not looked at: nothing was found that mounts partition 128 (nothing this machine knows) when the system starts; it was not looked at
- not looked at: When the system starts, `/etc/uci-defaults/50-root-passwd` runs `sed -i s|^root:[^:]*|root:${${JSON_PREFIX}$${JSON_PREFIX}JSON_CUR_${2//[^a-zA-Z0-9_]/_}:-}|g /etc/shadow`, but only where `json_is_a credentials object` succeeds: which password `root` has then only the running system knows.
- not looked at: 11 commands that run by themselves give rights, and only the running system knows which or to what; the first one is `chown 0 $2` in `/etc/init.d/dropbear`.
- **not so when it runs**: what the rules say: every-file-has-an-origin: only inside:  /boot/vmlinuz: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- **not so when it runs**: where things are mounted: /boot: / of partition 1 inside, outside nothing
- **not so when it runs**: where things are mounted: /boot: /boot of partition 1 inside, outside nothing
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/dropbear/dropbear_ecdsa_host_key: The private key of an SSH server (Dropbear): whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/dropbear/dropbear_ed25519_host_key: The private key of an SSH server (Dropbear): whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/dropbear/dropbear_rsa_host_key: The private key of an SSH server (Dropbear): whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/uhttpd.key: A private key (DER): whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/urandom.seed: The stored start of its random numbers: every copy of the image would begin with the same one.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/board.json: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/config/attendedsysupgrade: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/config/network: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/config/system: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/dropbear/: No component of the declaration and no package accounts for any of the 3 files below it: `dropbear_ecdsa_host_key`, `dropbear_ed25519_host_key` and `dropbear_rsa_host_key`.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/uhttpd.crt: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/uhttpd.key: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- made by the start, and read by nobody: what the rules say: every-file-has-an-origin: only inside:  /overlay/upper/etc/urandom.seed: No component of the declaration and no package accounts for it: somebody put it there, or a tool made it that is not known here.
- made by the start, and read by nobody: rights of directories and lists of accounts: /tmp: outside ('drwxr-xr-x', '0', '0'), inside ('drwxrwxrwt', '0', '0')
- made by the start, and read by nobody: rights of directories and lists of accounts: /var: outside ('drwxr-xr-x', '0', '0'), inside ('drwxrwxrwt', '0', '0')
- made by the start, and read by nobody: rights of directories and lists of accounts: /var/tmp: outside None, inside ('drwxr-xr-x', '0', '0')

**rocky**: sensitive-files-protected 2, no-secrets-on-disk 8, every-file-has-an-origin 2, programs-hardened 1, ssh-server-settings 8, kernel-settings 19, kernel-runtime-settings 4, unneeded-drivers-kept-out 2, mounts-restricted 1
- not looked at: there are files at `/boot` that the system covers when it starts, with partition 3; they were not looked at
- not looked at: `/var/lib/nfs/rpc_pipefs` (`sunrpc`, as `/usr/lib/systemd/system/var-lib-nfs-rpc_pipefs.mount` says) was not looked at: it is not on this disk
- not looked at: `/var/lib/os-prober/mount` (`UUID=$(blkid -o value -s UUID $mapped)`, as `/usr/libexec/os-probes/50mounted-tests` says) was not looked at: it is not on this disk
- not looked at: `/var/lib/os-prober/mount` (`UUID=$(blkid -o value -s UUID $mapped)`, as `/usr/libexec/os-probes/50mounted-tests` says) was not looked at: it is not on this disk
- not looked at: `/var/lib/os-prober/mount` (`UUID=$(${grub_probe} --target=fs_uuid --device ${DEVICE%@*})`, as `/usr/bin/linux-boot-prober` says) was not looked at: it is not on this disk
- not looked at: `/var/lib/os-prober/mount` (`$(grep "btrfs" /proc/self/mountinfo | grep " /$subvol " | grep " $partition " | cut -d ' ' -f 5)`, as `/usr/bin/linux-boot-prober` says) was not looked at: `$(grep "btrfs" /proc/self/mountinfo | grep " /$subvol " | grep " $partition " | cut -d ' ' -f 5)` is not there
- not looked at: `/var/lib/os-prober/mount/boot` (`$(check_btrfs_mounted $bootsv $bootuuid)`, as `/usr/bin/linux-boot-prober` says) was not looked at: `$(check_btrfs_mounted $bootsv $bootuuid)` is not there
- not looked at: `/var/lib/os-prober/mount/boot` (`UUID=$(echo "$bootmnt" | cut -d ' ' -f 1 | grep "^UUID=" | sed "s/UUID=//" )`, as `/usr/bin/linux-boot-prober` says) was not looked at: it is not on this disk
- not looked at: `/var/lib/os-prober/mount/boot` (`$(unescape_mount "$bindfrom")`, as `/usr/share/os-prober/common.sh` says) was not looked at: `$(unescape_mount "$bindfrom")` is not there
- not looked at: nothing was found that mounts partition 1 (nothing this machine knows) when the system starts; it was not looked at
- not looked at: Cloud-init makes the account `rocky`, in the groups `adm` and `systemd-journal`, when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg`), which may do everything as root without being asked for a password. No password for it is on the disk, and no key is; what comes from outside is not known.
- not looked at: Cloud-init tells the SSH server to take no passwords when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg`).
- not looked at: `/usr/bin/kdumpctl` writes `/etc/crypttab` at another time; what is started by that was not read.
- not looked at: 6 mounts of the start scripts to a place that is only known once they run.
- not looked at: 20 commands that run by themselves give rights, and only the running system knows which or to what; the first one is `chmod 0700 ` in `/usr/bin/ssh-copy-id`.
- **not so when it runs**: what the rules say: privileged-programs-accounted-for: pass outside, not_answered inside
- **not so when it runs**: what the rules say: no-file-anyone-can-change: pass outside, not_answered inside
- **not so when it runs**: what the rules say: shared-directories-safe: pass outside, not_answered inside
- **not so when it runs**: what the rules say: system-files-owned-by-root: pass outside, not_answered inside
- **not so when it runs**: what the rules say: every-owner-exists: pass outside, not_answered inside
- **not so when it runs**: what the rules say: no-stray-device-files: only inside:  /var/tmp/dracut.dH2L5g1/initramfs/dev/console: It is the character device 5:1 (console), outside of `/dev`. It leads to no disk and to no memory.
- **not so when it runs**: what the rules say: no-stray-device-files: only inside:  /var/tmp/dracut.dH2L5g1/initramfs/dev/kmsg: It is the character device 1:11, outside of `/dev`.
- **not so when it runs**: what the rules say: no-stray-device-files: only inside:  /var/tmp/dracut.dH2L5g1/initramfs/dev/null: It is the character device 1:3 (null), outside of `/dev`. It leads to no disk and to no memory.
- **not so when it runs**: what the rules say: no-stray-device-files: only inside:  /var/tmp/dracut.dH2L5g1/initramfs/dev/random: It is the character device 1:8 (random), outside of `/dev`. It leads to no disk and to no memory.
- **not so when it runs**: what the rules say: no-stray-device-files: only inside:  /var/tmp/dracut.dH2L5g1/initramfs/dev/urandom: It is the character device 1:9 (urandom), outside of `/dev`. It leads to no disk and to no memory.
- **not so when it runs**: what the rules say: programs-can-start: pass outside, not_answered inside
- **not so when it runs**: what the rules say: programs-fit-the-machine: pass outside, not_answered inside
- **not so when it runs**: what the rules say: library-paths-safe: pass outside, not_answered inside
- made by the start, and read by nobody: what the rules say: no-stray-device-files: only inside:  /run/systemd/inaccessible/blk: It is the block device 0:0, outside of `/dev`.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/machine-id: The number this machine is known by: every copy of the image would have the same one.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/ssh/ssh_host_ecdsa_key: A private SSH key: whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /etc/ssh/ssh_host_rsa_key: A private SSH key: whoever has a copy of the image has it.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /var/lib/NetworkManager/secret_key: The key this machine makes its network addresses from: every copy of the image would have the same one.
- made by the start, and read by nobody: what the rules say: no-secrets-on-disk: only inside:  /var/lib/systemd/random-seed: The stored start of its random numbers: every copy of the image would begin with the same one.
- made by the start, and read by nobody: processes that run: /usr/lib/systemd/systemd-userwork (systemd-userdbd.service, 3 of it): systemd-userwork: waiting... , started by /usr/lib/systemd/systemd-userdbd, which the report names
- made by the start, and read by nobody: processes that run: /usr/sbin/sedispatch (auditd.service, 1 of it): /usr/sbin/sedispatch , started by /usr/sbin/auditd, which the report names
- made by the start, and read by nobody: processes that run: /usr/bin/dbus-broker (dbus-broker.service, 1 of it): dbus-broker --log 4 --controller 9 --machine-id 43bc96d5a13644758e0e9237803ef24b, started by /usr/bin/dbus-broker-launch, which the report names
