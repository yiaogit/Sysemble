# Sysemble VM image (P1-e3a/P1-e5a v2, P2-a1 v3 env mode, M0-1 slim base)

Builds the frozen arm64 engine-VM image consumed by the macOS
Virtualization.framework helper (P1-e3b). Version `0.3.0` adds the **env mode**
used by `sysemble env up`: `openssh-server`, `git` and `sudo` are preinstalled
(no language toolchain — M0-1 C2), a one-shot `sysemble-bootstrap.service`
creates the `dev` user, grants passwordless sudo and starts `sshd` when the
kernel command line carries `sysemble.mode=env`, `/etc/profile.d/sysemble-workdir.sh`
puts interactive logins in `/work`, and the manifest gains a `dev` section with
`"sudo": true`. Build mode (`sysemble-vm run`, `sysemble-vm-agent.service`) is
unchanged, as is version `0.2.0`'s engine-in-VM path.

```
engine/vm/image/build/
  disk.img          raw ext4, 12 GiB sparse, label sysemble-engine, guest root
  vmlinuz           guest kernel (arm64 Image, Debian trixie linux-image-arm64)
  initrd.img        guest initramfs
  sysemble-vm.json  manifest (schema 1; v3 adds the dev/env section)
```

Contract: [`docs/plan/P1-e3-workplan.md`](../../../docs/plan/P1-e3-workplan.md)
sections 1, 2.1, and 4, [`docs/plan/P1-e5-workplan.md`](../../../docs/plan/P1-e5-workplan.md)
section 2.1 (v2), and [`docs/plan/P2-env-workplan.md`](../../../docs/plan/P2-env-workplan.md)
section 3.7 (v3 env mode, refined by the P2-a1 frozen cross-slice contract).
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
| `--ref <name>` | manifest label (default `sysemble-vm:0.3.0`); not a docker tag |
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
   `sudo` for the env-mode guest, and deliberately no compiler toolchain.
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
   checks: bootstrap enabled, no `ssh_host_*`, `/usr/sbin/sshd`, `git`, `sudo`
   and `visudo` present, `rustc`/`cargo`/`cc`/`gcc` absent, and
   `/etc/profile.d/sysemble-workdir.sh` present at 0644.
7. Writes `sysemble-vm.json` from the files themselves: kernel release and
   sha256, initrd sha256, disk sha256 + size, guest dpkg package count,
   `mmdebstrap` version, UTC timestamp, the v2 `guest.build_mode`/
   `guest.engine_build`/`engine.image`/`engine.archive` contract fields, and
   the v3 `dev` section (`modes`, `cmdline`, `bootstrap_unit`, virtiofs tags,
   `ssh`, `sudo: true`). There are no toolchain versions in the manifest
   anymore; the diskcheck is what proves the tools present/absent.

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
  "version": "0.3.0",
  "ref": "sysemble-vm:0.3.0",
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
    "sudo": true
  },
  "engine": {
    "image": "sysemble-engine:0.1.0",
    "archive": "engine-image.tar"
  },
  "packages": 223,
  "mmdebstrap": "1.5.7",
  "created": "2026-11-30T00:00:00Z"
}
```

`packages` is the guest's installed dpkg package count (not the build
environment's), and `disk.size_bytes` is the logical 12 GiB size; the allocated
(physical) size stays much smaller because the image is sparse. `dev` is the
host-readable capability marker: an image without `dev` cannot serve
`sysemble env up`, and `dev.sudo=true` advertises the passwordless-sudo policy
the bootstrap installs. `dev` carries no toolchain strings (M0-1 C2); the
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

## Image size (v2 → v3, measured)

| Version | Guest packages | disk.img allocated | Notes |
|---|---|---|---|
| 0.2.0 (v2) | 203 | 744,980,480 B (711 MiB) | podman + binfmt-support + file |
| 0.3.0 (v3, M0-1 slim) | 223 | 819,314,688 B (781 MiB) | + openssh-server, git, sudo; no compiler toolchain |

Measured on 2026-12-01 with the macOS Docker Desktop arm64 native build
(61 s total wall; 54 s inside the build container). The 12 GiB logical size is
unchanged. The v3-preview toolchain build weighed 1,517,223,936 B and 280
packages; removing `build-essential`, `rustc` and `cargo` and adding `sudo`
cuts the sparse allocation by 697,909,248 B (about −46%, 1.41 GiB → 781 MiB) and
the package count by 57. The exact numbers are recorded at the end of every
build (`VM-IMAGE: complete` summary and `manifest packages`).

## Tests

```sh
# static only: files, unit/network/modules contracts, script CLIs, the v3
# env-mode contract (bootstrap unit/script, sudoers, no CARGO_TARGET_DIR, no
# vsock, manifest dev section with sudo and no toolchain), the slim package
# list, C4 login profile, CI snippet
bash engine/vm/image/tests/image_test.sh

# artifacts: --verify, manifest v3 dev section (sudo=true, no toolchain),
# sha256 recomputation, ext4/arm64 magic, sparseness, guest files (debugfs, or
# a debugfs container, or the build log on hosts without either), git/sshd/
# sudo/visudo present, rustc/cargo/cc/gcc absent, the login profile at 0644,
# and no SSH host keys in the disk
bash engine/vm/image/tests/image_test.sh --docker

# env-mode bootstrap container smoke test: user/keys/sshd config/sudoers/
# ready, a second boot, an SSH login, the C4 login directory, and the failure
# paths (needs Docker + network)
bash engine/vm/image/tests/image_test.sh --smoke
# ...or run it directly
bash engine/vm/image/tests/bootstrap_smoke.sh
```

`--docker` is historical: it checks the built image directory and works for
both engines. Guest-install checks use local `debugfs` when it exists, otherwise
a throwaway `debian:trixie` container that installs `e2fsprogs` (Docker daemon
needed), otherwise the `diskcheck: OK` lines that `in-container-build.sh`
records with `debugfs` before writing the manifest. `--manifest-dir <dir>`
points the artifact checks somewhere else. `--smoke` is separate so `--docker`
keeps working on hosts where the image was built elsewhere (no Docker daemon
needed).

## arm64-only limitation

Virtualization.framework on Apple Silicon can only boot arm64 guests, so this
image is arm64-only: the build refuses a non-arm64 host, and the manifest hard
codes `"arch": "arm64"`. The guest can still *produce* x86_64 artifacts: with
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

- **`docker daemon is not reachable`** — start Docker Desktop; or on Linux arm64
  use `--engine native` with sudo.
- **`the VM image is arm64-only`** — the host reports an x86_64 machine; use an
  Apple Silicon Mac or an arm64 Linux runner.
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
produces and verifies the image bytes and the in-guest bootstrap script.
