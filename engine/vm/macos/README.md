# Sysemble macOS VM helper (P1-e3b, P2-a2, M1-K5)

`sysemble-vm` is the macOS side of the P1-e3 prototype: a single,
dependency-free SwiftPM executable that boots the E3a Linux image with
**Virtualization.framework**, exposes the repository and the output directory
over virtiofs, and speaks the file-based job protocol frozen in
[`docs/plan/P1-e3-workplan.md`](../../../docs/plan/P1-e3-workplan.md) sections
2.2 and 2.3.

`recognize` reads text off a PNG without starting a VM. `run` is one-shot: it
boots, runs a job, and exits with the guest's exit code. `serve` (P2-a2, M1-K5) is the long-running env runtime: it boots the v3 dev
image, shares the repository read-write and a control directory read-write, and
stays in the foreground until it is asked to stop. It also speaks the M1-K5
stdin control channel (`pause`, `resume`, `stop`, `status`), bounds teardown
with `--shutdown-timeout`, can attach extra disks, and can start in runner mode.
Neither mode is a daemon, an SSH server, or a desktop integration; the helper
never speaks SSH itself. The Tauri shell and distribution signing are P1-e4
work.

## Requirements

- macOS 13 or newer, Apple Silicon (`arm64`). The E3a guest image is arm64-only;
  Virtualization.framework cannot run an arm64 guest on an Intel Mac.
- Xcode Command Line Tools with Swift 5.9+ and `codesign`
  (tested with Swift 6.4 on macOS 26.6.2).
- The runtime `com.apple.security.virtualization` entitlement. `build.sh`
  ad-hoc signs the binary with it; an unsigned process fails `validate()` with
  an entitlement error.
- For `run` only: an E3a image (`engine/vm/image/build/`), an E3a guest script
  (`engine/vm/guest/minimal-build.sh`), and a `plan.json`.

The deployment target is `.macOS(.v13)`. The Linux-VM APIs used here are
available by macOS 12, but `probe` consults `VZVirtualMachine.isSupported`
only inside `#available(macOS 14, *)`; on macOS 13 `probe --json` reports
`"supported": "unknown"` and explains why. `run` does not depend on that query:
it lets `VZVirtualMachineConfiguration.validate()` decide.

## Build and sign

```bash
bash engine/vm/macos/build.sh          # release
bash engine/vm/macos/build.sh --debug  # debug configuration
```

The script:

1. runs `swift build -c release` (or `debug`) for this package;
2. `codesign --force --sign - --entitlements sysemble-vm.entitlements` on the
   product, i.e. an **ad-hoc** signature carrying
   `com.apple.security.virtualization`;
3. verifies the signature with `codesign --verify`, checks that
   `codesign -d --entitlements -` contains the entitlement, prints the
   entitlements and the absolute binary path.

The default product is `.build/release/sysemble-vm` (a SwiftPM symlink into
`.build/out/Products/Release/`). `.build/` is gitignored by the local
`.gitignore`. Rebuilding replaces the signature, so always run `build.sh`
rather than a bare `swift build` before `probe`/`run`.

`build.sh` pins clang's module cache to `.build/clang-module-cache` and passes
`--disable-sandbox` to SwiftPM. The package has no dependencies or build
plugins, so SwiftPM's build sandbox has nothing to isolate; this also lets the
build run when the script itself is inside a sandbox. Neither choice affects
the produced binary.

## probe

```bash
./engine/vm/macos/.build/release/sysemble-vm probe
./engine/vm/macos/.build/release/sysemble-vm probe --json
./engine/vm/macos/.build/release/sysemble-vm probe --json --image-dir engine/vm/image/build
```

Real output on the development Mac (macOS 26.6.2, arm64):

```json
{
  "arch" : "arm64",
  "cpus" : 10,
  "entitled" : true,
  "macos" : "26.6.2",
  "reason" : "ok: Virtualization.framework is supported and VZVirtualMachineConfiguration.validate() accepted the signature.",
  "rosetta" : "installed",
  "supported" : true,
  "build_mode" : "engine-in-vm"
}
```

| Field | Type | Meaning |
|---|---|---|
| `supported` | boolean, or `"unknown"` on macOS < 14 | `VZVirtualMachine.isSupported`; false on a host that cannot virtualize (e.g. a CI runner). |
| `entitled` | boolean | `VZVirtualMachineConfiguration.validate()` accepted a minimal Linux VM configuration built from 1 MiB throw-away kernel/initrd/disk files. `false` means the signature/entitlement was rejected. |
| `arch` | string | `uname -m` (`arm64` on Apple Silicon). |
| `macos` | string | Host macOS version, e.g. `26.6.2`. |
| `cpus` | number | `ProcessInfo.processorCount`. |
| `rosetta` | string | `VZLinuxRosettaDirectoryShare.availability`: `installed`, `notInstalled`, `notSupported`, or `unknown`. This host-capability query does not need the virtualization entitlement or a VM. |
| `rosetta_reason` | string, optional | Present when `rosetta` is `unknown` (and when the test override is active). Explains why the status could not be determined. |
| `build_mode` | string, optional | `guest.build_mode` read from a `sysemble-vm.json`: `engine-in-vm` for the v2 image (P1-e5a). Source order: `--image-dir <dir>`, `SYSEMBLE_VM_IMAGE_DIR`, then `engine/vm/image/build` relative to the current directory. Omitted when no manifest is found. |
| `build_mode_reason` | string, optional | Why `build_mode` is unavailable, only when the manifest directory was named explicitly. |
| `reason` | string | Human-readable explanation; `ok: ...` only when supported and signed and Rosetta is installed. |

The entitlement check creates a temporary configuration with
`VZLinuxBootLoader` + `VZDiskImageStorageDeviceAttachment`, calls `validate()`,
and deletes the temporary directory. **No VM is started.** `probe` always exits
0 (except for invalid arguments): it is a diagnostic, not a gate. On CI it is
expected to report `supported=false`; that is not a test failure.

What `entitled=true` means: `validate()` did not reject the code signature. If
the host cannot virtualize, the probe reports that as a `reason` note instead of
blaming the signature. It is still possible for a managed/MDM Mac to reject an
ad-hoc entitlement at `VZVirtualMachine` start time even though `validate()`
passed; `run` then exits 4 with the framework's error and the serial log.

### Rosetta for Linux (`--rosetta`, P1-e6a)

`run --rosetta` first checks
`VZLinuxRosettaDirectoryShare.availability` and only continues when it is
`installed`; otherwise it exits 3 with a readable message:

- `notInstalled`: run `softwareupdate --install-rosetta` (add
  `--agree-to-license` for a non-interactive install);
- `notSupported`: the host cannot run Rosetta for Linux (hardware, OS policy,
  or MDM), so x86_64 translation is not available;
- `unknown`: the status could not be read; the message carries the reason.

When it proceeds, the helper adds a `VZLinuxRosettaDirectoryShare` as a
virtiofs device with tag `rosetta` (next to `sysemble-repo`/`sysemble-out`).
The v2 guest agent mounts tag `rosetta` at `/mnt/rosetta` and registers the
x86-64 interpreter with `update-binfmts` before it writes `ready`; a missing
share or a failed registration only logs a warning, so arm64 builds keep
working. The end-to-end proof is
[`engine/vm/spikes/rosetta-spike.sh`](../spikes/rosetta-spike.sh) and
[`e6b-engine.sh`](../spikes/e6b-engine.sh).

For tests only, `SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY` can force
`installed|notInstalled|notSupported|unknown` in both `probe` and `run`. This is
how the failure branches are exercised without uninstalling Rosetta; it is not
used by the helper or the desktop app.

## recognize

```bash
./engine/vm/macos/.build/release/sysemble-vm recognize /tmp/frame.png
```

Reads one PNG with the system text recognizer and prints exactly one JSON line:

```json
{"width":800,"height":600,"lines":[{"text":"m2b-test login:","x":0,"y":48,"width":120,"height":16,"confidence":0.98}]}
```

The box origin is the image's top-left corner; coordinates are pixels, rounded
and clamped to the image. The recognizer uses the accurate level with language
correction off and English (en-US). The image is handed over unchanged (no
scaling, inversion, or other preprocessing), and no VM or image directory is
touched. A usage error exits 2; an unreadable/non-image file or a recognition
failure exits 3 with one reason line on stderr and nothing on stdout. An empty
`lines` list is a successful answer. This command needs no Virtualization
entitlement.

