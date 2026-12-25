#!/usr/bin/env python3
"""On the host (the MV segment, R619): how often the picture of a workspace
changes, as `env.frame` shows it to the user.

    mv-frame-rate.py <user door> <env> <seconds> <askers>

ASKERS connections ask for the picture one request after another for SECONDS
seconds. Prints `{"changes": C, "answers": A, "errors": E}`, C and A per
second: C counts the times that a picture differs from the one taken before
it. C cannot be larger than A, so a small C beside a small A says that the
pictures could not be asked for fast enough, not that the screen was slow."""
import json
import socket
import sys
import threading
import time


def ask(door, env):
    stream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    stream.settimeout(10)
    try:
        stream.connect(door)
        request = {
            "v": 11,
            "id": "rate",
            "method": "env.frame",
            "params": {"env": env, "region": "0,0,16,16"},
            "client": {"cli": "runtime-real", "session": "mv", "agent": "runtime-real", "cwd": "/tmp", "actor": "user"},
        }
        stream.sendall((json.dumps(request) + "\n").encode())
        with stream.makefile("r", encoding="utf-8") as reader:
            for line in reader:
                frame = json.loads(line)
                if "result" in frame:
                    whole = frame["result"]["frame"]
                    return whole["taken_at"], whole["digest"]
                if "error" in frame:
                    return None
    except (OSError, ValueError, KeyError):
        return None
    finally:
        stream.close()
    return None


def changes_of(seen):
    """The number of changes in (taken_at, digest) pairs, in order of time."""
    digests = [digest for _taken_at, digest in sorted(set(seen))]
    return sum(1 for before, after in zip(digests, digests[1:]) if before != after)


def main():
    door, env, seconds, askers = sys.argv[1], sys.argv[2], float(sys.argv[3]), int(sys.argv[4])
    seen, errors = [], []
    end = time.monotonic() + seconds

    def work():
        while time.monotonic() < end:
            answer = ask(door, env)
            if answer is None:
                errors.append(1)
                time.sleep(0.05)
            else:
                seen.append(answer)

    threads = [threading.Thread(target=work) for _ in range(askers)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    print(json.dumps({
        "changes": round(changes_of(seen) / seconds, 1),
        "answers": round(len(seen) / seconds, 1),
        "errors": len(errors),
    }))
    return 0


if __name__ == "__main__":
    sys.exit(main())
