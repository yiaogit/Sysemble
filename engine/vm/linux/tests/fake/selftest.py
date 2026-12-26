#!/usr/bin/env python3
"""Proves the pretend programs by playing the helper's side by hand.

    python3 selftest.py            the programs themselves, a few seconds
    python3 selftest.py --suite    also the whole contract suite, against stand_in.py

When a check of `contract_test.py` fails for the helper and everything here
passes, the helper is to blame.
"""

import ctypes
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
import fakelib  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
FAILED = []
PASSED = 0
MIB = 1024 * 1024


def check(condition, what, detail=""):
    global PASSED
    if condition:
        PASSED += 1
        print("PASS: " + what, flush=True)
    else:
        FAILED.append(what)
        print("FAIL: %s - %s" % (what, str(detail)[:600]), flush=True)


def until(condition, timeout=10):
    deadline = time.monotonic() + timeout
    while not condition():
        if time.monotonic() > deadline:
            return False
        time.sleep(0.005)
    return True


class Monitor:
    def __init__(self, connection):
        self.connection = connection
        connection.settimeout(10)
        self.reader = connection.makefile("rb")
        self.events = []

    def line(self):
        text = self.reader.readline()
        return json.loads(text) if text else None

    def answer(self):
        """The next line that is not an event."""
        while True:
            message = self.line()
            if message is None or "event" not in message:
                return message
            self.events.append(message["event"])

    def ask(self, command, **arguments):
        return self.raw(json.dumps({"execute": command, **({"arguments": arguments} if arguments else {})}))

    def raw(self, text):
        self.connection.sendall(text.encode() + b"\n")
        return self.answer()

    def human(self, line):
        return self.ask("human-monitor-command", **{"command-line": line})["return"]

    def wait(self, name):
        while name not in self.events:
            message = self.line()
            if message is None:
                raise EOFError(name)
            if "event" in message:
                self.events.append(message["event"])
        self.events.remove(name)


class Bench:
    """A place to run the programs in, and what they leave behind."""

    def __init__(self, **scenario):
        self.root = tempfile.mkdtemp(prefix="svs-", dir="/tmp" if os.path.isdir("/tmp") else None)
        self.control = os.path.join(self.root, "control")
        self.records = os.path.join(self.root, "records")
        for path in (self.control, self.records, self.path("repo")):
            os.mkdir(path)
        for name, text in (("uid_gid", "1000:1000:dev\n"), ("authorized_keys", "ssh-ed25519 AAAA\n"),
                           ("net", "address=192.168.64.77/24\ngateway=192.168.64.1\ndns=192.168.64.1\n")):
            self.put("control/" + name, text)
        for name in ("vmlinuz", "initrd.img"):
            self.put(name, name)
        with open(self.path("disk.img"), "wb") as disk:
            disk.truncate(MIB)
        self.environment = {**os.environ, "SYSEMBLE_FAKE_DIR": self.records,
                            "SYSEMBLE_FAKE_SCENARIO": json.dumps(scenario)}
        self.children = []

    def __enter__(self):
        return self

    def __exit__(self, *_):
        for child in self.children:
            if child.poll() is None:
                child.kill()
            child.wait()
        shutil.rmtree(self.root, ignore_errors=True)

    def path(self, name):
        return os.path.join(self.root, name)

    def put(self, name, text):
        with open(self.path(name), "w", encoding="utf-8") as handle:
            handle.write(text)

    def get(self, name):
        try:
            with open(self.path(name), encoding="utf-8", errors="replace") as handle:
                return handle.read()
        except OSError:
            return ""

    def spawn(self, name, *arguments, descriptors=()):
        with open(self.path(name + ".out"), "wb") as output:
            child = subprocess.Popen([os.path.join(HERE, name), *arguments], stdin=subprocess.DEVNULL, stdout=output,
                                     stderr=output, env=self.environment, pass_fds=descriptors)
        self.children.append(child)
        return child

    def run(self, name, *arguments):
        done = subprocess.run([os.path.join(HERE, name), *arguments], stdin=subprocess.DEVNULL, capture_output=True,
                              text=True, env=self.environment, timeout=20)
        return done.returncode, done.stdout, done.stderr

    def record(self, child, name):
        return json.loads(self.get("records/%s-%d.json" % (name, child.pid)) or "{}")

    def share(self, tag, directory, *more):
        path = self.path(tag)
        child = self.spawn("virtiofsd", "--socket-path", path, "--shared-dir", directory, *more)
        until(lambda: os.path.exists(path) or child.poll() is not None)
        return child, ["-chardev", "socket,id=%s,path=%s" % (tag, path),
                       "-device", "vhost-user-fs-pci,chardev=%s,tag=%s" % (tag, tag)]

    def machine(self, *more, append="sysemble.mode=env", console=""):
        return ["-nodefaults", "-display", "none", "-machine", "q35,accel=kvm,memory-backend=mem", "-m", "64M",
                "-object", "memory-backend-memfd,id=mem,size=64M,share=on", "-kernel", self.path("vmlinuz"),
                "-initrd", self.path("initrd.img"), "-append", append, "-device", "virtio-serial-pci",
                "-chardev", "file,id=console,path=%s%s" % (self.path("serial.log"), console),
                "-device", "virtconsole,chardev=console",
                "-drive", "if=none,id=disk,format=raw,file=" + self.path("disk.img"),
                "-device", "virtio-blk-pci,drive=disk", *more]

    def qemu(self, *arguments, descriptors=()):
        """A QEMU whose monitor is one end of a socket pair."""
        ours, theirs = socket.socketpair()
        child = self.spawn("qemu-system-x86_64", *arguments, "-chardev", "socket,id=qmp,fd=%d" % theirs.fileno(),
                           "-qmp", "chardev:qmp", descriptors=(theirs.fileno(), *descriptors))
        theirs.close()
        return child, Monitor(ours)

    def ready(self, child):
        if not until(lambda: self.get("control/ready") or child.poll() is not None) or child.poll() is not None:
            raise RuntimeError("not ready: " + self.get("qemu-system-x86_64.out") + self.get("serial.log"))