## run

```bash
# 1. Produce a plan for the E3a guest.
mkdir -p out/vm
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > out/vm/plan.json

# 2. Boot the image, share the repo/out, run the guest job, return its rc.
./engine/vm/macos/.build/release/sysemble-vm run \
  --image-dir engine/vm/image/build \
  --repo "$PWD" \
  --out out/vm \
  --plan out/vm/plan.json
```

### Engine-in-VM (`--engine-image`, P1-e5a)

Export the engine archive once, write a job that calls the frozen guest script,
and pass both optional shares:

```bash
bash engine/image/export-image.sh --out engine/image/build

cat > out/vm/engine-job.sh <<'EOF'
bash /work/engine/vm/guest/engine-build.sh \
  --plan /export/plan.json --out /out --export /export \
  --engine-image /engine/engine-image.tar
EOF

./engine/vm/macos/.build/release/sysemble-vm run \
  --image-dir engine/vm/image/build --repo "$PWD" \
  --out out/vm --plan out/vm/plan.json \
  --rosetta --engine-image engine/image/build/engine-image.tar \
  --job engine-job.sh --timeout 3600 --json
```

The helper attaches the archive directory; the guest job mounts tag
`sysemble-engine` at `/engine` (its first stage), loads the image with podman
only when missing, runs it with `--platform linux/amd64` under Rosetta, and
prints `VM-ENGINE-BUILD: complete`. The default job is unchanged, so E4 and
the arm64 minimal build keep working without `--engine-image`.

Options (matching workplan section 2.3):

| Option | Default | Meaning |
|---|---|---|
| `--image-dir <dir>` | required | Directory with `disk.img`, `vmlinuz`, `initrd.img` (E3a). |
| `--repo <dir>` | required | Repository shared read-only at `/work`. Must contain `builders/debian/build.sh` and `engine/vm/guest/minimal-build.sh`. |
| `--out <dir>` | required | Host output directory shared read-write at `/export`; created if missing. |
| `--plan <plan.json>` | required | Copied to `<out>/plan.json` (guest sees `/export/plan.json`). |
| `--cpus N` | `4` | vCPU count; validated against VZ's allowed range. |
| `--memory-mb N` | `4096` | Guest memory; validated against VZ's allowed range. |
| `--ready-timeout N` | `180` | Seconds to wait for `.sysemble-vm/ready`. |
| `--timeout N` | `1800` | Seconds to wait for `.sysemble-vm/done` after dispatch. |
| `--no-clone` | off | Use `<image-dir>/disk.img` in place instead of cloning to `<out>/vm-disk.img`. |
| `--rosetta` | off | Check `VZLinuxRosettaDirectoryShare.availability`; only `installed` proceeds (otherwise exit 3) and a virtiofs share with tag `rosetta` is attached. |
| `--job <name>` | off (frozen build) | Run `bash /export/<name>` instead of the frozen guest build. `<name>` must be a basename of a regular file in `--out`; no `/`, `.`, or `..`. Debug/E6b override. |
| `--engine-image <tar>` | off | Share the archive's directory read-only with virtiofs tag `sysemble-engine`; the guest mounts it at `/engine` and sees `/engine/<basename>`. Used with `--rosetta --job` for P1-e5 engine-in-VM. The archive must exist, be non-empty, and not live in `/`. |
| `--dry-run` | off | Validate inputs, prepare `--out`, publish and print `job.sh`, then exit 0 before cloning a disk or starting a VM. |
| `--json` | off | Print a structured result object on stdout instead of the human log tail. Diagnostics stay on stderr. |

By default the disk is cloned to `<out>/vm-disk.img` with `cp -c` (APFS
copy-on-write) and falls back to a full `FileManager` copy if cloning is not
available. The v2 `disk.img` is a 12 GiB sparse raw ext4 image; cloning is cheap
but guest writes consume space on the out volume. `--no-clone` skips the clone
and lets the guest write directly to the image, so only use it on a disposable
image.

### Host/guest paths

| Host | Guest | Share | Access |
|---|---|---|---|
| `<repo>` | `/work` | virtiofs tag `sysemble-repo` | read-only |
| `<out>` | `/export` | virtiofs tag `sysemble-out` | read-write |
| Rosetta | `/mnt/rosetta` (guest-chosen) | virtiofs tag `rosetta` | read-only, only with `--rosetta` |
| Engine archive directory | `/engine` (guest-chosen) | virtiofs tag `sysemble-engine` | read-only, only with `--engine-image` |
| — | `/out` | guest raw ext4 disk | guest-internal build directory |

The helper adds **no host paths** to the guest. The kernel command line is
fixed, the attached disk is a block device, and the job script contains only
guest paths. The guest builds on its own case-sensitive ext4 `/out` and copies
only top-level artifacts to `/export`, avoiding APFS case-collision problems.

### Protocol

The host prepares `<out>/.sysemble-vm/` (removing stale `ready`, `done`,
`job.sh`, `job.sh.tmp`, `log`) and writes `<out>/plan.json`. It never writes
the guest's `ready`, `log`, or `done`.

| File | Direction | Contract |
|---|---|---|
| `.sysemble-vm/ready` | guest → host | Written by `sysemble-vm-agent.service` once shares are mounted. Presence starts the job phase. |
| `.sysemble-vm/job.sh` | host → guest | Published atomically (`job.sh.tmp` + `rename`). Default exact content:<br>`bash /work/engine/vm/guest/minimal-build.sh --plan /export/plan.json --out /out --export /export`<br>With `--job <name>`: `bash /export/<name>` (one line). |
| `.sysemble-vm/log` | guest → host | Full stdout/stderr of `job.sh` (redirected by the guest agent). |
| `.sysemble-vm/done` | guest → host | One line: the guest exit code. |
| `vm-serial.log` | guest → host | Virtio console output; input side is `/dev/null`. Truncated at the start of each run. |

On success the host reads `done`, prints the last 100 lines of `log` (human
mode; `--json` omits the log body and reports `log_path`), stops the VM with
`stop()` and waits for the stopped state before exiting with the guest's code.
Full logs stay on disk as evidence.

### JSON result

```json
{
  "done" : true,
  "elapsed_seconds" : 215.705,
  "job" : "minimal-build.sh",
  "log_path" : "/Users/me/sysemble/out/vm/.sysemble-vm/log",
  "rc" : 0,
  "ready" : true,
  "rosetta" : false,
  "serial_log" : "/Users/me/sysemble/out/vm/vm-serial.log",
  "work_dir" : "/Users/me/sysemble/out/vm/.sysemble-vm"
}
```

Paths above are illustrative; the scalar fields are from the local E2E run
described below.

`rc` is the value read from `done`, or the helper's failure code (3/4/130/143).
`ready`/`done` say whether each protocol milestone was observed; they are
booleans even on failure. `elapsed_seconds` is wall time from the start of the
run (from VM start once a VM exists) to the result, rounded to milliseconds.
`job` is the effective job name (the frozen `minimal-build.sh` or the `--job`
override), `rosetta` is the boolean `--rosetta` switch, and `engine_image`
(the absolute archive path) is added only when `--engine-image` is set.
An `error` string is added on failures after argument parsing, including path
errors before a VM exists. Usage errors (exit 2) are plain text on stderr, with
no JSON object. Diagnostics (serial/guest log tails) go to stderr so stdout
stays valid JSON. With `--dry-run --json` the object is
`{"dry_run": true, "rc": 0, "job": ..., "job_path": ..., "rosetta": ..., "work_dir": ...}`
(+ `engine_image` with `--engine-image`).

### Local E2E status

On 2026-11-24, a developer Mac (macOS 26.6.2, arm64, 4 vCPU / 4 GiB) ran the
helper twice against E3a image `0.1.0` with
`--ready-timeout 180 --timeout 900 --json`. Both runs returned guest
**rc=0**:

- VM reached `ready` about 1.7 s after start; `done` arrived after 92.5 s and
  215.7 s respectively (mmdebstrap took 76 s vs 165 s; package download
  dominates). The serial log shows `virtio_blk ... [vda] ... 6.00 GiB`, systemd
  on arm64, and both virtiofs mounts;
