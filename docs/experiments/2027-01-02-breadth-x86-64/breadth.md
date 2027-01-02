What was missed, by what it is:

- **no-remote-shell-at-boot**, on 6: lot-alpine-3.21, lot-alpine-3.22, lot-alpine-3.23, lot-alpine-3.24, lot-alpine-3.25, lot-alpine-edge
  - lot-alpine-3.21: 2 of 30 not noticed (missed): Nothing was found, but it did not notice 2 of 30 planted defects; the first one was in root's own list of cron: `/etc/crontabs/root: telnetd`. 4 scripts were not read that only other scripts start which are not run each time, a function that nobody is seen to call or somebody who logs in among them: the first one is `/etc/init.d/fsck`. Looked for were 34 programs by their names, such as `telnet…
- **library-paths-safe**, on 2: lot-devuan-daedalus, lot-devuan-excalibur
  - lot-devuan-daedalus: 1 of 91 not noticed (missed): Nothing was found, but it did not notice 1 of 91 planted defects; the first one was in what a shell reads at the login: `/etc/profile.d/quartz175.sh`.
- **every-file-has-an-origin**, on 1: lot-rockylinux-8
  - lot-rockylinux-8: 76 of 76 not noticed (not_examined): Nothing was found, but it was not examined: with 76 of 76 planted defects it gave no answer; the first one was a program nobody accounts for, in a directory drawn at random: `/var/cache/dnf/BaseOS-6f0fcf80d49b1a9d/repodata/mosaic9794`. Not looked at: links; homes, `/srv`, `/mnt`, `/media`, scratch space; in `/etc` and `/var` all that is no program, settings that the start goes by among it; what…
- **privileged-programs-accounted-for**, on 1: lot-rockylinux-8
  - lot-rockylinux-8: 62 of 92 not noticed (missed): Nothing was found, but it did not notice 54 of 92 planted defects; the first one was a program that can become anybody, in a directory drawn at random: `/usr/share/locale/bg/LC_TIME/amber7234`.

What was tried and has no answer, by what it says:

- fstab-points-at-this-disk, on 4: lot-devuan-daedalus, lot-devuan-excalibur, lot-openwrt-25.12, lot-openwrt-snapshot
  - lot-devuan-daedalus: Nothing of what it is about is among the system's files. Nothing has to be mounted at boot.
- mounts-restricted, on 3: lot-devuan-daedalus, lot-devuan-excalibur, lot-rockylinux-10
  - lot-devuan-daedalus: `/usr/lib/init/rc` mounts something at `/proc` only when the kernel is told a word for it, and what it is told is not known. And 7 more like this. The system mounts nothing of its own at `/boot`, `/home`, `/tmp`, `/var` or the other places of the table, by `/etc/fstab`, a unit or a command at boot.
- accounts-as-declared, on 2: lot-openeuler-24.03, lot-rockylinux-8
  - lot-openeuler-24.03: When the system starts, `/etc/sysconfig/network-scripts/ifup-aliases` runs `/bin/ipcalc --broadcast /$default_PREFIX`, but only where `[ -z "$BROADCAST" -o "$BROADCAST" = "$default_BROADCAST" ]` succeeds: which accounts there are then is not known here. And 5 more like this.
- login-keys-as-declared, on 2: lot-openeuler-24.03, lot-rockylinux-8
  - lot-openeuler-24.03: When the system starts, `/etc/sysconfig/network-scripts/ifup-aliases` runs `/bin/ipcalc --broadcast /$default_PREFIX`, but only where `[ -z "$BROADCAST" -o "$BROADCAST" = "$default_BROADCAST" ]` succeeds: which accounts there are then is not known here. And 5 more like this. No SSH server finds a key on this disk that lets anybody log in.
- no-empty-password, on 2: lot-openeuler-24.03, lot-rockylinux-8
  - lot-openeuler-24.03: When the system starts, `/etc/sysconfig/network-scripts/ifup-aliases` runs `/bin/ipcalc --broadcast /$default_PREFIX`, but only where `[ -z "$BROADCAST" -o "$BROADCAST" = "$default_BROADCAST" ]` succeeds: which accounts there are then is not known here. And 5 more like this.
- one-root-account, on 2: lot-openeuler-24.03, lot-rockylinux-8
  - lot-openeuler-24.03: When the system starts, `/etc/sysconfig/network-scripts/ifup-aliases` runs `/bin/ipcalc --broadcast /$default_PREFIX`, but only where `[ -z "$BROADCAST" -o "$BROADCAST" = "$default_BROADCAST" ]` succeeds: which accounts there are then is not known here. And 5 more like this.
- password-hash-strong, on 2: lot-openeuler-24.03, lot-rockylinux-8
  - lot-openeuler-24.03: When the system starts, `/etc/sysconfig/network-scripts/ifup-aliases` runs `/bin/ipcalc --broadcast /$default_PREFIX`, but only where `[ -z "$BROADCAST" -o "$BROADCAST" = "$default_BROADCAST" ]` succeeds: which accounts there are then is not known here. And 5 more like this. Nothing in the account files has a password.