def refused_arguments():
    good = ["-machine", "q35", "-m", "64M"]
    with Bench() as bench:
        disk = bench.path("disk.img")
        cases = {
            "an unknown option": ["-foo"], "an option without its value": ["-smp"], "a stray word": ["stray.img"],
            "an unknown device": ["-device", "nonsense"], "an unknown property": ["-device", "virtio-rng-pci,foo=1"],
            "a device without its drive": ["-device", "virtio-blk-pci,drive=nope"],
            "a console without its bus": ["-chardev", "null,id=c", "-device", "virtconsole,chardev=c"],
            "a card without its netdev": ["-device", "virtio-net-pci,netdev=nope"],
            "a chardev on something that is no socket": ["-chardev", "socket,id=c,fd=77"],
            "wait= for a client": ["-chardev", "socket,id=c,path=/x,wait=off"],
            "a socket nobody listens on": ["-chardev", "socket,id=c,path=/nonexistent"],
            "an unknown network": ["-netdev", "carrier-pigeon,id=n"],
            "an unknown network key": ["-netdev", "user,id=n,foo=1"],
            "a forwarding rule without a guest port": ["-netdev", "user,id=n,hostfwd=tcp:127.0.0.1:0-"],
            "a kernel that is not there": ["-kernel", "/nonexistent"],
            "a disk that is not there": ["-drive", "if=none,id=d,file=/nonexistent,format=raw"],
            "an unknown sandbox key": ["-sandbox", "on,foo=deny"], "an unknown -run-with key": ["-run-with", "foo=on"],
            "an unknown machine key": ["-machine", "q35,foo=1"], "an unknown object": ["-object", "nonsense,id=x"],
            "two things with one id": ["-chardev", "null,id=c", "-chardev", "null,id=c"],
            "memory that does not fit its back end": ["-machine", "memory-backend=mem", "-object",
                                                      "memory-backend-memfd,id=mem,size=65M,share=on"],
            "a comma that was not doubled": ["-drive", "if=none,id=d,format=raw,file=%s,with comma" % disk],
        }
        for what, arguments in cases.items():
            code, out, error = bench.run("qemu-system-x86_64", *good, *arguments)
            check(code == 1 and not out and error.startswith("qemu-system-x86_64: "), "QEMU refuses " + what,
                  (code, out, error))
        code, out, _ = bench.run("qemu-system-x86_64", "--version")
        check(code == 0 and out.startswith("QEMU emulator version 11.2.0\n"), "QEMU says it is 11.2.0", out)
        code, _, error = bench.run("virtiofsd", "--nonsense")
        check(code == 2 and "unexpected argument" in error, "virtiofsd refuses an unknown option", error)
        code, _, error = bench.run("virtiofsd", "--socket-path", bench.path("s"), "--shared-dir", "/nonexistent")
        check(code == 1 and "does not exist" in error, "virtiofsd refuses a directory that is not there", error)
        code, _, error = bench.run("virtiofsd", "--socket-path", bench.path("s"), "--shared-dir", "/",
                                   "--translate-uid", "x")
        check(code == 2, "virtiofsd refuses a rule it cannot read", error)
        code, _, error = bench.run("passt", "--nonsense")
        check(code == 1 and "unrecognized" in error, "passt refuses an unknown option", error)
        bench.environment["SYSEMBLE_FAKE_SCENARIO"] = '{"redy_ms":1}'
        code, _, error = bench.run("qemu-system-x86_64", *good)
        check(code == 1 and "redy_ms" in error, "a misspelt scenario is an error", error)


