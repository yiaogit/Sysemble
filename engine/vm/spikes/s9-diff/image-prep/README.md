# Image preparation scripts (S9)

These are the exact scripts used to build the six image pairs in the privileged
lab container (`debian:trixie`, arm64, Docker Desktop). They assume:

- the host directory `/tmp/sysemble-spike-s9/` is bind-mounted at `/host`;
- the pristine `disk.img` copy is at `/host/host/base.img`, copied into the
  container volume as `/work/base.img`;
- the container is privileged (loop devices, `mknod`, `setcap`, `setfattr`);
- network access is available for `apt-get` and `apk`.

| Script | Purpose |
|---|---|
| `prep-images.sh` | small change (tree + hand edits), large change (63 packages), simulated boot noise |
| `mutate-boot.py` | the files a boot/shutdown cycle writes, used by `prep-images.sh` |
| `prep-extra.sh` | Alpine 3.20.10 (apk + OpenRC), BusyBox minimal system, edge cases |
| `timing.sh` | 5 cold + 5 hot runs per group, `drop_caches` before each cold run |

They are preserved for reproducibility, not as a supported product build path.
The images themselves were deleted at the end of the experiment.
