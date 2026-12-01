# s9diff — S9 spike: compare two mounted root filesystems

A standalone Rust prototype for verification item S9, answering the questions in
[`docs/experiments/2026-12-01-s9-diff.md`](../../../../docs/experiments/2026-12-01-s9-diff.md):
how long does a diff between two disk checkpoints take, is it accurate, and can the
file/account/service parts stay distribution-independent?

The program compares two **read-only mounted** root filesystems. It never modifies
either side and never opens non-regular files (FIFOs, devices, sockets).

## Build

No external crates; builds offline. Keep `CARGO_HOME` and the target directory
outside the repository (in the experiment they lived in a Docker volume):

```bash
CARGO_HOME=/work/cargo CARGO_TARGET_DIR=/work/target \
  cargo build --release --offline
```

The crate has an empty `[workspace]` table so it is not absorbed by the repository
workspace.

## Run

Mount two checkpoints read-only, without journal replay:

```bash
mount -t ext4 -o ro,noload,loop /path/before.img /mnt/before
mount -t ext4 -o ro,noload,loop /path/after.img  /mnt/after
s9diff --before /mnt/before --after /mnt/after --json out.json
```

Text summary goes to stdout (at most 40 lines; overflow is reported as a count).
`--json FILE` writes the full structured result.

Options:

| Option | Meaning |
|---|---|
| `--before DIR` / `--after DIR` | two mounted checkpoints (required) |
| `--json FILE` | write the full JSON document |
| `--exclude FILE` | replace the built-in exclusion table with a data file |
| `--no-default-excludes` | disable all exclusions (used to measure boot noise) |
| `--hash-all` | read and SHA-256 every regular file on both sides |
| `--quiet` | no text summary |
| `--content-max-bytes N` | cap for config-file content diff (default 65536) |
| `--max-diff-lines N` | cap for diff lines per file (default 60) |

## How it works

1. **Parallel walk** of both trees with `read_dir`/`lstat` (one thread per
   checkpoint). Collects type, mode, uid, gid, size, mtime/ctime with nanoseconds,
   nlink, inode, symlink target, xattrs and decoded file capabilities.
2. **Merge compare** of the two sorted entry lists. Directories are only compared
   for mode/uid/gid (entry mtime is noise); directory add/remove is implied by
   their contents and not reported.
3. **Conditional digest**: SHA-256 is computed only when size, mtime or ctime
   differs (or with `--hash-all`). ctime is the free tamper detector for content
   changes whose size and mtime were restored; it is also recorded in the JSON
   `trigger` field.
4. **Category adapters**, each optional and skipped with a reason when absent:
   * packages: dpkg (status + `/var/lib/dpkg/info/*.list`), apk
     (`/lib/apk/db/installed`), pacman (`/var/lib/pacman/local`); rpm is detected
     but not implemented;
   * services: systemd `.wants`/`.requires` symlinks and OpenRC
     `/etc/runlevels/*`;
   * accounts: `/etc/passwd`, `group`, `shadow`, `gshadow`, `subuid`, `subgid`.
5. **Folding**: files owned by changed packages are removed from the file list;
   package-database state, account files and service enablement links are
   represented by their category instead of being duplicated. Post-install
   symlinks (e.g. update-alternatives) are folded when their target chain ends at
   a file owned by a changed package.
6. **Bounded content diff** for text files under `/etc`, `/usr/local/etc` and
   `/boot` (line LCS, capped lines/bytes).

## Default exclusions

[`excludes/default.txt`](excludes/default.txt) is data, compiled in as a fallback
via `include_str!`. It covers pseudo filesystems, runtime/temp directories, logs,
package-manager caches/indexes, systemd first-boot identity/timers, and shell
history. The package database, account files and `/etc` are deliberately **not**
excluded.

## Accuracy check

```bash
python3 check_accuracy.py samples   # 35 assertions over all six scenarios
```

## Layout

| Path | Content |
|---|---|
| `src/` | program (11 modules, std only) |
| `excludes/default.txt` | default exclusion table |
| `samples/` | actual JSON/text outputs for all scenarios |
| `measurements/` | raw per-run timings and the summary CSV |
| `image-prep/` | image-preparation scripts used for the six scenarios |
| `check_accuracy.py` | 35 assertions against the recorded standard answers |

## Known limits

Ext4 only in this spike; no real boot; rpm unimplemented; package upgrades and
non-ext4 filesystems untested. See §7 of the experiment report for the full list.