def a_whole_life():
    with Bench() as bench:
        bench.put("control/ready", "stale\n")
        share, arguments = bench.share("sysemble-control", bench.control)
        repo, more = bench.share("sysemble-repo", bench.path("repo"), "--readonly")
        child, monitor = bench.qemu(*bench.machine(*arguments, *more), "-netdev",
                                    "user,id=net0,restrict=on,hostfwd=tcp:127.0.0.1:0-192.168.64.77:22",
                                    "-device", "virtio-net-pci,netdev=net0,mac=02:00:00:00:00:01")
        check("QMP" in (monitor.line() or {}), "the monitor greets")
        check(monitor.ask("query-status")["error"]["class"] == "CommandNotFound", "nothing before qmp_capabilities")
        check(monitor.ask("qmp_capabilities") == {"return": {}}, "qmp_capabilities")
        # Not just any `ready`: the one from before lies there until the guest writes its own.
        until(lambda: bench.get("control/ready") not in ("", "stale\n"))
        bench.ready(child)
        record = bench.record(child, "qemu")
        check(record["stale"] == ["ready"], "the guest notes what lay in its control directory", record["stale"])
        check(bench.get("control/ip.txt") == "192.168.64.77\n"
              and bench.get("control/host_ed25519.pub").startswith("ssh-ed25519 ")
              and re.fullmatch(r"\S+Z ready\n", bench.get("control/ready")), "it writes what the bootstrap writes")
        check(record["shares"]["sysemble-repo"]["read_only"] and not record["shares"]["sysemble-control"]["read_only"],
              "QEMU knows what each virtiofsd shares", record["shares"])
        check(monitor.ask("query-status")["return"] == {"status": "running", "running": True}, "query-status")
        check(monitor.ask("query-version")["return"]["qemu"]["major"] == 11, "query-version")
        check(monitor.ask("nonsense")["error"]["desc"] == "The command nonsense has not been found",
              "an unknown command")
        check("unexpected" in monitor.ask("stop", x=1)["error"]["desc"], "an unknown argument")
        check("error" in monitor.raw("nonsense"), "a line that is not JSON")
        check(monitor.raw('{"execute":"query-status","id":7}').get("id") == 7, "an id comes back")
        labels = {entry["label"] for entry in monitor.ask("query-chardev")["return"]}
        check(labels == {"sysemble-control", "sysemble-repo", "console", "qmp"}, "query-chardev", labels)
        text = monitor.human("info usernet")
        rule = re.search(r"TCP\[HOST_FORWARD\] +\d+ +127\.0\.0\.1 +(\d+) +192\.168\.64\.77 +22 ", text)
        check(text.startswith("Hub -1 (net0):\r\n") and rule, "info usernet, as QEMU prints it", text)
        port = int(rule[1])
        check("Could not set up host forwarding rule" in monitor.human("hostfwd_add net0 tcp:127.0.0.1:%d-:22" % port),
              "a port that is taken")
        check(monitor.human("hostfwd_add net0 tcp:127.0.0.1:0-:22") == "" and
              monitor.human("info usernet").count("HOST_FORWARD") == 2, "hostfwd_add")
        with socket.create_connection(("127.0.0.1", port), 5) as login:
            check(login.recv(100) == b"SSH-2.0-PretendGuest_1.0\r\n", "port 22 of the guest answers")
            login.sendall(b"abc")
            check(login.recv(100) == b"abc", "and echoes")
            check(monitor.ask("stop") == {"return": {}} and monitor.events == ["STOP"], "stop, its event first",
                  monitor.events)
            login.sendall(b"def")
            login.settimeout(0.3)
            try:
                check(False, "nothing comes from a paused guest", login.recv(100))
            except TimeoutError:
                check(True, "nothing comes from a paused guest")
            check(monitor.ask("query-status")["return"] == {"status": "paused", "running": False},
                  "query-status, paused")
            monitor.ask("stop")
            check(monitor.events == ["STOP"], "a second stop has no event", monitor.events)
            monitor.ask("cont")
            login.settimeout(5)
            check(monitor.events == ["STOP", "RESUME"] and login.recv(100) == b"def", "cont")
            login.shutdown(socket.SHUT_WR)
            check(login.recv(100) == b"goodbye\n" and login.recv(100) == b"", "the end of a connection")
        monitor.ask("system_powerdown")
        monitor.wait("SHUTDOWN")
        check(child.wait(5) == 0 and "reboot: Power down" in bench.get("serial.log"), "the power button",
              child.returncode)
        check(share.wait(5) == 0 and repo.wait(5) == 0, "each virtiofsd leaves with QEMU")
        check(os.path.exists(bench.path("sysemble-repo")) and os.path.exists(bench.path("sysemble-repo.pid")),
              "and leaves its files behind")


