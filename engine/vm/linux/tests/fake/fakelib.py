"""What the pretend programs share: the record they leave for the tests, the
scenario they play, and QEMU's option syntax."""

import json
import os
import signal
import struct
import sys
import threading
import time

DIRECTORY = os.environ.get("SYSEMBLE_FAKE_DIR", "")

# Nothing a test forgot may live longer than this.
LIFETIME_SECONDS = 300


def scenario():
    """The keys are listed in ../README.md; a misspelt one must not pass for a
    test that found nothing wrong."""
    known = {
        "ready_ms", "failed", "ip", "power", "power_ms", "button_before_ready",
        "crash_ms", "crash", "poweroff_ms", "reboot_ms", "start_error", "display_ms",
        "ports_taken", "monitor", "qmp_delay_ms", "stop_event_delay_ms",
        "refuse", "stuck", "version", "virtiofsd", "passt", "window",
    }
    text = os.environ.get("SYSEMBLE_FAKE_SCENARIO", "")
    values = json.loads(text) if text else {}
    unknown = sorted(set(values) - known)
    if unknown:
        sys.exit("pretend program: unknown scenario key(s): " + ", ".join(unknown))
    return values


def inherited():
    """The descriptors this process was started with, by number."""
    found = {}
    for name in os.listdir("/proc/self/fd"):
        try:
            target = os.readlink("/proc/self/fd/" + name)
        except OSError:
            continue  # the descriptor of the listing itself
        if target != "/proc/%d/fd" % os.getpid():
            found[name] = target
    return found


def parent_death_signal():
    import ctypes  # not above: where its libffi keeps a file open, `inherited` would list it
    number = ctypes.c_int(0)
    ctypes.CDLL(None).prctl(2, ctypes.byref(number))  # PR_GET_PDEATHSIG
    return number.value


def set_parent_death_signal(number):
    import ctypes
    ctypes.CDLL(None).prctl(1, number)  # PR_SET_PDEATHSIG


class Record:
    """`<name>-<pid>.json` in SYSEMBLE_FAKE_DIR says how the program was
    started, `<name>-<pid>.events` what happened, one JSON object per line.
    Times are CLOCK_MONOTONIC, so a test can compare them with its own."""

    def __init__(self, name):
        self.values = {
            "name": name,
            "pid": os.getpid(),
            "ppid": os.getppid(),
            "argv": sys.argv[1:],
            "fds": inherited(),
            "death_signal": parent_death_signal(),
            "started": time.monotonic(),
        }
        self.path = os.path.join(DIRECTORY, "%s-%d.json" % (name, os.getpid()))
        self.lock = threading.Lock()

    def save(self, **values):
        with self.lock:
            self.values.update(values)
            if DIRECTORY:
                temporary = self.path + ".tmp"
                with open(temporary, "w", encoding="utf-8") as handle:
                    json.dump(self.values, handle, ensure_ascii=False)
                os.replace(temporary, self.path)

    def event(self, what, **values):
        if DIRECTORY:
            line = json.dumps({"t": time.monotonic(), "what": what, **values})
            with open(self.path[:-5] + ".events", "a", encoding="utf-8") as handle:
                handle.write(line + "\n")


def first_times(name, count):
    """True for the first `count` calls of a test, in whatever process."""
    for number in range(count if DIRECTORY else 0):
        try:
            os.close(os.open(os.path.join(DIRECTORY, ".%s-%d" % (name, number)),
                             os.O_CREAT | os.O_EXCL, 0o600))
            return True
        except FileExistsError:
            continue
    return False


def limit_lifetime():
    signal.alarm(LIFETIME_SECONDS)


def words(text):
    """`a,b=c,,d` as ["a", "b=c,d"]: in QEMU a doubled comma is a comma."""
    parts, current, index = [], "", 0
    while index < len(text):
        if text[index] == ",":
            if text[index + 1:index + 2] == ",":
                current += ","
                index += 2
                continue
            parts.append(current)
            current = ""
        else:
            current += text[index]
        index += 1
    return parts + [current]


GET_FEATURES = 1
# No request of vhost-user: how the pretend QEMU asks which directory it got.
WHAT_DO_YOU_SHARE = 0x70726574


def vhost_user_message(connection):
    """The next (request, payload), or None when the other side is gone. Both
    pretend programs talk like the real ones do: QEMU's side asks, virtiofsd's
    answers and never speaks first."""
    def exactly(length):
        data = b""
        while len(data) < length:
            more = connection.recv(length - len(data))
            if not more:
                return None
            data += more
        return data
    header = exactly(12)
    if header is None:
        return None
    request, _, length = struct.unpack("=III", header)
    payload = exactly(length)
    return None if payload is None else (request, payload)


def send_vhost_user(connection, request, payload=b"", reply=False):
    flags = 1 | (4 if reply else 0)  # version 1; bit 2 marks an answer
    connection.sendall(struct.pack("=III", request, flags, len(payload)) + payload)


class Bad(Exception):
    """A complaint about one option, worded as QEMU words it."""


def pairs(text, implied=None):
    """`driver,key=value,flag` as a list of pairs, the first word being the
    value of `implied`. Also takes the JSON form of -device, -object and so on."""
    if text.startswith("{"):
        def flat(prefix, value):
            if isinstance(value, dict):
                for key, inner in value.items():
                    yield from flat(prefix + "." + key if prefix else key, inner)
            elif isinstance(value, bool):
                yield prefix, "on" if value else "off"
            else:
                yield prefix, value if isinstance(value, str) else str(value)
        try:
            return list(flat("", json.loads(text)))
        except ValueError as error:
            raise Bad("JSON parse error: %s" % error)
    found = []
    for number, word in enumerate(words(text)):
        key, separator, value = word.partition("=")
        if separator:
            found.append((key, value))
        elif number == 0 and implied:
            found.append((implied, word))
        elif word:
            found.append((word, "on"))
        else:
            raise Bad("Expected parameter before ','")
    return found


def switch(value):
    if value in ("on", "yes", "true", "y"):
        return True
    if value in ("off", "no", "false", "n"):
        return False
    raise Bad("Parameter expects 'on' or 'off', got '%s'" % value)
