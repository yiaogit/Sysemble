# Sysemble VM payload bundle and macOS app (P1-e5c)

This directory owns the two build steps that turn the P1-e5 image v2 into a
runnable `Sysemble.app`:

- **`build-bundle.sh`** copies the VM image artifacts, compresses the 12 GiB
  sparse root disk with zstd, and freezes sizes/sha256 in `bundle.json`.
- **`own-images.sh`** puts the images of the checker and the reader into an app,
  the two machines that the runtime starts for work of its own: sealed verdicts
  and the look at a disk. Build them first with
  `engine/vm/checker/build-checker.sh` and `engine/vm/reader/build-reader.sh`;
  an app is not packaged without them.
- **`package-macos.sh`** assembles the app by hand (no `tauri-cli`), signs the
  helper and then the app, and verifies the result.

The generated `build/` and `dist/` directories are ignored by
[`.gitignore`](.gitignore) and are never committed.

## Layout

```
engine/vm/bundle/
  build-bundle.sh
  package-macos.sh
  tests/bundle_test.sh
  README.md
  build/                      # generated; ignored
    sysemble-vm.json          # image v2 manifest (copied)
    disk.img.zst              # 12 GiB sparse disk, zstd -19
    vmlinuz
    initrd.img
    engine-image.tar          # amd64 OCI archive (~114 MiB); not with an amd64 image
    bundle.json               # frozen size/sha256/version manifest
  dist/                       # generated; ignored (the packager now defaults to
                              # apps/desktop/dist)
    Sysemble.app/
      Contents/
        Info.plist
        MacOS/Sysemble                 # Tauri desktop release binary
        Helpers/sysemble               # command-line release binary
        Helpers/sysemble-verify        # checks exported evidence, by itself
        Helpers/sysemble-vm            # VZ helper + virtualization entitlement
        Resources/sysemble-guest       # guest tool (target/guest/aarch64)
        Resources/skills/sysemble/SKILL.md
        Resources/engine-vm/           # build/ payload, byte-for-byte
        Resources/images/              # the checker and the reader, each in a
                                       # directory with its version
```

## Prerequisites

- macOS arm64 (the VZ helper is arm64; the app is assembled for this Mac).
- `bash` 3.2+, `python3` (writes/verifies `bundle.json`), `shasum`.
- `zstd` (`brew install zstd`) **or** a running Docker with network access for
  the `alpine:3.20` streaming fallback.
- Xcode Command Line Tools: `codesign`, `plutil`, `file`, `xattr`.
- For `--build`: a Rust toolchain. When `cargo` is not on `PATH`, the script
  falls back to `<repo>/.tools/{cargo,rustup}` or a sibling workspace
  `.tools` directory (the layout used by this checkout).
- A signed helper at `engine/vm/macos/.build/release/sysemble-vm` (build it
  with `bash engine/vm/macos/build.sh`).
- `target/guest/aarch64/sysemble-guest` (build it with `bash tools/build-guest.sh`).
- The entry skill at `skills/sysemble/SKILL.md`.
- Release binaries: `cargo build --release -p sysemble-cli` and the desktop
  crate (or pass `--build`).

## Build the bundle

```bash
bash engine/vm/bundle/build-bundle.sh
bash engine/vm/bundle/build-bundle.sh --verify engine/vm/bundle/build
```

Defaults: `--image-dir engine/vm/image/build`,
`--engine-image engine/image/build/engine-image.tar`,
`--out engine/vm/bundle/build`, `--app-min-version 0.0.1`.

The engine archive is for builds in the machine, which is a mode of macOS. An
image for amd64 is for Linux, so its payload is made without the archive and is
refused with it; one for arm64 is refused without it.

Measured on macOS 26.6.2 arm64 (zstd 1.5.7, single worker):

| File | Size |
|---|---:|
| `disk.img` (sparse logical) | 12,884,901,888 B (12.0 GiB) |
| `disk.img.zst` | 246,542,701 B (235.1 MiB, 1.9% of logical) |
| `vmlinuz` | 37,797,824 B (36.0 MiB) |
| `initrd.img` | 36,024,231 B (34.4 MiB) |
| `engine-image.tar` | 119,632,384 B (114.1 MiB) |
| `bundle.json` | 1,082 B |
| **bundle total** | **439,999,159 B (419.6 MiB)** |

