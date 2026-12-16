#!/usr/bin/env python3
"""S35: what a fallback copy of a sparse image costs.

The fallback reads a sparse image in 1 MiB blocks and skips every block
that is all zero (it seeks over it in the destination).  This is the
block-copy fallback the contract names for a filesystem that cannot clone.

The source images are made here, in a temporary directory, and removed
when done.  For 2 GiB and 6 GiB: one non-zero 1 MiB block every 64 MiB,
three copies of each size.  Prints and writes a JSON summary.
"""

import argparse
import json
import os
import statistics
import sys
import time

BLOCK = 1 << 20
STRIDE_BLOCKS = 64
REPEATS = 3
SIZES = (("2GiB", 2 << 30), ("6GiB", 6 << 30))


def allocated_bytes(path):
    st = os.stat(path)
    return st.st_size, st.st_blocks * 512


def make_sparse(path, size):
    """A sparse file: one non-zero 1 MiB block every 64 MiB."""
    block = os.urandom(BLOCK)
    blocks = size // BLOCK
    with open(path, "wb") as f:
        f.truncate(size)
        for i in range(0, blocks, STRIDE_BLOCKS):
            f.seek(i * BLOCK)
            f.write(block)
        f.flush()
        os.fsync(f.fileno())
    return len(range(0, blocks, STRIDE_BLOCKS))


def copy_sparse(src, dst):
    """Read 1 MiB blocks; seek over all-zero blocks instead of writing them."""
    zero = bytes(BLOCK)
    read_blocks = 0
    written_blocks = 0
    started = time.perf_counter_ns()
    with open(src, "rb") as s, open(dst, "wb") as d:
        while True:
            chunk = s.read(BLOCK)
            if not chunk:
                break
            read_blocks += 1
            if chunk == zero:
                d.seek(len(chunk), os.SEEK_CUR)
            else:
                d.write(chunk)
                written_blocks += 1
        d.truncate()
        d.flush()
        os.fsync(d.fileno())
    elapsed_ms = (time.perf_counter_ns() - started) / 1000000.0
    return round(elapsed_ms, 1), read_blocks, written_blocks


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", required=True)
    ap.add_argument("--out")
    args = ap.parse_args()

    os.makedirs(args.dir, exist_ok=True)
    result = {"block_bytes": BLOCK, "stride_blocks": STRIDE_BLOCKS, "repeats": REPEATS, "sizes": {}}
    for name, size in SIZES:
        src = os.path.join(args.dir, "s35-sparse-%s.src" % name)
        for path in [src] + [
            os.path.join(args.dir, "s35-sparse-%s.copy-%d" % (name, i))
            for i in range(1, REPEATS + 1)
        ]:
            if os.path.exists(path):
                os.unlink(path)
        nonzero = make_sparse(src, size)
        src_logical, src_blocks = allocated_bytes(src)
        runs = []
        written = []
        dst_allocated = []
        for i in range(1, REPEATS + 1):
            dst = os.path.join(args.dir, "s35-sparse-%s.copy-%d" % (name, i))
            elapsed_ms, read_blocks, written_blocks = copy_sparse(src, dst)
            dst_logical, dst_blocks = allocated_bytes(dst)
            if dst_logical != size:
                raise SystemExit("copy %s: size %d, expected %d" % (dst, dst_logical, size))
            if read_blocks != size // BLOCK:
                raise SystemExit("copy %s: read %d blocks" % (dst, read_blocks))
            runs.append(elapsed_ms)
            written.append(written_blocks)
            dst_allocated.append(dst_blocks)
            os.unlink(dst)
        os.unlink(src)
        result["sizes"][name] = {
            "logical_bytes": size,
            "nonzero_blocks": nonzero,
            "source_allocated_bytes": src_blocks,
            "runs_ms": runs,
            "median_ms": statistics.median(runs),
            "written_blocks": written,
            "destination_allocated_bytes": dst_allocated,
        }
        print("%s: runs %s ms, median %.1f ms, %d bytes allocated" %
              (name, runs, statistics.median(runs), src_blocks), file=sys.stderr)
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(result, f, indent=2)
        f.write("\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
