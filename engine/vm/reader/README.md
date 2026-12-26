# The disk reader's image (`sysemble-reader`)

The machine that looks at the disk of a system from outside
(`docs/plan/AU-contract.md`). The runtime starts a new one for every look and
throws it away after it. It has no network card, no login and no root file
system anybody can write to; it never executes anything of the system it looks
at.

| File | What it is |
| --- | --- |
| `build-reader.sh` | builds the image in a container; `--verify <dir>` checks one that is there |
| `in-container-build.sh` | the build itself, run in the container |
| `add-openscap.sh` | its second half with `--with-openscap` |
| `drivers.py` | which of the kernel's drivers are loaded, and in which order |
| `init` | the machine's first program: drivers, one look, the end |
| `version` | the version the runtime asks for |
| `tests/reader_test.sh` | static checks; no container, no network |
| `tests/try-in-qemu.sh` | starts the image on a disk in QEMU and prints the answer; a trial, not part of the product |
| `tests/exchange.py` | writes a job and reads an answer, for that trial |
| `tests/base-from-packages.sh` | makes what the build needs of a workspace image out of a distribution's kernel packages, for a trial without one |

## Building

The image has the architecture of the host it is built on: arm64 on Apple
Silicon and arm64 Linux, amd64 on x86_64 Linux. Needs Docker (on Linux `docker`
may be podman's), the network (for the build only), and two things built
before:

```sh
bash engine/vm/image/build-image.sh       # the workspace image: kernel and drivers
bash tools/build-guest.sh                 # sysemble-guest, static, from this source (--arch x86_64 there)
bash engine/vm/reader/build-reader.sh     # -> engine/vm/reader/build/{reader.img,sysemble-reader.json}
bash engine/vm/reader/build-reader.sh --with-openscap   # the same with OpenSCAP: 35 MiB more, about a minute longer
```

The two archives of OpenSCAP (226 MB) are kept in `engine/vm/reader/downloads`.
The same inputs and the same Debian packages give the same bytes
(`SOURCE_DATE_EPOCH`, 0 unless set). Build it again after a change to
`crates/sysemble-guest/src/disk` or `crates/sysemble-audit`; raise `version`
when the runtime has to have the new one.

## What happens in it

Three disks: `/dev/vda`, a copy of the image; `/dev/vdb`, the disk to look at;
`/dev/vdc`, the exchange disk (`crates/sysemble-audit/src/job.rs`: the job in
its first 16 MiB, the answer behind it). `init` loads the drivers, mounts the
image's second partition as the root and runs

```sh
sysemble-guest disk read --judged /dev/vdb --exchange /dev/vdc
```

once; then the machine ends. The tool

1. writes "the reader did not come to an end" as the answer. That is what is
   found if the disk brings the kernel down. After a panic the machine starts
   again, finds that answer and ends;
2. reads the partition table of `/dev/vdb` (GPT, also by its second copy; MBR
   with logical partitions) or finds one file system on the bare disk, and
   mounts what the manifest lists under `filesystems`: read-only, no device
   files, no setuid, **nothing executable**. The root is the first partition
   with an `/etc/passwd` or a first program, or the one the declaration names.
   Everything the system itself mounts when it starts is put in its place, as
   its fstab, its mount units and the `mount` commands of its start scripts say
   it: other partitions, bind mounts, overlays, and the partitions systemd
   finds by their purpose. What was mounted may say more (units on a `/usr` of
   its own), so it is asked again until nothing new comes. Whose the files on a
   vfat are is said there, too;
3. holds the rules of `sysemble-audit` against it, lays a writable layer in
   memory over it, plants a defect for each rule there and runs them again;
4. runs OpenSCAP, if the job asks for it and the image has it;
5. replaces the answer with the report. Instead of a report there is
   `error.json` with one sentence.

What it prints goes to the console (`hvc0`), for a person.

**The judged disk is a copy the runtime made for this look, and it is written
to:** when a file system was not unmounted cleanly, its last changes stand in
its journal and not yet in their place, and the kernel puts them there when it
mounts it. That is what the system itself finds at its next start; without it
the rules would pass over a tree that nobody will ever run. The snapshot of a
running system always is such a disk.

**What is looked at has to be what the system finds when it starts.** If a
journal cannot be replayed, or the system mounts something over files that were
looked at and that cannot be followed (it is on another disk, or encrypted), the
files are looked at as they are, the report's first limit says why, and what
would be a `pass` is `not_answered`.

## OpenSCAP, when it is in the image

It is an extra beside the rules, for the systems the SCAP Security Guide is
written for: Debian 12 and 13, Ubuntu 22.04 and 24.04, RHEL 9 and 10, Fedora,
openSUSE, OpenEmbedded. For any other the report says that there are no rules
for it. The manifest then has `openscap` (the program's version) and `content`
(version, and each file with its SHA-256, the systems it is for and its
profiles). Without it both are absent, and a job that asks for OpenSCAP gets a
report that says so.

* The program is built from its release (1.4.6, SHA-256 in `add-openscap.sh`)
  instead of taken from the distribution: 1.3 crashes when it reads the package
  list of a Debian that is not running, and this one is built **without the
  engine for script checks**. Those scripts would look at the reader itself.
  Rules that exist only as a script are `not_answered`.
* The rules are the files of the release (0.1.83), unchanged; their licence
  (BSD-3-Clause) is beside them in the image. OpenSCAP is LGPL-2.1; its source
  is the archive the script names.
* The scanner looks at a mounted root as `oscap-chroot` does. It then asks
  `<root>/proc/mounts` which file systems there are, finds nothing, and passes
  every rule that looks through all of them without having looked. The reader
  puts the list there: that of a process whose root is the judged one and in
  whose view each file system has the options of the system's own fstab.
* Rules also ask for processes, kernel settings in force, the state of
  services. None of that is on a disk, and "nothing found" is a pass for one
  rule and a failure for the next. The reader works each definition out again
  with those tests left open; a result that hangs on one is `not_answered`.
  `openscap/results.txt` and the ARF have what OpenSCAP itself said.

## Trying it without a Mac

```sh
bash engine/vm/reader/tests/base-from-packages.sh /tmp/base linux-image-*.deb linux-modules-*.deb
sudo bash engine/vm/reader/in-container-build.sh --base /tmp/base --guest <static sysemble-guest> --out /tmp/image
bash engine/vm/reader/tests/try-in-qemu.sh /tmp/image/reader.img disk.raw
```

Under emulation a look takes about ten seconds, most of it the machine's start.

## Where the runtime looks

The directory of its configuration, `SYSEMBLE_READER_IMAGE_DIR`,
`$SYSEMBLE_HOME/images/sysemble-reader-<version>`, the app's
`Resources/images/sysemble-reader-<version>`, `engine/vm/reader/build` below the
current directory; the first with a manifest that fits is used, and its disk
has to have the manifest's SHA-256.

## What it does not look at

LVM, RAID, encrypted partitions, a system that is only in an initial memory
disk, partitions and subvolumes the system does not mount (the report says
which), and what is only there while the system runs. A file system made to
break the kernel that mounts it can break this machine; it reaches nothing
else, and that one answer is not to be trusted.
