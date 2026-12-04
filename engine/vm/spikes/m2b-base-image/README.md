# M2-B base-image checks

Run inside a fresh `sysemble-vm:0.4.1` workspace with a writable `/work`; do
not install anything in the workspace. The host entry is
`host/run.sh`; it starts a temporary testhost and workspace and then invokes
the guest scripts.

- `scripts/check-tools.sh`: versions, firmware files, package count, `command -v`
  for the driver programs.
- `scripts/png-screendump.sh`: downloads the tested cloud image, boots it
  headless with a display device, and asks QMP for two PNG screenshots; prints
  the PNG headers, dimensions and hashes.
- `scripts/config-disk-ssh.sh`: builds the `cidata` FAT disk with
  `/usr/sbin/mkfs.vfat` (not on `PATH`) and `mcopy`, boots a fresh overlay with
  it as a read-only second disk, waits for the serial login prompt, and uses
  `SSH_ASKPASS` to run `id -un` plus `scp` upload/download.
- `seed/user-data`, `seed/meta-data`: the test user and test password; the
  password is a test value that exists only in the temporary guest.

Example inside the workspace:

```sh
sh /work/scripts/check-tools.sh
sh /work/scripts/png-screendump.sh
sh /work/scripts/config-disk-ssh.sh
```