- the frozen builder ran `--dry-run` against the read-only `/work` share
  (`builder_dry_run=pass`), then `mmdebstrap` 1.5.7 built the arm64 rootfs
  (19,301 entries) and exported `rootfs.tar.gz` (about 246.4 MB) plus
  `artifact-vm.json`;
- the host recomputed the tar sha256 for each run and it matched the
  corresponding `rootfs.tar.gz.sha256` (for the final run,
  `1ee9d6b4d3d58af11ad1f65ff33a51e1cb13a297ffb6b16f0a7f7871adad1b58`);
- `disk.img` was APFS-cloned to `vm-disk.img` (6 GiB logical, 1.5 GiB
  allocated) and the VM was stopped cleanly after each `done`.

Failure paths were exercised on the same image: a 1 s ready timeout exited 4
with `rc=4` in JSON and preserved the serial log; SIGINT and SIGTERM stopped
the VM and exited 130/143; an ad-hoc re-sign without the entitlement made
`run` exit 4 with the entitlement hint before a VM existed; and a deliberately
invalid plan returned the guest's `rc=1` (with the builder validation error in
`.sysemble-vm/log`). This was a developer Mac, not a CI runner. See the
workplan acceptance matrix V3-V8.

### Rosetta for Linux E2E (P1-e6a)

On 2026-11-26 the same developer Mac ran the P1-e6a spike with
`--rosetta --job rosetta-spike.sh --timeout 1800 --json`. The helper reported
`rosetta=installed`, attached the share, and the guest proved:

