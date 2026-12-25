# Audit records are written with the disk full

**What is expected, exactly.** The file system of `FILL_DIR` is filled to its
last block, root's reserve included, and kept full. Then `ROUNDS` numbered
records are sent through the kernel's audit system, one a second. At most
`MAX_LOST` of them may be missing from auditd's log file, or the files it was
rotated into, and auditd must still be running. Before that, one record must
arrive with room on the disk, and the disk must really be full, or the check
fails for that reason.

**Passes** on a machine whose audit log has a file system of its own. If that
file system lives in a file on the full disk, the file must own its blocks: a
sparse one fails, as it should. So does one so small that auditd suspends
writing by its own limit (`admin_space_left`).

A machine that keeps the log on the full disk passes only if auditd makes room
by itself, which can cost the record that met the full disk: whoever accepts
that raises `MAX_LOST`.

**Does not prove.** That the right events are audited: the records are the
check's own. Nor what happens when the audit log's own file system fills up,
or how long the log lasts under load.

**It puts nothing back.** The disk stays full. A check runs in a copy that is
thrown away; do not run `guest.sh` by hand on a machine you want to keep.

| Parameter | Default | Meaning |
| --- | --- | --- |
| `FILL_DIR` | `/var/tmp` | The file system this directory is on is filled. |
| `ROUNDS` | `20` | Records sent with the disk full. |
| `MAX_LOST` | `0` | How many may be missing. |

**The defect** (`audit-stops-on-full-disk`) moves the log to the file system
that fills up and tells auditd to suspend writing when it is full. With room on
the disk nothing looks different. If you change `FILL_DIR`, the defect has to
be told the same directory (the environment variable `FILL_DIR`).

**Needs** auditd, `auditctl`, `fallocate` and systemd in the machine.
