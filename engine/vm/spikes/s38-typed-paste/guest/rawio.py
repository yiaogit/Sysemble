#!/usr/bin/env python3
"""S38 guest reader: read the terminal in raw mode and put every byte in a file.

The program does not echo anything.  It turns off the terminal line discipline
(ICANON, ECHO, ISIG, IEXTEN, IXON, ICRNL), records the old and new termios
values, then reads and appends each chunk to --out without buffering.  It
stays alive until the host creates --stop-file or sends a signal.

Only the temporary experiment disk is involved.  Run, for example:
  python3 rawio.py --device /dev/tty1 --out /mnt/s38/out/received.raw \
    --ready /mnt/s38/out/reader.ready --stop-file /mnt/s38/out/reader.stop \
    --done /mnt/s38/out/reader.done --meta /mnt/s38/out/reader.meta.json
"""
import argparse
import errno
import json
import os
import select
import signal
import sys
import termios
import time
import tty


def jsonable(value):
    if isinstance(value, (bytes, bytearray)):
        return list(value)
    if isinstance(value, (list, tuple)):
        return [jsonable(item) for item in value]
    return value


def put_json(path, data):
    if not path:
        return
    temporary = path + ".tmp-%d" % os.getpid()
    with open(temporary, "w", encoding="utf-8") as handle:
        json.dump(data, handle, ensure_ascii=False, separators=(",", ":"), sort_keys=True)
        handle.write("\n")
    os.replace(temporary, path)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--device", help="terminal device path; omitted means stdin (fd 0)")
    parser.add_argument("--out", required=True)
    parser.add_argument("--ready", required=True)
    parser.add_argument("--stop-file", required=True)
    parser.add_argument("--done", required=True)
    parser.add_argument("--meta", required=True)
    parser.add_argument("--arrivals", help="append JSON lines with time and hex of each read")
    args = parser.parse_args()

    for path in (args.out, args.ready, args.done, args.meta, args.arrivals):
        if path and os.path.exists(path):
            os.unlink(path)

    fd = os.open(args.device, os.O_RDONLY | os.O_NOCTTY) if args.device else sys.stdin.fileno()
    is_tty = os.isatty(fd)
    before = termios.tcgetattr(fd) if is_tty else None
    after = None
    started = time.time_ns()
    started_monotonic = time.monotonic_ns()
    state = {"stopped": False}

    def on_signal(signum, frame):
        state["stopped"] = True

    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, on_signal)

    if is_tty:
        # tty.setraw changes all the input flags needed for a raw byte stream.
        tty.setraw(fd, termios.TCSANOW)
        after = termios.tcgetattr(fd)

    out_fd = os.open(args.out, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o644)
    put_json(args.ready, {
        "pid": os.getpid(), "unix_ns": started, "monotonic_ns": started_monotonic,
        "device": args.device or "fd0", "isatty": is_tty,
    })

    chunks = 0
    total = 0
    error = None
    try:
        while not state["stopped"]:
            if os.path.exists(args.stop_file):
                break
            try:
                ready, _, _ = select.select([fd], [], [], 0.05)
            except InterruptedError:
                continue
            if not ready:
                continue
            try:
                chunk = os.read(fd, 65536)
            except OSError as exc:
                if exc.errno in (errno.EIO, errno.EBADF):
                    break
                error = repr(exc)
                break
            if not chunk:
                break
            view = memoryview(chunk)
            while view:
                written = os.write(out_fd, view)
                view = view[written:]
            now = time.time_ns()
            if args.arrivals:
                with open(args.arrivals, "a", encoding="utf-8") as handle:
                    handle.write(json.dumps({
                        "unix_ns": now,
                        "monotonic_ns": time.monotonic_ns() - started_monotonic,
                        "n": len(chunk), "hex": chunk.hex(),
                    }, separators=(",", ":")) + "\n")
            chunks += 1
            total += len(chunk)
    finally:
        try:
            os.close(out_fd)
        except OSError:
            pass
        restored = None
        restore_error = None
        if is_tty and before is not None:
            try:
                termios.tcsetattr(fd, termios.TCSANOW, before)
                restored = jsonable(termios.tcgetattr(fd))
            except OSError as exc:
                restore_error = repr(exc)
        try:
            os.close(fd)
        except OSError:
            pass
        finished = time.time_ns()
        meta = {
            "pid": os.getpid(), "device": args.device or "fd0", "isatty": is_tty,
            "started_unix_ns": started, "finished_unix_ns": finished,
            "started_monotonic_ns": started_monotonic,
            "duration_ms": (finished - started) / 1e6,
            "bytes": total, "chunks": chunks, "error": error,
            "termios_before": jsonable(before) if before is not None else None,
            "termios_raw": jsonable(after) if after is not None else None,
            "termios_restored": restored,
            "termios_restore_error": restore_error,
        }
        put_json(args.meta, meta)
        put_json(args.done, {"unix_ns": finished, "bytes": total, "chunks": chunks})


if __name__ == "__main__":
    main()