- `/mnt/rosetta/rosetta` mounted from virtiofs tag `rosetta`;
- `/proc/sys/fs/binfmt_misc/rosetta` was `enabled` with `flags: POCF`;
- `busybox-amd64 uname -m` printed `x86_64`;
- 64 MiB `sha256sum`: 24.859 ms native arm64 vs 264.241 ms through Rosetta
  (10.63x, over the workplan's 10x warning line); the like-for-like
  busybox-arm64 vs busybox-amd64 control was 183.966 ms vs 264.772 ms
  (**1.44x**), so the raw ratio is mostly the coreutils-vs-busybox digest
  implementation gap, not translation.

The run returned **rc=0**; the cold run took 36.6 s and a repeat took 6.8 s
end to end. `pgrep -fl sysemble-vm` showed no leftover helper. Details and the
reproduction script are in [`engine/vm/spikes`](../spikes/README.md).

### Engine-in-VM E2E (P1-e5a)

On 2026-11-30 the final helper built the x86_64 minimal Debian qcow2 fully
inside the arm64 guest with image v2 (`0.2.0`, 12 GiB sparse disk, 203 guest
packages) and the 114 MiB engine archive:

- image v2 preinstalled podman/binfmt-support/file; the agent mounted the
  Rosetta share and registered `flags: POCF` before writing `ready`;
- the helper attached the archive directory with tag `sysemble-engine`;
  `engine-build.sh` mounted it at `/engine`, `podman load`ed the amd64 image
  (already-load path also verified in the script), and ran
  `container-entry.sh` with `--privileged --network host --platform linux/amd64`;
- the guest recomputed `disk.qcow2` sha256 and compared it with
  `artifact.json`, then printed `VM-ENGINE-BUILD: complete`;
- host result: **rc=0**, `ready=true`, `done=true`, `elapsed_seconds=206.626`;
  `artifact.json` has `arch=x86_64`, `boot.mode=uefi`, 14 packages;
  `disk.qcow2` is 402 MB (sha256 `74ec7590…b0982b`) and the raw `disk.img`
  sha256 is `dea2b453…008eef` — both matched independent host recomputation;
- the base image `disk.img` sha256 stayed `5154b47b…6e7b12`, and
  `pgrep -fl` found no helper, podman, conmon, crun, or netavark process.

The first run of the same image (with the pre-probe-change helper binary)
took 334.1 s and also returned rc=0. Both runs wrote the build log to
`.sysemble-vm/log`; the guest's `podman run` phase took 201 s and 328 s.

### Exit codes

| Code | Meaning |
|---|---|
| `0` | success (probe: always, unless arguments are invalid) |
| `2` | usage error: unknown/missing option, bad number, out of VZ range, `--out /`, bad `--job` basename |
| `3` | image/path error: missing `disk.img`/`vmlinuz`/`initrd.img`, repo scripts, plan; unreadable/clone-failed disk; bad `--out`; `--job` file missing; `--engine-image` missing/empty; `--rosetta` with Rosetta not installed/not supported/unknown |
| `4` | VM lifecycle: configuration rejected, start failure, `ready` timeout, `done` timeout, unreadable `done` |
| `n` | the guest's exit code (0–255 as seen by the shell) |
| `130` / `143` | SIGINT / SIGTERM: `stop()` is called and the VM is waited for before exiting |

Timeouts stop the VM and preserve `vm-serial.log`, the guest `log`, and any
partial exports.

## serve (P2-a2, M1-K5)

`serve` is the long-running counterpart of `run`: it boots the v3 dev image and
keeps the VM up until it is asked to stop, so `sysemble env up` can return a
copy-pasteable SSH command. It runs no job and has **no** SSH client, port
proxy, or vsock; the host reaches the guest over VZ NAT (`192.168.64.x`).

```bash
sysemble-vm serve --image-dir <dir> --state-dir <dir> --name <env> \
                  [--repo <dir> [--repo-ro] | --no-repo] \
                  [--cpus 4] [--memory-mb 4096] [--ready-timeout 180] \
                  [--mac 02:xx:xx:xx:xx:xx] [--mode env|runner] \
                  [--egress on|off] [--extra-disk <path>[:ro]]... \
                  [--display <width>x<height> [--sound]] \
                  [--control-stdin] [--shutdown-timeout 10] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `--image-dir <dir>` | required | Directory with `disk.img`, `vmlinuz`, `initrd.img`. |
| `--state-dir <dir>` | required | Helper state: `state.json`, `control/`, `logs/`, `vm-disk.img`. |
| `--name <env>` | required | Environment name (no `/`). |
| `--repo <dir>` | required unless `--no-repo` | Shared at `/work` (virtiofs tag `sysemble-repo`), read-write by default. |
| `--repo-ro` | off | Requires `--repo`; share the repository **read-only** (host-enforced) and append `sysemble.repo=ro`. Mutually exclusive with `--no-repo`; `/run/sysemble` stays writable. |
| `--no-repo` | off | Attach no repository share, make `--repo` optional, and append `sysemble.norepo=1` to the kernel cmdline. Mutually exclusive with `--repo` and `--repo-ro`. |
| `--cpus N` | `4` | vCPU count, validated against VZ's range. |
| `--memory-mb N` | `4096` | Guest memory, validated against VZ's range. |
| `--ready-timeout N` | `180` | Seconds to wait for the guest's `ready` marker. |
| `--mac <addr>` | random | Virtio-net MAC (`02:xx:xx:xx:xx:xx`); `env up` persists one per environment. |
| `--mode env\|runner` | `env` | `runner` keeps `sysemble.mode=env`, applies the stricter K9/K16 closed-runner rules, and appends `sysemble.runner=1` last. |
| `--egress on\|off` | `on` | `off` appends `sysemble.egress=off` (K16). In runner mode the flag is accepted but the generic marker is not added, because `sysemble.runner=1` already implies stricter rules. |
| `--extra-disk <path>[:ro]` | off | Repeatable. Attached after the root disk as `/dev/vdb`, `/dev/vdc`, ... in the order given. `:ro` attaches read-only. The path must be an existing regular file. |
| `--display <W>x<H>` | none | The workspace gets a display of that size (even numbers, 640-1920 by 480-1080), a keyboard and a pointing device, and the kernel command line ends with `sysemble.display=1`; an image with a desktop starts it. It starts hidden in a placeholder window; a `window` command below can show it, and `frame` can read its picture. Refused with `--mode runner`. Without the option nothing about the helper changes (including no `window`/`display` fields and no application object). |
| `--sound` | off | Sound output through the host's output device, no microphone (design 0029). Only together with `--display`; refused with `--mode runner`. |
| `--restore <file>` | none | Go on from the memory a `save` command wrote, instead of booting (design 0028). Only together with `--display` and `--control-stdin`; refused with `--mode runner`. Every other option has to be what it was: the framework refuses a machine that differs. The control directory is left as the guest wrote it, and the serial log goes on. When the memory cannot be read: `cannot restore the saved memory: ...` and exit 4. |
| `--control-stdin` | off | stdin is the K5 JSON command channel; stdout becomes a JSON-lines stream (see below). Without it stdin is never read. |
| `--shutdown-timeout N` | `10` | Seconds to wait for the guest's graceful shutdown during teardown (stdin EOF, `stop`, SIGTERM/SIGINT) before forcing `stop()`. |
| `--json` | off | Without `--control-stdin`: print the ready object as pretty JSON instead of `ready: <ip>`. With `--control-stdin`, stdout is already JSON lines. |

- The kernel cmdline is the frozen `run` cmdline plus `sysemble.mode=env`,
  then the optional markers in this fixed order: `sysemble.repo=ro`
  (`--repo-ro`), `sysemble.norepo=1` (`--no-repo`), `sysemble.egress=off`
  (`--egress off`, env mode only), `sysemble.runner=1` (`--mode runner`).
  `sysemble.mode=env` is always present, so the guest reuses the same one-shot
  bootstrap (K9). A one-shot bootstrap that sees `sysemble.norepo=1` or
  `sysemble.runner=1` must not wait for `/work`; `sysemble.egress=off` and
  `sysemble.runner=1` install the K16 outbound policy.
- virtiofs: `--repo` is shared at `/work` (tag `sysemble-repo`), read-write by
  default or read-only with `--repo-ro`; `<state-dir>/control` is always
  read-write at `/run/sysemble` (tag `sysemble-control`).
  With `--no-repo` only the control share is attached. No `sysemble-out`,
  `rosetta`, or `sysemble-engine` share is attached, and no
  `VZVirtioSocketDevice` is configured.
- Extra disks are raw images handed to `VZDiskImageStorageDeviceAttachment` in
  flag order. The root disk remains `/dev/vda`; the first `--extra-disk` is
  `/dev/vdb`, the second `/dev/vdc`, and so on. Only a literal trailing `:ro`
  is a mode marker; a host path that itself ends in `:ro` cannot be attached
  read-write.
- The disk is `<state-dir>/vm-disk.img`: APFS-cloned from `<image-dir>/disk.img`
  on the first serve (`cp -c`, full-copy fallback) and reused afterwards. The
  serial log is `<state-dir>/logs/serial.log`.
- Host inputs (written by `sysemble env up` before launch):
  `<state-dir>/control/authorized_keys` and `uid_gid` (`<uid>:<gid>:<user>`).
- Guest outputs, atomically renamed: `ready`, `failed`, `ip.txt`,
  `host_ed25519.pub`, `bootstrap.log`.

### state.json (M1-K2)

`<state-dir>/state.json` is written atomically (same-directory temp file +
`rename`) at startup, readiness, every pause/resume, and teardown. The fixed
K2 fields are always present:

| Field | Type | Meaning |
|---|---|---|
| `state` | string | Helper lifecycle: `starting`, `running`, `stopped`, `failed`, `crashed`. Pausing does **not** change it; `paused` carries that bit. |
| `pid` | number | Helper process id. `pid` + `boot_id` identify one boot. |
| `boot_id` | string | Fresh UUID per helper start. |
| `ready` | boolean | The guest wrote `ready` and a valid IP was read. |
| `paused` | boolean | The VM is paused; written true on `pause`, false on `resume`/teardown. |
| `stop_reason` | string or null | `null` while alive; at teardown one of `stdin-eof`, `stop-command`, `sigterm`, `sigint`. |
| `shutdown_graceful` | boolean or null | `null` while alive; `true` when the guest powered off within `--shutdown-timeout`, `false` when the VM had to be force-stopped. |
| `shutdown_ms` | number or null | `null` while alive; wall time of the whole teardown, including a resume if the VM was paused, in milliseconds. |

The following M0 fields are also written, unchanged, because
`crates/sysemble-env`'s `HelperState` still reads them until the K10 migration:
`guest_ip` (string), `ssh_port` (22), `serial_log` (string), `started_at` (UTC
ISO-8601), and `error` (string, only on failure). They are informational
extras; the K2 fields above are authoritative. A helper killed with `kill -9`
cannot write a final record, so `state.json` is left as `state=running` with a
`pid` that is no longer alive and its `boot_id`; that is the abnormal-exit
marker (M0-C6/L2).

### Control channel (`--control-stdin`, M1-K5)

The parent starts the helper with the read end of a pipe as stdin and keeps the
write end open. Commands are one JSON object per line:

```json
{"cmd":"pause"}   {"cmd":"resume"}   {"cmd":"stop"}   {"cmd":"status"}
{"cmd":"frame","path":"<a file directly in the state directory>","known":"<seed>"}
{"cmd":"window","id":1,"action":"open","title":"work","lang":"zh","cause":"app"}
```

Every command gets exactly one reply line. **stdout rule:** with
`--control-stdin`, every line on stdout is one complete JSON object and carries
exactly one of:

- `"cmd"` — a reply to a command. Success:
  `{"ok":true,"cmd":"pause","ms":3,"state":"running","paused":true}`;
  `status` also carries `"ready":bool`, and for a workspace with a display
  `"display":{"width":…,"height":…,"shown":bool}` and `"window":W`. The display
  `width`/`height` remain the configured baseline; `shown` says whether the
  window is actually visible on the host's screen now (it no longer includes
  whether the application is active). `frame` (only with `--display`) writes
  the display's picture to `path` as a PNG and answers with `"seed"` (a
  string that names this state of the picture, including the surface identity
  and the current width and height), `"width"`, `"height"` and
  `"bytes"`; when `known` is the seed of the picture as it still is, nothing
  is written and the answer carries `"unchanged":true`. Its failures:
  `no picture yet` (the guest has not lit the display), `this workspace has
  no display`, `the machine has stopped`, `the path is not a file in the state directory`. Failure:
  `{"ok":false,"cmd":"…","error":"…"}`. `state` is the same helper lifecycle
  value as `state.json` `state`; `paused` is the VM pause flag; `ms` is the
  time spent handling the command.

  `status` and the `ready` event also carry `"save_restore"`: `supported`, and
  when it is `false` a `kind` (`system`, `configuration` with the framework's
  words and the kinds of device in the way, `mode` for a machine without a
  display). It is asked of the machine as it is, with a target's disc and
  sticks in it; when they are in the way, `blocked_by` has
  `removable_storage`. `save` (design 0028) pauses the machine, writes its
  memory to `path`, a new file directly in `<state-dir>/suspending`, and leaves
  it paused: `"ms"`, `"pause_ms"`, `"bytes"`. A `stop` after that cuts the power,
  `resume` lets it go on as before. When it fails (`kind`: `unsupported`,
  `invalid`, `locked`, `failed`) nothing is left at `path` and a machine it had
  paused goes on. `locked`: the system encrypts the file with a key it gives
  out only while the Mac's screen is unlocked; reading it back needs the same.
- `"event"` — a lifecycle event. `{"event":"ready",…}` carries the same fields
  as the old ready object (`state`, `name`, `pid`, `boot_id`, `guest_ip`,
  `ssh_port`, `serial_log`, `started_at`), plus `"window":W` for a helper with
  a display. `{"event":"teardown","reason":…,
  "graceful":…,"ms":…,"state":"stopped","paused":false}` is emitted once after
  the final `state.json` write.

Nothing else is written to stdout in control mode. stderr remains the
human-readable log. Without `--control-stdin`, stdout keeps its M0 behavior
(human `ready: <ip>` or the pretty-printed `--json` object) and stdin is not
read at all.

Teardown is one path for stdin EOF (the parent exited or was killed), the
`stop` command, and SIGTERM/SIGINT: if the VM is paused, resume it first;
`requestStop()` for a normal guest shutdown; wait `--shutdown-timeout` seconds
(default 10); if the VM is still not stopped, call `stop()`; write `state.json`
with `stop_reason`/`shutdown_graceful`/`shutdown_ms`; exit 0. A parent that
closes the helper's stdout pipe does not kill the helper: `SIGPIPE` is ignored
while the control channel is active, so the final state write still happens.

### Window command (`window`, MV contract 2.3–2.6)

A helper started with `--display` also accepts window commands.  A helper
without the option answers
`{"ok":false,"cmd":"window","id":N,"error":"this machine has no display"}`
without a `window` field, and its `status` reply has no `window`; everything
else about a no-display helper is unchanged.

```json
{"cmd":"window","id":1,"action":"open","fullscreen":true,"cause":"app","title":"work","lang":"zh"}
{"cmd":"window","id":2,"action":"close","cause":"app"}
```

`id` is the caller's number for this command, echoed in its reply.  `action`
is `open` or `close`; an open takes a string `title`, `lang` (`zh` or `en`)
and optional boolean `fullscreen`, and `cause` is `app` or `system`.  An empty
title is accepted: the window title is then just the suffix sentence.
A close takes neither `fullscreen` nor a title.  An open success reply is
`{"ok":true,"cmd":"window","id":N,"ms":…,"window":W}`; a failure is
`{"ok":false,"cmd":"window","id":N,"error":E,"window":W}` (both carry `W`
when the helper has a display).  Besides invalid fields, the errors are
`no screen` when there is no graphical session (the host has no screen
object; the test switch below forces this), `the machine has stopped`, and
`fullscreen did not settle` after the five-second limit.

`W` is `{"seq":0,"open":false,"fullscreen":false,"resizes":false,
"width":<current>, "height":<current>}`.  `seq` starts at 0 and goes up once
per transition (and once per settled resize).  An open of a closed window
emits `open`; an open with `fullscreen:true` is two transitions and two
events, `open` then `fullscreen_enter`.  A repeated open is a success, brings
the window forward, replaces the title/language and sends no event unless
`fullscreen` differs.  Close from full screen emits `fullscreen_exit` then
`close`; close while closed is a quick success with no event.  `resizes` is
always false (the host never changes the guest display mode).  The guest's
picture can change its own mode: after the same new width and height have
been seen for 500 ms, `W` takes them and one `resize` transition is emitted;
the view is laid out for the new picture.

Events are
`{"event":"window","kind":K,"cause":C,"at":"<RFC3339>","window":W}`;
`cause` is omitted for `resize`, and `chars` is only for the typing events
(`typed` and `type_cancelled`, below).  `cause` is the command's value, or `window` when a human closed or
toggled full screen.  A command's events are written before its reply.
Window commands execute one at a time (a waiting command also queues later
window commands) and reply in that order, but do not hold up `status`,
`frame`, `pause`, `resume` or `stop`: each of those answers within one
second while a full-screen transition is waiting and while text is being
typed.  A full-screen transition must settle within
5 seconds; otherwise its command fails with `fullscreen did not settle` and
`W` remains as it was.

The full-screen machine has four phases: windowed, entering, fullscreen and
exiting, and remembers the cause of the current transition.  Opposite-
direction notifications are ignored.  The failure callbacks return to the
stable state and fail the waiting command; success sets the new state only
from the matching phase.  After a timeout the phase stays in flight (the
cause is retained, so a late notification is still credited to the original
command, not to the window), and a retry waits for that transition instead
of toggling from a stale snapshot.  A close waits for an in-flight transition
before deciding whether to exit full screen.

The view starts in the hidden placeholder window and has four states: no
view, hidden in the placeholder, on screen, destroyed (only when the machine
stops; the old destroy function is now `destroy()`).  An on-screen window has
a title bar and is resizable; its title is `title` followed by
` — guest screen; input goes to the guest` (Chinese:
` — 客户机画面，输入会送进客户机`), with the same text in a 22-point strip
across the top in full screen.  The picture is scaled to the largest uniform
size that fits, centred with black around it; the minimum content size is
half the baseline.  The first open also fits a large baseline into the
screen's visible area (still proportional, still not changing the guest
resolution) and centres the window; later opens keep the user's placement.
A minimized window is explicitly restored by open and deminiaturized before
close.  No display-resolution API is called, and
`automaticallyReconfiguresDisplay` stays false.  The close button hides the
window without destroying it.  The window is a normal application only
while open (Dock icon and menu bar): open switches to regular (and logs the
return value), activates, then orders front and becomes main, focuses the
view and checks `isVisible` before replying; a close instead restores
accessory mode after the view is back in the placeholder and before its
reply.  The menu bar has the app menu with only a no-shortcut Close Window
item (no Quit: a user termination hides the window and cancels the quit), an
Edit menu with the item that types the clipboard's text (below), and a View menu with the full-screen item; automatic tab-bar and injected
Writing Tools/AutoFill/Start Dictation/Emoji menus are removed, and the
dictation/character-palette defaults are set before launching finishes.  The
main loop decides on every key event (including `flagsChanged`) before AppKit
has it, and claims ⌃⌘F and ⌘⇧V.  A local, common-mode key monitor makes the
same decision for the events that AppKit's own inner loops take (menus,
dragging); an event is never decided on twice.  The monitor alone is not
enough: on macOS 27.3.1 it is sometimes not called at all for the life of the
process, and the shortcuts then went to the guest.  After claiming one it sends all eight
modifier key-ups with the no-modifier raw flags and swallows the real
modifier releases until all modifiers are up or a modifier is pressed anew;
the claimed key code itself is swallowed until its key-up.  Every other
Command combination passes.

Closing first stops a typing run or takes its sheet away.  It makes the view
cease to be first responder, releases every modifier and mouse button
(mouse-ups at the last pointer location) to the view, exits full screen if
needed, releases again immediately before moving the view back to the
placeholder, and only then replies.  A failed exit restores the view as first
responder.  Held ordinary keys are given key-ups and cleared from the
one-second missing-key guard.  Losing main-window status also sends the same
modifier release, controlled by the queryable `resignMainReleasesModifiers`
property (true except while text is being typed).  The guard itself still
sends a missing key-up only when `CGEventSource.keyState(.hidSystemState,
key:)` says the physical key is not held.

Before the ready event a picture-size change is adopted silently: `W` takes
the new width/height with no event and no seq change, so ready still has
seq 0.  The frame seed is `<surface id>:<change count>:<width>x<height>`, so
a picture that changes size or moves to another surface changes its seed.  A
target's pointer range check, coordinate conversion (using the view's own
range) and reply width/height all use the one current size read at the start
of that pointer command; `target.status` uses that current size too, and a
remembered pointer is clamped after a shrink.  Closing a target window clears
its remembered held-button state.

### Typing the clipboard's text (MV contract 2.8)

The Edit menu's item "Type the Clipboard's Text into the Guest" (Chinese:
"把剪贴板里的文字敲进去"; shortcut ⌘⇧V) types the host clipboard's plain text
into the guest as key presses, in a workspace's and in a peer target's
window.  Its wording follows the `lang` of the latest open.  No control
command starts it, and nothing starts it by itself.

- **What can be typed:** the 95 printable ASCII characters, tab and newline,
  as keys of a US keyboard; `\r\n` and `\r` count as one newline; at most 600
  characters.  Otherwise no key is sent and a sheet on the window says why.
  A clipboard that also has files counts as having no text.  A machine that is
  not running is not typed into.
- **Newlines ask first:** a sheet says the number of lines and that each will
  be run as if Return were pressed, and shows the first 80 characters.
  Declining sends nothing and emits no event.
- **Pace:** 5 ms held and 5 ms between, one step at a time from timers on the
  main run loop, so the control channel keeps answering.  The title and the
  full-screen strip show the progress.
- **Stopping:** a press of any physical key (which still goes on to the guest),
  choosing the item again, hiding the window, `pause`, `stop` and every other
  teardown.  The key and the modifiers that were down are released.  A run is
  never followed by a second one from the same request.
- **Events:** `typed` at the end, `type_cancelled` when stopped, both with
  cause `window` and `chars`, the number of characters whose key was pressed.
  `W.seq` stays as it is.  The text is never in an event or in the log.

`sysemble-vm keymap` (not in `--help`) prints the helper's key table in the
shape of `spec/keymap/us-ascii.json`, for the comparison in `vm_test.sh`.

### Test-only overrides (never used by the product)

- `SYSEMBLE_VM_TEST_EXTRA_CMDLINE`: append the given fragment to the `serve`
  kernel cmdline after the production markers. T11b uses `init=/bin/sh` to get
  a guest shell on image 0.3.0 (whose bootstrap does not know
  `sysemble.norepo=1`) and read `/proc/cmdline`; the production markers and
  their order are not affected.
- `SYSEMBLE_VM_TEST_SERIAL_INPUT=<path>`: use that file (or FIFO) as the serial
  console input instead of `/dev/null`, so a test can type diagnostic commands
  into the guest. It has no effect when unset.
- `SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN=1`: a `window` open runs the same
  window creation, view move, layout, state transitions, events and replies
  and reports `W.open:true`, but skips putting the window on screen, activating
  it and switching the application to regular; its internal record is written
  to stderr with the `window-test:` prefix instead.  Full-screen changes also
  happen internally with the same events and five-second limit.  This is what
  `vm_test.sh --window` sets for every child; it never puts a window on the
  host screen.
- `SYSEMBLE_VM_TEST_WINDOW_NO_SCREEN=1`: pretend the host has no graphical
  session; a `window` open answers `no screen` and changes no state.  Close
  and status keep working.
- `SYSEMBLE_VM_TEST_WINDOW_FULLSCREEN_UNSTABLE=1`: with the offscreen switch,
  a requested full-screen transition never settles, so tests can exercise the
  five-second timeout and still answer `status`/`frame`/`pause`/`resume`/
  `stop` while it waits.
- `SYSEMBLE_VM_TEST_WINDOW_ACTIONS=1`: adds the control command
  `{"cmd":"test-window","do":…}`.  Without the variable it is an unknown
  command as before.  Its actions are the test-only window injections used by
  `tests/window_test.py`: `state` (phase, view host, frame, first responder,
  window visibility/minimization, full-screen count, menu and default flags),
  `events` (the view-delivered events; `{"clear":true}` empties them),
  `clear-events`, `key` (`type` = `keyDown`/`keyUp`/`flagsChanged` or `down`;
  `keyCode`, characters, `modifiers`, `isARepeat`) through the same stored
  local-monitor closure, `pointer` (`x`,`y`), `close-button`,
  `menu-fullscreen`, `menu-close`, `application-terminate`,
  `will-power-off`, `system-terminate`, the `fullscreen-will-enter` /
  `-did-enter` / `-will-exit` / `-did-exit` / `-failed-enter` / `-failed-exit`
  notifications, `display-size` and `clear-display-size` (a simulated guest
  mode change), `screen-size` (a visible-screen rectangle for first-open
  fitting), `minimize`, `resign-main`, `set-resign-main-release` (`enabled`),
  `menu-inject`, `menu-will-open`, `menu-inject-and-will-open`,
  `event-tracking` (`seconds`), and unknown action refusal.  State replies
  include `resignMainReleasesModifiers`, `displayIsReady`, `windowTitle`,
  `barTitle`, and on a target also the test process's
  `targetHeld`/`targetPointer`.
  With this variable typing never reads the real clipboard: `typing-clipboard`
  (`text`, absent for no plain text; `types`, the other type names) sets what
  it finds, `typing-choose` is the menu item, `typing-answer` (`confirm`)
  answers a sheet, which is not put up off screen, and `typing-state` changes
  nothing.  Each replies with `typing`: `active`, `sent`, `total`, `releases`,
  `cancelCause`, `sheet`, and for a sheet `sheetMessage` and `sheetConfirms`.

### serve exit codes

| Code | Meaning |
|---|---|
| `0` | teardown on stdin EOF, `stop`, SIGTERM, or SIGINT: graceful shutdown or force stop after `--shutdown-timeout`, `state=stopped` |
| `1` | guest bootstrap failure (`failed`), VM crash, or unexpected stop |
| `2` | usage error (including `--repo` + `--no-repo`, bad `--mode`, bad timeout, bad extra-disk value) |
| `3` | image/path error (including a missing or non-regular `--extra-disk`) |
| `4` | VM start failure or `ready` timeout (`state=failed`) |

The v2 (0.2.0) image has no `dev` section and is rejected by
`sysemble env up` (Rust) before the helper is launched; `serve` itself only
validates the boot artifacts it is given and the `sysemble.mode=env` contract
that the v3 guest bootstrap implements.

## serve --mode target (design 0025, MP contract)

```sh
sysemble-vm serve --mode target --state-dir <dir> --name <target> \
    --disk <raw image> [--cpus 2] [--memory-mb 2048] [--display 1280x800] \
    --control-stdin [--net-fd 3 --mac 02:33:00:00:00:02] \
    [--outbound-mac 02:34:00:00:00:02] [--sound] \
    [--data-disk <file>]... [--disc <file>] \
    [--usb-disk <file> | --usb-disk-ro <file>]...
```

A peer target: a target under test that runs on the host beside the
workspace instead of inside it. The runtime has already put a clone of the
image in the state directory; the helper boots it through EFI, with the
firmware's variables in `<state-dir>/efi-vars.fd` and the machine identifier
in `<state-dir>/machine-id` (both kept between starts). Devices: the disk
(virtio block), entropy, the serial console (written afresh to
`<state-dir>/serial.log` at every start; input through a pipe), a display of
the given size, a USB keyboard and a USB pointer, and with `--net-fd <n>
--mac <address>` a virtio network card whose other end is the datagram socket
the runtime hands over as descriptor `<n>` (its forwarder lets SSH in and
nothing out; without the two options there is no card). `--outbound-mac
<address>` adds a second card, on the host's shared network: this one reaches
out, and the runtime gives it only after a person said yes (design 0029).
`--sound` adds sound output through the host's output device; there is no
microphone. No shared
directory, no control directory, no kernel command line of ours (the image's
own boot loader decides), and no readiness handshake: `{"event":"ready",…}`
(`state`, `name`, `pid`, `boot_id`, `started_at`, and the initial `window` W)
is sent once the machine has started. The picture starts in the same hidden
placeholder window as a workspace and can be opened by the same `window`
command.

Further disks (design 0031) are raw images given beside `--disk`, for a target
that has more than one and for a machine that a system is being installed on:

| Option | Device |
|---|---|
| `--data-disk <file>` | A disk like the main one: virtio, read-write, cached the same way. Repeatable. |
| `--disc <file>` | The installation disc: USB mass storage, read-only. At most one. |
| `--usb-disk <file>` | The image of a USB stick: USB mass storage, read-write: what the guest writes goes into that file. Repeatable. |
| `--usb-disk-ro <file>` | The same, read-only. Repeatable. |

The guest is given them in a fixed order, whatever the order on the command
line: `--disk` (always `/dev/vda`), the data disks (`/dev/vdb`, `/dev/vdc`,
...), the disc, the sticks; those of one kind, and the two options for sticks
are one kind, in the order they were given. Read-only is enforced by the host.
No boot order is set: the firmware goes by the boot entries in its variables,
and with nothing on the main disk it is to come to the disc by itself (S39, not
tried on a real machine yet).

Every one of these files is looked at before anything is made or started. A
file that is not there or is not a regular one (a link to one is followed), or
whose length is not a positive multiple of 512 bytes, is exit 3. Exit 2: a
second `--disc`, an empty value, the same file twice (under another name too,
and the main disk's counts), and any of the four options in the other modes. On
a system without a USB mass storage device for guests, which is one older than
macOS 13 and so older than this helper runs on, the three options that need it
are `this system version has no removable storage device` and exit 4.

Refused with exit 2 before anything is touched: `--image-dir`, `--repo`,
`--repo-ro`, `--no-repo`, `--egress`, `--extra-disk`,
`--ready-timeout`, `--shutdown-timeout`, `--json`; a missing `--state-dir`,
`--name`, `--disk` or `--control-stdin`; `--net-fd` without `--mac` or the
other way round, a descriptor of 2 or below, one that is not a datagram
socket, an address that is not six two-digit hexadecimal groups. `--disk`,
`--outbound-mac` and `--net-fd` are refused in the other modes, except that `--mode runner` takes
`--net-fd <n>` with `--mac`: its one network card is then attached to that
socket and not to the host (a machine made from a checkpoint, MC contract).

Its control channel has `status`, `pause`, `resume`, `stop`, `frame`, `save`
and `window` as above, and four more. `status` reports the current picture
width/height (not the baseline) in both `display` and `window`:

```json
{"cmd":"shutdown"}
{"cmd":"keys","presses":[{"mods":["shift"],"keys":[{"code":0,"chars":"A","plain":"a","fn":false}]}],"hold_ms":50,"gap_ms":50}
{"cmd":"pointer","actions":[{"action":"click","x":10,"y":20,"button":"left"}],"gap_ms":10}
{"cmd":"serial","data":"<base64>"}
```

- `shutdown`: presses the machine's power button. The answer
  (`"state":"running"`) says that it was pressed and comes at once; what the
  guest makes of it is its own affair, and an installer may well take no
  notice. When it does power off, the helper ends as it does whenever a guest
  powers off by itself. Refused while the machine is paused (`kind`: `paused`)
  and when the framework says that the machine cannot be asked.
- `keys`: each press holds its modifiers (`shift`, `control`, `option`) while
  its keys go down and up. A modifier is sent as a "flags changed" event with
  the device bits a real keyboard sets as well (S33-K); `code` is the host's
  key code, `fn` marks a key that gives no character. The answer carries
  `"sent"`, after the last event.
- `pointer`: `move`, `click` (with `x`, `y`, `button`), `press`, `release`
  (with `button`: `left`, `right`, `middle`), `scroll` (with `lines`, positive
  scrolls down). Positions are pixels of the current screen from its top
  left; one outside it refuses the whole command before anything is sent.
  The range check, conversion into the view's (possibly uniformly scaled)
  coordinate range, and the answer's `"width"`/`"height"` all come from the
  one current size read for that pointer command. A remembered pointer is
  clamped after the picture shrinks. The answer carries `"sent"`, `"width"`,
  `"height"`.
- `serial`: the bytes are written to the console eight at a time, about a
  kilobyte a second (a console drops or doubles what comes in one burst). The
  answer carries `"sent"`.

A refusal may carry `"kind"`: `invalid` (a bad command or position),
`paused` (keys, the pointer and the serial port are refused while the
machine is paused: what is sent then would only arrive after it resumes,
S33-P; `shutdown` is refused too), `no_picture`. While one `keys`, `pointer`
or `serial` is being sent, the next command waits for it.

Stopping a target is cutting its power: `stop`, stdin EOF, SIGTERM and SIGINT
all stop the machine at once, without asking the guest to shut down (that is
`shutdown`), and
`{"event":"teardown","reason":…,"state":"stopped","paused":false}` follows.
The last lines of its log (stderr) say `sysemble-vm: display: never shown`
(or `was shown`, with a warning at the moment it was), for a test to read.
Exit codes: `0` when told to stop or when the guest powered off, by itself or
after a `shutdown` (reason `guest-stopped`), `1` when the machine stopped with
an error, `2` usage, `3` a missing state directory or disk or a further disk
that is no raw image, `4` when the machine could not start. One line of
`scroll` is one step of the guest's wheel: the helper sends twelve of the
host's scroll lines for it (measured on a Linux guest: a host line arrives as a
high-resolution wheel movement of 10, a step is 120). The middle button has not
been tried on a real guest yet.

## Tests

```bash
bash engine/vm/macos/tests/vm_test.sh
```

The default suite (164 checks on this host) never starts a VM:

- `probe --json` schema/types, host arch/macOS, self-consistency, exit 0;
- `probe` `rosetta` field and the forced `installed/notInstalled/notSupported/
  unknown` mapping (including `rosetta_reason` for `unknown`);
- human `probe` fields;
- `--help`/`run --help` exit 0; unknown/missing options exit 2;
- `run` path validation with synthetic image/repo trees exits 3 (missing
  image-dir, missing `disk.img`, missing guest script, missing plan, bad disk
  size, `--out` is a file);
- `run --rosetta` exits 3 with the right hint for notInstalled/notSupported/
  unknown, and proceeds when installed;
- `--job` basename validation (slash/`..`/empty exit 2, missing or directory
  file exit 3) and the exact `job.sh`/stdout override;
- `--dry-run` keeps the frozen default job and does not clone a disk;
- `--engine-image` missing/empty archive exit 3, missing value exit 2, and the
  `--rosetta --job` combination records the archive and keeps the job command;
  the source check asserts the read-only `sysemble-engine` tag;
- `--json` error object contract (`rc=3`, required fields);
- `serve`: `--help` documents `sysemble.mode=env`, missing/mistyped options exit
  2, missing image/repo exits 3, `--state-dir /` exits 2, and the source checks
  assert the repo/control tags, the env cmdline fragment, the absence of
  `VZVirtioSocketDevice`, and the control/state/disk contract in `Serve.swift`;
- `serve` K5 grammar: `--control-stdin`/`--no-repo` take no value,
  `--shutdown-timeout`/`--mode`/`--extra-disk` reject missing or invalid
  values, `--repo` and `--no-repo` are mutually exclusive, `--no-repo` removes
  the `--repo` requirement, and a missing/non-regular `--extra-disk` exits 3;
  source checks cover the `sysemble.runner=1` marker, ordered read-only extra
  disks, the stdin channel, and the K2 `state.json` fields;
- the pure `Window.swift` probe: the aspect-fit geometry table (larger,
  smaller, both aspect mismatches, full screen minus the 22-point bar, the
  half-baseline minimum), `seq` transitions and the 500 ms resize debounce,
  the width/height-bearing frame seed, pointer conversion/clamping and the
  one-second key-up guard;
- the pure `Typing.swift` probe: newline normalisation, every refusal, the
  confirmation, the key events of the whole table, the pace on a fake clock,
  stopping at every step, the reported count; and the printed key table
  against `spec/keymap/us-ascii.json`;
- the pure `TargetStorage.swift` probe (with `Support.swift`, whose errors it
  throws): which device each of the four options for a peer target's further
  disks makes, their order, and every refusal with its exit code; and the same
  refusals through the built helper, with nothing left in the state directory;
- a source assertion confines screen, activation
  and normal-app-policy calls to the open path's `presentOnScreen`;
- `codesign --verify` and the virtualization entitlement;
- `bash -n` for the shell scripts, including the Rosetta spike.

`--boot` adds an opt-in E2E smoke test (3 more checks, 167 total when it runs).
It is **skipped by default** and only runs when `engine/vm/image/build/` has a
complete E3a image and the E3a guest script exists:

```bash
bash engine/vm/macos/tests/vm_test.sh --boot --plan out/vm/plan.json
# or against another image directory:
bash engine/vm/macos/tests/vm_test.sh --boot --plan out/vm/plan.json \
  --image-dir /tmp/sysemble-m1-image
```

`--control` adds the opt-in M1-K5 real-machine suite implemented by
[`tests/control_test.py`](tests/control_test.py). It boots one 2048 MiB, 2-vCPU VM at a
time with state under `/tmp/sysemble-m1-helper-<random>/` (removed at the end)
and checks the acceptance rows 1–12 from the M1-2 task: status before/after
ready, 10 pause/resume round trips with timings and a TCP-22 frozen check,
`state.json` pause tracking, stdin close and a real parent process exiting
(3 repetitions each), a parent process being `kill -9`ed and a stdin-writer
`kill -9` (3 repetitions each), paused-close teardown, a guest unit that
ignores SIGTERM (force stop at `--shutdown-timeout 5`), the `stop` command,
read-write and `:ro` extra disks, `--mode runner` `/proc/cmdline`, `--no-repo`,
and killing the helper itself with `kill -9`; it also checks that SIGTERM and
SIGINT go through the same teardown path. T11b reads the guest's
`/proc/cmdline` through a diagnostic `init=/bin/sh` console boot (test-only
hooks above), so the no-repo marker is checkable even on an image without SSH.
On the 0.4.0 image the suite also runs the V2-V7 M1-2c checks: `--no-repo`
boot time and normal networking, closed-runner isolation (external TCP/ICMP
blocked, nft drop counter, loopback/subnet still working), the K6 static
`net` address, two read-only extra ext4 disks with known content, runner
teardown, and the K9 guest tooling. The M1-2d checks add the host-enforced
`--repo-ro` share (guest writes rejected, host tree unchanged), `--egress off`
(external TCP/ICMP/DNS blocked, nft counter grows), the two egress
combinations, and the tightened 0.4.1 runner with a second station VM on the
same bridge (DNS/active-connect/cross-VM isolation). The suite adds 125
checks; the full run on the 0.4.1 image was
`291 passed, 0 failed, 0 skipped`.

Two more cases, not in that count, run a peer target. D1 gives it two data
disks, a disc and two sticks and looks from inside the guest at the names, the
order, what is read-only and what a write does, then at the files on the host;
it also checks that `save_restore` is the framework's answer. D2 is `shutdown`:
refused while paused, otherwise answered at once, the guest powers off and the
helper exits 0. The target boots the distribution's arm64 cloud image that the
peer target checks of `tools/e2e` use, with a root login on the serial port put
in by a workspace. It is taken from the file `SYSEMBLE_VM_TARGET_IMAGE` names (a
raw image) or from `target/e2e-cache/mp/`, where those checks keep it;
otherwise a workspace fetches it, a few hundred MB, at every run.
`SYSEMBLE_VM_CONTROL_ONLY=D1,D2` runs these two alone.

The suite never runs in CI:

```bash
bash engine/vm/macos/tests/vm_test.sh --control
# or against another image directory:
bash engine/vm/macos/tests/vm_test.sh --control --image-dir /tmp/sysemble-m1-image
```

`--window` adds the opt-in offscreen window protocol suite implemented by
[`tests/window_test.py`](tests/window_test.py): it sets
`SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN=1` for every child that can open a window,
sets the action switch for the injected-event cases, boots one 2048 MiB,
2-vCPU VM at a time and never puts a window on the host screen.  It checks
acceptance rows 13–16 on the helper side plus every review-fix regression:
ready/status `window` W, all four window states, duplicate commands, `seq`,
events before their command's reply, the five-second fullscreen timeout,
late notifications and opposite-direction notifications, failures and
queued reply order, pre-ready silent size adoption, the helper-level resize,
ten open/close application-mode cycles through the internal record, menu
cleanup and close-menu/quit/‑shortcut/keys behavior, shutdown and polite
termination, screen fitting, the minimization and main-window cases, typing
from a pretended clipboard (order, refusals, sheet, every way to stop within
100 ms, the shortcut, the channel during 600 characters), shortcuts taken from
the event queue with and without the local monitor, and the same window
command on a peer target.  The geometry table is the pure probe
above.  Its run on the 0.4.1 image was
`VM helper tests: 425 passed, 0 failed, 0 skipped`. It never runs in CI:

```bash
bash engine/vm/macos/tests/vm_test.sh --window
```

The suite prints `VM helper tests: N passed, M failed, K skipped` and exits
non-zero only on failures. CI runs the default mode.

## CI

[`ci-snippet.yml`](ci-snippet.yml) is the `vm-helper` job fragment for the main
workflow (`macos-latest`, 30 min): build + ad-hoc sign, `probe --json`, static
tests. The fragment is merged into the real workflow by the P1-e3 integration
slice; this copy is the frozen reference.

GitHub-hosted macOS runners are themselves Virtualization.framework guests and
Apple does not support nested virtualization, so the CI job **never** calls
`run`. `probe --json` is expected to report `supported=false` there; build,
signature, and probe still prove V3.

## Known limits

- **The host presents the guest's picture at a bounded rate.** While the
  window is on screen it presents at most about 28–29 frames a second; while
  hidden in the placeholder it is about 14–15 frames a second. The guest can
  submit faster (50–90 times a second) without a backlog; the display path,
  not the helper, is the limit. Taking a frame while hidden is still normal.
- **A synthetic key can still get stuck if the HID state cannot be read.**
  The helper sends the missing key-up after one second only when
  `CGEventSource.keyState(.hidSystemState, key:)` says the physical key is
  not held (it leaves a really held key alone). If a host version makes that
  hardware-state query unavailable or wrong, pressing the same key once on
  the physical keyboard clears the stuck key.
- **Typing assumes a US layout in the guest.** With another layout, or with
  Caps Lock on in the guest, other characters arrive.
- **Windows do not change the guest display mode.** The window scales the
  existing picture uniformly, centres it and leaves black margins; it never
  calls a display-resolution API (`resizes` is always false). A guest that
  changes its own mode is followed after the change has been stable for
  500 ms.
- **No VM in CI.** Real boot is verified on a developer Mac (and the independent
  acceptance Mac), not on `macos-latest` runners. Do not turn the CI job into a boot
  gate.
- **arm64 guest only.** The E3a image is an arm64 Debian rootfs and the helper's
  device set has no UEFI/GRUB path. This prototype does not boot an x86_64
  kernel; with `--rosetta`, x86_64 *userland* binaries run under translation
  inside the arm64 guest (P1-e6a spike), while the P1-e2 container backend
  remains the native x86_64 path. P1-e5a's engine-in-VM path uses exactly this
  to build an x86_64 artifact (`artifact.json arch=x86_64`), but the guest
  itself is still arm64.
- **Rosetta needs the host install.** `--rosetta` exits 3 unless
  `VZLinuxRosettaDirectoryShare.availability` is `installed`; the install is a
  host-wide action (`softwareupdate --install-rosetta`) that may be blocked by
  MDM. CI runners cannot run the spike (no nested virtualization), so Rosetta
  evidence is local-only.
- **Ad-hoc entitlement only.** The binary is signed ad-hoc, not with a Developer
  ID and not notarized. Managed Macs or future OS policy may reject it. This is
  local-development signing, not a distribution mechanism.
- **No image verification.** `run` checks that the image files exist, are
  non-empty, and that `disk.img` is 512-byte aligned. It does not verify the
  manifest `sha256` values; that is `image_test.sh --verify` (E3a).
- **Guest artifacts are not bit-reproducible.** Two local runs had the same
  19,301 rootfs entries but different `rootfs.tar.gz` bytes/hashes because
  mmdebstrap embeds timestamps. The helper returns the guest's exit code and
  exports whatever the guest wrote; it does not claim reproducibility.
- **Shared filesystem semantics.** virtiofs shares sit on APFS (case-insensitive
  by default). The protocol uses ASCII filenames and the guest builds in
  `/out`, but arbitrary case-colliding paths must not be written to `/export`.
- **`--no-clone` is destructive.** The guest writes to the original image.
- **`--job` runs a host-provided script as root.** It is an explicit debug/E6b
  override, not a sandbox: the helper only requires a basename that exists in
  `--out`, and the script has the same root access as the frozen build. Do not
  pass untrusted names.
- **`--dry-run` is not a build.** It leaves `plan.json` and
  `.sysemble-vm/job.sh` in `--out` but starts no VM and produces no artifacts.
- **No snapshots, SSH, vsock, graphics, or resume.** Serial and the four
  protocol files are the entire guest interface.
- **Logs are unbounded.** `vm-serial.log` and `.sysemble-vm/log` are kept in
  full; the helper only tails them (100 guest lines, 40 serial lines on
  failures). A very chatty job can fill the host disk.
- **One VM per process.** Resource limits (CPU/memory ranges) come from
  Virtualization.framework and vary by host.
- **`--no-repo` needs a marker-aware image.** The helper attaches only the
  control share and appends `sysemble.norepo=1`; the current 0.4.1 image
  bootstrap understands it and boots without the 120 s `/work` retry (about
  5 s to ready on this host). With the older 0.3.0 image the marker was
  ignored, so the bootstrap waited 120 s and exited 1 with `state=failed`;
  that historical behavior is what T11/T11b used to record the marker through
  a diagnostic `init=/bin/sh` boot.
- **`--extra-disk` paths ending in `:ro`.** The suffix is the only supported
  mode notation, so a host file whose name literally ends in `:ro` is always
  attached read-only. The disk itself is passed through unchanged; the helper
  does not create filesystems or partition tables.
- **`--control-stdin` owns stdout.** In control mode the helper writes only JSON
  lines on stdout and ignores `SIGPIPE` on that pipe, because a died parent's
  read end must not abort the final state write. stderr is the human log.
- **A helper `kill -9` is not a clean stop.** The process and its VM disappear
  together (same process), and `state.json` is left at `state=running` with a
  dead `pid` and the preserved `boot_id`; the next run must treat that as an
  abnormal exit and expect journal replay on the disk.
