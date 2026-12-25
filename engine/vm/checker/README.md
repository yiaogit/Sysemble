# The checker machine's image (`sysemble-checker`)

The second, minimal machine of a sealed verdict on a peer target
(`docs/plan/MP2b-contract.md`). It holds the SSH client that does `copy`,
`assert exec` and `assert file_sha256`, and makes the looks from outside
(`assert probe`, `docs/design/0035-assert-probe.md`), so that neither the host nor a
workspace speaks SSH to what is being judged. The runtime starts a new one for
every verdict that has one of those steps and throws it away after it.

| File | What it is |
| --- | --- |
| `build-checker.sh` | builds the image in a container; `--verify <dir>` checks one that is there |
| `in-container-build.sh` | the build itself, run in the container |
| `init` | the machine's whole user space besides `sysemble-guest target checker` |
| `version` | the version the runtime asks for (`IMAGE_VERSION` in `target/peer/checker/image.rs`; a test keeps the two equal) |
| `tests/checker_test.sh` | static checks; no container, no network |

## Building

The image has the architecture of the host it is built on: arm64 on Apple
Silicon and arm64 Linux, amd64 on x86_64 Linux. The runtime takes only one that
fits its host. Needs Docker (on Linux `docker` may be podman's, without root),
the network (Debian packages of the build only), and two things built before:

```sh
bash engine/vm/image/build-image.sh       # the workspace image: kernel, modules, ssh and its libraries
bash tools/build-guest.sh                 # sysemble-guest, static, from this source (--arch x86_64 there)
bash engine/vm/checker/build-checker.sh   # -> engine/vm/checker/build/{checker.img,sysemble-checker.json}
```

The same inputs and the same Debian packages give the same bytes
(`SOURCE_DATE_EPOCH`, 0 unless set). Build it again after a change to
`crates/sysemble-guest/src/target/{checker,outside,reach}.rs`; raise `version` (and
`IMAGE_VERSION`) when the runtime has to have the new one.

## Where the runtime looks

The directory of its configuration, `SYSEMBLE_CHECKER_IMAGE_DIR`,
`$SYSEMBLE_HOME/images/sysemble-checker-<version>`, the app's
`Resources/images/sysemble-checker-<version>`, `engine/vm/checker/build` below
the current directory; the first with a manifest that fits is used. The disk
is taken into the artifact store and has to have the manifest's SHA-256.
Packing it into the app is not done yet.

## What is in it

A raw disk with one EFI system partition, and in it one file: the workspace
image's kernel, an initial memory disk and the command line
(`EFI/BOOT/BOOTAA64.EFI`, `BOOTX64.EFI` on amd64). The memory disk: a static busybox, `ssh` with the
libraries it names, `sysemble-guest`, `init`, the virtio drivers the kernel
does not have built in. Version 1.1.0 (protocol 2)
added the looks from outside; they need no tool the image did not have. No
`sshd`, no login, no package manager, no root file
system on disk. What a verdict needs (the login, the commands, the files to
copy in) is appended to the verdict's own copy of the disk, never to this
image.
