# Sysemble VM guest files (v3 env mode + M0-1 slim base + 0.4.1 M1-3c egress/runner rules + 0.5.0 desktop)

These files are baked into the arm64 Debian trixie guest rootfs by
[`engine/vm/image/in-container-build.sh`](../image/in-container-build.sh). The
image serves two modes:

- **build mode** (`sysemble-vm run`, P1-e3a/P1-e5a): no SSH, no vsock, no guest
  network service. The macOS host interacts through virtiofs shares and files in
  the output directory, and the single-shot `job.sh` runs through the guest
  agent. This mode is unchanged in v3, by M0-1 and by 0.4.0.
- **env mode** (`sysemble env up`, P2-a1; 0.4.0 adds K6/K9): the host appends
  `sysemble.mode=env` to the kernel command line, shares the repo read-write at
  `/work` plus a control directory at `/run/sysemble`, and a one-shot bootstrap
  creates the `dev` user, installs the SSH key, grants passwordless sudo,
  starts `sshd` and writes `ready`. The host then SSHes directly over the VZ NAT
  network (`host 192.168.64.1` ↔ `guest 192.168.64.x`). There is no vsock and
  no persistent guest agent. In 0.4.0 the same bootstrap can also configure a
  **static address** from the control file `net` (M1 K6) and, when the kernel
  command line carries `sysemble.runner=1`, become a **closed runner**: no
  `/work` share and an nftables rule that drops outbound traffic outside the
  local subnet (M1 K9; tightened in M1-3c to host-only SSH/established replies).
  K5's `--no-repo` also skips `/work` (`sysemble.norepo=1`) but never adds the
  outbound rule. K14/K16's `sysemble.egress=off` limits outbound traffic to the
  host gateway and drops DNS to that host.

The guest is also a test workstation since 0.4.0: QEMU for x86_64 and aarch64,
both UEFI firmware sets, `qemu-img`/`qemu-nbd`, the filesystem/partition tools
and `nftables` are preinstalled (no GUI frontend for the emulator, no language
toolchain).

Since 0.5.0 (design 0024) the workspace can have a desktop. Four files here
make it:

| File | Installed as | What it does |
|---|---|---|
| `sysemble-desktop.service` | `/etc/systemd/system/sysemble-desktop.service`, enabled | Runs only with `sysemble.display=1` on the kernel command line, only in env mode, never in a runner; after and requiring the bootstrap. Loads the display and input modules itself, then starts the starter on the seventh virtual terminal. No `Conflicts=`: a boot without the token is untouched. |
| `sysemble-desktop` | `/usr/local/sbin/sysemble-desktop` | As root: reads the env user from `/run/sysemble/uid_gid`, makes its runtime directory, drops to it and runs `startx` with the session script; the X server has no network listener and never blanks. |
| `sysemble-desktop-session` | `/usr/local/bin/sysemble-desktop-session` | As the env user inside X: gives the panel its default configuration the first time, opens a terminal in `/work`, then `startxfce4`. |
| `Xwrapper.config` | `/etc/X11/Xwrapper.config` | Lets a service (not only a console login) start the X server. |

The helper adds the token for a workspace started with `--display` and gives
the machine the display, keyboard and pointing device; the size of the screen
is the helper's, nothing here fixes it.

The P1-e5a v2 image added two optional build-mode shares: `rosetta` (Rosetta for
Linux) and `sysemble-engine` (read-only engine archive). Those are build-mode
only; env mode has neither.

Contract: [`docs/plan/P1-e3-workplan.md`](../../../docs/plan/P1-e3-workplan.md)
sections 1, 2.2, and 2.4, [`docs/plan/P1-e5-workplan.md`](../../../docs/plan/P1-e5-workplan.md)
sections 2.1 and 2.4, and [`docs/plan/M0-contract.md`](../../../docs/plan/M0-contract.md)
C2-C4 (the M0-1 revision of the P2-a1 v3 env protocol; it supersedes the P2-a1
slice prompt where they differ).

## Install locations

