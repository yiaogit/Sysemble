# Sysemble VM image (0.5.0: a desktop the workspace can start)

Builds the frozen arm64 engine-VM image consumed by the macOS
Virtualization.framework helper (P1-e3b). Version `0.3.0` added the **env mode**
used by `sysemble env up`: `openssh-server`, `git` and `sudo` are preinstalled
(no language toolchain — M0-1 C2), a one-shot `sysemble-bootstrap.service`
creates the `dev` user, grants passwordless sudo and starts `sshd` when the
kernel command line carries `sysemble.mode=env`, `/etc/profile.d/sysemble-workdir.sh`
puts interactive logins in `/work`, and the manifest gains a `dev` section with
`"sudo": true`.

Version `0.4.0` (M1-3) made the same guest a workstation and a closed test
runner. It adds QEMU for x86_64 and aarch64 (TCG, no GUI frontend), both UEFI
firmware sets, `qemu-img`/`qemu-nbd`, the filesystem/partition tools needed to
read foreign disk images, and `nftables`/`socat`/`iputils-ping`. The one-shot
bootstrap learns two contract features: a `net` control file with
`address=`/`gateway=`/`dns=` lines configures a **static address** through
systemd-networkd (K6), and a kernel command line carrying
`sysemble.runner=1` adds an **outbound nftables rule** that only allows the
local subnet and skips the optional `/work` share (K9). K5's `--no-repo`
appends `sysemble.norepo=1`; either token makes `/work` optional, but only the
runner token installs the outbound rule. The manifest grows a `tools` section
(QEMU versions + UEFI firmware paths) and `dev.runner` / `dev.net_static` /
`dev.norepo`. Version `0.4.1` (M1-3c/K16) adds the `sysemble.egress=off`
outbound policy (host gateway only, DNS to the host dropped), tightens the
runner to host:22 inbound plus established host replies outbound, broadcasts a
newly configured static address with a gratuitous ARP, and advertises
`dev.egress`/`dev.rules_version=2`. Version `0.5.0` (design 0024) adds the
workspace desktop: an X server with the kernel's own display driver and a
small XFCE (session, window manager, desktop, panel, terminal; no display
manager, Recommends off), started for the env user by
`sysemble-desktop.service` only when the kernel command line carries
`sysemble.display=1`, never in a runner. The manifest says `dev.display: true`.
Without the token nothing of it runs or loads: the unit is skipped, the
display and input modules are loaded by the unit itself and not from
`modules-load.d`, and the first virtual terminal keeps its login prompt (the
X server takes the seventh). Build mode (`sysemble-vm run`,
`sysemble-vm-agent.service`) is unchanged, as is version `0.2.0`'s
engine-in-VM path.

```
engine/vm/image/build/
  disk.img          raw ext4, 12 GiB sparse, label sysemble-engine, guest root
  vmlinuz           guest kernel (arm64 Image, Debian trixie linux-image-arm64;
                    on x86_64 Linux a bzImage from linux-image-amd64)
  initrd.img        guest initramfs
  sysemble-vm.json  manifest (schema 1; v3 dev/env + 0.4.0 tools/runner)
```

Contract: [`docs/plan/P1-e3-workplan.md`](../../../docs/plan/P1-e3-workplan.md)
sections 1, 2.1, and 4, [`docs/plan/P1-e5-workplan.md`](../../../docs/plan/P1-e5-workplan.md)
section 2.1 (v2), [`docs/plan/P2-env-workplan.md`](../../../docs/plan/P2-env-workplan.md)
section 3.7 (v3 env mode, refined by the P2-a1 frozen cross-slice contract),
[`docs/plan/M0-contract.md`](../../../docs/plan/M0-contract.md) C2–C4, and
[`docs/plan/M1-contract.md`](../../../docs/plan/M1-contract.md) K6/K9.
The guest files baked into the disk are in
[`engine/vm/guest/`](../guest/README.md).

## Build

macOS (Apple Silicon) via Docker Desktop, arm64 native — no emulation:

```sh
bash engine/vm/image/build-image.sh --out engine/vm/image/build
```

Linux arm64 (CI or a dev box):

```sh
# auto: docker when the daemon is usable, otherwise the native path with sudo
bash engine/vm/image/build-image.sh --out engine/vm/image/build

# explicit, native, passwordless sudo (GitHub ubuntu-24.04-arm)
sudo bash engine/vm/image/build-image.sh --engine native --out engine/vm/image/build

# explicit docker
bash engine/vm/image/build-image.sh --engine docker --out engine/vm/image/build
```