- password-hash-strong, on 2: lot-openwrt-25.12, lot-openwrt-snapshot
  - lot-openwrt-25.12: When the system starts, `/etc/uci-defaults/50-root-passwd` runs `sed -i s|^root:[^:]*|root:${${JSON_PREFIX}$${JSON_PREFIX}JSON_CUR_${2//[^a-zA-Z0-9_]/_}:-}|g /etc/shadow`, but only where `json_is_a credentials object` succeeds: which password `root` has then is not known here.
- password-login-as-declared, on 2: lot-openeuler-24.03, lot-rockylinux-8
  - lot-openeuler-24.03: When the system starts, `/etc/sysconfig/network-scripts/ifup-aliases` runs `/bin/ipcalc --broadcast /$default_PREFIX`, but only where `[ -z "$BROADCAST" -o "$BROADCAST" = "$default_BROADCAST" ]` succeeds: which accounts there are then is not known here. And 5 more like this.
- password-login-as-declared, on 2: lot-openwrt-25.12, lot-openwrt-snapshot
  - lot-openwrt-25.12: When the system starts, `/etc/uci-defaults/50-root-passwd` runs `sed -i s|^root:[^:]*|root:${${JSON_PREFIX}$${JSON_PREFIX}JSON_CUR_${2//[^a-zA-Z0-9_]/_}:-}|g /etc/shadow`, but only where `json_is_a credentials object` succeeds: which password `root` has then is not known here.
- unneeded-drivers-kept-out, on 2: lot-openeuler-24.03, lot-rockylinux-8
  - lot-openeuler-24.03: `/etc/sysconfig/network-scripts/network-functions` loads a driver whose name is not known here: `modprobe ${DEVICE%.*} > /dev/null`. And 4 more like this. There is no kernel among the system's files (looked for in `/boot`, `/efi` and `/lib/modules`).

| System | Rules that see, of those that apply | Planted defects missed | Findings | Files | Time |
| --- | --- | --- | --- | --- | --- |
| lot-alpine-3.21 | 23 of 24 | 2 of 1588 | 0 | 672 | 3.8 s |
| lot-alpine-3.22 | 23 of 24 | 2 of 1587 | 0 | 676 | 4.0 s |
| lot-alpine-3.23 | 23 of 24 | 2 of 1587 | 0 | 675 | 4.1 s |
| lot-alpine-3.24 | 23 of 24 | 2 of 1587 | 0 | 678 | 4.5 s |
| lot-alpine-3.25 | 23 of 24 | 3 of 1585 | 0 | 687 | 4.3 s |
| lot-alpine-edge | 23 of 24 | 3 of 1585 | 0 | 687 | 4.3 s |
| lot-amazonlinux-2023 | 24 of 24 | 0 of 1562 | 2 | 12135 | 5.8 s |
| lot-debian-bookworm | 23 of 23 | 0 of 1552 | 4 | 13692 | 6.4 s |
| lot-debian-forky | 24 of 24 | 0 of 1551 | 2 | 14258 | 14.1 s |
| lot-debian-trixie | 24 of 24 | 0 of 1557 | 3 | 14297 | 12.1 s |
| lot-devuan-daedalus | 21 of 24 | 1 of 1479 | 10 | 11487 | 13.9 s |
| lot-devuan-excalibur | 21 of 24 | 1 of 1492 | 10 | 11950 | 15.6 s |
| lot-fedora-43 | 24 of 24 | 0 of 1564 | 5 | 10061 | 9.9 s |
| lot-fedora-44 | 24 of 24 | 0 of 1564 | 5 | 10321 | 10.2 s |
| lot-fedora-45 | 24 of 24 | 0 of 1560 | 3 | 12540 | 11.9 s |
| lot-kali-current | 24 of 24 | 0 of 1542 | 2 | 11479 | 7.5 s |
| lot-openeuler-24.03 | 19 of 26 | 0 of 1575 | 14 | 22130 | 59.2 s |
| lot-openwrt-25.12 | 22 of 25 | 0 of 1602 | 33 | 1170 | 9.5 s |
| lot-openwrt-snapshot | 22 of 25 | 0 of 1826 | 33 | 944 | 19.5 s |
| lot-rockylinux-8 | 15 of 24 | 138 of 1572 | 2 | 17279 | 49.4 s |
| lot-rockylinux-9 | 23 of 23 | 0 of 1587 | 2 | 15121 | 10.1 s |
| lot-rockylinux-10 | 23 of 24 | 0 of 1588 | 2 | 14774 | 9.9 s |
| lot-ubuntu-jammy | 23 of 23 | 0 of 1580 | 4 | 18100 | 22.5 s |
| lot-ubuntu-noble | 23 of 23 | 0 of 1616 | 3 | 18601 | 24.4 s |
| lot-ubuntu-resolute | 24 of 24 | 0 of 1578 | 4 | 23883 | 27.2 s |
| lot-ubuntu-stonking | 24 of 24 | 0 of 1574 | 4 | 24120 | 29.7 s |

26 systems: 26 read, 9 with something missed, 0 not read or not there yet.