Compression took **143 s**. Two independent builds produced the same
`disk.img.zst` size and sha256, so the single-worker recipe is reproducible on
this host/zstd version. The build checks the kernel/initrd/engine archive
against their source manifests before writing `bundle.json`, and removes a
stale `bundle.json` first so an interrupted rebuild cannot look valid.

`bundle.json` freezes:

```json
{
  "schema": 1,
  "vm_version": "0.2.0",
  "app_min_version": "0.0.1",
  "engine_image_ref": "sysemble-engine:0.1.0",
  "engine_image_sha256": "28e83bf1...",
  "installed": {
    "disk_size_bytes": 12884901888,
    "disk_sha256": "5154b47b..."
  },
  "files": {
    "sysemble-vm.json": { "sha256": "...", "size_bytes": 937 },
    "disk.img.zst": { "sha256": "...", "size_bytes": 246542701 },
    "vmlinuz": { "sha256": "...", "size_bytes": 37797824 },
    "initrd.img": { "sha256": "...", "size_bytes": 36024231 },
    "engine-image.tar": { "sha256": "...", "size_bytes": 119632384 }
  }
}
```

`engine_image_ref`/`engine_image_sha256` are present because
`engine/image/build/engine-image.json` existed; verification cross-checks
them. `--verify` recomputes every file's size and sha256, checks
`installed.disk_sha256` against `sysemble-vm.json`, checks `vm_version`, and
rejects stray visible files in the bundle directory. It exits 1 with a
readable `FAIL:` line on any mismatch.

### Compression and reproducibility

The disk is compressed with `zstd -19 -T1` (one worker) so the recorded
sha256 is stable for the same input and zstd version. Multi-threaded zstd
output is not deterministic. Different zstd releases may also produce
different bytes; `bundle.json` is the source of truth for a given build.
When host `zstd` is absent, the script streams the sparse file through
`docker run ... alpine:3.20`, adding zstd in the container; the 12 GiB file is
never copied uncompressed to a temporary file.

## Package the app

```bash
# Reuse the existing release binary:
bash engine/vm/bundle/package-macos.sh --out engine/vm/bundle/dist

# Rebuild the desktop crate first, then assemble:
bash engine/vm/bundle/package-macos.sh --build --out engine/vm/bundle/dist
```

Defaults: `--bundle engine/vm/bundle/build`,
`--out apps/desktop/dist`,
`--identity "$SYSEMBLE_CODESIGN_IDENTITY"` or `-` (ad-hoc).

The script verifies the payload bundle, checks `app_min_version` against the
app version (`version` in `apps/desktop/src-tauri/tauri.conf.json`), copies the
cargo binary to `Contents/MacOS/sysemble`, writes `Info.plist`
(`tech.sysemble.desktop`, `LSMinimumSystemVersion 14.0`,
`NSHighResolutionCapable`), copies the payload to
`Contents/Resources/engine-vm/`, and signs inside-out:

1. `Contents/Helpers/sysemble` (the command line) and `Contents/Helpers/sysemble-verify`
2. `Contents/Helpers/sysemble-vm` with
   `--entitlements engine/vm/macos/sysemble-vm.entitlements --options runtime --timestamp`
3. `Sysemble.app` with `--options runtime --timestamp`

`--deep` is never used for signing (only `codesign --verify --deep --strict`).
Ad-hoc signing may reject `--timestamp` on some macOS releases; the script
then retries once without it and prints the downgrade. A Developer ID identity
is never silently downgraded.

Measured app size for the M1-13 image: **511.9 MiB** (`du -sk`). Breakdown:

| Component | Size |
|---|---:|
| `Contents/Resources/engine-vm/` | 492.3 MiB payload |
| `Contents/MacOS/Sysemble` | 16,051,184 B (15.3 MiB) |
| `Contents/Helpers/sysemble` | 2,817,840 B (2.7 MiB) |
| `Contents/Helpers/sysemble-vm` | 408,256 B (398.7 KiB) |
| `Contents/Resources/sysemble-guest` | 1,183,920 B (1.1 MiB) |