def the_other_network():
    with Bench() as bench:
        with socket.socket() as taken:
            taken.bind(("127.0.0.1", 0))
            taken.listen()
            port = taken.getsockname()[1]
            code, _, error = bench.run("passt", "-f", "-s", bench.path("p"), "-t", "127.0.0.1/%d:22" % port)
            check(code == 1 and "Address already in use" in error, "passt finds a taken port", error)
        passt = bench.spawn("passt", "-fq1", "-s", bench.path("p"), "-4", "-a", "192.168.64.77", "-t",
                            "127.0.0.1/%d:22" % port)
        until(lambda: os.path.exists(bench.path("p")))
        _, arguments = bench.share("sysemble-control", bench.control)
        child, monitor = bench.qemu(*bench.machine(*arguments, append="sysemble.mode=env sysemble.norepo=1"),
                                    "-netdev", "stream,id=net0,server=off,addr.type=unix,addr.path=" + bench.path("p"),
                                    "-device", "virtio-net-pci,netdev=net0")
        bench.ready(child)
        with socket.create_connection(("127.0.0.1", port), 5) as login:
            login.settimeout(5)
            stream = login.makefile("rwb")
            check(stream.readline() == b"SSH-2.0-PretendGuest_1.0\r\n", "the guest is reached through passt")
            payload = os.urandom(MIB)
            stream.write(payload)
            stream.flush()
            check(stream.read(MIB) == payload, "a megabyte comes back unchanged")
        monitor.line()
        monitor.ask("qmp_capabilities")
        monitor.ask("quit")
        monitor.wait("SHUTDOWN")
        check(child.wait(5) == 0 and passt.wait(5) == 0, "quit, and passt --one-off leaves with QEMU")


def the_remote_display():
    """A descriptor goes over the monitor and becomes a client's connection."""
    with Bench() as bench:
        for more, wanted in (((), b""), (("-vnc", "none"), b"RFB 003.008\n")):
            child, monitor = bench.qemu("-machine", "q35", "-S", *more)
            monitor.line()
            monitor.ask("qmp_capabilities")
            check("SCM_RIGHTS" in str(monitor.ask("getfd", fdname="window")), "getfd without a descriptor")
            ours, theirs = socket.socketpair()
            request = json.dumps({"execute": "getfd", "arguments": {"fdname": "window"}}).encode() + b"\n"
            socket.send_fds(monitor.connection, [request], [theirs.fileno()])
            theirs.close()
            answers = [monitor.answer(), monitor.ask("add_client", protocol="vnc", fdname="window", skipauth=True)]
            check(all("return" in answer for answer in answers), "both commands succeed", answers)
            ours.settimeout(5 if wanted else 0.3)
            try:
                greeting = ours.recv(12)
            except TimeoutError:
                greeting = b""
            check(greeting == wanted, "a greeting" if wanted else "without -vnc nothing comes, as with the real one", greeting)
            check("not been found" in str(monitor.ask("add_client", protocol="vnc", fdname="window")), "it is used up")
            ours.close()
            monitor.ask("quit")
            child.wait(5)
    code, _, error = Bench().run("qemu-system-x86_64", "-vnc", ":0")
    check(code == 1 and "listens nowhere" in error, "a display that listens is refused", error)


