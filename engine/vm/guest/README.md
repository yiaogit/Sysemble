# Sysemble VM guest files (P1-e3a/P1-e5a v2, P2-a1 v3 env mode, M0-1 slim base)

These files are baked into the arm64 Debian trixie guest rootfs by
[`engine/vm/image/in-container-build.sh`](../image/in-container-build.sh). The
image serves two modes:

- **build mode** (`sysemble-vm run`, P1-e3a/P1-e5a): no SSH, no vsock, no guest
  network service. The macOS host interacts through virtiofs shares and files in
  the output directory, and the single-shot `job.sh` runs through the guest
  agent. This mode is unchanged in v3 and by M0-1.
- **env mode** (`sysemble env up`, P2-a1): the host appends `sysemble.mode=env`
  to the kernel command line, shares the repo read-write at `/work` plus a
  control directory at `/run/sysemble`, and a one-shot bootstrap creates the
  `dev` user, installs the SSH key, grants passwordless sudo, starts `sshd` and
  writes `ready`. The host then SSHes directly over the VZ NAT network
  (`host 192.168.64.1` ↔ `guest 192.168.64.x`). There is no vsock and no
  persistent guest agent.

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
<state>/control/               ──virtiofs──▶   /run/sysemble (rw, tag sysemble-control)
  uid_gid                      "501:20:dev"    sysemble-bootstrap.service:
  authorized_keys              one or more     1. mount /run/sysemble, /work (retry 120 s)
                                                  also: delete old markers
                                               2. validate uid_gid + authorized_keys
                                               3. create dev (uid 501, gid 20=group reuse),
                                                  home /home/dev, shell /bin/bash
                                                  install ~dev/.ssh/authorized_keys (0600)
                                               4. write /etc/sudoers.d/90-sysemble
                                                  ("<user> ALL=(ALL) NOPASSWD:ALL", 0440),
                                                  validated with visudo -cf
                                               5. write /etc/ssh/sshd_config.d/sysemble.conf
                                                  (no SetEnv; PerSourcePenalties no)
                                               6. ssh-keygen -A (image has no host keys)
                                               7. wait for en* global IPv4 (max 60 s)
                                               8. sshd -t, then
                                                  systemctl --no-block start ssh.service
                                               9. wait for :22 LISTEN (max 30 s)
                                              10. write ready, exit (no sysemble process)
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
SSH. Debian trixie merged the former `systemd-networkd` binary package into
`systemd`: `systemd-networkd.service` ships in `systemd`, so the list includes
`systemd` explicitly (it is also a dependency of `systemd-sysv`).

`jq` is what the frozen builder uses for JSON parsing in the guest (there is no
python3 in the guest package list); `mmdebstrap` + `debian-archive-keyring` are
what the guest itself uses to build the artifact rootfs.

## Limitations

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
