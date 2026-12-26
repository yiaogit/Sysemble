#!/usr/bin/env python3
"""The contract of `sysemble-vm` on Linux, checked against pretend programs.

It runs the real helper; QEMU, virtiofsd and passt are the scripts in `fake/`,
so nothing here needs KVM, an image or the network, and nothing is learnt about
the real programs: that is `control_test.py`'s part.

    python3 contract_test.py [--list] [--verbose] [word]...

runs every test, or those whose name contains one of the words. Environment:
SYSEMBLE_VM_HELPER (default: target/debug/sysemble-vm next to this directory).
See README.md.
"""

import json
import os
import re
import shutil
import signal
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
FAKE = os.path.join(HERE, "fake")
HELPER = os.environ.get("SYSEMBLE_VM_HELPER") or os.path.join(
    os.path.dirname(HERE), "target", "debug", "sysemble-vm")

# Long enough for a slow machine; nothing waits this long when all is well.
PATIENCE = 20.0
FROZEN = ("console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target "
          "sysemble.mode=env")
ADDRESS = "192.168.64.77"
MAC = "02:33:00:00:00:4d"
MIB = 1024 * 1024
DISK_SIZE = 64 * MIB
FAR_OFFSET = 40 * MIB

COUNTS = {"PASS": 0, "FAIL": 0, "SKIP": 0}
FAILED = []
TESTS = []
VERBOSE = False


def report(verdict, name, detail=""):
    COUNTS[verdict] += 1
    if verdict == "FAIL":
        FAILED.append(name)
    shown = detail if verdict != "PASS" or VERBOSE else ""
    print("%s: %s%s" % (verdict, name, " - " + shown.replace("\n", " | ") if shown else ""), flush=True)


def test(function):
    """Runs with nothing but the helper."""
    TESTS.append((function.__name__.replace("_", " "), function, False))
    return function


def machine_test(function):
    """Needs a helper that agrees to start a machine here."""
    TESTS.append((function.__name__.replace("_", " "), function, True))
    return function


class Trouble(Exception):
    """A test cannot go on; the text is its failure."""


def tail(text, size=400):
    text = text.strip()
    return "..." + text[-size:] if len(text) > size else text