| Source file | Guest path | Mode |
|---|---|---|
| `sysemble-vm-agent` | `/usr/local/sbin/sysemble-vm-agent` | 0755 |
| `sysemble-vm-agent.service` | `/etc/systemd/system/sysemble-vm-agent.service` | 0644 |
| `sysemble-bootstrap` | `/usr/local/sbin/sysemble-bootstrap` | 0755 |
| `sysemble-bootstrap.service` | `/etc/systemd/system/sysemble-bootstrap.service` | 0644 |
| `ssh-service-sysemble.conf` | `/etc/systemd/system/ssh.service.d/sysemble-env.conf` | 0644 |
| `sysemble-workdir.sh` | `/etc/profile.d/sysemble-workdir.sh` | 0644 |
| `virtiofs.conf` | `/etc/modules-load.d/virtiofs.conf` | 0644 |
| `20-wired.network` | `/etc/systemd/network/20-wired.network` | 0644 |

`engine-build.sh` is not installed into the disk: the host job runs it from
the read-only repository share (`/work/engine/vm/guest/engine-build.sh`), so
the guest always executes the version of the commit that is mounted.

The 0.4.0 static network file is **not** baked into the image:
`10-sysemble-static.network` is written into `/run/systemd/network/` by the
bootstrap on a boot whose control directory has a valid `net` file, and removed
again on a boot without it. Nothing static survives a reboot.

The image build also runs `systemctl --root` to enable
`sysemble-vm-agent.service`, `sysemble-bootstrap.service`,
`systemd-networkd.service`, `systemd-resolved.service`, and (for serial
debugging) `serial-getty@hvc0.service`. It does **not** enable
`ssh.service`/`ssh.socket`: `ssh.socket` is masked and the bootstrap starts
`ssh.service` itself only in env mode. `sysemble-vm-agent.service` carries
`ConditionKernelCommandLine=!sysemble.mode=env`; `sysemble-bootstrap.service`
carries `ConditionKernelCommandLine=sysemble.mode=env`.

## Mode selection (kernel command line)

`sysemble-vm run` boots with the frozen cmdline
`console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target`
(no token = build mode). `sysemble-vm serve` appends ` sysemble.mode=env`. The
two units are conditioned on that token, so exactly one of them runs.

The 0.4.0 runner token is independent: `sysemble-vm serve --mode runner` keeps
`sysemble.mode=env` and additionally appends ` sysemble.runner=1` (M1 K9). The
bootstrap reads `/proc/cmdline`, skips the repo share, and loads the outbound
nftables rule; the `sysemble-bootstrap.service` condition is still only
`sysemble.mode=env`, so the same one-shot unit serves both roles.

K5's `--no-repo` is a separate token: it appends ` sysemble.norepo=1`. Either
`sysemble.runner=1` or `sysemble.norepo=1` makes `/work` optional and avoids the
120 s mount retry; only `sysemble.runner=1` installs the runner nftables rule.
`sysemble.egress=off` is independent of `/work`: it installs the host-gateway
egress rule and can appear together with `sysemble.norepo=1`.

## File job protocol

```
macOS host                                    guest (systemd, root)
──────────                                    ─────────────────────
<out>/.sysemble-vm/          ──virtiofs──▶    /export/.sysemble-vm/
<out>/plan.json              ──virtiofs──▶    /export/plan.json
<repo>                       ──virtiofs──▶    /work (ro)
                                              agent: modprobe virtiofs
                                              agent: mount sysemble-repo -> /work (ro)
                                              agent: mount sysemble-out  -> /export (rw)
                                              agent: optional rosetta share -> /mnt/rosetta
                                                     + update-binfmts (POCF, warning on failure)
                                              agent: write ready (atomic rename)
<out>/.sysemble-vm/job.sh    ─────────────▶   agent: poll, then bash job.sh
                                              agent: job output -> log
                                              agent: exit code -> done (atomic rename)
<out>/.sysemble-vm/done      ◀─────────────   agent: sync, exit 0 (no poweroff)
host reads log + done, then stops the VM
```

Details that the host may rely on:

- `ready` is one line, `<UTC timestamp> ready` (ISO 8601, e.g.
  `2026-11-24T18:00:00Z ready`). It is written to a temporary file and renamed,
  so a partially written marker is never observable.
- `job.sh` is discovered by polling every second. The host must create it with
  a rename (`job.sh.tmp` → `job.sh`), as frozen in the workplan.
- The job runs as `bash /export/.sysemble-vm/job.sh` with stdout and stderr
  redirected to `/export/.sysemble-vm/log`; the guest build log is therefore
  the whole job output, uncompressed and unmodified.
- `done` contains one decimal exit status (0 on success) and is written through
  a temporary file + rename, then `sync`ed.
- The protocol is **single-shot**: the agent exits after one job. Each host run
  uses a freshly cloned disk image, so there is no second job.
- The agent never calls `poweroff`/`reboot`. The macOS host stops the VM after
  reading `done`; the host's own timeout is the only deadline (180 s for
  `ready`, 1800 s for the job by default).
- Every agent log line starts with `sysemble-vm-agent:`. Job output is not
  prefixed: it belongs to the builder/mmdebstrap.

## Env-mode bootstrap protocol (v3, `sysemble env up`)

The host writes two files into the control directory **before boot**, the guest
bootstrap writes markers back **once**, and then the host connects over SSH.
There is no job file, no long-lived guest process, and no vsock.

```
macOS host (sysemble-vm serve)                 guest (systemd, root, env mode)
──────────────────────────────                 ──────────────────────────────
<repo>                         ──virtiofs──▶   /work        (rw, tag sysemble-repo)
                                                (omitted in runner/no-repo mode)
<state>/control/               ──virtiofs──▶   /run/sysemble (rw, tag sysemble-control)
  uid_gid                      "501:20:dev"    sysemble-bootstrap.service:
  authorized_keys              one or more     1. mount /run/sysemble; mount /work
  net (optional, K6)           address=…            unless runner/no-repo (no 120 s wait)
                                  gateway=…      2. delete old markers
                                  dns=…          3. no net -> remove stale static config,
                                                     keep DHCP; valid net -> write
                                                     /run/systemd/network/10-sysemble-static.network,
                                                     reload networkd, wait for the address;
                                                     invalid net -> failed, stop
                                                4. validate uid_gid + authorized_keys
                                                5. create dev (uid 501, gid 20=group reuse),
                                                   home /home/dev, shell /bin/bash
                                                   install ~dev/.ssh/authorized_keys (0600)
                                                6. write /etc/sudoers.d/90-sysemble
                                                   ("<user> ALL=(ALL) NOPASSWD:ALL", 0440),
                                                   validated with visudo -cf
                                                7. write /etc/ssh/sshd_config.d/sysemble.conf
                                                   (no SetEnv; PerSourcePenalties no)
                                                8. ssh-keygen -A (image has no host keys)
                                                9. wait for the IPv4 (static one already
                                                   up) and write ip.txt (no /24)
                                               10. firewall before sshd:
                                                   runner -> /run/sysemble-runner.nft
                                                   (host:22 in, established
                                                   host replies out);
                                                   egress=off -> /run/sysemble-egress.nft
                                                   (host only, DNS dropped)
                                               11. sshd -t, then
                                                   systemctl --no-block start ssh.service
                                               12. wait for :22 LISTEN (max 30 s)
                                               13. write ready, exit (no sysemble process)
  host_ed25519.pub             ◀─────────────   guest SSH ed25519 host public key
  ip.txt                       ◀─────────────   guest IPv4 (no /24)
  bootstrap.log                ◀─────────────   "sysemble-bootstrap: …" progress log
  ready                        ◀─────────────   "<UTC ISO8601> ready"
  failed                       ◀─────────────   one-line reason (success path omits it)
host reads ready + ip.txt + host_ed25519.pub, then:
  ssh -i <key> -p 22 dev@<ip>
```

Details that the host may rely on:

- Every marker is written with a temporary file + rename, so a partial file is
  never observable. At startup the bootstrap deletes the stale `ready`,
  `failed`, `ip.txt` and `host_ed25519.pub` in the control directory (the host
  also deletes them; the two deletions are independent safety nets).
- `uid_gid` is one line, `<uid>:<gid>:<user>` (P2-a uses `501:20:dev`). uid and
  gid must be decimal and non-zero; user must match `^[a-z_][a-z0-9_-]{0,31}$`
  and must not be `root`. An existing gid (macOS gid 20 is Debian's `dialout`)
  is reused as the primary group without renaming it. A uid that is already
  used by a **different** user fails the bootstrap (no `useradd -o`). A second
  boot of the same clone whose user already has the requested uid/gid passes
  idempotently; the sudoers drop-in is rewritten identically (one line, 0440).
  If the user exists but its uid or gid differs from `uid_gid`, the `failed`
  line contains the exact sentence `delete this environment's cloned disk and
  run env up again` (contract C3.3).
- `authorized_keys` is installed to `/home/<user>/.ssh/authorized_keys` with
  mode 0600 (directory 0700), owned by `<uid>:<gid>`.
- The user gets **passwordless sudo**: the bootstrap writes
  `/etc/sudoers.d/90-sysemble` with `<user> ALL=(ALL) NOPASSWD:ALL`, mode 0440,
  after validating it with `visudo -cf`. A rejected drop-in fails the bootstrap
  (`failed`, no `ready`) and does not replace an already installed good one.
  This replaces the old "the user never gets sudo" rule (M0-1 C3.1).
- **Static address (M1 K6).** If the control directory contains a `net` file,
  its three lines must be exactly `address=<IPv4>/<prefix>`, `gateway=<IPv4>`
  and `dns=<IPv4>`, each exactly once. Missing/duplicate/unknown keys, blank
  lines, a missing prefix, a non-IPv4 value or an off-subnet gateway write
  `failed` (`invalid net file: …`) and never `ready`. On success the bootstrap
  writes `/run/systemd/network/10-sysemble-static.network` with `Address=`,
  `Gateway=`, `DNS=`, `DHCP=no`, `IPv6AcceptRA=no` and
  `LinkLocalAddressing=no`, reloads
  systemd-networkd, waits up to 30 s for the address on the wired interface and
  writes it to `ip.txt` without the prefix. `10-` sorts before the baked
  `20-wired.network`, and networkd applies the first matching file, so no DHCP
  or IPv6 RA request is made. When `net` is absent the bootstrap removes a
  stale `10-sysemble-static.network` (if one exists), reloads networkd and keeps
  the 0.3.0 DHCP path; the same clone can therefore alternate static/DHCP
  across boots.
- **Closed runner (M1 K9, tightened by M1-3c/K16).** When `/proc/cmdline`
  carries `sysemble.runner=1` the bootstrap skips the `sysemble-repo` mount
  entirely (no 120 s wait for a share started with `--no-repo`) and, after the
  IPv4 is known but **before** `sshd` starts, writes
  `/run/sysemble-runner.nft` and loads it:

  ```
  table inet sysemble_runner {
    chain input {
      type filter hook input priority filter; policy accept;
      iifname "lo" accept
      ip saddr <host-gateway> tcp dport 22 accept
      counter drop
    }
    chain output {
      type filter hook output priority filter; policy accept;
      oifname "lo" accept
      ip daddr <host-gateway> ct state established,related accept
      counter drop
    }
  }
  ```

  The host gateway comes from the static `net` file, else the IPv4 default
  route. The runner cannot initiate any connection (including host/DNS); only
  replies to host-initiated SSH are allowed outbound, and only host:22 is
  allowed inbound. Other VMs on the same bridge, IPv6 and DNS all hit `drop`.
  ARP is link-layer and still works. If the gateway is unknown, the same rules
  are loaded without the host address (loopback only), then `failed` is
  written and `ready` is not. `nft -c -f`/`nft -f` failure also fails the boot.
- **Egress off (M1 K14/K16).** `sysemble.egress=off` loads
  `/run/sysemble-egress.nft`:

  ```
  table inet sysemble_egress {
    chain output {
      type filter hook output priority filter; policy accept;
      oifname "lo" accept
      ip daddr <host-gateway> udp dport 53 drop
      ip daddr <host-gateway> tcp dport 53 drop
      ip daddr <host-gateway> accept
      counter drop
    }
  }
  ```

  Only the host gateway is reachable; DNS to the host is dropped; loopback and
  host-to-guest SSH are unaffected. It does not change `/work` and can be
  combined with `sysemble.norepo=1`. Without `sysemble.runner=1` or
  `sysemble.egress=off`, no nft rules are loaded.
- **Static address broadcast (K16).** After a valid static address appears,
  the bootstrap sends one gratuitous ARP with
  `arping -U -c 1 -I <iface> <address>` (`iputils-arping`). This is link-layer,
  so the nft rules cannot block it; a failure is logged and ignored.
- The image ships **no** `/etc/ssh/ssh_host_*` (otherwise every clone would
  share the same host key). The bootstrap runs `ssh-keygen -A` on first boot;
  the keys then live on the clone's disk and survive reboots of that clone.
- `sshd` is not started in build mode: `ssh.socket` is masked, `ssh.service` is
  not enabled, and `ssh.service` carries a `sysemble.mode=env` condition. In
  env mode the bootstrap validates the config with `sshd -t` and starts
  `ssh.service` with `systemctl --no-block` (no synchronous-start deadlock),
  then confirms `:22` is listening before writing `ready`. The generated
  `/etc/ssh/sshd_config.d/sysemble.conf` carries no `SetEnv CARGO_TARGET_DIR`
  item anymore (M0-1 C3.2), and sets `PerSourcePenalties no` (M0-1b). The env
  guest is only reachable from the host through the VZ NAT, so every connection
  comes from the same gateway address; OpenSSH 10's default per-source
  penalties would let ordinary runtime probing (unauthenticated connections)
  lock out the SSH commands that follow. The guest has no other clients, so the
  mechanism has no security value here.
- On any failure the bootstrap writes `failed` (one line) and exits non-zero;
  `ready` is never written. The host can fail immediately on `failed` instead
  of waiting for its timeout.
- After success the bootstrap exits; `pgrep -a sysemble` is empty in env mode
  (build mode still shows the one-shot agent only while a job runs).

## Login directory (M0-1 C4)

The image installs `/etc/profile.d/sysemble-workdir.sh` (mode 0644, sourced by
`/etc/profile` for login shells). It changes to `/work` **only** when the shell
is interactive and `/work` is a mount point; every other case is a no-op. The
observable behavior the host and tests rely on:

| Command | Output |
|---|---|
| `ssh … dev@<ip> pwd` | `/home/dev` |
| `ssh … dev@<ip> 'bash -lc pwd'` | `/home/dev` |
| `ssh … dev@<ip> 'bash -lic pwd'` | `/work` (when `/work` is a mount point) |
| interactive login (no command), then `pwd` | `/work` (when `/work` is a mount point) |

`/work` is always a virtiofs mount in env mode, so the last two rows are the
normal case there. The profile tests it with `mountpoint -q /work`, so a plain
directory named `/work` does not trigger the `cd`.

## Minimal build (`minimal-build.sh`)

Called by the host-written `job.sh`:

```
bash /work/engine/vm/guest/minimal-build.sh \
  --plan /export/plan.json --out /out --export /export
```

Stages:

1. `bash /work/builders/debian/build.sh --plan <plan> --out /out/dry --dry-run`
   — proves the frozen P0/P1 builder runs inside the guest against the read-only
   repository. A non-zero status aborts the job. `builder_dry_run=pass` is
   recorded on success.
2. `mmdebstrap --variant=minbase --include="<guest list>" trixie /out/rootfs`
   — native arm64 rootfs (no emulation).
3. `tar -C /out/rootfs -czf /export/rootfs.tar.gz .` plus
   `sha256sum` → `/export/rootfs.tar.gz.sha256` (relative name inside the file).
4. `/export/artifact-vm.json`:

```json
{
  "schema": 1,
  "name": "sysemble-vm-build",
  "arch": "arm64",
  "kernel_release": "6.12.x-arm64",
  "rootfs_files": 12345,
  "tar_path": "rootfs.tar.gz",
  "tar_size_bytes": 123456789,
  "tar_sha256": "…64 hex…",
  "mmdebstrap": "1.5.7",
  "builder_dry_run": "pass",
  "created": "2026-11-24T00:00:00Z",
  "plan": "/export/plan.json",
  "out": "/out"
}
```

`rootfs_files` is the number of entries in the exported tar (files, directories,
and symlinks). Success prints the final line `VM-BUILD: complete`; every failure
prints `VM-BUILD: failed: <reason>` and exits non-zero (2 for usage errors).

`--out` must be guest-local. It is rejected for `/work`, `/export`, and their
subtrees: both shares live on APFS, which is case-insensitive, and unpacking a
Debian rootfs there fails with ELOOP/EEXIST on paths that differ only by case
(`PAM.7.gz` vs `pam.7.gz`; see the P1-e2 evidence in
[`engine/runtime/container-entry.sh`](../../runtime/container-entry.sh)). Only
top-level artifacts are written to `/export`.

## Engine-in-VM (`engine-build.sh`, v2)

P1-e5a runs the amd64 engine image inside the arm64 guest through podman and
Rosetta:

```bash
bash /work/engine/vm/guest/engine-build.sh \
  --plan /export/plan.json --out /out --export /export \
  --engine-image /engine/engine-image.tar
```

The host helper shares the archive's directory read-only as virtiofs tag
`sysemble-engine` when it is started with `--engine-image`; `engine-build.sh`
mounts that tag at `/engine` as its first stage. The agent mounts `/mnt/rosetta`
and registers the interpreter when it is started with `--rosetta`. The engine
archive is deliberately not baked into disk.img.

Stages:

1. Assert `/mnt/rosetta`, `/mnt/rosetta/rosetta` and an enabled
   `/proc/sys/fs/binfmt_misc/rosetta` entry; fail early with the `--rosetta`
   hint otherwise.
2. `podman image exists sysemble-engine:0.1.0 || podman load -i <archive>`, then
   check that the loaded image is `amd64`.
3. `podman run --rm --name sysemble-engine-build --privileged --network host
   --platform linux/amd64 -v /work:/work:ro -v /export:/export
   sysemble-engine:0.1.0 bash /work/engine/runtime/container-entry.sh --plan
   <plan> --out <out> --export <export> --mode execute`.
4. Assert `artifact.json.arch == "x86_64"`, `disk.img`/`disk.qcow2` exist, and
   the guest-recomputed qcow2 sha256 matches artifact.json. Remove the
   container, kill the leftover `netavark` helper, print
   `VM-ENGINE-BUILD: complete`.

`--plan` and `--export` must be under `/export` (the only writable host share
the container mounts), and `--out` is container-local (`/out`) so it stays on
the case-sensitive filesystem.

## Guest package list

The E3a minimal guest list, frozen in `minimal-build.sh`:

```
systemd-sysv systemd udev kmod initramfs-tools linux-image-arm64 systemd-resolved
ca-certificates mmdebstrap debian-archive-keyring curl jq rsync procps iproute2
netbase util-linux bash coreutils tar gzip zstd e2fsprogs
```

The v2 image build adds `podman`, `binfmt-support` and `file` for the
engine-in-VM path. The v3 (P2-a1, slimmed by M0-1) image build additionally
installs `openssh-server`, `git` and `sudo`; the v3-preview toolchain packages
(`build-essential`, `rustc`, `cargo`) are gone, because the env-mode guest is an
SSH target and M0-1 C2 forbids a language toolchain in the base image (P2-d/
per-profile toolchains are a later task). `minimal-build.sh` keeps its smaller
rootfs list because the minimal arm64 path does not need a container runtime or
SSH.

The 0.4.0 (M1-3) image build adds the workstation/runner tools:

| Group | Packages | What they provide |
|---|---|---|
| emulators / firmware | `qemu-system-x86`, `qemu-system-arm`, `qemu-utils`, `ovmf`, `qemu-efi-aarch64` | `qemu-system-x86_64`, `qemu-system-aarch64`, `qemu-img`, `qemu-nbd`; x86_64 OVMF and aarch64 AAVMF code + variable stores. `seabios` comes in as a hard dependency of `qemu-system-x86`; no GUI frontend is installed (Recommends are off) |
| filesystems / partitions | `dosfstools`, `mtools`, `xfsprogs`, `btrfs-progs`, `squashfs-tools`, `erofs-utils`, `gdisk`, `parted`, `fdisk`, `kpartx` | `mkfs.vfat`, `mcopy`, `mkfs.xfs`, `mkfs.btrfs`, `unsquashfs`/`mksquashfs`, `mkfs.erofs`, `sgdisk`, `parted`, `fdisk`/`sfdisk`, `kpartx` |
| network | `nftables`, `iputils-ping`, `iputils-arping`, `socat` | `nft` (runner/egress rules), `ping`, `arping` (gratuitous ARP), `socat` |

The 0.4.1 image had 287 dpkg packages and a 12 GiB sparse disk whose allocated
size was 1,049,673,728 B (1001 MiB); the 0.5.0 numbers are in
`engine/vm/image/README.md`. `mmdebstrap` runs with
`Apt::Install-Recommends "false"`, so `qemu-system-gui`, SDL and the sPICE
modules do not leak in; X11 and GTK are in the image since 0.5.0, for the
workspace desktop only.
`python3-minimal` is **not** added by 0.4.0, but it is still present as a
transitive dependency of the pre-existing `mmdebstrap` (which build mode needs
for `minimal-build.sh`); 0.3.0 had exactly the same dependency, so removing it
would change build mode (M1-3 report notes this contract conflict).

Debian trixie merged the former `systemd-networkd` binary package into
`systemd`: `systemd-networkd.service` ships in `systemd`, so the list includes
`systemd` explicitly (it is also a dependency of `systemd-sysv`).

`jq` is what the frozen builder uses for JSON parsing in the guest (there is no
python3 in the guest package list); `mmdebstrap` + `debian-archive-keyring` are
what the guest itself uses to build the artifact rootfs.

## Limitations

- **QEMU is TCG-only.** Virtualization.framework does not expose KVM to the
  guest, so `qemu-system-x86_64`/`qemu-system-aarch64` emulate in software.
  They can boot foreign systems for tests, but not at native speed. There is no
  graphical frontend; use `-display none`/`-nographic` and serial output.
- **Runner network isolation is not yet exercised on a real VM.** The
  nftables rule and the `/work` skip are covered by the container smoke test,
  but the helper copy used for this slice still lacks `--mode runner`, so R6 is
  deferred to a later round (M1-3 report).
- **arm64 only.** These files target the Debian arm64 guest used by
  Virtualization.framework on Apple Silicon. The guest can *produce* x86_64
  artifacts through the amd64 engine image + Rosetta (engine-in-VM), but the
  guest itself cannot be anything but arm64.
- **No vsock, no guest agent RPC in either mode.** Build mode's only control
  channel is the four job files above; env mode's only control channel is the
  two host-written control files plus the five guest-written markers, after
  which the host talks plain SSH over the VZ NAT network. There is no
  `sysemble-agent` daemon and no vsock device in the VZ configuration.
- **Network is required** for both mmdebstrap stages. NAT + DHCP + resolved must
  work (see `20-wired.network`); a DNS failure fails the job, not the VM.
- **The serial console** shows agent and systemd boot lines
  (`console=hvc0`), and `serial-getty@hvc0.service` provides a getty for
  watching boot messages. The prototype has no root password (the root account
  is locked), so the getty is a diagnostic view, not a login path.
- **No cleanup between jobs.** The guest's `/out` is on the ephemeral VM disk;
  the host clones `disk.img` per run and discards it.