def how_it_can_go_wrong():
    def started(*more, **scenario):
        bench = Bench(**scenario)
        _, arguments = bench.share("sysemble-control", bench.control)
        child, monitor = bench.qemu(*bench.machine(*arguments, *more, append="sysemble.mode=env sysemble.norepo=1"))
        return bench, child, monitor

    bench, child, monitor = started(failed="the reason")
    with bench:
        check(until(lambda: bench.get("control/failed") == "the reason\n") and not bench.get("control/ready"), "failed")
    bench, child, monitor = started(crash_ms=0)
    with bench:
        check(child.wait(10) == -signal.SIGKILL, "a crash", child.returncode)
    bench, child, monitor = started(poweroff_ms=0)
    with bench:
        check(child.wait(10) == 0 and "SHUTDOWN" in bench.get("records/qemu-%d.events" % child.pid),
              "the guest powers off")
    bench, child, monitor = started("-no-reboot", reboot_ms=0)
    with bench:
        check(child.wait(10) == 0 and "guest-reset" in bench.get("records/qemu-%d.events" % child.pid),
              "a reboot with -no-reboot")
    bench, child, monitor = started(reboot_ms=0)
    with bench:
        check(until(lambda: bench.get("serial.log").count("Linux version") == 2) and child.poll() is None,
              "a reboot without it")
    bench, child, monitor = started(power="ignore", stuck=True)
    with bench:
        bench.ready(child)
        monitor.line()
        monitor.ask("qmp_capabilities")
        monitor.ask("system_powerdown")
        monitor.ask("quit")
        child.terminate()
        time.sleep(0.3)
        check(child.poll() is None, "only SIGKILL ends a stuck QEMU")
    bench, child, monitor = started(start_error={"message": "the reason"})
    with bench:
        check(child.wait(10) == 1 and "the reason" in bench.get("qemu-system-x86_64.out"), "an error at the start")
    bench, child, monitor = started(ready_ms=None)
    with bench:
        monitor.connection.close()
        monitor.reader.close()
        time.sleep(0.3)
        check(child.poll() is None, "QEMU goes on when its monitor is closed, as the real one does")
        child.terminate()
        check(child.wait(5) == 0, "SIGTERM ends it")
    with Bench(ports_taken=1) as bench:
        arguments = ["-machine", "q35", "-netdev", "user,id=n,hostfwd=tcp:127.0.0.1:%d-:22"]
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            arguments[-1] %= free.getsockname()[1]
        code, _, error = bench.run("qemu-system-x86_64", *arguments)
        check(code == 1 and "Could not set up host forwarding rule" in error, "a port that is taken once", error)
        child, monitor = bench.qemu(*arguments)
        check(monitor.line() and child.poll() is None, "and free the second time")
    with Bench(virtiofsd={"no_user_namespaces": True}) as bench:
        code, _, error = bench.run("virtiofsd", "--socket-path", bench.path("s"), "--shared-dir", bench.control)
        check(code == 1 and "Error entering sandbox" in error, "virtiofsd without user namespaces", error)


def who_their_parent_is():
    """The records must tell a child that dies with its parent from one that
    does not, and a leaked descriptor from none."""
    with Bench() as bench:
        def before():
            ctypes.CDLL(None).prctl(1, signal.SIGKILL)
        read_end, write_end = os.pipe()
        for name, options in (("bound", {"preexec_fn": before}), ("free", {"pass_fds": [write_end]})):
            child = subprocess.Popen([os.path.join(HERE, "qemu-system-x86_64"), "-machine", "q35"],
                                     env=bench.environment, stdin=subprocess.DEVNULL, **options)
            bench.children.append(child)
            until(lambda: bench.record(child, "qemu").get("flags") is not None)
            record = bench.record(child, "qemu")
            extra = set(record["fds"]) - {"0", "1", "2"}
            if name == "bound":
                check(record["death_signal"] == signal.SIGKILL and not extra, "a child that dies with us", record)
            else:
                check(record["death_signal"] == 0 and extra == {str(write_end)},
                      "one that does not, with a descriptor of ours", record)
        os.close(read_end)
        os.close(write_end)
    check(fakelib.words("a,,b,c=d,,") == ["a,b", "c=d,"], "a doubled comma is a comma")


def main():
    for part in (refused_arguments, a_whole_life, the_other_network, the_remote_display, how_it_can_go_wrong, who_their_parent_is):
        try:
            part()
        except Exception as error:  # noqa: BLE001 - the other parts still say something
            check(False, part.__name__.replace("_", " "), repr(error))
    print("\nSELFTEST SUMMARY: %d passed, %d failed" % (PASSED, len(FAILED)), flush=True)
    code = 1 if FAILED else 0
    if "--suite" in sys.argv[1:]:
        environment = {**os.environ, "SYSEMBLE_VM_HELPER": os.path.join(HERE, "stand_in.py")}
        code |= subprocess.run([sys.executable, os.path.join(os.path.dirname(HERE), "contract_test.py")],
                               env=environment, check=False).returncode
    return code


if __name__ == "__main__":
    sys.exit(main())