Options:

| Flag | Meaning |
|---|---|
| `--ref <name>` | manifest label (default `sysemble-vm:0.5.0`); not a docker tag |
| `--out <dir>` | output directory (default `engine/vm/image/build`) |
| `--engine auto\|docker\|native` | `auto` = macOS → docker; Linux arm64 → docker if the daemon answers, else native |
| `--no-cache` | docker: `--pull=always` for the base image; native: ignored |
| `--verify <dir>` | re-check an existing manifest and its files (no build) |
| `-h, --help` | usage |

The build streams everything to `<out>/build-image.log` and verifies the
manifest on the host with `python3` when it finishes. `--verify` can be run on
any host with `python3` (amd64 included): it does not need Docker.

The native path installs mmdebstrap, e2fsprogs, systemd and python3 with
`apt-get` as root, so use it on an ephemeral CI runner or a disposable arm64
host (the docker path only touches the build container).

```sh
bash engine/vm/image/build-image.sh --verify engine/vm/image/build
```

## What the build does

1. Runs `in-container-build.sh` as root in Linux arm64, either inside
   `debian:trixie` (`docker run --rm --privileged --platform linux/arm64 -v
   <repo>:/src:ro -v <out>:/out`) or directly on an arm64 host.
2. Installs `mmdebstrap`, `debian-archive-keyring`, `e2fsprogs`, `systemd`
   (only for `systemctl --root`), `python3` and `file` in the build
   environment.
3. `mmdebstrap --variant=minbase --include=<guest list> trixie <rootfs>` —
   arm64 native, no qemu, no Rosetta. The v2 list adds `podman`,
   `binfmt-support` and `file`; the v3 list adds `openssh-server`, `git` and
   `sudo` for the env-mode guest, and deliberately no compiler toolchain. The
   0.4.0 list adds `qemu-system-x86`, `qemu-system-arm`, `qemu-utils`, `ovmf`,
   `qemu-efi-aarch64`, `dosfstools`, `mtools`, `xfsprogs`, `btrfs-progs`,
   `squashfs-tools`, `erofs-utils`, `gdisk`, `parted`, `fdisk`, `kpartx`,
   `nftables`, `iputils-ping`, `iputils-arping` (92 KiB installed; used for
   the static-address gratuitous ARP) and `socat`. `seabios` arrives as a hard
   dependency of `qemu-system-x86`; it is not listed separately. mmdebstrap is
   pinned to `Recommends=false` (`Apt::Install-Recommends "false"`), so no
   `qemu-system-gui`, X11/GTK/SDL or OpenGL/sPICE module is dragged in.
4. Installs the guest agent, its unit, `modules-load.d/virtiofs.conf` and
   `20-wired.network`, enables the units offline, points `/etc/resolv.conf` at
   the systemd-resolved stub (with a `1.1.1.1` fallback), sets the hostname and
   a machine-id. At boot the agent optionally mounts the `rosetta` virtiofs
   share and registers the x86-64 interpreter with `update-binfmts`; a missing
   share only logs a warning and never blocks `ready`.
5. Installs the v3 env-mode files: `/usr/local/sbin/sysemble-bootstrap`, the
   `sysemble-bootstrap.service` oneshot unit, the
   `ssh.service.d/sysemble-env.conf` condition, and
   `/etc/profile.d/sysemble-workdir.sh` (0644, C4). It enables the bootstrap,
   masks `ssh.socket`, does not enable `ssh.service` (the bootstrap starts it
   in env mode only), and deletes any `/etc/ssh/ssh_host_*` the package
   postinst generated (every clone must generate its own host keys).