## Verify the app

```bash
bash engine/vm/bundle/package-macos.sh --verify engine/vm/bundle/dist/Sysemble.app
```

The verifier checks:

- `codesign --verify --deep --strict --verbose=2`
- helper entitlement contains `com.apple.security.virtualization`
- `Info.plist` executable/identifier/minimum-version/high-resolution keys
- `Contents/Resources/engine-vm/` contains all six payload files and passes
  `build-bundle.sh --verify` (every recorded sha256/size)
- the bundled command line prints the skill markers and `version`
- the bundled helper's `probe --json` reports `supported=true, entitled=true`
- main binary and helper are executable arm64 Mach-O files
- app size is printed

It also runs `spctl --assess` and reports a rejection as a **warning**, because
an ad-hoc, non-notarized app is expected to be rejected. Probe the helper
directly (it should report `supported=true`, `entitled=true`,
`rosetta=installed`):

```bash
engine/vm/bundle/dist/Sysemble.app/Contents/Helpers/sysemble-vm probe --json
```

The GUI is deliberately not launched by these scripts; a human should run the
app from Finder/`open` on a real desktop session.

## The Linux package

```bash
bash engine/vm/bundle/package-linux.sh --build --out target/linux/tree
bash engine/vm/bundle/pack-linux.sh arch target/linux/tree target/linux   # or deb
```

What is in the tree stands at the top of `package-linux.sh`, and why in
[design 0037 §6.4](../../../docs/design/0037-linux-host.md). Beside the app, the
command line and the helper the package has `sysemble-verify`, which checks
exported evidence and needs none of the others:
[how to use it alone](../../../crates/sysemble-verify/README.md).
`tests/linux_package_test.sh` installs a package in a clean container, runs what
is in it and takes it off again; CI does that for Debian 13 and Arch.

## Tests

```bash
bash engine/vm/bundle/tests/bundle_test.sh
bash engine/vm/bundle/tests/bundle_test.sh --skip-build   # verify existing bundle only
```

Measured result: **34 passed, 0 failed, 0 skipped** (199.4 s wall on a clean
run, including the 169 s rebuild and a 30 s streaming decompression check).

The default suite runs static checks (`bash -n`, `--help`, unknown-option exit
2, missing-`--verify` failures, synthetic bad `bundle.json`, `.gitignore`,
signing flags) and then builds the real bundle, verifies it, checks the exact
file set, compares `bundle.json` against the manifest and actual files, and
streams `zstd -dc disk.img.zst | shasum -a 256` to prove the decompressed
12 GiB disk matches `installed.disk_sha256` without writing a temporary image.

## Gatekeeper, ad-hoc signing, and notarization

There is **no Apple Developer ID** in this phase. The default output is
ad-hoc-signed and **not notarized**:

- On the Mac that built it, the app runs normally.
- If the `.app` is zipped/copied to another Mac, Gatekeeper quarantines it.
  The user must right-click → **Open** (or run
  `xattr -dr com.apple.quarantine /path/to/Sysemble.app`) once.
- `spctl --assess` rejects it; this is expected and is reported as a warning
  by `--verify`, not a failure.
- Distribution to other users remains blocked until an Apple Developer ID
  Application certificate is available and the app is signed + notarized.
  Set `SYSEMBLE_CODESIGN_IDENTITY` (or `--identity`) to switch the signing
  identity; notarization/stapling is a separate future pipeline.

The helper needs `com.apple.security.virtualization` even under ad-hoc
signing; MDM/SIP policy can still deny it, in which case `probe` reports
`entitled=false` and the desktop falls back to another engine backend.

## Scope

This directory only builds the payload bundle and the manually assembled
`.app`. It does not implement the first-run installer, Tauri IPC/UI, or
notarization. The Tauri bundle config is intentionally left untouched; this
path exists so P1-e5 can ship a working app without `tauri-cli` while the
installer/bundler integration is developed separately.
