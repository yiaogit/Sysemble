What was missed, by what it is:

- **fstab-points-at-this-disk**, on 1: openeuler
  - openeuler: 4 of 30 not noticed (not_examined): Nothing was found, but it was not examined: with 4 of 30 planted defects it gave no answer; the first one was by the kernel's line, as swap space: `UUID=5bfbad9f-6d6d-4242-8c8c-455841d00000`.
- **init-can-start**, on 1: openeuler
  - openeuler: 2 of 10 not noticed (missed): Nothing was found, but it did not notice 2 of 10 planted defects; the first one was a program the boot loader names and that is not there: `/pepper165`.
- **no-remote-shell-at-boot**, on 1: openeuler
  - openeuler: 2 of 66 not noticed (not_examined): Nothing was found, but it was not examined: with 2 of 66 planted defects it gave no answer; the first one was in a command that the kernel's line names: `/boot/grub2/grub.cfg: telnetd`. `/boot/efi/EFI/openEuler/grub.cfg` gives the kernel the initial memory disk `/initramfs-6.6.0-189.5.4.175.oe2403sp5.x86_64.img`: what is started in there before the first program was not looked at. `/boot/grub2/…
- **system-files-owned-by-root**, on 1: openeuler
  - openeuler: 1 of 116 not noticed (not_examined): Nothing was found, but it was not examined: with 1 of 116 planted defects it gave no answer; the first one was what root starts at boot, and is another account's, in a command that the kernel's line names: `/var/lib/sierra4999/nectar2518`. 2 defects cannot be where they were meant to be, and were not planted; the first one: a file of another account, `/boot/lotus6168` (nothing there can be give…

What was tried and has no answer, by what it says:

- accounts-as-declared, on 1: ipfire
  - ipfire: When the network changes, `/etc/rc.d/helper/azure-setup` runs `useradd ${user%%/*} -s /usr/bin/run-setup -g nobody -m`, but only where `! getent passwd "${user}" &>/dev/null` succeeds: which accounts there are then is not known here. When the network changes, `/etc/rc.d/helper/oci-setup` runs `useradd setup -s /usr/bin/run-setup -g nobody -m`, but only where `! getent passwd setup &>/dev/null` succeeds: then of `setup` this is so: The declaration does not name this account (number 1001).
- login-keys-as-declared, on 1: ipfire
  - ipfire: When the network changes, `/etc/rc.d/helper/azure-setup` runs `useradd ${user%%/*} -s /usr/bin/run-setup -g nobody -m`, but only where `! getent passwd "${user}" &>/dev/null` succeeds: which accounts there are then is not known here. No SSH server finds a key on this disk that lets anybody log in.
- login-keys-as-declared, on 1: yocto
  - yocto: `/etc/init.d/sshd` says `$SSHD_OPTS` to the SSH server, and nothing here says what stands for that. No SSH server finds a key on this disk that lets anybody log in.
- mounts-restricted, on 1: ipfire
  - ipfire: Not tried here, because not the fstab but something else says how it is mounted: dev-shm. `/var/ipfire/extrahd/bin/extrahd.pl` mounts something at a place that is only known once it runs.
- mounts-restricted, on 1: yocto
  - yocto: `/etc/init.d/psplash.sh` mounts something at `/mnt` only when the kernel is told a word for it, and what it is told is not known. And 1 more like this. The system mounts nothing of its own at `/boot`, `/home`, `/tmp`, `/var` or the other places of the table, by `/etc/fstab`, a unit or a command at boot.

| System | Rules that see, of those that apply | Planted defects missed | Findings | Files | Time |
| --- | --- | --- | --- | --- | --- |
| amazon | 29 of 29 | 0 of 1555 | 48 | 45263 | 39.5 s |
| ipfire | 26 of 29 | 0 of 1515 | 163 | 28589 | 114.6 s |
| photon | 29 of 29 | 0 of 1484 | 59 | 16640 | 20.9 s |
| dietpi | not read: the disk was not read: the reader machine was not done within 600 s and was stopped; the last it printed: sysemble-reader: gpt, 2 partitions; root: 2 (ext4); 152193 ms | | | | |
| kali | 29 of 29 | 0 of 1574 | 43 | 31434 | 88.1 s |
| gentoo | 29 of 29 | 0 of 1504 | 50 | 82903 | 34.9 s |
| yocto | 27 of 29 | 0 of 1435 | 59 | 7667 | 15.3 s |
| openeuler | 25 of 29 | 9 of 1523 | 54 | 33251 | 104.7 s |
| debian | not looked at yet | | | | |
| ubuntu | not looked at yet | | | | |
| fedora | not looked at yet | | | | |
| alpine | not looked at yet | | | | |
| openwrt | not looked at yet | | | | |
| rocky | not looked at yet | | | | |
| raspios | not looked at yet | | | | |
| flatcar | not looked at yet | | | | |
| devuan | not looked at yet | | | | |
| raspios-desktop | not looked at yet | | | | |

18 systems: 7 read, 1 with something missed, 11 not read or not there yet.