6. Creates the 12 GiB sparse ext4 image with
   `mke2fs -t ext4 -F -L sysemble-engine -d <rootfs> disk.img`, copies the
   newest `/boot/vmlinuz-*` / `initrd.img-*`, and reads the finished disk back
   with `debugfs` (the `diskcheck: OK` lines in the log), including the v3/M0-1
   checks (bootstrap enabled, no `ssh_host_*`, `/usr/sbin/sshd`, `git`, `sudo`
   and `visudo` present, `rustc`/`cargo`/`cc`/`gcc` absent,
   `/etc/profile.d/sysemble-workdir.sh` at 0644) and the 0.4.0 checks:
   `qemu-system-x86_64`, `qemu-system-aarch64`, `qemu-img`, `qemu-nbd`,
   `mkfs.vfat`, `mkfs.xfs`, `mkfs.btrfs`, `mkfs.erofs`, `unsquashfs`,
   `sgdisk`, `parted`, `fdisk`, `kpartx`, `nft`, `socat`, `mcopy` and `ping`
   present; the four UEFI firmware files present; and no
   `qemu-system-gui`/X11/GTK/SDL package in the guest dpkg database.
7. Writes `sysemble-vm.json` from the files themselves: kernel release and
   sha256, initrd sha256, disk sha256 + size, guest dpkg package count,
   `mmdebstrap` version, UTC timestamp, the v2 `guest.build_mode`/
   `guest.engine_build`/`engine.image`/`engine.archive` contract fields, the
   v3 `dev` section (`modes`, `cmdline`, `bootstrap_unit`, virtiofs tags,
   `ssh`, `sudo: true`, plus 0.4.0 `runner: true`, `net_static: true` and
   `norepo: true`, plus 0.4.1 `egress: true` and `rules_version: 2`, plus
   0.5.0 `display: true`), and
   the 0.4.0 `tools` section: `qemu-system-x86_64`, `qemu-system-aarch64` and
   `qemu-img` versions read from the rootfs, and the four firmware paths
   (`tools.firmware.x86_64.{code,vars}`,
   `tools.firmware.aarch64.{code,vars}`). There are no toolchain versions in
   the manifest; the diskcheck is what proves the tools present/absent.

### Why the rootfs is not built under `--out`