def read(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as handle:
            return handle.read()
    except OSError:
        return ""


def until(condition, timeout=PATIENCE, step=0.01):
    """The first true value of `condition`, or None."""
    deadline = time.monotonic() + timeout
    while True:
        value = condition()
        if value:
            return value
        if time.monotonic() > deadline:
            return None
        time.sleep(step)


class Box:
    """One test's directories and processes. Everything started from here
    carries a token in its environment, which is how leftovers are found."""

    def __init__(self, name):
        self.name = name
        self.token = uuid.uuid4().hex
        base = "/tmp" if os.path.isdir("/tmp") else None
        # Short: the socket directory below it must fit in a socket address.
        self.root = tempfile.mkdtemp(prefix="svm-", dir=base)
        self.runtime = self.make("run", 0o700)
        self.image = self.make("image")
        self.fakes = self.make("fakes")
        self.work = self.make("状态")
        self.repo = self.make("状态/仓库")
        for part in ("vmlinuz", "initrd.img"):
            with open(os.path.join(self.image, part), "wb") as handle:
                handle.write(b"pretend " + part.encode())
        with open(os.path.join(self.image, "disk.img"), "wb") as disk:
            disk.truncate(DISK_SIZE)
            disk.write(b"near")
            disk.seek(FAR_OFFSET)
            disk.write(b"far")
        self.helpers = []

    def make(self, name, mode=0o755):
        path = os.path.join(self.root, name)
        os.makedirs(path, mode=mode)
        return path

    def close(self):
        for _ in range(3):
            for pid in self.processes():
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            for helper in self.helpers:
                helper.reap()
            if not self.processes():
                break
            time.sleep(0.05)
        shutil.rmtree(self.root, ignore_errors=True)

    # --- checks ----------------------------------------------------------

    def check(self, condition, what, detail=""):
        report("PASS" if condition else "FAIL", "%s: %s" % (self.name, what), str(detail))
        return bool(condition)

    def skip(self, what, reason):
        report("SKIP", "%s: %s" % (self.name, what), reason)

    def fields(self, what, values, wanted, others=False):
        """These keys and, unless `others`, no more, each with a value that its
        rule accepts. A rule is a value or a function; one under `key?` may be
        missing."""
        wrong = []
        names = {key.rstrip("?") for key in wanted}
        for key in sorted(set(values) - names if not others else ()):
            wrong.append("unknown %s=%r" % (key, values[key]))
        for key, rule in wanted.items():
            name = key.rstrip("?")
            if name not in values:
                if not key.endswith("?"):
                    wrong.append("missing " + name)
            elif not (rule(values[name]) if callable(rule) else
                      type(values[name]) is type(rule) and values[name] == rule):
                wrong.append("%s=%r" % (name, values[name]))
        return self.check(not wrong, what, "; ".join(wrong) or json.dumps(values, ensure_ascii=False))

    # --- the outside -----------------------------------------------------

    def environment(self, scenario=None, **changes):
        environment = {key: value for key, value in os.environ.items() if not key.startswith("SYSEMBLE_")}
        environment.update(
            XDG_RUNTIME_DIR=self.runtime, SYSEMBLE_FAKE_DIR=self.fakes, SYSEMBLE_FAKE_RUN=self.token,
            SYSEMBLE_FAKE_SCENARIO=json.dumps(scenario or {}),
            SYSEMBLE_VM_QEMU=os.path.join(FAKE, "qemu-system-x86_64"),
            SYSEMBLE_VM_VIRTIOFSD=os.path.join(FAKE, "virtiofsd"),
            SYSEMBLE_VM_PASST=os.path.join(FAKE, "passt"))
        if not real_kvm():
            environment["SYSEMBLE_VM_TEST_KVM"] = os.path.join(self.image, "vmlinuz")
        for key, value in changes.items():
            environment.pop(key, None)
            if value is not None:
                environment[key] = value
        return environment

    def run(self, arguments, timeout=PATIENCE, scenario=None, stdin=subprocess.DEVNULL, pass_fds=(),
            **environment):
        """One run to its end: (exit code, stdout, stderr)."""
        try:
            done = subprocess.run([HELPER, *arguments], stdin=stdin, capture_output=True, timeout=timeout,
                                  env=self.environment(scenario, **environment), pass_fds=pass_fds,
                                  start_new_session=True)
        except subprocess.TimeoutExpired:
            raise Trouble("no end within %g s: sysemble-vm %s" % (timeout, " ".join(arguments)))
        return done.returncode, done.stdout.decode(errors="replace"), done.stderr.decode(errors="replace")

    def state_dir(self, name="one", network=True, fresh=True):
        """A state directory as the runtime prepares it."""
        path = os.path.join(self.work, name)
        control = os.path.join(path, "control")
        if fresh or not os.path.isdir(control):
            os.makedirs(control, exist_ok=True)
            files = {"uid_gid": "%d:%d:dev\n" % (os.getuid(), os.getgid()),
                     "authorized_keys": "ssh-ed25519 AAAA test\n"}
            if network:
                files["net"] = "address=%s/24\ngateway=192.168.64.1\ndns=192.168.64.1\n" % ADDRESS
            for file_name, text in files.items():
                with open(os.path.join(control, file_name), "w", encoding="utf-8") as handle:
                    handle.write(text)
        return path

    def arguments(self, state, extra=(), repo=True, control=True):
        words = ["serve", "--image-dir", self.image, "--state-dir", state, "--name", "one"]
        for name, value in (("--cpus", "2"), ("--memory-mb", "2048"), ("--ready-timeout", "15")):
            words += [] if name in extra else [name, value]
        words += ["--repo", self.repo] if repo else ["--no-repo"]
        return words + (["--control-stdin"] if control else []) + list(extra)

    def serve(self, *extra, state=None, scenario=None, repo=True, control=True, pass_fds=(), **environment):
        """Start a helper and leave it running."""
        state = state or self.state_dir()
        helper = Helper(self, state, self.arguments(state, extra, repo, control),
                        self.environment(scenario, **environment), pass_fds)
        self.helpers.append(helper)
        return helper

    def start(self, *extra, **options):
        """The same, until it says it is ready."""
        helper = self.serve(*extra, **options)
        helper.event("ready")
        return helper

    def processes(self):
        """{pid: command line} of everything that carries the token."""
        mark = ("SYSEMBLE_FAKE_RUN=" + self.token).encode()
        found = {}
        for name in os.listdir("/proc"):
            if name.isdigit() and int(name) != os.getpid():
                try:
                    with open("/proc/%s/environ" % name, "rb") as handle:
                        if mark not in handle.read():
                            continue
                    with open("/proc/%s/cmdline" % name, "rb") as handle:
                        found[int(name)] = handle.read().replace(b"\0", b" ").decode(errors="replace")[:160]
                except OSError:
                    continue
        return found

    def socket_files(self):
        found = []
        for directory, _, names in os.walk(self.runtime):
            found += [os.path.relpath(os.path.join(directory, name), self.runtime) for name in names]
        return sorted(found)

    def records(self, name):
        """What the pretend programs of this name noted, oldest first."""
        found = []
        for file_name in os.listdir(self.fakes):
            if file_name.startswith(name + "-") and file_name.endswith(".json"):
                path = os.path.join(self.fakes, file_name)
                with open(path, encoding="utf-8") as handle:
                    values = json.load(handle)
                values["events"] = [json.loads(line) for line in read(path[:-5] + ".events").splitlines()]
                found.append(values)
        return sorted(found, key=lambda values: values["started"])

    def record(self, name="qemu", **wanted):
        """The last one, or the last one with these values."""
        found = [values for values in self.records(name)
                 if all(values.get(key) == value for key, value in wanted.items())]
        if not found:
            raise Trouble("no pretend %s was started %s" % (name, wanted or ""))
        return found[-1]

    def nothing_left(self, what="no process and no socket file is left"):
        started = time.monotonic()
        gone = until(lambda: not self.processes(), 1.0)
        files = self.socket_files()
        self.check(gone and not files, what, "after %.0f ms: %s %s"
                   % ((time.monotonic() - started) * 1000, self.processes(), files))


class Helper:
    """One running `sysemble-vm serve`, and every line it printed."""

    def __init__(self, box, state, arguments, environment, pass_fds):
        self.box = box
        self.state_dir = state
        self.log = os.path.join(box.root, "helper-%d.log" % len(box.helpers))
        self.lines = []         # (time, text)
        self.taken = 0
        self.finished = False
        self.changed = threading.Condition()
        with open(self.log, "wb") as log:
            # Its own session: Ctrl-C at the suite must not look like a signal
            # to the helper.
            self.process = subprocess.Popen([HELPER, *arguments], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                            stderr=log, env=environment, pass_fds=pass_fds,
                                            start_new_session=True)
        self.pid = self.process.pid
        self.reader = threading.Thread(target=self.read_lines, daemon=True)
        self.reader.start()

    def read_lines(self):
        try:
            for line in self.process.stdout:
                with self.changed:
                    self.lines.append((time.monotonic(), line.decode(errors="replace").rstrip("\n")))
                    self.changed.notify_all()
        except (OSError, ValueError):
            pass
        with self.changed:
            self.finished = True
            self.changed.notify_all()

    def next(self, what, timeout=PATIENCE):
        """The next line on stdout as (time, object)."""
        deadline = time.monotonic() + timeout
        with self.changed:
            while self.taken == len(self.lines):
                left = deadline - time.monotonic()
                if self.finished or left <= 0:
                    raise Trouble("%s while waiting for %s; it said: %s"
                                  % ("the helper ended" if self.finished else "nothing came", what,
                                     tail(self.stderr())))
                self.changed.wait(left)
            when, text = self.lines[self.taken]
            self.taken += 1
        try:
            values = json.loads(text)
        except ValueError:
            values = None
        if not isinstance(values, dict) or ("cmd" in values) == ("event" in values):
            raise Trouble("a line on stdout is not an object with either \"cmd\" or \"event\": %r" % text)
        return when, values

    def event(self, name, timeout=PATIENCE):
        """Wait for this event; answers are not expected in between."""
        when, values = self.next("the event '%s'" % name, timeout)
        if values.get("event") != name:
            raise Trouble("expected the event '%s', got %s" % (name, values))
        self.last_time = when
        return values

    def wait_for_qemu(self):
        """Until this helper's QEMU runs the guest."""
        if not until(lambda: any(event["what"] == "running" for record in self.box.records("qemu")
                                 if record["ppid"] == self.pid for event in record["events"]), 5):
            raise Trouble("QEMU never ran; the helper said: " + tail(self.stderr()))

    def write(self, data):
        try:
            self.process.stdin.write(data)
            self.process.stdin.flush()
        except OSError as error:
            raise Trouble("the helper does not take commands: %s; it said: %s" % (error, tail(self.stderr())))

    def ask(self, command, timeout=PATIENCE, **more):
        """One command and its answer."""
        self.write(json.dumps({"cmd": command, **more}).encode() + b"\n")
        when, values = self.next("the answer to '%s'" % command, timeout)
        if values.get("cmd") != command:
            raise Trouble("expected an answer to '%s', got %s" % (command, values))
        self.last_time = when
        return values

    def close_stdin(self):
        try:
            self.process.stdin.close()
        except OSError:
            pass

    def exit_code(self, timeout=PATIENCE):
        try:
            code = self.process.wait(timeout)
        except subprocess.TimeoutExpired:
            raise Trouble("the helper did not end within %g s; it said: %s" % (timeout, tail(self.stderr())))
        self.reader.join(2)
        return code

    def state(self):
        """state.json, with its keys in the order of the file."""
        try:
            with open(os.path.join(self.state_dir, "state.json"), encoding="utf-8") as handle:
                return json.load(handle)
        except (OSError, ValueError) as error:
            return {"state": "unreadable: %s" % error}

    def stderr(self):
        return read(self.log)

    def serial(self):
        return read(os.path.join(self.state_dir, "logs", "serial.log"))

    def remaining(self):
        found = []
        while self.taken < len(self.lines):
            found.append(self.next("the rest")[1])
        return found

    def reap(self):
        try:
            self.process.wait(1)
        except subprocess.TimeoutExpired:
            return
        for stream in (self.process.stdin, self.process.stdout):
            try:
                stream.close()
            except OSError:
                pass

    def ends(self, reason, graceful=True, what="", timeout=PATIENCE):
        """The end that was asked for: exit 0, the record, the event, nothing
        left. `graceful` None: either is right."""
        box = self.box
        what = what or reason
        code = self.exit_code(timeout)
        rest = self.remaining()
        state = self.state()
        either = (lambda value: isinstance(value, bool)) if graceful is None else graceful
        problems = [] if code == 0 else ["exit code %d" % code]
        for key, value in (("state", "stopped"), ("stop_reason", reason), ("paused", False)):
            if state.get(key) != value:
                problems.append("state.json %s=%r" % (key, state.get(key)))
        if not (either(state.get("shutdown_graceful")) if callable(either) else
                state.get("shutdown_graceful") is either):
            problems.append("state.json shutdown_graceful=%r" % state.get("shutdown_graceful"))
        if type(state.get("shutdown_ms")) is not int:
            problems.append("state.json shutdown_ms=%r" % state.get("shutdown_ms"))
        if "error" in state:
            problems.append("state.json error=%r" % state["error"])
        box.check(not problems, "%s: exit 0 and the record of a teardown" % what,
                  "%s; it said: %s" % ("; ".join(problems) or state, tail(self.stderr()) if problems else ""))
        box.check(len(rest) == 1 and rest[0].get("event") == "teardown", "%s: one teardown event, and nothing else"
                  % what, rest)
        if rest and rest[-1].get("event") == "teardown":
            box.fields("%s: the teardown event's fields" % what, rest[-1], {
                "event": "teardown", "reason": reason, "graceful": either, "state": "stopped", "paused": False,
                "ms": lambda value: type(value) is int and value == state.get("shutdown_ms")})
        box.nothing_left("%s: no process and no socket file is left" % what)

    def fails(self, code, lifecycle, words=(), what="", timeout=PATIENCE):
        """An end nobody asked for."""
        box = self.box
        got = self.exit_code(timeout)
        state = self.state()
        codes = code if isinstance(code, tuple) else (code,)
        lifecycles = lifecycle if isinstance(lifecycle, tuple) else (lifecycle,)
        good = got in codes and state.get("state") in lifecycles and isinstance(state.get("error"), str)
        box.check(good, "%s: exit %s, state=%s and an error in state.json"
                  % (what, " or ".join(map(str, codes)), " or ".join(lifecycles)),
                  "exit %d, %s; it said: %s" % (got, state, tail(self.stderr())))
        for word in words:
            box.check(word in str(state.get("error")) and word in self.stderr(),
                      "%s: the reason is passed on, to state.json and the log" % what,
                      "%r not in %r or the log: %s" % (word, state.get("error"), tail(self.stderr())))
        rest = [line for line in self.remaining() if line.get("event") == "ready"]
        box.check(not rest, "%s: no ready event after that" % what, rest)
        box.nothing_left("%s: no process and no socket file is left" % what)


def real_kvm():
    return os.access("/dev/kvm", os.R_OK | os.W_OK)


def no_machine_reason():
    """The helper's words for not starting a machine here, or None when it
    will. A first start whose stdin is already closed tells."""
    box = Box("probe")
    try:
        state = box.state_dir()
        code, _, error = box.run(box.arguments(state))
        if code == 3 and "kvm" in error.lower() and not real_kvm():
            return tail(error)
        return None
    except Trouble:
        return None
    finally:
        box.close()


# --- arguments -----------------------------------------------------------------

def refused(box, what, arguments, code=2, mentions=(), **options):
    """Refused before anything is touched. `mentions` are words in lower case."""
    state = os.path.join(box.work, "untouched")
    got, out, error = box.run(arguments, **options)
    problems = []
    if got != code:
        problems.append("exit code %d instead of %d" % (got, code))
    if out:
        problems.append("stdout has %r" % tail(out, 80))
    if not error.startswith("sysemble-vm: error: "):
        problems.append("stderr begins with %r" % error[:60])
    if os.path.lexists(state):
        problems.append("the state directory was made")
        shutil.rmtree(state, ignore_errors=True)
    problems += ["stderr does not mention %r: %s" % (word, tail(error, 200))
                 for word in mentions if word not in error.lower()]
    return box.check(not problems, what, "; ".join(problems))


@test
def usage_errors_exit_2_and_touch_nothing(box):
    state = os.path.join(box.work, "untouched")
    base = {"--image-dir": box.image, "--state-dir": state, "--name": "one", "--repo": box.repo}

    def serve(*extra, without=(), **values):
        words = ["serve"]
        for key, value in {**base, **{"--" + name.replace("_", "-"): value for name, value in values.items()}}.items():
            if key not in without:
                words += [key, value]
        return words + ["--control-stdin", *extra]

    cases = {
        "no command": [], "an unknown command": ["frobnicate"], "an option for a command": ["--json"],
        "probe: an unknown option": ["probe", "--bogus"], "probe: a stray word": ["probe", "extra"],
        "probe: --json with a value": ["probe", "--json=1"],
        "probe: --image-dir without a value": ["probe", "--image-dir"],
        "probe: --image-dir with an empty value": ["probe", "--image-dir="],
        "connect: no socket": ["connect"], "connect: two sockets": ["connect", "/a", "/b"],
        "connect: an unknown option": ["connect", "--bogus"], "connect: an empty name": ["connect", ""],
        "nothing but serve": ["serve"], "an unknown option": serve("--bogus"), "a stray word": serve("extra"),
        "--repo with --no-repo": serve("--no-repo"),
        "--repo-ro with --no-repo": serve("--no-repo", "--repo-ro", without=("--repo",)),
        "--repo-ro without --repo": serve("--repo-ro", without=("--repo",)),
        "neither --repo nor --no-repo": serve(without=("--repo",)),
        "a name with a slash": serve(name="a/b"), "the root as state directory": serve(state_dir="/"),
        "the root in a roundabout way": serve(state_dir="/tmp/.."),
        "an unknown mode": serve("--mode", "bogus"), "an unknown --egress": serve("--egress", "maybe"),
        "an extra disk that is only :ro": serve("--extra-disk", ":ro"),
        "--disk outside target mode": serve("--disk", os.path.join(box.image, "disk.img")),
        "--net-fd without --mac": serve("--net-fd", "3"),
        "--window-program without a screen": serve("--window-program", "/window"),
        "--window-program by a relative path": serve("--display", "1024x768", "--window-program", "window"),
    }
    for name in ("--image-dir", "--state-dir", "--name"):
        cases["no " + name] = serve(without=(name,))
    for name in ("--data-disk", "--disc", "--usb-disk", "--usb-disk-ro"):
        cases[name + " outside target mode"] = serve(name, os.path.join(box.image, "disk.img"))
    for name in ("--image-dir", "--repo", "--state-dir", "--name", "--cpus", "--memory-mb", "--ready-timeout", "--mac",
                 "--shutdown-timeout", "--mode", "--egress", "--extra-disk", "--net-fd", "--display", "--window-program", "--disk"):
        cases["%s without a value" % name] = serve(name, without=(name,))
        cases["%s with an empty value" % name] = serve(name, "", without=(name,))
        cases["%s= with an empty value" % name] = serve(name + "=", without=(name,))
    for name in ("--json", "--control-stdin", "--no-repo", "--repo-ro"):
        cases["%s with a value" % name] = serve(name + "=1", without=("--repo",) if name == "--no-repo" else ())
    for name in ("--cpus", "--memory-mb", "--ready-timeout", "--shutdown-timeout"):
        for value in ("0", "-1", "abc", "1.5", "99999999999999999999999"):
            cases["%s %s" % (name, value)] = serve(name, value)
    for value in ("02:33:00:00:00", "02:33:00:00:00:4d:01", "02:33:00:00:00:4g", "2:33:0:0:0:4d", "02-33-00-00-00-4d"):
        cases["--mac " + value] = serve("--mac", value)
    for value in ("2", "0", "-1", "abc", "300"):
        cases["--net-fd %s, not a descriptor of ours" % value] = serve("--net-fd", value, "--mac", MAC)
    for what, arguments in cases.items():
        refused(box, what, arguments)
    one, two = socket.socketpair()
    refused(box, "--net-fd with a stream socket", serve("--net-fd", str(one.fileno()), "--mac", MAC),
            pass_fds=[one.fileno()])
    one.close()
    two.close()
    box.check(not box.processes() and not box.socket_files() and not os.listdir(box.fakes),
              "no program was started for any of them", box.processes())


@test
def help_is_printed_and_exits_0(box):
    for arguments in (["--help"], ["-h"], ["serve", "--help"], ["probe", "--help"]):
        code, out, _ = box.run(arguments)
        box.check(code == 0 and "sysemble-vm" in out, " ".join(arguments), "exit %d, %r" % (code, tail(out, 80)))


@test
def what_linux_does_not_have_exits_3(box):
    state = os.path.join(box.work, "untouched")
    serve = ["serve", "--image-dir", box.image, "--state-dir", state, "--name", "one", "--repo", box.repo,
             "--control-stdin"]
    refused(box, "run", ["run", "--image-dir", box.image, "--repo", box.repo, "--out", state, "--plan", "/x"], 3,
            ["linux"])
    refused(box, "recognize", ["recognize", "/x.png"], 3, ["linux"])
    refused(box, "serve --sound", serve + ["--display", "1280x800", "--sound"], 3, ["linux"])
    target = ["serve", "--mode", "target", "--state-dir", state, "--name", "one", "--disk",
              os.path.join(box.image, "disk.img"), "--control-stdin"]
    refused(box, "serve --mode target --sound", target + ["--sound"], 3, ["sound", "linux"])


@test
def probe_describes_the_host(box):
    with open(os.path.join(box.image, "sysemble-vm.json"), "w", encoding="utf-8") as handle:
        json.dump({"guest": {"build_mode": "engine-in-vm"}}, handle)
    code, out, error = box.run(["probe", "--json", "--image-dir", box.image], timeout=60)
    try:
        values = json.loads(out)
    except ValueError:
        values = {}
    text = lambda value: isinstance(value, str) and value != ""  # noqa: E731
    box.check(code == 0, "exit 0", "exit %d: %s" % (code, tail(error)))
    box.fields("the fields", values, {
        "supported": lambda value: isinstance(value, bool), "entitled": True, "arch": os.uname().machine,
        "macos": "", "os": text, "kernel": lambda value: text(value) and os.uname().release in value,
        "cpus": lambda value: type(value) is int and value > 0, "rosetta": "notSupported", "reason": text,
        "build_mode?": "engine-in-vm"}, others=True)
    code, out, _ = box.run(["probe"], timeout=60)
    box.check(code == 0 and out.strip(), "without --json it is for people, and exits 0", "exit %d" % code)
    code, out, _ = box.run(["probe", "--json"], timeout=60, SYSEMBLE_VM_QEMU="/nonexistent/qemu")
    values = json.loads(out) if code == 0 else {}
    box.check(values.get("supported") is False and "qemu" in str(values.get("reason")).lower(),
              "without QEMU: supported is false and the reason names it", values)


def names(box, what, arguments, words, **options):
    """Exit 3 with a message that has these words. A host without KVM may be
    refused for that first, which is as true but proves nothing."""
    state = arguments[arguments.index("--state-dir") + 1]
    code, out, error = box.run(arguments, **options)
    if code == 3 and "kvm" in error.lower() and not all(word in error for word in words):
        return box.skip(what, "refused for KVM first: " + tail(error, 120))
    return box.check(code == 3 and not out and all(word in error for word in words) and not os.path.exists(state),
                     what, "exit %d, state directory %s, it said: %s"
                     % (code, "made" if os.path.exists(state) else "not made", tail(error)))


@test
def missing_files_exit_3_before_the_state_directory_is_made(box):
    state = os.path.join(box.work, "untouched")
    good = box.arguments(state)

    def changed(name, value):
        words = list(good)
        words[words.index(name) + 1] = value
        return words
    names(box, "no image directory", changed("--image-dir", "/nonexistent/image"), ["/nonexistent/image"])
    for part in ("disk.img", "vmlinuz", "initrd.img"):
        path = os.path.join(box.image, part)
        os.rename(path, path + ".away")
        names(box, "no " + part, good, [part])
        os.mkdir(path)
        names(box, "%s is a directory" % part, good, [part])
        os.rmdir(path)
        os.rename(path + ".away", path)
    disk = os.path.join(box.image, "disk.img")
    os.truncate(disk, DISK_SIZE + 1)
    names(box, "a disk.img that does not end on a sector", good, ["512"])
    os.truncate(disk, DISK_SIZE)
    names(box, "no repository", changed("--repo", "/nonexistent/repo"), ["/nonexistent/repo"])
    names(box, "the repository is a file", changed("--repo", disk), [disk])
    names(box, "no extra disk", good + ["--extra-disk", "/nonexistent/extra.img"], ["/nonexistent/extra.img"])
    names(box, "no extra disk, read-only", good + ["--extra-disk", "/nonexistent/extra.img:ro"],
          ["/nonexistent/extra.img"])
    names(box, "an extra disk that is a directory", good + ["--extra-disk", box.repo], [box.repo])
    fifo = os.path.join(box.root, "fifo")
    os.mkfifo(fifo)
    names(box, "an extra disk that is a pipe", good + ["--extra-disk", fifo], [fifo])


@test
def missing_programs_exit_3_and_are_named(box):
    state = os.path.join(box.work, "untouched")
    good = box.arguments(state)
    names(box, "no QEMU", good, ["qemu"], SYSEMBLE_VM_QEMU="/nonexistent/qemu")
    names(box, "no virtiofsd", good, ["virtiofsd"], SYSEMBLE_VM_VIRTIOFSD="/nonexistent/virtiofsd")
    names(box, "no passt, for a workspace that may go out", good, ["passt"], SYSEMBLE_VM_PASST="/nonexistent/passt")
    box.check(not os.listdir(box.fakes), "none of the others was started", os.listdir(box.fakes))


@test
def a_refusal_is_recorded_where_there_is_a_state_directory(box):
    state = box.state_dir()
    os.unlink(os.path.join(box.image, "vmlinuz"))
    code, _, _ = box.run(box.arguments(state), SYSEMBLE_VM_TEST_KVM=os.path.join(box.image, "initrd.img"))
    values = json.loads(read(os.path.join(state, "state.json")) or "{}")
    box.check(code == 3 and values.get("state") == "failed" and isinstance(values.get("error"), str),
              "state.json says failed, and why", "exit %d, %s" % (code, values))


@test
def connect_without_a_machine_fails_at_once(box):
    code, out, error = box.run(["connect", os.path.join(box.runtime, "nobody")], timeout=5)
    box.check(code not in (0, 2) and not out and error.startswith("sysemble-vm: error: "),
              "no such socket: an error on stderr", "exit %d, %r, %r" % (code, out, error))


# --- starting ------------------------------------------------------------------

def is_uuid(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}", value)


def is_now(value):
    if not isinstance(value, str) or not re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", value):
        return False
    import calendar
    return abs(time.time() - calendar.timegm(time.strptime(value, "%Y-%m-%dT%H:%M:%SZ"))) < 120


def nothing(value):
    return value is None


def sentences(value):
    return isinstance(value, list) and bool(value) and all(isinstance(text, str) and text for text in value)


def state_fields(helper, **changes):
    """Every field of state.json for a machine that runs."""
    return {
        "state": "running", "pid": helper.pid, "boot_id": is_uuid, "ready": True, "paused": False,
        "stop_reason": nothing, "shutdown_graceful": nothing, "shutdown_ms": nothing, "guest_ip": ADDRESS,
        "ssh_port": 22, "serial_log": os.path.join(helper.state_dir, "logs", "serial.log"), "started_at": is_now,
        "ssh_socket": lambda value: isinstance(value, str), "warnings?": sentences, **changes,
    }


@machine_test
def the_ready_event_and_state_json(box):
    helper = box.serve(state=box.state_dir())
    event = helper.event("ready")
    state = helper.state()
    wanted_socket = event.get("ssh_socket")
    box.check(state.get("state") == "running" and state.get("ready") is True,
              "state.json is written before the event", state)
    box.fields("the event's fields", event, {
        "event": "ready", "state": "running", "name": "one", "pid": helper.pid, "boot_id": state.get("boot_id"),
        "guest_ip": ADDRESS, "ssh_port": 22, "serial_log": os.path.join(helper.state_dir, "logs", "serial.log"),
        "started_at": state.get("started_at"), "ssh_socket": lambda value: isinstance(value, str),
        "warnings?": sentences})
    box.fields("state.json's fields", state, state_fields(helper))
    box.check(state.get("warnings") == event.get("warnings"), "both have the same warnings", state.get("warnings"))
    said = "copied from the image" in str(event.get("warnings"))
    box.check(said == ("full copy" in helper.stderr()), "a disk that had to be copied is one of them",
              (event.get("warnings"), helper.stderr()))
    box.check(list(state) == sorted(state), "state.json's keys are sorted", list(state))
    box.check(state.get("ssh_socket") == event.get("ssh_socket"), "both name the same socket", state)
    path = event.get("ssh_socket") or ""
    box.check(re.fullmatch(r"/[A-Za-z0-9/._-]{1,106}", path), "the socket's path is short and needs no quoting", path)
    if os.path.exists(path):
        mode = stat.S_IMODE(os.stat(os.path.dirname(path)).st_mode)
        box.check(stat.S_ISSOCK(os.stat(path).st_mode) and mode == 0o700,
                  "it is a socket in a directory of this user alone", oct(mode))
    left = [name for name in os.listdir(helper.state_dir) if "state.json" in name]
    box.check(left == ["state.json"], "no temporary file stays beside state.json", left)
    helper.close_stdin()
    helper.ends("stdin-eof")
    wanted = state_fields(helper, state="stopped", boot_id=event["boot_id"], stop_reason="stdin-eof",
                          shutdown_graceful=True, shutdown_ms=lambda value: type(value) is int)
    # Neither document says whether these two stay once the machine is gone.
    wanted["ready"] = lambda value: isinstance(value, bool)
    wanted["ssh_socket?"] = lambda value: value is None or value == wanted_socket
    del wanted["ssh_socket"]
    box.fields("state.json's fields after the end", helper.state(), wanted)


@machine_test
def starting_is_recorded_before_the_guest_is_up(box):
    helper = box.serve(scenario={"ready_ms": 700})
    state = until(lambda: (lambda found: found if found.get("state") == "starting" else None)(helper.state()), 5) or {}
    wanted = state_fields(helper, state="starting", ready=False, guest_ip="")
    wanted["ssh_socket?"] = lambda value: value is None or isinstance(value, str)
    del wanted["ssh_socket"]
    box.fields("the record of a start", state, wanted)
    event = helper.event("ready")
    box.check(event["boot_id"] == state.get("boot_id"), "the same boot_id until the end", event)
    helper.ask("stop")
    helper.ends("stop-command")


@machine_test
def markers_of_an_earlier_boot_are_gone_before_the_guest_starts(box):
    state = box.state_dir()
    stale = {"ready": "2020-01-01T00:00:00Z ready\n", "failed": "an old failure\n", "ip.txt": "192.168.64.9\n",
             "host_ed25519.pub": "ssh-ed25519 OLD\n", "bootstrap.log": "old\n"}
    for name, text in stale.items():
        with open(os.path.join(state, "control", name), "w", encoding="utf-8") as handle:
            handle.write(text)
    helper = box.serve(state=state, scenario={"ready_ms": 300})
    event = helper.event("ready")
    record = box.record()
    box.check(record.get("stale") == [], "the guest finds none of them", record.get("stale"))
    box.check(event["guest_ip"] == ADDRESS, "the address is the new one", event)
    box.check(event["guest_ip"] and {"uid_gid", "authorized_keys", "net"} <= set(record["control_files"]),
              "what the runtime put there stays", record["control_files"])
    helper.close_stdin()
    helper.ends("stdin-eof")


@machine_test
def without_the_control_channel(box):
    helper = box.serve(control=False)
    helper.close_stdin()
    until(lambda: helper.lines or helper.finished)
    box.check([text for _, text in helper.lines[:1]] == ["ready: " + ADDRESS], "it prints `ready: <address>`",
              "%s; it said: %s" % (helper.lines, tail(helper.stderr())))
    time.sleep(0.3)
    box.check(helper.process.poll() is None, "it does not read stdin, so its end means nothing")
    os.kill(helper.pid, signal.SIGTERM)
    box.check(helper.exit_code() == 0 and helper.state().get("stop_reason") == "sigterm", "SIGTERM ends it",
              helper.state())
    box.check(len(helper.lines) == 1, "nothing else is printed", helper.lines)
    box.nothing_left()
    helper = box.serve("--json", control=False)
    until(lambda: helper.finished or (helper.lines and helper.lines[-1][1] == "}"))
    try:
        values = json.loads("\n".join(text for _, text in helper.lines))
    except ValueError:
        values = {}
    box.check(values.get("guest_ip") == ADDRESS and "event" not in values and len(helper.lines) > 1,
              "--json: the ready object, printed for people", helper.lines)
    os.kill(helper.pid, signal.SIGTERM)
    helper.exit_code()


# --- the control channel -------------------------------------------------------

def reply_fields(command, **more):
    return {"ok": True, "cmd": command, "ms": lambda value: type(value) is int and 0 <= value < 5000,
            "state": "running", "paused": False, **more}


@machine_test
def every_command_gets_one_answer(box):
    helper = box.start()
    box.fields("status", helper.ask("status"), reply_fields("status", ready=True))
    box.fields("pause", helper.ask("pause"), reply_fields("pause", paused=True))
    box.fields("state.json while paused", helper.state(), state_fields(helper, paused=True))
    box.fields("status while paused", helper.ask("status"), reply_fields("status", ready=True, paused=True))
    box.fields("pause again", helper.ask("pause"), reply_fields("pause", paused=True))
    box.fields("resume", helper.ask("resume"), reply_fields("resume"))
    box.fields("state.json after resume", helper.state(), state_fields(helper))
    box.fields("resume again", helper.ask("resume"), reply_fields("resume"))
    path = os.path.join(helper.state_dir, "frame.png")
    box.fields("frame", helper.ask("frame", path=path), {"ok": False, "cmd": "frame",
                                                         "error": "this workspace has no display"})
    text = lambda value: isinstance(value, str) and value != ""  # noqa: E731
    box.fields("frame without a path", helper.ask("frame"), {"ok": False, "cmd": "frame", "error": text})
    box.fields("an unknown command", helper.ask("nonsense"), {
        "ok": False, "cmd": "nonsense", "error": lambda value: text(value) and "nonsense" in value})
    for what, line in {
        "a line that is not JSON": b"nonsense", "a list": b"[1]", "an object without cmd": b"{}",
        "a cmd that is not a string": b'{"cmd":1}', "bytes that are not UTF-8": b'{"cmd":"\xff\xfe"}',
        "a very long line": b"x" * MIB,
    }.items():
        helper.write(line + b"\n")
        _, answer = helper.next("the answer to " + what)
        box.check(answer.get("ok") is False and isinstance(answer.get("cmd"), str) and text(answer.get("error")),
                  what + ": refused with an answer", answer)
    helper.write(b"\n  \n" + b'{"cmd":"status"}\r\n{"cmd":"pause"}\n{"cmd":"what"}\n{"cmd":"resume"}\n{"cmd":"sta')
    answers = [helper.next("an answer to the batch")[1] for _ in range(4)]
    box.check([(answer.get("cmd"), answer.get("ok")) for answer in answers]
              == [("status", True), ("pause", True), ("what", False), ("resume", True)],
              "several lines at once are answered in order; empty ones are not", answers)
    helper.write(b'tus"}\n')
    box.check(helper.next("the answer to a line sent in two parts")[1].get("cmd") == "status",
              "a line sent in two parts is one command")
    time.sleep(0.2)
    box.check(helper.taken == len(helper.lines), "no line more than that", helper.lines[helper.taken:])
    helper.write(b'{"cmd":"stop"}')
    helper.close_stdin()
    helper.ends("stdin-eof", what="a last line without its newline is dropped")


@machine_test
def commands_before_the_guest_is_ready(box):
    helper = box.serve(scenario={"ready_ms": 1200})
    box.fields("status", helper.ask("status"), {
        "ok": True, "cmd": "status", "ms": lambda value: type(value) is int, "state": "starting", "paused": False,
        "ready": False})
    helper.wait_for_qemu()
    time.sleep(0.2)
    box.check(helper.ask("pause").get("paused") is True, "pause", helper.state())
    time.sleep(1.3)
    box.check(helper.taken == len(helper.lines), "a paused guest does not get ready", helper.lines[helper.taken:])
    box.check(helper.ask("resume").get("ok") is True, "resume")
    helper.event("ready")
    helper.ask("stop")
    helper.ends("stop-command")


@machine_test
def pause_and_resume_are_answered_once_they_are_true(box):
    helper = box.start(scenario={"stop_event_delay_ms": 250})
    for command, event in (("pause", "STOP"), ("resume", "RESUME")):
        helper.ask(command)
        happened = [found["t"] for found in box.record()["events"] if found["what"] == event]
        box.check(happened and helper.last_time >= happened[-1],
                  "%s waits for the event, not for QEMU's answer" % command,
                  "answered at %.3f, event at %s" % (helper.last_time, happened))
    helper.close_stdin()
    helper.ends("stdin-eof")


@machine_test
def a_slow_monitor_is_only_slow(box):
    helper = box.start(scenario={"qmp_delay_ms": 300})
    answer = helper.ask("pause")
    box.check(answer.get("ok") is True and answer.get("ms", 0) >= 290, "pause, with the time it took", answer)
    box.check(helper.ask("resume").get("ok") is True, "resume")
    helper.close_stdin()
    helper.ends("stdin-eof")


@machine_test
def a_pause_that_fails_is_answered_and_the_machine_goes_on(box):
    helper = box.start(scenario={"refuse": ["stop"]})
    answer = helper.ask("pause")
    box.fields("the answer", answer, {"ok": False, "cmd": "pause",
                                      "error": lambda value: isinstance(value, str) and value != ""})
    box.fields("status", helper.ask("status"), reply_fields("status", ready=True))
    box.check(helper.state().get("paused") is False, "state.json does not say paused", helper.state())
    helper.close_stdin()
    helper.ends("stdin-eof")


# --- the end that was asked for ------------------------------------------------

@machine_test
def every_way_to_end_it_is_the_same_teardown(box):
    helper = box.start()
    box.fields("stop is answered first", helper.ask("stop"), reply_fields("stop"))
    helper.ends("stop-command")
    commands = [event["name"] for event in box.record()["events"] if event["what"] == "command"]
    box.check("system_powerdown" in commands, "the guest was asked to shut down", commands)
    box.check("reboot: Power down" in helper.serial(), "and did", tail(helper.serial(), 200))
    for number, reason in ((signal.SIGTERM, "sigterm"), (signal.SIGINT, "sigint")):
        helper = box.start()
        os.kill(helper.pid, number)
        helper.ends(reason)
    helper = box.start()
    helper.close_stdin()
    helper.ends("stdin-eof")
    helper = box.start()
    helper.write(b'{"cmd":"stop"}\n{"cmd":"stop"}\n')
    helper.close_stdin()
    code = helper.exit_code()
    events = [line for line in helper.remaining() if line.get("event") == "teardown"]
    box.check(code == 0 and len(events) == 1, "stop, stop and the end of stdin together: one teardown", events)


@machine_test
def ctrl_c_in_a_terminal_reaches_the_whole_group(box):
    """A terminal sends SIGINT to QEMU, virtiofsd and passt as well."""
    helper = box.start()
    os.killpg(helper.pid, signal.SIGINT)
    helper.ends("sigint", what="the guest still shuts down by itself")


@machine_test
def a_paused_machine_is_resumed_and_shut_down(box):
    for way in ("stdin-eof", "stop-command", "sigterm"):
        helper = box.start()
        helper.ask("pause")
        if way == "stdin-eof":
            helper.close_stdin()
        elif way == "stop-command":
            helper.ask("stop")
        else:
            os.kill(helper.pid, signal.SIGTERM)
        helper.ends(way)


@machine_test
def the_parent_is_killed(box):
    for paused in (False, True):
        state = box.state_dir("parent-%s" % paused)
        parent = subprocess.Popen(
            [sys.executable, os.path.abspath(__file__), "--hold", "pause" if paused else "run", HELPER,
             *box.arguments(state)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=box.environment(),
            start_new_session=True)
        try:
            line = parent.stdout.readline().decode().strip()
            what = "a paused machine" if paused else "a running machine"
            if not line.isdigit():
                raise Trouble("the parent did not get as far as ready: %s" % tail(parent.stderr.read().decode()))
            parent.kill()
            parent.wait(5)
            gone = until(lambda: not box.processes(), 10)
            values = json.loads(read(os.path.join(state, "state.json")) or "{}")
            box.check(gone and values.get("state") == "stopped" and values.get("stop_reason") == "stdin-eof"
                      and values.get("shutdown_graceful") is True,
                      what + " shuts down normally, though nobody reads stdout any more",
                      "%s %s" % (box.processes(), values))
            box.check(not box.socket_files(), what + ": no socket file is left", box.socket_files())
        finally:
            parent.kill()
            parent.wait(5)
            parent.stdout.close()
            parent.stderr.close()


def hold(argv):
    """`--hold`: a parent that starts the helper, and is there to be killed."""
    child = subprocess.Popen(argv[1:], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    for line in child.stdout:
        if json.loads(line).get("event") == "ready" and argv[0] == "pause":
            child.stdin.write(b'{"cmd":"pause"}\n')
            child.stdin.flush()
        else:
            print(child.pid, flush=True)
            break
    time.sleep(60)


@machine_test
def told_to_end_while_it_starts(box):
    for way in ("stdin-eof", "stop-command", "sigterm", "sigint"):
        helper = box.serve("--shutdown-timeout", "1", scenario={"ready_ms": 5000})
        if not until(lambda: helper.state().get("state") == "starting", 5):
            raise Trouble("no record of a start; the helper said: " + tail(helper.stderr()))
        if way == "stop-command":
            box.check(helper.ask("stop").get("ok") is True, "stop is answered")
        elif way == "stdin-eof":
            helper.close_stdin()
        else:
            os.kill(helper.pid, signal.SIGTERM if way == "sigterm" else signal.SIGINT)
        helper.ends(way, graceful=None, what=way + " at once")
    helper = box.serve("--shutdown-timeout", "1", scenario={"ready_ms": 5000})
    helper.wait_for_qemu()
    helper.close_stdin()
    helper.ends("stdin-eof", graceful=None, what="stdin-eof while the guest boots")
    helper = box.serve()
    helper.close_stdin()
    helper.exit_code()
    box.check(helper.state().get("state") == "stopped" and helper.state().get("stop_reason") == "stdin-eof",
              "a stdin that is closed from the beginning", helper.state())
    box.nothing_left()


@machine_test
def a_guest_that_ignores_the_power_button_is_stopped_after_the_timeout(box):
    helper = box.start("--shutdown-timeout", "1", scenario={"power": "ignore"})
    started = time.monotonic()
    helper.close_stdin()
    helper.ends("stdin-eof", graceful=False)
    spent = helper.state().get("shutdown_ms") or 0
    box.check(1000 <= spent <= 3000, "after the second it was given, not much later",
              "%s ms, %.0f ms outside" % (spent, (time.monotonic() - started) * 1000))


@machine_test
def a_qemu_that_does_not_react_is_killed(box):
    helper = box.start("--shutdown-timeout", "1", scenario={"power": "ignore", "stuck": True})
    helper.close_stdin()
    helper.ends("stdin-eof", graceful=False)
    box.check((helper.state().get("shutdown_ms") or 0) <= 5000, "soon after it refused to quit", helper.state())


@machine_test
def two_machines_side_by_side(box):
    one = box.start(state=box.state_dir("one"))
    two = box.start("--egress", "off", state=box.state_dir("two"))
    sockets = [helper.state()["ssh_socket"] for helper in (one, two)]
    box.check(sockets[0] != sockets[1] and all(banner(box, path) for path in sockets), "each has its own socket",
              sockets)
    one.close_stdin()
    box.check(one.exit_code() == 0, "one ends")
    box.check(two.ask("status").get("ready") is True and banner(box, sockets[1]), "the other does not notice")
    two.close_stdin()
    two.ends("stdin-eof", what="until it ends too")


@machine_test
def a_new_start_after_every_end(box):
    boots = []
    for _ in range(3):
        helper = box.start()
        boots.append(helper.state()["boot_id"])
        helper.close_stdin()
        helper.exit_code()
    box.check(len(set(boots)) == 3, "each has a boot_id of its own", boots)


# --- the ends nobody asked for -------------------------------------------------

@machine_test
def the_guest_does_not_get_ready(box):
    quick = {"button_before_ready": "seen"}
    helper = box.serve(scenario={"failed": "the pretend reason", **quick})
    helper.fails(1, "failed", ["the pretend reason"], what="its bootstrap fails")
    helper = box.serve("--ready-timeout", "1", scenario={"ready_ms": None, **quick})
    started = time.monotonic()
    helper.fails(4, "failed", what="it says nothing for --ready-timeout seconds")
    box.check(time.monotonic() - started < 10, "and that takes no longer than it has to")
    helper = box.serve(scenario={"ip": "not-an-address", **quick})
    helper.fails(1, "failed", what="its address is none")
    helper = box.serve(repo=True, scenario={"ready_ms": 100, "crash_ms": None, "power": "ignore", "failed": "x"},
                       state=box.state_dir("stubborn"))
    helper.fails(1, "failed", what="it fails and ignores the power button", timeout=40)


@machine_test
def qemu_does_not_start(box):
    message = "could not open kernel file: the pretend reason"
    helper = box.serve(scenario={"start_error": {"message": message}})
    helper.fails(4, "failed", [message], what="it ends at once with a message")
    helper = box.serve("--ready-timeout", "2", scenario={"monitor": "silent"})
    helper.fails(4, "failed", what="its monitor stays silent")


@machine_test
def virtiofsd_or_passt_does_not_start(box):
    for name in ("virtiofsd", "passt"):
        helper = box.serve(scenario={name: {"error": "the pretend reason"}})
        helper.fails((3, 4), "failed", ["the pretend reason"], what=name)


@machine_test
def a_virtiofsd_that_is_too_old(box):
    old = {"virtiofsd": {"old": True}}
    helper = box.serve(scenario=old)
    helper.fails((3, 4), "failed", ["virtiofsd", "too old", "1.13"], what="serve names it and what is needed")
    box.check(not box.records("qemu"), "QEMU is not started", box.records("qemu"))
    _, out, _ = box.run(["probe", "--json"], timeout=60, scenario=old)
    values = json.loads(out or "{}")
    box.check(values.get("supported") is False and "virtiofsd 1.10.0 is too old" in str(values.get("reason")),
              "probe says so before anything is started", values)


@machine_test
def the_port_is_taken_by_somebody_else(box):
    for what, extra, scenario in (
            ("QEMU's network", ["--egress", "off"], {}),
            ("passt", [], {}),
            ("an older passt with other words for it", [], {"passt": {"old_messages": True}})):
        for name in os.listdir(box.fakes):
            os.unlink(os.path.join(box.fakes, name))
        helper = box.serve(*extra, scenario={"ports_taken": 2, **scenario})
        event = helper.event("ready")
        rules = box.record("passt" if "passt" in what else "qemu")["forwards"]
        box.check(len(rules) == 1 and rules[0][0] == "127.0.0.1" and rules[0][1] > 0,
                  what + ": another one is used, on 127.0.0.1 only", rules)
        box.check(banner(box, event["ssh_socket"]), what + ": the guest is reached through it")
        helper.close_stdin()
        helper.ends("stdin-eof", what=what)
        for name in os.listdir(box.fakes):
            os.unlink(os.path.join(box.fakes, name))
        helper = box.serve(*extra, scenario={"ports_taken": 1000, **scenario})
        try:
            helper.event("ready")
        except Trouble:
            helper.fails(4, "failed", what=what + ", every port")
        else:
            box.check(True, what + ": it leaves the choice to the kernel, so no port can be taken")
            helper.close_stdin()
            helper.exit_code()


@machine_test
def the_machine_ends_while_it_serves(box):
    helper = box.start(scenario={"crash_ms": 200})
    helper.fails(1, "crashed", what="QEMU is killed")
    helper = box.start(scenario={"crash_ms": 200, "crash": "exit"})
    helper.fails(1, "crashed", what="QEMU gives up")
    helper = box.start(scenario={"poweroff_ms": 200})
    helper.fails(1, "stopped", what="the guest powers off by itself")
    helper = box.start()
    helper.ask("pause")
    os.kill(box.record()["pid"], signal.SIGKILL)
    helper.fails(1, "crashed", what="QEMU is killed while paused")


@machine_test
def a_helper_program_ends_while_it_serves(box):
    for name in ("virtiofsd", "passt"):
        helper = box.start(scenario={name: {"exit_ms": 600}})
        helper.fails(1, ("crashed", "failed"), what=name)


@machine_test
def the_guest_reboots(box):
    helper = box.start(scenario={"reboot_ms": 100})
    if until(lambda: helper.process.poll() is not None, 2):
        helper.fails(1, "stopped", what="that ends it, like powering off")
    else:
        box.check(helper.ask("status").get("ready") is True, "it goes on serving")
        time.sleep(0.5)
        helper.close_stdin()
        helper.ends("stdin-eof")


@machine_test
def the_helper_is_killed(box):
    for what in ("running", "paused", "starting"):
        state = box.state_dir(what)
        helper = box.serve(state=state, scenario={"ready_ms": 60 if what != "starting" else 60000})
        if what == "starting":
            helper.wait_for_qemu()
        else:
            helper.event("ready")
        if what == "paused":
            helper.ask("pause")
        before = helper.state()
        os.kill(helper.pid, signal.SIGKILL)
        killed = time.monotonic()
        helper.exit_code()
        gone = until(lambda: not box.processes(), 1.0, step=0.002)
        box.check(gone, "%s: QEMU, virtiofsd and passt go with it" % what,
                  "after %.0f ms: %s" % ((time.monotonic() - killed) * 1000, box.processes()))
        after = helper.state()
        box.check(after == before and after.get("pid") == helper.pid,
                  "%s: state.json still names the dead process" % what,
                  after)
        again = box.start(state=state)
        box.check(again.state().get("boot_id") != before.get("boot_id"), "%s: the next start works" % what)
        box.check(banner(box, again.state()["ssh_socket"]), "%s: and its socket" % what)
        again.close_stdin()
        again.ends("stdin-eof", what=what + ", next start")


@machine_test
def the_helper_is_killed_while_qemu_hangs(box):
    """Only SIGKILL reaches a QEMU whose main loop hangs or that is stopped. Its
    own `-run-with exit-with-parent=on` asks for SIGTERM, and takes the place
    of the SIGKILL that the helper asked for."""
    helper = box.start(scenario={"stuck": True})
    os.kill(helper.pid, signal.SIGKILL)
    helper.exit_code()
    box.check(until(lambda: not box.processes(), 1.0, step=0.002), "QEMU goes all the same",
              "%s, started with %s" % (box.processes(), box.record()["run_with"]))


# --- what QEMU is told ---------------------------------------------------------

def ended_well(helper):
    helper.close_stdin()
    if helper.exit_code() != 0:
        raise Trouble("the helper did not end well: " + tail(helper.stderr()))


@machine_test
def the_machine_is_built_as_asked(box):
    # One processor: not the default, and there on every host.
    helper = box.start("--cpus", "1", "--memory-mb", "1536")
    qemu = box.record()
    box.check(qemu["append"] == FROZEN, "the kernel command line is the frozen one", qemu["append"])
    box.check([qemu["kernel"], qemu["initrd"]] == [os.path.join(box.image, name) for name in ("vmlinuz", "initrd.img")],
              "kernel and initrd are the image's", (qemu["kernel"], qemu["initrd"]))
    box.check(qemu["memory_mib"] == 1536 and qemu["shared_memory"], "the memory, shared for virtiofs",
              qemu["memory_mib"])
    box.check(qemu["smp"].get("cpus") == "1", "the processors", qemu["smp"])
    box.check({**qemu["machine"], **qemu["accel"]}.get("accel") == "kvm" and qemu["machine"].get("type") == "q35",
              "q35 with KVM", (qemu["machine"], qemu["accel"]))
    box.check(qemu["cpu"] and qemu["cpu"].split(",")[0] == "host", "the host's processor", qemu["cpu"])
    box.check({"nodefaults", "no-user-config"} <= set(qemu["flags"]) and qemu["display"] == "none",
              "nothing that was not asked for", (qemu["flags"], qemu["display"]))
    denied = {key: value for key, value in qemu["sandbox"].items() if key != "enable"}
    box.check(qemu["sandbox"].get("enable") == "on" and set(denied.values()) == {"deny"} and len(denied) == 4,
              "the sandbox is on, with every restriction", qemu["sandbox"])
    box.check("virtio-rng-pci" in qemu["devices"], "a source of random numbers", qemu["devices"])
    disk = os.path.join(helper.state_dir, "vm-disk.img")
    box.check(qemu["disks"] == [{"file": disk, "format": "raw", "read_only": False}], "one disk, its own",
              qemu["disks"])
    box.check(set(qemu["shares"]) == {"sysemble-repo", "sysemble-control"}, "both shares", qemu["shares"])
    mac = str(qemu["nics"][0]["mac"]) if len(qemu["nics"]) == 1 else ""
    box.check(re.fullmatch(r"[0-9a-f]{2}(:[0-9a-f]{2}){5}", mac) and not int(mac[:2], 16) & 1,
              "one network card with an address for one machine", qemu["nics"])
    box.check(not qemu["not_played"], "no option the pretend QEMU does not play", qemu["not_played"])
    shares = {record["shared_dir"]: record for record in box.records("virtiofsd")}
    box.check(set(shares) == {os.path.realpath(box.repo), os.path.realpath(os.path.join(helper.state_dir, "control"))},
              "a virtiofsd for the repository and one for the control directory", list(shares))
    for directory, record in shares.items():
        squashed = all(rules and all(rule.startswith("squash-guest:0:%d:" % own) for rule in rules)
                       for rules, own in ((record["translate_uid"], os.getuid()),
                                          (record["translate_gid"], os.getgid())))
        box.check(not record["read_only"] and record["sandbox"] == "namespace" and squashed,
                  "%s: writable, in its sandbox, every file this user's" % os.path.basename(directory), record["argv"])
    ended_well(helper)
    other = box.start()
    box.check(box.record()["nics"][0]["mac"] != mac, "without --mac the address is random", mac)
    ended_well(other)


def without_screens(box):
    """The stand-in has none, and says so."""
    helper = box.serve("--display", "1024x768")
    helper.close_stdin()
    code = helper.exit_code()
    if code == 3 and "no screens" in helper.stderr():
        box.skip("a workspace's screen", tail(helper.stderr()))
        return True
    return False


@machine_test
def a_workspace_shows_its_screen(box):
    if without_screens(box):
        return
    plain = box.start()
    before = box.record(ppid=plain.pid)
    ended_well(plain)
    helper = box.serve("--display", "1024x768", scenario={"display_ms": 300, "ready_ms": 300})
    until(lambda: [record for record in box.records("qemu") if record.get("ppid") == helper.pid], 5)
    dark = frame(helper)
    box.fields("before the guest shows something", dark, {"ok": False, "cmd": "frame", "error": "no picture yet"})
    event = helper.event("ready")
    window = {"seq": 0, "open": False, "fullscreen": False, "resizes": False, "width": 1024, "height": 768}
    box.check(event.get("window") == window and event["save_restore"]["supported"] is False,
              "the event tells about the window and the memory", event)
    qemu = box.record(ppid=helper.pid)
    box.check(qemu["append"] == FROZEN + " sysemble.display=1", "the guest is told", qemu["append"])
    box.check(qemu["screen"] == [1024, 768] and "usb-tablet" in qemu["devices"], "a card and a pointer", qemu["devices"])
    box.check(qemu["devices"][:len(before["devices"])] == before["devices"], "behind every other device", qemu["devices"])
    box.check(not qemu["not_played"], "no option the pretend QEMU does not play", qemu["not_played"])
    path = os.path.join(helper.state_dir, "frame.png")
    shown = frame(helper)
    box.fields("a picture", shown, reply_fields(
        "frame", width=1024, height=768, seed=lambda value: isinstance(value, str) and value != "",
        bytes=lambda value: type(value) is int and value > 0))
    with open(path, "rb") as handle:
        box.check(handle.read(8) == b"\x89PNG\r\n\x1a\n", "it is a PNG in the state directory")
    os.unlink(path)
    helper.ask("pause")
    same = frame(helper, known=shown["seed"])
    box.check(same.get("unchanged") is True and same["paused"] and not os.path.exists(path),
              "the same picture is not written again, also while paused", same)
    helper.ask("resume")
    box.fields("nowhere but in the state directory", helper.ask("frame", path=os.path.join(box.work, "elsewhere.png")),
               {"ok": False, "cmd": "frame", "error": "the path is not a file in the state directory"})
    box.fields("status", helper.ask("status"), reply_fields(
        "status", ready=True, display={"width": 1024, "height": 768, "shown": False}, window=window,
        save_restore=lambda value: value["supported"] is False))
    opened = helper.ask("window", id=4, action="open", title="one", lang="en", cause="app")
    box.check(opened["ok"] is False and opened["id"] == 4 and opened["window"] == window
              and opened["error"] == "a machine has no window on Linux", "without a program there is no window", opened)
    closed = helper.ask("window", id=5, action="close", cause="system")
    box.check(closed["ok"] is True and closed["id"] == 5, "closing it is done", closed)
    ended_well(helper)
    left = [name for name in os.listdir(helper.state_dir) if name.startswith("screen")]
    box.check(left == [], "nothing of the pictures stays", left)


WINDOW = os.path.join(FAKE, "window")


def change(box, helper, what, kind, cause, **window):
    """One event of the window's, and the state it leaves."""
    event = helper.event("window")
    box.check(event.get("kind") == kind and event.get("cause") == cause
              and all(event["window"][key] == value for key, value in window.items())
              and re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", event["at"]) is not None, what, event)
    return event


def a_window(box, helper, name):
    """What is the same for a workspace and a target."""
    qemu = lambda: box.record(ppid=helper.pid)  # noqa: E731
    box.check(qemu()["vnc"] == "none", "QEMU is ready for a client, and listens nowhere", qemu()["vnc"])
    show = {"action": "open", "title": name, "lang": "zh", "cause": "app"}
    helper.write(json.dumps({"cmd": "window", "id": 1, **show}).encode() + b"\n")
    change(box, helper, "it opens", "open", "app", seq=1, open=True, fullscreen=False)
    answer = helper.next("the answer")[1]
    box.fields("and the answer follows", answer, {
        "ok": True, "cmd": "window", "id": 1, "ms": lambda value: type(value) is int,
        "window": lambda value: value["seq"] == 1 and value["open"] is True})
    program = box.record("window")
    box.check(program["ppid"] == helper.pid and program["argv"][0] == "--machine-window"
              and sorted(program["fds"]) == sorted(["0", "1", "2", *program["argv"][1:]])
              and program["death_signal"] == signal.SIGKILL and program["display"] == "wayland-9",
              "the program gets two sockets and nothing else, and ends with the helper", program)
    box.check(until(lambda: box.record("window").get("greeting") == "RFB 003.008\n", 5), "it has QEMU's remote display")
    status = helper.ask("status")
    box.check(status["display"]["shown"] is True and status["window"]["open"] is True, "status knows", status)

    os.kill(program["pid"], signal.SIGUSR2)
    change(box, helper, "the user fills the screen", "fullscreen_enter", "window", seq=2, fullscreen=True)
    helper.ask("pause")
    helper.ask("resume")
    told = lambda: [event["running"] for event in box.record("window")["events"] if event.get("do") == "machine"]  # noqa: E731
    box.check(until(lambda: told() == [False, True], 5), "the program hears of a pause", told())
    again = helper.ask("window", id=2, fullscreen=True, **show)
    box.check(again["ok"] and again["window"]["seq"] == 2, "what is so already changes nothing", again)
    helper.write(json.dumps({"cmd": "window", "id": 3, "action": "close", "cause": "system"}).encode() + b"\n")
    change(box, helper, "closing leaves full screen first", "fullscreen_exit", "system", seq=3, open=True, fullscreen=False)
    change(box, helper, "and then the window", "close", "system", seq=4, open=False)
    box.check(helper.next("the answer")[1].get("id") == 3, "and the answer follows")
    box.check(until(lambda: any(event["what"] == "watched no more" for event in qemu()["events"]), 5)
              and program["pid"] not in box.processes(), "the program has gone, and QEMU's client with it")

    for number, what, cause in ((signal.SIGUSR1, "the user closes it", "window"), (signal.SIGHUP, "the program crashes", "program")):
        helper.write(json.dumps({"cmd": "window", "id": 9, **show}).encode() + b"\n")
        helper.event("window")
        helper.next("the answer")
        os.kill(box.record("window")["pid"], number)
        change(box, helper, what, "close", cause, open=False)
    box.check("ended by itself: the pretend window crashed" in helper.stderr(), "a crash is in the log", tail(helper.stderr()))
    helper.write(json.dumps({"cmd": "window", "id": 10, **show}).encode() + b"\n")
    helper.event("window")
    helper.next("the answer")


@machine_test
def a_window_is_drawn_by_a_program_of_its_own(box):
    if without_screens(box) or without_targets(box):
        return
    session = {"WAYLAND_DISPLAY": "wayland-9", "DISPLAY": None}
    helper = box.serve("--display", "1024x768", "--window-program", WINDOW, **session)
    helper.event("ready")
    a_window(box, helper, "one")
    # Still open: it goes with the machine.
    ended_well(helper)
    box.nothing_left()

    helper = target(box, "--window-program", WINDOW, **session)
    helper.event("ready")
    a_window(box, helper, "one / web")
    helper.ask("stop")
    helper.ends_with("stop-command", 0, "stop")
    box.check("display: was shown" in helper.stderr(), "the log says that it was seen", tail(helper.stderr()))
    box.nothing_left()

    # The program goes because its picture has ended: it did not end the window.
    show = {"id": 1, "action": "open", "title": "one", "lang": "zh", "cause": "app"}
    for what, end, reason, code in (
            ("the guest powers off under an open window", lambda _: helper.ask("shutdown"), "guest-stopped", 0),
            ("QEMU dies under an open window", lambda qemu: os.kill(qemu["pid"], signal.SIGKILL), "error", 1)):
        helper = target(box, "--window-program", WINDOW, scenario={"button_before_ready": "kept"}, **session)
        helper.event("ready")
        helper.write(json.dumps({"cmd": "window", **show}).encode() + b"\n")
        helper.event("window")
        helper.next("the answer")
        end(box.record(ppid=helper.pid))
        helper.ends_with(reason, code, what)


@machine_test
def a_window_that_does_not_come_up(box):
    if without_screens(box):
        return
    show = {"id": 1, "action": "open", "title": "one", "lang": "zh", "cause": "app"}
    helper = box.start("--display", "1024x768", "--window-program", WINDOW, WAYLAND_DISPLAY=None, DISPLAY="")
    nowhere = helper.ask("window", **show)
    box.check(nowhere["ok"] is False and nowhere["error"] == "no screen" and not box.records("window"),
              "nobody is logged in who could see it", nowhere)
    ended_well(helper)
    helper = box.start("--display", "1024x768", "--window-program", WINDOW, DISPLAY=":9",
                       scenario={"window": {"error": "cannot open display"}})
    broken = helper.ask("window", **show)
    box.check(broken["ok"] is False and broken["error"].endswith("cannot open display") and broken["window"]["seq"] == 0,
              "the program's own words", broken)
    ended_well(helper)
    helper = box.start("--display", "1024x768", "--window-program", WINDOW, DISPLAY=":9", scenario={"refuse": ["add_client"]})
    refused = helper.ask("window", **show)
    commands = [event["name"] for event in box.record(ppid=helper.pid)["events"] if event["what"] == "command"]
    box.check(refused["ok"] is False and "add_client" in refused["error"] and commands[-1] == "closefd",
              "QEMU does not want a client", (refused, commands))
    ended_well(helper)
    helper = box.start("--display", "1024x768", "--window-program", WINDOW, DISPLAY=":9",
                       scenario={"window": {"slow_ms": 700}})
    helper.write(json.dumps({"cmd": "window", **show}).encode() + b"\n" + b'{"cmd":"status"}\n')
    status = helper.next("the answer to 'status'")[1]
    box.check(status.get("cmd") == "status" and status["window"]["open"] is False, "others are answered meanwhile", status)
    helper.event("window")
    box.check(helper.next("the answer")[1]["ok"] is True, "and then it is there")
    ended_well(helper)


@machine_test
def mac_no_repo_repo_ro_runner_and_egress(box):
    cases = (
        ("--mac", ["--mac", MAC.upper()], True, ""),
        ("--no-repo", [], False, " sysemble.norepo=1"),
        ("--repo-ro", ["--repo-ro"], True, " sysemble.repo=ro"),
        ("--mode runner", ["--mode", "runner"], True, " sysemble.runner=1"),
        ("--egress off", ["--egress", "off"], True, " sysemble.egress=off"),
        ("--egress on", ["--egress=on", "--mode=env"], True, ""),
        ("--repo-ro --egress off", ["--repo-ro", "--egress", "off"], True, " sysemble.repo=ro sysemble.egress=off"),
        ("--no-repo --egress off --mode runner", ["--egress", "off", "--mode", "runner"], False,
         " sysemble.norepo=1 sysemble.runner=1"),
    )
    for what, extra, repo, markers in cases:
        shutil.rmtree(box.fakes)
        os.mkdir(box.fakes)
        isolated = "runner" in what or "off" in what
        # A closed machine needs no passt, so it must start without one.
        changes = {"SYSEMBLE_VM_PASST": "/nonexistent/passt"} if isolated else {}
        helper = box.start(*extra, repo=repo, **changes)
        qemu = box.record()
        box.check(qemu["append"] == FROZEN + markers, what + ": the kernel command line", qemu["append"])
        if what == "--mac":
            box.check(qemu["nics"][0]["mac"].lower() == MAC, what + ": the card's address", qemu["nics"])
        box.check(("sysemble-repo" in qemu["shares"]) == repo, what + ": the repository is %sshared"
                  % ("" if repo else "not "), list(qemu["shares"]))
        read_only = {tag: share["read_only"] for tag, share in qemu["shares"].items()}
        box.check(not read_only["sysemble-control"] and read_only.get("sysemble-repo", False) == ("--repo-ro" in what),
                  what + ": who may write what", read_only)
        nets = list(qemu["netdevs"].values())
        if isolated:
            network = nets[0] if len(nets) == 1 else {}
            closed = {key: network.get(key) for key in ("type", "restrict", "ipv6")}
            box.check(closed == {"type": "user", "restrict": "on", "ipv6": "off"},
                      what + ": QEMU's own network, with no way out", nets)
        else:
            passt = box.record("passt")
            options = passt["options"]
            box.check([net["type"] for net in nets] == ["stream"] and "--ipv4-only" in options
                      and "--no-map-gw" in options and options.get("--map-host-loopback", ["none"]) == ["none"],
                      what + ": passt, without a way to this machine's own services", passt["argv"])
            box.check("--no-dhcp" not in options and options.get("--address") in ([ADDRESS], [ADDRESS + "/24"])
                      and options.get("--gateway") == ["192.168.64.1"],
                      what + ": it answers DHCP, with the net file's values",
                      passt["argv"])
        rules = qemu["forwards"] if isolated else box.record("passt")["forwards"]
        box.check(len(rules) == 1 and rules[0][0] == "127.0.0.1" and rules[0][-1] == 22,
                  what + ": one forwarded port, on 127.0.0.1", rules)
        box.check(banner(box, helper.state()["ssh_socket"]), what + ": the guest's port 22 is reached")
        ended_well(helper)


@machine_test
def without_a_net_file_the_guest_still_gets_an_address(box):
    """The runtime writes the file before every start; on macOS a machine
    without it uses DHCP, closed or not. QEMU's restricted network answers DHCP
    without naming a router, which the bootstrap of a closed machine needs."""
    for what, extra in (("passt", []), ("QEMU's network", ["--egress", "off"])):
        state = box.state_dir("dhcp-%d" % len(extra), network=False)
        helper = box.serve(*extra, state=state)
        event = helper.event("ready")
        box.check(re.fullmatch(r"192\.168\.64\.\d+", event["guest_ip"]), what + ": from the usual subnet", event)
        box.check(banner(box, event["ssh_socket"]), what + ": and the guest is reached there")
        ended_well(helper)


@machine_test
def net_fd_is_the_only_network(box):
    ours, theirs = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
    try:
        ours.settimeout(5)
        helper = box.serve("--mode", "runner", "--net-fd", str(theirs.fileno()), "--mac", MAC, repo=False,
                           pass_fds=[theirs.fileno()], SYSEMBLE_VM_PASST="/nonexistent/passt")
        event = helper.event("ready")
        qemu = box.record()
        box.check("ssh_socket" not in event and helper.state().get("ssh_socket") is None,
                  "there is no SSH socket: the runtime holds the other end", event)
        box.check([net["type"] for net in qemu["netdevs"].values()] == ["dgram"] and not qemu["forwards"],
                  "one card, on that descriptor", qemu["netdevs"])
        box.check(qemu["append"] == FROZEN + " sysemble.norepo=1 sysemble.runner=1", "the kernel command line",
                  qemu["append"])
        hello = ours.recv(2000)
        own = bytes(int(part, 16) for part in MAC.split(":"))
        box.check(hello[6:12] == own, "the guest's frames come out with the given address", hello.hex())
        ask = (b"\xff" * 6 + b"\x02" * 6 + bytes.fromhex("08060001080006040001") + b"\x02" * 6
               + socket.inet_aton("192.168.64.1") + bytes(6) + socket.inet_aton(ADDRESS))
        ours.send(ask)
        answer = ours.recv(2000)
        box.check(answer[:6] == b"\x02" * 6 and answer[22:28] == own, "and frames go in", answer.hex())
        helper.close_stdin()
        helper.ends("stdin-eof")
        helper = box.serve("--net-fd", str(theirs.fileno()), "--mac", MAC, pass_fds=[theirs.fileno()],
                           SYSEMBLE_VM_PASST="/nonexistent/passt")
        helper.event("ready")
        box.check(box.record()["append"] == FROZEN and not box.record()["forwards"], "the same for a workspace",
                  box.record()["netdevs"])
        ended_well(helper)
    finally:
        ours.close()
        theirs.close()


@machine_test
def children_cannot_outlive_the_helper_and_inherit_nothing_else(box):
    helper = box.start("--repo-ro")
    records = box.records("qemu") + box.records("virtiofsd") + box.records("passt")
    box.check(sorted(record["name"] for record in records) == ["passt", "qemu", "virtiofsd", "virtiofsd"],
              "one QEMU, two virtiofsd, one passt", [record["name"] for record in records])
    for record in records:
        box.check(record["ppid"] == helper.pid and record["death_signal"] == signal.SIGKILL,
                  "%s is the helper's own child and dies with it" % record["name"], record)
        named = set(re.findall(r"(?:fd=|str=|--fd[= ]|-F )(\d+)", " ".join(record["argv"])))
        extra = {number: target for number, target in record["fds"].items() if number not in {"0", "1", "2"} | named}
        box.check(not extra and record["fds"].get("0") == "/dev/null",
                  "%s inherits only the descriptors its arguments name" % record["name"], record["fds"])
        box.check(helper.process.stdout and record["fds"].get("1") == record["fds"].get("2")
                  and record["fds"].get("1", "").startswith(helper.state_dir),
                  "%s writes to a log in the state directory, not to our stdout" % record["name"], record["fds"])
    ended_well(helper)


@machine_test
def an_older_qemu_and_a_host_without_user_namespaces(box):
    helper = box.start(scenario={"version": "10.0.0"})
    box.check("exit-with-parent" not in box.record()["run_with"], "QEMU 10.0 is not given what came with 10.2",
              box.record()["run_with"])
    ended_well(helper)
    helper = box.start(scenario={"virtiofsd": {"no_user_namespaces": True}})
    box.check({share["sandbox"] for share in box.records("virtiofsd")[-2:]} == {"none"},
              "virtiofsd runs without its sandbox where it cannot have one",
              [share["argv"] for share in box.records("virtiofsd")])
    said = [warning for warning in helper.state().get("warnings", []) if "without its sandbox" in warning]
    box.check(len(said) == 1, "and says so to the user, once for both", helper.state().get("warnings"))
    ended_well(helper)


@machine_test
def the_disk_is_cloned_once_and_kept(box):
    source = os.path.join(box.image, "disk.img")
    before = os.stat(source)
    state = box.state_dir()
    helper = box.start(state=state)
    path = os.path.join(state, "vm-disk.img")
    found = os.stat(path)
    box.check(found.st_size == DISK_SIZE, "as large as the image's", found.st_size)
    box.check(found.st_blocks * 512 < 8 * MIB, "its holes are kept", "%d bytes on disk" % (found.st_blocks * 512))
    with open(path, "rb") as disk:
        near = disk.read(4)
        disk.seek(FAR_OFFSET)
        box.check((near, disk.read(3)) == (b"near", b"far"), "its contents are the image's", near)
    box.check(box.record().get("boots") == 1, "the guest's first boot", box.record().get("boots"))
    ended_well(helper)
    again = box.start(state=state)
    box.check(box.record().get("boots") == 2 and os.stat(path).st_ino == found.st_ino,
              "the second start uses the same disk", box.record().get("boots"))
    ended_well(again)
    after = os.stat(source)
    box.check((before.st_mtime_ns, before.st_size) == (after.st_mtime_ns, after.st_size), "the image is untouched")
    box.check(not [name for name in os.listdir(state) if "vm-disk" in name and name != "vm-disk.img"],
              "no unfinished copy lies around", os.listdir(state))


@machine_test
def extra_disks_come_in_order(box):
    paths = [os.path.join(box.root, name) for name in ("b.img", "a.img", "colon:ro.img")]
    for path in paths:
        with open(path, "wb") as disk:
            disk.truncate(MIB)
    helper = box.start("--extra-disk", paths[0], "--extra-disk=%s:ro" % paths[1], "--extra-disk", paths[2])
    disks = [(disk["file"], disk["format"], disk["read_only"]) for disk in box.record()["disks"]]
    box.check(disks == [(os.path.join(helper.state_dir, "vm-disk.img"), "raw", False), (paths[0], "raw", False),
                        (paths[1], "raw", True), (paths[2], "raw", False)], "/dev/vda, vdb, vdc, vdd", disks)
    ended_well(helper)


@machine_test
def paths_with_commas_spaces_and_other_letters(box):
    """QEMU splits its arguments at commas."""
    odd = os.path.join(box.work, "a, b=c 100%")
    os.mkdir(odd)
    extra = os.path.join(odd, "extra, one.img")
    with open(extra, "wb") as disk:
        disk.truncate(MIB)
    image = os.path.join(odd, "image,dir")
    os.rename(box.image, image)
    box.image = image
    repo = os.path.join(odd, "repo,id=x")
    os.rename(box.repo, repo)
    box.repo = repo
    helper = box.start("--extra-disk", extra, state=box.state_dir("a, b=c 100%/state,dir"))
    qemu = box.record()
    box.check([disk["file"] for disk in qemu["disks"]] == [os.path.join(helper.state_dir, "vm-disk.img"), extra],
              "the disks", qemu["disks"])
    box.check(qemu["shares"]["sysemble-repo"]["directory"] == os.path.realpath(repo), "the shares", qemu["shares"])
    box.check("Linux version" in helper.serial(), "the serial log", tail(helper.serial()))
    box.check(banner(box, helper.state()["ssh_socket"]), "the SSH socket")
    helper.close_stdin()
    helper.ends("stdin-eof")


@machine_test
def the_serial_log_and_the_test_hooks(box):
    state = box.state_dir()
    ended_well(box.start(state=state))
    helper = box.start(state=state)
    box.check(helper.serial().count("Linux version") == 1, "the serial log begins anew with every start",
              tail(helper.serial()))
    ended_well(helper)
    fifo = os.path.join(box.root, "console")
    os.mkfifo(fifo)
    helper = box.serve("--shutdown-timeout", "1", repo=False, SYSEMBLE_VM_TEST_EXTRA_CMDLINE="init=/bin/sh",
                       SYSEMBLE_VM_TEST_SERIAL_INPUT=fifo)
    if not until(lambda: "/bin/sh:" in helper.serial(), 5):
        raise Trouble("no shell on the console; the helper said: " + tail(helper.stderr()))
    box.check(box.record()["append"] == FROZEN + " sysemble.norepo=1 init=/bin/sh",
              "SYSEMBLE_VM_TEST_EXTRA_CMDLINE comes last", box.record()["append"])
    for _ in range(2):  # a writer that closes the pipe must not end the console's input
        writer = os.open(fifo, os.O_WRONLY | os.O_NONBLOCK)
        os.write(writer, b"cat /proc/cmdline\n")
        os.close(writer)
        time.sleep(0.1)
    box.check(until(lambda: helper.serial().count(FROZEN + " sysemble.norepo=1 init=/bin/sh") >= 3, 5),
              "SYSEMBLE_VM_TEST_SERIAL_INPUT is typed into the console", tail(helper.serial()))
    helper.close_stdin()
    helper.exit_code()


# --- connect -------------------------------------------------------------------

class Connection:
    """`sysemble-vm connect <socket>`, as ssh would run it."""

    def __init__(self, box, path):
        self.process = subprocess.Popen([HELPER, "connect", path], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.PIPE, env=box.environment(), start_new_session=True)
        self.data = bytearray()
        self.ended = False
        self.reader = threading.Thread(target=self.receive, daemon=True)
        self.reader.start()

    def receive(self):
        while True:
            data = os.read(self.process.stdout.fileno(), 65536)
            if not data:
                self.ended = True
                return
            self.data += data

    def close(self):
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait(5)
        self.reader.join(2)
        for stream in (self.process.stdin, self.process.stdout, self.process.stderr):
            try:
                stream.close()
            except OSError:
                pass


HELLO = b"SSH-2.0-PretendGuest_1.0\r\n"


def banner(box, path):
    connection = Connection(box, path)
    try:
        return until(lambda: bytes(connection.data) == HELLO, 5)
    finally:
        connection.close()


@machine_test
def connect_joins_stdin_and_stdout_to_the_guest(box):
    for what, extra in (("passt", []), ("QEMU's network", ["--egress", "off"])):
        helper = box.start(*extra)
        path = helper.state()["ssh_socket"]
        one = Connection(box, path)
        two = Connection(box, path)
        box.check(until(lambda: bytes(one.data) == HELLO and bytes(two.data) == HELLO, 5),
                  what + ": the guest speaks first, on two connections at once", (bytes(one.data), bytes(two.data)))
        payload = os.urandom(4 * MIB)
        writer = threading.Thread(target=lambda: (one.process.stdin.write(payload), one.process.stdin.flush()),
                                  daemon=True)
        writer.start()
        whole = until(lambda: len(one.data) >= len(HELLO) + len(payload), 30)
        box.check(whole and bytes(one.data) == HELLO + payload, what + ": 4 MiB there and back are unchanged",
                  "%d bytes came back" % len(one.data))
        two.process.stdin.write(b"last words")
        two.process.stdin.close()
        box.check(until(lambda: two.ended, 5) and bytes(two.data) == HELLO + b"last wordsgoodbye\n",
                  what + ": the end of stdin is passed on, and what the guest says after it still comes",
                  bytes(two.data)[:80])
        box.check(two.process.wait(5) == 0, what + ": then it exits 0", two.process.returncode)
        helper.ask("pause")
        late = Connection(box, path)
        time.sleep(0.4)
        box.check(not late.data and not late.ended, what + ": a paused guest says nothing", bytes(late.data))
        helper.ask("resume")
        box.check(until(lambda: bytes(late.data) == HELLO, 5), what + ": and says it after the pause", bytes(late.data))
        helper.close_stdin()
        box.check(helper.exit_code() == 0, what + ": the machine ends with connections open")
        box.check(until(lambda: one.ended and late.ended, 2) and one.process.wait(2) is not None,
                  what + ": which end with it")
        for connection in (one, two, late):
            connection.close()
        box.nothing_left(what + ": no process and no socket file is left")


@machine_test
def connect_works_as_the_proxy_command_of_ssh(box):
    ssh = shutil.which("ssh")
    if not ssh:
        return box.skip("ssh", "there is no ssh here")
    odd = os.path.join(box.work, "it's 100% 项目")
    os.mkdir(odd)
    link = os.path.join(odd, "sysemble-vm")
    os.symlink(os.path.abspath(HELPER), link)
    helper = box.start()
    done = subprocess.run(
        [ssh, "-v", "-F", "none", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", "UserKnownHostsFile=/dev/null",
         "-o", "StrictHostKeyChecking=yes", "-o", "ProxyCommand=" + proxy_command(link, helper.state()["ssh_socket"]),
         "dev@" + ADDRESS, "true"], stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
        env=box.environment(SHELL="/bin/sh"))
    box.check(b"PretendGuest_1.0" in done.stderr, "ssh hears the guest, whatever the helper's path",
              tail(done.stderr.decode(errors="replace")))
    ended_well(helper)


def proxy_command(helper, path):
    """For ssh with SHELL=/bin/sh: quoted for the shell, % doubled for ssh."""
    return "'%s' connect %s" % (helper.replace("'", "'\\''").replace("%", "%%"), path)


# --- KVM -----------------------------------------------------------------------

@machine_test
def without_kvm_nothing_is_started(box):
    state = os.path.join(box.work, "untouched")
    code, out, error = box.run(box.arguments(state), SYSEMBLE_VM_TEST_KVM="/nonexistent/kvm")
    if code == 0:
        return box.skip("no KVM", "the helper does not take SYSEMBLE_VM_TEST_KVM, and this host has KVM")
    box.check(code == 3 and "kvm" in error.lower() and not out and not os.path.exists(state),
              "exit 3, KVM is named, and nothing was touched", "exit %d: %s" % (code, tail(error)))


# --- targets -------------------------------------------------------------------

class Target(Helper):
    """`serve --mode target`; what it leaves is not a workspace's record."""

    def ends_with(self, reason, code, what):
        got = self.exit_code()
        rest = self.remaining()
        wanted = {"event": "teardown", "reason": reason, "state": "stopped", "paused": False}
        self.box.check(got == code and rest == [wanted], "%s: exit %d and one teardown event" % (what, code),
                       "exit %d, %s; it said: %s" % (got, rest, tail(self.stderr())))
        self.box.nothing_left("%s: no process is left" % what)


def firmware(box, *features):
    """The description of a pretend firmware, before all others by its name."""
    directory = box.make("config-%d" % len(os.listdir(box.root)))
    os.makedirs(os.path.join(directory, "qemu/firmware"))
    for name in ("CODE.fd", "VARS.fd"):
        with open(os.path.join(directory, name), "wb") as handle:
            handle.write(b"pretend " + name.encode())
    flash = lambda name: {"filename": os.path.join(directory, name), "format": "raw"}  # noqa: E731
    with open(os.path.join(directory, "qemu/firmware/00-pretend.json"), "w", encoding="utf-8") as handle:
        json.dump({"interface-types": ["uefi"], "features": list(features),
                   "mapping": {"device": "flash", "executable": flash("CODE.fd"), "nvram-template": flash("VARS.fd")},
                   "targets": [{"architecture": "x86_64", "machines": ["pc-q35-*"]}]}, handle)
    return directory


def target(box, *extra, scenario=None, state=None, config=None, pass_fds=(), **environment):
    state = state or box.make("状态/target-%d" % len(box.helpers))
    disk = os.path.join(state, "disk.img")
    if not os.path.exists(disk):
        shutil.copy(os.path.join(box.image, "disk.img"), disk)
    arguments = ["serve", "--mode", "target", "--state-dir", state, "--name", "web", "--disk", disk, "--cpus", "2",
                 "--memory-mb", "512", "--display", "1024x768", "--control-stdin", *extra]
    helper = Target(box, state, arguments, box.environment(scenario, XDG_CONFIG_HOME=config or firmware(box), **environment), pass_fds)
    box.helpers.append(helper)
    return helper


def without_targets(box):
    """The stand-in has none, and says so."""
    helper = target(box)
    helper.close_stdin()
    code = helper.exit_code()
    if code == 3 and "no targets" in helper.stderr():
        box.skip("targets", tail(helper.stderr()))
        return True
    return False


def frame(helper, **more):
    return helper.ask("frame", path=os.path.join(helper.state_dir, "frame.png"), **more)


@machine_test
def a_target_is_started_through_its_firmware(box):
    if without_targets(box):
        return
    config = firmware(box)
    ours, theirs = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
    helper = target(box, "--net-fd", str(theirs.fileno()), "--mac", MAC, config=config, pass_fds=(theirs.fileno(),))
    theirs.close()
    ready = helper.event("ready")
    box.fields("the ready event", ready, {
        "event": "ready", "state": "running", "name": "web", "pid": helper.pid,
        "boot_id": lambda value: isinstance(value, str) and len(value) == 36,
        "started_at": lambda value: re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", value) is not None,
        "save_restore": lambda value: (value.get("supported"), value.get("kind"), value.get("system")) == (
            False, "system", "Linux") and isinstance(value.get("error"), str),
        "window": {"seq": 0, "open": False, "fullscreen": False, "resizes": False, "width": 1024, "height": 768}})
    record = box.record()
    variables = os.path.join(helper.state_dir, "efi-vars.fd")
    box.check(record["flash"] == [{"file": os.path.join(config, "CODE.fd"), "format": "raw", "read_only": True},
                                  {"file": variables, "format": "raw", "read_only": False}],
              "the firmware is read-only and the variables are its own", record["flash"])
    box.check(stat.S_IMODE(os.stat(variables).st_mode) == 0o600 and read(variables) == "pretend VARS.fd",
              "the variables are a copy of the template, for the user alone")
    said = json.loads(read(os.path.join(helper.state_dir, "firmware.json")))
    box.check(said == {"code": {"path": os.path.join(config, "CODE.fd"), "format": "raw"},
                       "variables": {"path": os.path.join(config, "VARS.fd"), "format": "raw"}},
              "which firmware it was is written down", said)
    box.check(record["kernel"] is None and not record["shares"] and not box.records("virtiofsd")
              and not box.records("passt"), "no kernel, no share, no network of the helper's", record["shares"])
    box.check(record["screen"] == [1024, 768] and "usb-tablet" in record["devices"] and "usb-kbd" not in record["devices"],
              "a screen, a USB pointer, and no USB keyboard", record["devices"])
    box.check([disk["file"] for disk in record["disks"]] == [os.path.join(helper.state_dir, "disk.img")]
              and record["memory_mib"] == 512 and record["smp"].get("cpus") == "2", "the one disk, the size asked for",
              (record["disks"], record["memory_mib"], record["smp"]))
    box.check(record["nics"] == [{"mac": MAC, "netdev": "net0"}] and record["netdevs"]["net0"]["type"] == "dgram",
              "one card, on the runtime's socket", record["nics"])
    helper.close_stdin()
    helper.ends_with("stdin-eof", 0, "a closed channel")
    ours.close()

    with open(variables, "w", encoding="utf-8") as handle:
        handle.write("changed by the guest")
    again = target(box, state=helper.state_dir, config=config)
    again.event("ready")
    second = box.record(ppid=again.pid)
    box.check(second["uuid"] == record["uuid"] and len(second["uuid"]) == 36 and read(variables) == "changed by the guest",
              "a second start is the same machine with its variables", (record["uuid"], second["uuid"]))
    box.check(second["nics"] == [] and second["netdevs"] == {}, "without --net-fd it has no card", second["nics"])
    again.ask("stop")
    again.ends_with("stop-command", 0, "stop")


@machine_test
def a_target_shows_its_screen_and_takes_input(box):
    if without_targets(box):
        return
    helper = target(box, scenario={"display_ms": 400})
    helper.event("ready")
    first = frame(helper)
    box.check(first["ok"] is False and first["kind"] == "no_picture", "nothing to see before the guest shows something", first)
    shown = until(lambda: next((answer for answer in [frame(helper)] if answer["ok"]), None))
    box.fields("a picture", shown or {}, {
        "ok": True, "cmd": "frame", "state": "running", "paused": False, "width": 1024, "height": 768,
        "seed": lambda value: isinstance(value, str) and value != "", "bytes": lambda value: type(value) is int and value > 0})
    path = os.path.join(helper.state_dir, "frame.png")
    with open(path, "rb") as handle:
        box.check(handle.read(8) == b"\x89PNG\r\n\x1a\n", "it is a PNG in the state directory")
    os.unlink(path)
    same = frame(helper, known=shown["seed"])
    box.check(same.get("unchanged") is True and not os.path.exists(path), "the same picture is not written again", same)
    outside = helper.ask("frame", path=os.path.join(box.work, "elsewhere.png"))
    box.check(outside["ok"] is False and outside["kind"] == "invalid", "nowhere but in the state directory", outside)

    inputs = lambda: [event["events"] for event in box.record()["events"] if event["what"] == "input"]  # noqa: E731
    keys = helper.ask("keys", presses=[{"mods": ["shift"], "keys": [{"code": 0, "chars": "A", "plain": "a", "fn": False}]},
                                       {"mods": [], "keys": [{"code": 36}]}], hold_ms=5, gap_ms=5)
    box.check(keys["ok"] and keys["sent"] == 2 and inputs() == [
        ["shift down"], ["a down"], ["a up"], ["shift up"], ["ret down"], ["ret up"]], "a press is a press", inputs())
    box.check(frame(helper, known=shown["seed"]).get("unchanged") is None, "a picture that has changed is another one")
    before = len(inputs())
    pointer = helper.ask("pointer", gap_ms=1, actions=[{"action": "click", "x": 1023, "y": 0, "button": "left"},
                                                       {"action": "scroll", "lines": 1}])
    box.check(pointer["ok"] and (pointer["width"], pointer["height"]) == (1024, 768) and inputs()[before:] == [
        ["x=32752", "y=21"], ["left down"], ["left up"], ["wheel-down down", "wheel-down up"]],
        "the pointer points at the middle of a pixel", inputs()[before:])
    before = len(inputs())
    for what, command in (("keys", {"presses": [{"keys": [{"code": 999}]}]}),
                          ("pointer", {"actions": [{"action": "move", "x": 1024, "y": 0}]}), ("serial", {"data": "?"})):
        answer = helper.ask(what, **command)
        box.check(answer["ok"] is False and answer["kind"] == "invalid", "%s: nonsense is refused" % what, answer)
    box.check(len(inputs()) == before, "and nothing of it was sent")

    serial = helper.ask("serial", data="aGVsbG8gdGhlcmUK")
    log = os.path.join(helper.state_dir, "serial.log")
    box.check(serial["sent"] == 12 and until(lambda: "hello there" in read(log), 5), "the serial port both ways", read(log))

    helper.ask("pause")
    refusals = [helper.ask("keys", presses=[]), helper.ask("pointer", actions=[]), helper.ask("serial", data="")]
    box.check(all(answer["ok"] is False and answer["kind"] == "paused" for answer in refusals) and frame(helper)["ok"],
              "paused: no input, but a picture", refusals)
    box.check(helper.ask("status")["paused"] is True and helper.ask("resume")["paused"] is False, "status knows, resume works")
    for what, more in (("window", {"id": 4, "action": "open"}), ("save", {"path": os.path.join(helper.state_dir, "memory")}),
                       ("dance", {})):
        answer = helper.ask(what, **more)
        box.check(answer["ok"] is False and isinstance(answer["error"], str), "%s is refused by name" % what, answer)
    closed = helper.ask("window", id=5, action="close", cause="system")
    box.check(closed["ok"] is True and closed["id"] == 5 and closed["window"]["open"] is False,
              "closing the window it does not have is done", closed)
    helper.ask("stop")
    helper.ends_with("stop-command", 0, "stop")
    box.check("system_powerdown" not in str(box.record()["events"]), "nobody pressed its power button")
    box.check("display: never shown" in helper.stderr(), "the log says that nobody looked on", tail(helper.stderr()))


@machine_test
def a_target_ends_like_the_machine_it_is(box):
    if without_targets(box):
        return
    for what, scenario, reason, code in (
            ("the guest powers off", {"poweroff_ms": 100}, "guest-stopped", 0),
            ("QEMU dies", {"crash_ms": 100}, "error", 1)):
        helper = target(box, scenario=scenario)
        helper.event("ready")
        helper.ends_with(reason, code, what)
    helper = target(box, scenario={"reboot_ms": 100})
    helper.event("ready")
    again = until(lambda: any(event["what"] == "RESET" for event in box.record(ppid=helper.pid)["events"]), 5)
    box.check(again and helper.ask("status")["ok"], "a guest that restarts goes on")
    helper.process.send_signal(signal.SIGTERM)
    helper.ends_with("sigterm", 0, "SIGTERM")

    helper = target(box)
    helper.event("ready")
    helper.process.kill()
    helper.exit_code()
    box.nothing_left("a killed helper leaves no machine")

    helper = target(box, scenario={"start_error": {"message": "no such thing", "code": 1}})
    code = helper.exit_code()
    box.check(code == 4 and not helper.remaining() and "no such thing" in helper.stderr(),
              "a QEMU that does not start: exit 4 with its words", "exit %d: %s" % (code, tail(helper.stderr())))
    helper = target(box, "--memory-mb", "64")
    box.check(helper.exit_code() == 2, "too little memory: exit 2", tail(helper.stderr()))


@machine_test
def a_target_reaches_out_through_a_card_of_its_own(box):
    if without_targets(box):
        return
    out = "02:34:00:00:00:07"
    helper = target(box, "--outbound-mac", out)
    helper.event("ready")
    record, passt = box.record(), box.record("passt")
    box.check(record["nics"] == [{"mac": out, "netdev": "net1"}] and record["netdevs"]["net1"]["type"] == "stream",
              "one card, joined with passt", (record["nics"], record["netdevs"]))
    box.check(not passt["forwards"], "nothing leads in through it", passt["forwards"])
    helper.ask("stop")
    helper.ends_with("stop-command", 0, "stop")
    box.nothing_left("passt goes with the machine")

    helper = target(box, "--outbound-mac", out, scenario={"passt": {"exit_ms": 300}})
    helper.event("ready")
    helper.ends_with("error", 1, "a machine that has lost its way out")

    started = len(box.records("qemu"))
    state = box.make("no-passt")
    shutil.copy(os.path.join(box.image, "disk.img"), os.path.join(state, "disk.img"))
    code, _, error = box.run(
        ["serve", "--mode", "target", "--state-dir", state, "--name", "web", "--disk", os.path.join(state, "disk.img"),
         "--control-stdin", "--outbound-mac", out],
        XDG_CONFIG_HOME=firmware(box), SYSEMBLE_VM_PASST="/nonexistent/passt")
    box.check(code == 3 and "passt" in error and len(box.records("qemu")) == started and os.listdir(state) == ["disk.img"],
              "without passt it is refused before anything is touched", "exit %d: %s" % (code, tail(error)))


@machine_test
def a_target_with_more_disks_a_disc_and_sticks(box):
    if without_targets(box):
        return
    files = box.make("disks")

    def image(name, size=4096):
        path = os.path.join(files, name)
        with open(path, "wb") as handle:
            handle.truncate(size)
        return path
    data, other, disc, stick, fixed = (image(name) for name in ("a", "b", "disc.iso", "stick", "fixed"))
    helper = target(box, "--disc", disc, "--data-disk", data, "--usb-disk-ro", fixed, "--data-disk", other,
                    "--usb-disk", stick, scenario={"button_before_ready": "seen"})
    helper.event("ready")
    record = box.record()
    box.check([(disk["file"], disk["read_only"]) for disk in record["disks"]] == [
        (os.path.join(helper.state_dir, "disk.img"), False), (data, False), (other, False)],
        "the main disk is the first, the data disks follow", record["disks"])
    box.check([(disk["device"], disk["file"], disk["read_only"]) for disk in record["removable"]] == [
        ("ide-cd", disc, True), ("usb-storage", fixed, True), ("usb-storage", stick, False)],
        "then the disc in a drive, then the sticks on USB", record["removable"])
    helper.ask("pause")
    refused_ = helper.ask("shutdown")
    box.check(refused_["ok"] is False and refused_["kind"] == "paused", "the power button does nothing while paused",
              refused_)
    helper.ask("resume")
    pressed = helper.ask("shutdown")
    box.fields("the power button is pressed", pressed,
               {"ok": True, "cmd": "shutdown", "state": "running", "paused": False})
    helper.ends_with("guest-stopped", 0, "the guest powers off")

    started = len(box.records("qemu"))
    empty, odd = image("empty", 0), image("odd", 4097)
    link = os.path.join(files, "link")
    os.symlink(data, link)
    for what, words, code, said in (
            ("a file that is not there", ["--disc", files + "/nothing"], 3, "--disc is not a regular file"),
            ("a directory", ["--data-disk", files], 3, "--data-disk is not a regular file"),
            ("an empty one", ["--usb-disk", empty], 3, "not a positive multiple of 512"),
            ("a length no disk has", ["--usb-disk-ro", odd], 3, "not a positive multiple of 512"),
            ("one file twice", ["--data-disk", data, "--disc", link], 2, "is given already, as --data-disk"),
            ("two discs", ["--disc", disc, "--disc", stick], 2, "only once")):
        helper = target(box, *words)
        found = helper.exit_code()
        box.check(found == code and said in helper.stderr() and len(box.records("qemu")) == started
                  and os.listdir(helper.state_dir) == ["disk.img"], "%s: exit %d before anything is made" % (what, code),
                  "exit %d: %s" % (found, tail(helper.stderr())))


@machine_test
def a_target_without_a_fitting_firmware_exits_3(box):
    if without_targets(box):
        return
    config = firmware(box, "secure-boot", "requires-smm")
    # An empty file hides its namesake, whatever this host has.
    for directory in ("/usr/share/qemu/firmware", "/etc/qemu/firmware"):
        for name in os.listdir(directory) if os.path.isdir(directory) else ():
            open(os.path.join(config, "qemu/firmware", name), "w", encoding="utf-8").close()
    helper = target(box, config=config)
    code = helper.exit_code()
    box.check(code == 3 and "OVMF" in helper.stderr() and not box.records("qemu")[1:],
              "the missing firmware is named, and QEMU is not started", "exit %d: %s" % (code, tail(helper.stderr())))


@machine_test
def more_than_any_host_has_exits_2(box):
    state = os.path.join(box.work, "untouched")
    for name, value in (("--cpus", "100000"), ("--memory-mb", "1000000000")):
        code, _, error = box.run(box.arguments(state, [name, value]))
        box.check(code == 2 and not os.path.exists(state), "%s %s" % (name, value),
                  "exit %d: %s" % (code, tail(error, 160)))


# --- running them --------------------------------------------------------------

def main(argv):
    global VERBOSE
    if argv[:1] == ["--hold"]:
        return hold(argv[1:])
    words = [word for word in argv if not word.startswith("--")]
    unknown = [word for word in argv if word.startswith("--") and word not in ("--list", "--verbose")]
    if unknown:
        sys.exit("unknown option %s; see the head of this file" % unknown[0])
    VERBOSE = "--verbose" in argv
    chosen = [entry for entry in TESTS if not words or any(word in entry[0] for word in words)]
    if "--list" in argv:
        print("\n".join(name for name, _, _ in chosen))
        return 0
    if not os.access(HELPER, os.X_OK):
        sys.exit("no helper at %s; build it, or set SYSEMBLE_VM_HELPER" % HELPER)
    if not chosen:
        sys.exit("no test has a name like that; --list shows them")

    def interrupted(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, interrupted)
    print("INFO: helper %s" % HELPER, flush=True)
    started = time.monotonic()
    box = None
    try:
        reason = no_machine_reason() if any(needs for _, _, needs in chosen) else None
        if reason:
            print("INFO: no test can start a machine: " + reason, flush=True)
        for name, function, needs in chosen:
            if needs and reason:
                report("SKIP", name, "no usable /dev/kvm here, and the helper does not take SYSEMBLE_VM_TEST_KVM")
                continue
            box = Box(name)
            begun = time.monotonic()
            try:
                function(box)
            except Trouble as trouble:
                report("FAIL", name, str(trouble))
            except Exception as error:  # a broken test is a failure, and the others still run
                report("FAIL", name, "the test itself broke: %r (line %s)"
                       % (error, error.__traceback__.tb_next and error.__traceback__.tb_next.tb_lineno))
            finally:
                box.close()
                box = None
                if VERBOSE:
                    print("INFO: %s took %.1f s" % (name, time.monotonic() - begun), flush=True)
    except KeyboardInterrupt:
        print("\ninterrupted", flush=True)
        FAILED.append("interrupted")
    finally:
        if box:
            box.close()
    print("\nCONTRACT SUMMARY: %d passed, %d failed, %d skipped (%.0f s)"
          % (COUNTS["PASS"], COUNTS["FAIL"], COUNTS["SKIP"], time.monotonic() - started), flush=True)
    for name in FAILED:
        print("  failed: " + name, flush=True)
    return 1 if FAILED else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