On Docker Desktop for Mac the `--out` bind mount is APFS, which is
case-insensitive by default. Debian packages contain paths that differ only by
case (`PAM.7.gz` vs `pam.7.gz`); a symlink whose target collapses onto its own
name fails with ELOOP/EEXIST. P1-e2 hit exactly this when the builder wrote a
rootfs straight into a bind-mounted host directory
([`engine/runtime/container-entry.sh`](../../runtime/container-entry.sh)). The
rootfs therefore stays at `/build/rootfs` (container/host-local,
case-sensitive) and only `disk.img`, `vmlinuz`, `initrd.img` and the manifest
cross the bind mount. `mke2fs -d` copies the tree into the ext4 image, and the
image itself stays sparse (the plan's `du` < logical-size check).

## Manifest

```json
{
  "schema": 1,
  "name": "sysemble-vm",
  "version": "0.5.0",
  "ref": "sysemble-vm:0.5.0",
  "arch": "arm64",
  "kernel": {"path": "vmlinuz", "release": "6.12.x-arm64", "sha256": "..."},
  "initrd": {"path": "initrd.img", "sha256": "..."},
  "disk": {"path": "disk.img", "sha256": "...", "size_bytes": 12884901888},
  "guest": {
    "agent_unit": "sysemble-vm-agent.service",
    "minimal_build": "engine/vm/guest/minimal-build.sh",
    "engine_build": "engine/vm/guest/engine-build.sh",
    "build_mode": "engine-in-vm"
  },
  "dev": {
    "modes": ["env"],
    "cmdline": "sysemble.mode=env",
    "bootstrap_unit": "sysemble-bootstrap.service",
    "repo_tag": "sysemble-repo",
    "control_tag": "sysemble-control",
    "ssh": {"port": 22, "user": "dev"},
    "sudo": true,
    "runner": true,
    "net_static": true,
    "norepo": true,
    "egress": true,
    "rules_version": 2,
    "display": true
  },
  "tools": {
    "qemu-system-x86_64": "10.0.13",
    "qemu-system-aarch64": "10.0.13",
    "qemu-img": "10.0.13",
    "firmware": {
      "x86_64": {
        "code": "/usr/share/OVMF/OVMF_CODE_4M.fd",
        "vars": "/usr/share/OVMF/OVMF_VARS_4M.fd"
      },
      "aarch64": {
        "code": "/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd",
        "vars": "/usr/share/AAVMF/AAVMF_VARS.fd"
      }
    }
  },
  "engine": {
    "image": "sysemble-engine:0.1.0",
    "archive": "engine-image.tar"
  },
  "packages": 287,
  "mmdebstrap": "1.5.7",
  "created": "2026-12-01T00:00:00Z"
}
```

`packages` is the guest's installed dpkg package count (not the build
environment's), and `disk.size_bytes` is the logical 12 GiB size; the allocated
(physical) size stays much smaller because the image is sparse. `dev` is the
host-readable capability marker: an image without `dev` cannot serve
`sysemble env up`; `dev.sudo=true` advertises the passwordless-sudo policy the
bootstrap installs; `dev.runner=true` means the bootstrap understands
`sysemble.runner=1` and the closed-runner nftables rule; `dev.net_static=true`
means it understands the `net` control file; `dev.norepo=true` means it
understands K5's `sysemble.norepo=1` and skips `/work` without installing a
rule; `dev.egress=true` means it understands `sysemble.egress=off`, and
`dev.rules_version=2` is the K16 firewall rule generation. `dev` carries no toolchain
strings (M0-1 C2). `tools` is the 0.4.0 capability marker for the guest's
virtualization tools: the three binaries' versions plus the absolute guest
paths of the x86_64 and aarch64 UEFI code and variable-store files. The
diskcheck plus the artifact tests prove what the disk actually contains.

## Env mode (v3, `sysemble env up`)

The host appends ` sysemble.mode=env` to the frozen kernel command line
(`console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target`)
and shares two virtiofs directories read-write:

| Tag | Guest mount | Host path |
|---|---|---|
| `sysemble-repo` | `/work` | the repository |
| `sysemble-control` | `/run/sysemble` | the env state control dir |

`sysemble-bootstrap.service` (`Type=oneshot`, `RemainAfterExit=yes`,
`ConditionKernelCommandLine=sysemble.mode=env`) runs once: it mounts both
shares with retry, creates the numeric `dev` user, installs
`authorized_keys`, writes `/etc/sudoers.d/90-sysemble`
(`<user> ALL=(ALL) NOPASSWD:ALL`, 0440, validated with `visudo -cf`), writes
`/etc/ssh/sshd_config.d/sysemble.conf` (no `SetEnv CARGO_TARGET_DIR`,
`PerSourcePenalties no` so unauthenticated runtime probes cannot trip the
per-source penalty on the single host-gateway source address), generates the
SSH host keys (`ssh-keygen -A`), writes `host_ed25519.pub` and
`ip.txt`, runs `sshd -t`, starts `ssh.service` with `systemctl --no-block`,
waits for port 22, and writes `ready`. On failure it writes `failed` and exits
non-zero. Nothing sysemble-related stays running: the host talks to the guest
with plain SSH (`dev@<guest-ip>:22`) over the VZ NAT network. No vsock is
configured.

`/etc/profile.d/sysemble-workdir.sh` (0644, sourced by `/etc/profile`) changes
interactive login shells into `/work` when `/work` is a mount point (C4):

| Command | Output |
|---|---|
| `ssh … dev@<ip> pwd` | `/home/dev` |
| `ssh … dev@<ip> 'bash -lc pwd'` | `/home/dev` |
| `ssh … dev@<ip> 'bash -lic pwd'` | `/work` |
| interactive login (no command), then `pwd` | `/work` |

The agent (`sysemble-vm-agent.service`) carries
`ConditionKernelCommandLine=!sysemble.mode=env`, so build mode keeps exactly
its v2 behavior and env mode never runs the job protocol.

`ssh.socket` is masked and `ssh.service` is not enabled: sshd starts only in
env mode, and only after the bootstrap has written the config and host keys.
The image ships no `/etc/ssh/ssh_host_*`; each clone generates its own keys on
first boot and keeps them across reboots.

## Static address (M1 K6)

The host may write a `net` file into the control directory before boot:

```
address=192.168.64.200/24
gateway=192.168.64.1
dns=192.168.64.1
```

Exactly these three keys are accepted, each exactly once. The bootstrap
validates them strictly: the address must be `IPv4/prefix` (prefix 0–32), the
gateway and DNS must be IPv4, and the gateway must be in the address's subnet.
Missing, duplicate or unknown keys, blank lines, a missing prefix, a non-IPv4
value or an off-subnet gateway write `failed` (one line, prefixed with
`invalid net file:`) and never write `ready`.

When `net` is valid the bootstrap writes
`/run/systemd/network/10-sysemble-static.network` (volatile, so it can never
survive a reboot by accident):

```ini
[Match]
Name=enp0s1

[Network]
Address=192.168.64.200/24
Gateway=192.168.64.1
DNS=192.168.64.1
DHCP=no
IPv6AcceptRA=no
LinkLocalAddressing=no
```

`10-` sorts before the image's `20-wired.network`, and systemd-networkd applies
the first matching file, so no DHCP or IPv6 RA request is made. The bootstrap
reloads networkd, waits up to 30 s for the address to appear on the interface,
and writes it to `ip.txt` without the prefix length. It then sends one
gratuitous ARP (`arping -U -c 1 -I <iface> <address>`) so the host and bridge
neighbours update their cache immediately (K16). Broadcast failure is only a
warning in `bootstrap.log`; it never fails the boot. The rest of the env-mode
protocol (user, keys, sshd, `ready`) is unchanged.

Without `net` the bootstrap removes a stale
`10-sysemble-static.network` (if the same boot/test kept one), reloads networkd,
and keeps the 0.3.0 DHCP path. A clone can therefore boot with `net`, then
without it, then with it again, and each boot does the right thing.

## Closed runner mode (M1 K9, tightened by M1-3c/K16)

The helper appends `sysemble.runner=1` to the env-mode kernel command line for
a runner. The one-shot bootstrap then:

- does **not** mount the `sysemble-repo` share (a runner is started with
  `--no-repo`; a missing share never costs the 120 s mount retry);
- resolves the host gateway (static `net` gateway, else the IPv4 default
  route) and, **before** `sshd` starts, writes `/run/sysemble-runner.nft` and
  loads it:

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

The runner cannot initiate any connection (including to the host or DNS);
only replies belonging to host-initiated SSH are allowed outbound, and only
host:22 is allowed inbound. All other IPv4 and all IPv6 traffic hits a final
`drop`, so another VM on the same bridge is unreachable in both directions.
ARP is link-layer and is not filtered, so neighbour resolution still works.
If the host gateway cannot be determined, the bootstrap writes the same rules
without the host address (loopback only), loads them, writes `failed`, and
never writes `ready`. If `nft -c -f`/`nft -f` fails, the bootstrap also fails
instead of coming up unprotected.

## Egress off (M1 K14/K16)

`sysemble-vm serve --egress off` (helper) appends `sysemble.egress=off` to the
env-mode kernel command line. The bootstrap resolves the host gateway the same
way and loads `/run/sysemble-egress.nft` before `sshd` starts:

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

Outbound traffic is limited to the host gateway; DNS to that host (UDP and
TCP 53) is dropped, so name resolution fails; loopback is unaffected; host to
guest SSH still works. The token can coexist with `sysemble.norepo=1` (it does
not affect `/work`). Without either token no nft rules are loaded at all.

Runner mode is advertised as `dev.runner: true`; static addressing as
`dev.net_static: true`; `dev.egress: true` and `dev.rules_version: 2` advertise
the M1-3c firewall support. The real-VM isolation checks (runner, egress=off,
two guests on one bridge, IPv6) are part of the M1-3c report.

## No-repo (M1 K5)

`sysemble-vm serve --no-repo` appends `sysemble.norepo=1` to the env-mode
kernel command line (the runner token is independent and may also be present).
The bootstrap skips the `sysemble-repo` mount entirely, so a user who chooses
not to share a repository does not pay the 120 s mount retry. `sysemble.norepo`
does **not** add the K9 outbound rule and does not touch nftables; the guest
otherwise runs the normal env-mode protocol. `/work` stays a plain directory,
so `/etc/profile.d/sysemble-workdir.sh` does not `cd` (it already only changes
directory when `/work` is a mount point). The capability is advertised as
`dev.norepo: true`.

## Image size (v2 → v4, measured)

| Version | Guest packages | disk.img allocated | Notes |
|---|---|---|---|
| 0.2.0 (v2) | 203 | 744,980,480 B (711 MiB) | podman + binfmt-support + file |
| 0.3.0 (v3, M0-1 slim) | 223 | 819,314,688 B (781 MiB) | + openssh-server, git, sudo; no compiler toolchain |
| 0.4.0 (M1-3 tools) | 286 | 1,049,591,808 B (1001 MiB) | + QEMU x86_64/aarch64, both UEFI firmware sets, qemu-utils, filesystem/partition tools, nftables, socat; no GUI frontend |
| 0.4.1 (M1-3c rules) | 287 | 1,049,673,728 B (1001 MiB) | + `iputils-arping` (92 KiB) for the gratuitous ARP; egress/runner rules and the static broadcast |
| 0.5.0 (design 0024 desktop) | 464 | 1,469,366,272 B (1401 MiB) | + X server, input driver, a small XFCE and a terminal; started only with `sysemble.display=1` |

Measured on 2026-12-01 with the macOS Docker Desktop arm64 native build. 0.4.0
builds took 68–89 s total wall (62–82 s inside the build container); the final
M1-3c build took 341 s (326 s inside) because the package mirror was slow. The
12 GiB logical size is unchanged.
The 0.4.0 delta is mostly `qemu-efi-aarch64` (about 387 MiB installed, it
ships the AAVMF/variable-store images), `qemu-system-arm` (~63 MiB),
`qemu-system-x86` (~55 MiB), `qemu-system-data` (~18 MiB) and `ovmf` (~16 MiB).
The v3-preview toolchain build weighed 1,517,223,936 B and 280 packages;
removing `build-essential`, `rustc` and `cargo` and adding `sudo` cut the sparse
allocation by 697,909,248 B (about −46%, 1.41 GiB → 781 MiB) and the package
count by 57. The exact numbers are recorded at the end of every build
(`VM-IMAGE: complete` summary and `manifest packages`).

The ten largest packages that QEMU adds (guest `Installed-Size`, 0.3.0 → 0.4.0
diff intersected with the QEMU dependency closure):

| Package | Installed-Size |
|---|---|
| qemu-efi-aarch64 | 396,344 KiB |
| qemu-system-arm | 64,761 KiB |
| qemu-system-x86 | 56,117 KiB |
| qemu-system-data | 18,494 KiB |
| ovmf | 16,443 KiB |
| qemu-utils | 13,080 KiB |
| libcapstone5 | 9,188 KiB |
| libnss3 | 4,587 KiB |
| qemu-system-common | 3,668 KiB |
| ipxe-qemu | 2,942 KiB |

## Tests

```sh
# static only: files, unit/network/modules contracts, script CLIs, the v3
# env-mode contract (bootstrap unit/script, sudoers, no CARGO_TARGET_DIR, no
# vsock, manifest dev section with sudo and no toolchain), the 0.4.0 K6/K9
# contract (net validation, static .network, runner nft rule, /work skip),
# the slim package list, C4 login profile, CI snippet
bash engine/vm/image/tests/image_test.sh

# artifacts: --verify, manifest v3 dev section (sudo=true, no toolchain) plus
# 0.4.0 dev.runner/dev.net_static and tools, sha256 recomputation, ext4/arm64
# magic, sparseness, guest files (debugfs, or a debugfs container, or the build
# log on hosts without either), git/sshd/sudo/visudo present,
# rustc/cargo/cc/gcc absent, the QEMU/firmware/tool binaries present, no
# GUI/X11/GTK/SDL packages, the login profile at 0644, and no SSH host keys
bash engine/vm/image/tests/image_test.sh --docker --manifest-dir /tmp/sysemble-m1-image

# env-mode bootstrap container smoke test: user/keys/sshd config/sudoers/
# ready, a second boot, an SSH login, the C4 login directory, the failure
# paths, static net (valid + every invalid shape + stale-config cleanup) and
# runner mode (nft -c -f, loaded drop rule, no-repo boot), K5 norepo
# (`sysemble.norepo=1` only: skip /work, no nft rule) (needs Docker + network)
bash engine/vm/image/tests/image_test.sh --smoke
# ...or run it directly
bash engine/vm/image/tests/bootstrap_smoke.sh
```

Final M1-3c run on the build in `/tmp/sysemble-m1-image-2`: `image_test.sh`
427 static checks, the full `--docker --smoke --manifest-dir` run 551 checks
(0 failed), the nested smoke 208 assertions (0 failed), `--verify` OK. The
real-VM checks (runner, egress=off, broadcast, two guest isolation, IPv6, R1/R2
and norepo regression) are in the M1-3c report.

`--docker` is historical: it checks the built image directory and works for
both engines. Guest-install checks use local `debugfs` when it exists, otherwise
a throwaway `debian:trixie` container that installs `e2fsprogs` (Docker daemon
needed), otherwise the `diskcheck: OK` lines that `in-container-build.sh`
records with `debugfs` before writing the manifest. `--manifest-dir <dir>`
points the artifact checks somewhere else. `--smoke` is separate so `--docker`
keeps working on hosts where the image was built elsewhere (no Docker daemon
needed).

## The image has the host's architecture

Virtualization.framework on Apple Silicon can only boot arm64 guests, so on
macOS the image is arm64-only: the build refuses any other Mac, and `--verify`
there refuses an image whose manifest does not say `"arch": "arm64"`.

On an x86_64 Linux machine the same command builds an amd64 image, natively,
with the same package list apart from the kernel, and the manifest says
`"arch": "amd64"`. It is for the Linux host that is being developed
([design 0037](../../../docs/design/0037-linux-host.md)); nothing in the runtime
uses it yet. Podman without root is enough when its `docker` command
(podman-docker) is installed. `tools/build-guest.sh --arch x86_64` builds the
matching guest tool.

The arm64 guest can still *produce* x86_64 artifacts: with
`--rosetta` (and the v2+ image) the amd64 engine image runs under Rosetta and
`artifact.json` records `"arch": "x86_64"`. It cannot boot a foreign-arch
guest, and this heredoc does not build the x86_64 ISO/GPT pipeline on the host;
that stays with the container backend (P1-e2). The E3a guest build in
`engine/vm/guest/minimal-build.sh` still produces an arm64 rootfs.

## CI

[`ci-snippet.yml`](ci-snippet.yml) adds a `vm-image` job on
`ubuntu-24.04-arm` (45 min): build, `image_test.sh --docker --smoke`, then
upload the manifest, kernel, initrd and logs. The 12 GiB disk is **not**
uploaded. `ubuntu-24.04-arm` is a native arm64 Linux runner; GitHub's macOS
runners are Virtualization.framework guests themselves, so they cannot start a
nested VM — the real boot/protocol checks (V4-V7) run on Apple Silicon only.
CI cannot run the real `sysemble env up` either; it proves the image contents,
the manifest and the bootstrap script (container smoke), not the VZ boot.

The build is intentionally not bit-for-bit reproducible: `debian:trixie` is a
moving tag (override with `SYSEMBLE_VM_BUILD_IMAGE`), mmdebstrap pulls the
current trixie packages and `created` is the build time. Pin the image and
`SOURCE_DATE_EPOCH` if a byte-stable artifact is ever needed.

## Troubleshooting

- **`docker daemon is not reachable`** — start Docker Desktop; or on Linux
  use `--engine native` with sudo.
- **`the VM image is arm64-only on Darwin`** — the Mac reports an x86_64
  machine; use an Apple Silicon Mac, or build on Linux.
- **`diskcheck failed`** — the ext4 image does not contain the guest files; read
  the preceding `systemctl --root`/`install` output in `build-image.log`.
- **`no /boot/vmlinuz-*`** — `linux-image-arm64` did not finish installing;
  check network/mirror access and the mmdebstrap log.
- **`no initramfs found`** — the kernel postinst could not run
  `update-initramfs`; the build retries it with `chroot ... update-initramfs`.
- **`diskcheck failed: /etc/ssh contains ssh_host_*`** — the host-key deletion
  in `configure_guest` did not run; check the install output.
- **`diskcheck failed: /usr/bin/rustc must not be ...`** — a toolchain package
  came back through the include list or a dependency; remove it from
  `GUEST_INCLUDE` (M0-1 C2 has no compiler in the base image).
- **`visudo -cf ... failed` in the bootstrap log** — the generated
  `/etc/sudoers.d/90-sysemble` did not parse; the bootstrap writes `failed` and
  leaves any previously installed drop-in untouched.
- **`bootstrap_smoke.sh: docker daemon is not reachable`** — start Docker
  Desktop; the smoke test uses `--platform linux/arm64`.
- **Stale output** — `--out` is rewritten per build; delete it for a clean run.
  `--no-cache` only refreshes the docker base image.

## Out of scope

No VM boot, no serial log, no virtiofs protocol, no SSH client here — those
are the helper (`engine/vm/macos`) and `crates/sysemble-env`. This slice only
produces and verifies the image bytes and the in-guest bootstrap script. The
0.4.0 real-VM QEMU/UEFI/nbd checks (R4/R5) were run from a booted image; the
closed-runner network check (R6) is deferred because the helper copy used for
this slice does not expose `--mode runner`.
