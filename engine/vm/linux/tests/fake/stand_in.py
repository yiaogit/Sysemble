#!/usr/bin/env python3
"""The helper's side, for proving the pretend programs and the contract suite:
a small `sysemble-vm serve`, `connect` and argument check in Python, written
from the documents (`engine/vm/macos/README.md`, `../../README.md`, design
0037). It is not the helper and nobody should run a machine with it. When a
check fails for the helper and passes for this one, the helper is to blame."""

import ctypes
import json
import os
import re
import shutil
import signal
import socket
import stat
import subprocess
import sys
import threading
import time
import uuid

sys.dont_write_bytecode = True

ONCE = {"--image-dir", "--repo", "--state-dir", "--name", "--cpus", "--memory-mb", "--ready-timeout",
        "--mac", "--shutdown-timeout", "--mode", "--egress", "--display", "--disk", "--net-fd"}
FLAGS = {"--json", "--control-stdin", "--no-repo", "--repo-ro", "--sound"}
FROZEN = ("console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target "
          "sysemble.mode=env")


class Failure(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


def usage(message):
    raise Failure(2, message)


def log(line):
    try:
        os.write(2, (line + "\n").encode(errors="surrogateescape"))
    except OSError:
        pass


def out(line):
    try:
        os.write(1, (line + "\n").encode(errors="surrogateescape"))
    except OSError:
        pass


def compact(values):
    return json.dumps(values, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


# --- arguments ---------------------------------------------------------------

def number(values, name, default):
    text = values.get(name)
    if text is None:
        return default
    if not re.fullmatch(r"[0-9]{1,18}", text) or int(text) == 0:
        usage("%s requires a positive integer, got '%s'" % (name, text))
    return int(text)


def split(words, once, flags, repeated=()):
    values = {}
    index = 0
    while index < len(words):
        name, separator, value = words[index].partition("=") if words[index].startswith("--") \
            else (words[index], "", "")
        if name in ("--help", "-h") and not separator:
            return None
        if name in flags:
            if separator:
                usage("%s does not take a value" % name)
            values[name] = True
        elif name in once or name in repeated:
            if not separator:
                index += 1
                if index == len(words):
                    usage("%s requires a value" % name)
                value = words[index]
            if not value:
                usage("%s requires a non-empty value" % name)
            if name in repeated:
                values.setdefault(name, []).append(value)
            else:
                values[name] = value
        elif words[index].startswith("-"):
            usage("unknown option: %s" % words[index])
        else:
            usage("unexpected argument: %s" % words[index])
        index += 1
    return values


def serve_options(words):
    values = split(words, ONCE, FLAGS, {"--extra-disk"})
    if values is None:
        return None
    mode = values.get("--mode", "env")
    if mode not in ("env", "runner", "target"):
        usage("--mode must be 'env', 'runner' or 'target', got '%s'" % mode)
    if mode == "target":
        if "--sound" in values:
            raise Failure(3, "--sound is not available on Linux")
        raise Failure(3, "the stand-in has no targets")
    if "--disk" in values:
        usage("--disk is only for --mode target")
    for name in ("--image-dir", "--state-dir", "--name"):
        if name not in values:
            usage("missing required option %s" % name)
    if "--no-repo" in values and "--repo" in values:
        usage("--repo and --no-repo are mutually exclusive")
    if "--no-repo" in values and "--repo-ro" in values:
        usage("--repo-ro and --no-repo are mutually exclusive")
    if "--repo-ro" in values and "--repo" not in values:
        usage("--repo-ro requires --repo")
    if "--no-repo" not in values and "--repo" not in values:
        usage("missing required option --repo (or pass --no-repo)")
    if "/" in values["--name"]:
        usage("--name must be a non-empty environment name without '/'")
    if os.path.abspath(values["--state-dir"]) in ("/", "//"):
        usage("--state-dir must not resolve to the filesystem root")
    if "--mac" in values and not re.fullmatch(r"[0-9a-fA-F]{2}(:[0-9a-fA-F]{2}){5}", values["--mac"]):
        usage("--mac '%s' is not a valid MAC address" % values["--mac"])
    if values.get("--egress", "on") not in ("on", "off"):
        usage("--egress must be 'on' or 'off', got '%s'" % values["--egress"])
    if "--net-fd" in values:
        text = values["--net-fd"]
        if "--mac" not in values:
            usage("--net-fd needs --mac")
        if not text.isdigit() or int(text) < 3:
            usage("--net-fd must be a descriptor number above 2, got '%s'" % text)
        try:
            with socket.socket(fileno=os.dup(int(text))) as given:
                if given.type != socket.SOCK_DGRAM:
                    raise OSError
        except OSError:
            usage("--net-fd %s is not a datagram socket" % text)
    disks = []
    for text in values.get("--extra-disk", []):
        path, read_only = (text[:-3], True) if text.endswith(":ro") else (text, False)
        if not path:
            usage("--extra-disk requires a path before ':ro'")
        disks.append((os.path.abspath(path), read_only))
    options = {
        "image": os.path.abspath(values["--image-dir"]), "state": os.path.abspath(values["--state-dir"]),
        "repo": values.get("--repo") and os.path.abspath(values["--repo"]), "name": values["--name"],
        "read_only": "--repo-ro" in values, "cpus": number(values, "--cpus", 4),
        "memory": number(values, "--memory-mb", 4096), "ready": number(values, "--ready-timeout", 180),
        "shutdown": number(values, "--shutdown-timeout", 10), "runner": mode == "runner",
        "egress": values.get("--egress", "on") == "on", "disks": disks, "mac": values.get("--mac"),
        "net_fd": values.get("--net-fd") and int(values["--net-fd"]),
        "control": "--control-stdin" in values, "json": "--json" in values,
    }
    if "--display" in values:
        raise Failure(3, "serve --display is not available on Linux")
    return options


def command_line(options):
    words = [FROZEN]
    if options["read_only"]:
        words.append("sysemble.repo=ro")
    if not options["repo"]:
        words.append("sysemble.norepo=1")
    if not options["egress"] and not options["runner"]:
        words.append("sysemble.egress=off")
    if options["runner"]:
        words.append("sysemble.runner=1")
    extra = os.environ.get("SYSEMBLE_VM_TEST_EXTRA_CMDLINE")
    return " ".join(words + ([extra] if extra else []))


# --- the machine -------------------------------------------------------------

def program(variable, name):
    path = os.environ.get(variable) or shutil.which(name)
    if not path or not os.access(path, os.X_OK):
        raise Failure(3, "%s is not installed (%s)" % (name, path or "not in PATH"))
    return path


def comma(text):
    return text.replace(",", ",,")


class Machine:
    """QEMU, its virtiofsd processes, passt, and the bridge to the SSH port."""

    def __init__(self, options):
        self.options = options
        self.children = {}
        self.files = []
        self.events = []
        self.listener = None
        self.closed = False
        directory = os.path.join(os.environ["XDG_RUNTIME_DIR"], "sysemble")
        os.makedirs(directory, mode=0o700, exist_ok=True)
        digest = "%08x" % (hash_of(options["state"]) & 0xffffffff)
        self.prefix = os.path.join(directory, digest)
        self.ssh_socket = None if options["net_fd"] else self.prefix + ".ssh"
        self.warnings = set()

    def spawn(self, name, arguments, descriptors=()):
        def before():
            ctypes.CDLL(None).prctl(1, signal.SIGKILL)
            os.setpgid(0, 0)  # a terminal's Ctrl-C is for the helper alone
        path = os.path.join(self.options["state"], "logs", name + ".log")
        with open(path, "wb") as output:
            self.children[name] = subprocess.Popen(
                arguments, stdin=subprocess.DEVNULL, stdout=output, stderr=output,
                pass_fds=descriptors, preexec_fn=before)
        return path

    def ended(self, name):
        return self.children[name].poll() is not None

    def wait_socket(self, name, path, output):
        deadline = time.monotonic() + 5
        while not self.ended(name) and time.monotonic() < deadline:
            # A socket that is there may still belong to a program about to give up.
            if os.path.exists(path):
                time.sleep(0.1)
                if not self.ended(name):
                    return
            time.sleep(0.005)
        raise Failure(4, "%s ended: %s" % (name, read(output).strip()[-400:]))

    def share(self, tag, directory, read_only):
        path = "%s.%s" % (self.prefix, tag)
        self.files += [path, path + ".pid"]
        for sandbox in ("namespace", "none"):
            for stale in (path, path + ".pid"):
                remove(stale)
            arguments = [program("SYSEMBLE_VM_VIRTIOFSD", "virtiofsd"), "--socket-path", path, "--shared-dir",
                         directory, "--sandbox", sandbox, "--log-level", "warn",
                         "--translate-uid", "squash-guest:0:%d:4294967295" % os.getuid(),
                         "--translate-gid", "squash-guest:0:%d:4294967295" % os.getgid()]
            output = self.spawn(tag, arguments + (["--readonly"] if read_only else []))
            try:
                self.wait_socket(tag, path, output)
                if sandbox == "none":
                    self.warnings.add("virtiofsd runs without its sandbox: this host has no user namespaces")
                break
            except Failure:
                if sandbox == "none" or "Error entering sandbox" not in read(output):
                    raise
        return ["-chardev", "socket,id=c-%s,path=%s" % (tag, path),
                "-device", "vhost-user-fs-pci,chardev=c-%s,tag=%s" % (tag, tag)]

    def shares(self):
        options = self.options
        arguments = self.share("sysemble-control", os.path.join(options["state"], "control"), False)
        if options["repo"]:
            arguments += self.share("sysemble-repo", options["repo"], options["read_only"])
        return arguments

    def launch(self, disk):
        options = self.options
        logs = os.path.join(options["state"], "logs")
        serial = "file,id=console,path=" + comma(os.path.join(logs, "serial.log"))
        if os.environ.get("SYSEMBLE_VM_TEST_SERIAL_INPUT"):
            # Held open for writing: QEMU would wait for a writer, and stop
            # listening when the last one leaves.
            os.open(os.environ["SYSEMBLE_VM_TEST_SERIAL_INPUT"], os.O_RDWR)
            serial += ",input-path=" + comma(os.environ["SYSEMBLE_VM_TEST_SERIAL_INPUT"])
        arguments = [
            "-nodefaults", "-no-user-config", "-display", "none", "-no-reboot", "-cpu", "host",
            "-machine", "q35,accel=kvm,memory-backend=mem", "-m", "%dM" % options["memory"],
            "-object", "memory-backend-memfd,id=mem,size=%dM,share=on" % options["memory"],
            "-smp", str(options["cpus"]), "-kernel", os.path.join(options["image"], "vmlinuz"),
            "-initrd", os.path.join(options["image"], "initrd.img"), "-append", command_line(options),
            "-sandbox", "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
            "-device", "virtio-serial-pci", "-chardev", serial, "-device", "virtconsole,chardev=console",
            "-device", "virtio-rng-pci",
        ]
        for index, (path, read_only) in enumerate([(disk, False)] + options["disks"]):
            arguments += ["-drive", "if=none,id=disk%d,format=raw,file=%s%s"
                          % (index, comma(path), ",read-only=on" if read_only else ""),
                          "-device", "virtio-blk-pci,drive=disk%d" % index]
        mac = options["mac"] or "02:" + ":".join("%02x" % byte for byte in os.urandom(5))
        arguments += ["-device", "virtio-net-pci,netdev=net0,mac=%s,romfile=" % mac]
        for attempt in range(5):
            try:
                return self.boot(arguments, attempt == 4)
            except BlockingIOError:
                continue

    def boot(self, arguments, last):
        """One start of passt and QEMU. BlockingIOError: the port was taken."""
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            self.port = probe.getsockname()[1]
        network, descriptors = self.network(last)
        # Again for every start: a virtiofsd ends when the QEMU it served does.
        network += self.shares()
        ours, theirs = socket.socketpair()
        monitor = ["-chardev", "socket,id=monitor,fd=%d" % theirs.fileno()]
        monitor += ["-qmp", "chardev:monitor"]
        output = self.spawn("qemu", [program("SYSEMBLE_VM_QEMU", "qemu-system-x86_64"), *arguments, *monitor,
                                     *network], [theirs.fileno(), *descriptors])
        theirs.close()
        self.monitor = ours
        self.pending = b""
        try:
            self.read(min(60, self.options["ready"]))
            self.execute("qmp_capabilities")
        except OSError as error:
            # Still running and silent, or gone.
            if self.ended("qemu") or self.wait("qemu", 0.5):
                text = read(output).strip()[-400:]
                if "host forwarding rule" in text and not last:
                    raise BlockingIOError
                raise Failure(4, "VM failed to start: " + text)
            self.end()
            raise Failure(4, "QEMU's monitor did not answer: %s" % (error or "no greeting"))
        self.paused = False
        if self.ssh_socket:
            remove(self.ssh_socket)
            self.listener = socket.socket(socket.AF_UNIX)
            self.listener.bind(self.ssh_socket)
            self.listener.listen()
            self.files.append(self.ssh_socket)
            threading.Thread(target=self.accept, daemon=True).start()

    def network(self, last):
        options = self.options
        if options["net_fd"]:
            return ["-netdev", "dgram,id=net0,local.type=fd,local.str=%d" % options["net_fd"]], [options["net_fd"]]
        address, gateway, dns = "192.168.64.100/24", "192.168.64.1", "192.168.64.1"
        path = os.path.join(options["state"], "control", "net")
        text = read(path)
        if not text and (options["runner"] or not options["egress"]):
            # DHCP on a restricted network names no router, and the bootstrap
            # then refuses to go on: say what the runtime left out.
            text = "address=%s\ngateway=%s\ndns=%s\n" % (address, gateway, dns)
            with open(path + ".tmp", "w", encoding="ascii") as handle:
                handle.write(text)
            os.replace(path + ".tmp", path)
        if text:
            settings = dict(line.split("=", 1) for line in text.split())
            address, gateway, dns = settings["address"], settings["gateway"], settings["dns"]
        address, prefix = address.split("/")
        if options["runner"] or not options["egress"]:
            resolver = "192.168.64.3" if dns == gateway else dns
            return ["-netdev", "user,id=net0,restrict=on,ipv6=off,net=%s/%s,host=%s,dns=%s,dhcpstart=%s,"
                    "hostfwd=tcp:127.0.0.1:%d-%s:22" % (gateway.rsplit(".", 1)[0] + ".0", prefix, gateway,
                                                        resolver, address, self.port, address)], []
        path = self.prefix + ".passt"
        remove(path)
        self.files.append(path)
        output = self.spawn("passt", [
            program("SYSEMBLE_VM_PASST", "passt"), "-f", "-q", "-1", "-s", path, "-4", "-a", address, "-n", prefix,
            "-g", gateway, "--dns-forward", dns, "--no-map-gw", "-u", "none", "-t", "127.0.0.1/%d:22" % self.port])
        try:
            self.wait_socket("passt", path, output)
        except Failure:
            if "in use" in read(output) and not last:
                raise BlockingIOError
            raise
        return ["-netdev", "stream,id=net0,server=off,addr.type=unix,addr.path=" + path], []

    # The monitor.

    def read(self, timeout):
        self.monitor.settimeout(timeout)
        while b"\n" not in self.pending:
            data = self.monitor.recv(65536)
            if not data:
                raise ConnectionError("the monitor was closed")
            self.pending += data
        line, _, self.pending = self.pending.partition(b"\n")
        return json.loads(line)

    def execute(self, name, wanted=None, timeout=10):
        """Until the answer and, if one is named, the event have come."""
        self.monitor.settimeout(timeout)
        self.monitor.sendall(json.dumps({"execute": name}).encode() + b"\n")
        answered = False
        while not answered or wanted:
            message = self.read(timeout)
            if "event" in message:
                self.events.append(message)
                if message["event"] == wanted:
                    wanted = None
            elif "error" in message:
                raise RuntimeError(message["error"]["desc"])
            else:
                answered = True

    def poll(self):
        """None while it runs, else ("stopped" or "crashed", how)."""
        if not self.closed:
            try:
                while True:
                    message = self.read(0.0001)
                    if "event" in message:
                        self.events.append(message)
            except (TimeoutError, BlockingIOError):
                pass
            except OSError:
                self.closed = True
        for event in self.events:
            if event["event"] == "SHUTDOWN":
                return "stopped", event["data"]["reason"]
        if self.ended("qemu") or self.closed:
            self.wait("qemu", 1)
            log_text = read(os.path.join(self.options["state"], "logs", "qemu.log"))
            return "crashed", "QEMU ended (%s): %s" % (self.children["qemu"].returncode, log_text[-300:])
        for name, child in self.children.items():
            if child.poll() is not None:
                return "crashed", "%s ended (%s)" % (name, child.returncode)
        return None

    def wait(self, name, timeout):
        try:
            self.children[name].wait(timeout)
            return True
        except subprocess.TimeoutExpired:
            return False

    def end(self):
        if "qemu" in self.children and not self.ended("qemu"):
            try:
                self.monitor.settimeout(1)
                self.monitor.sendall(b'{"execute":"quit"}\n')
            except (OSError, AttributeError):
                pass
            self.wait("qemu", 1)
        # QEMU first: the others leave when it does.
        for name in sorted(self.children, key=lambda name: name != "qemu"):
            if name == "qemu" or not self.wait(name, 1):
                self.children[name].kill()
            self.children[name].wait()
        if self.listener:
            self.listener.close()
            self.listener = None
        for path in self.files:
            remove(path)

    # The bridge.

    def accept(self):
        listener = self.listener
        while True:
            try:
                near, _ = listener.accept()
            except OSError:
                return
            try:
                far = socket.create_connection(("127.0.0.1", self.port))
            except OSError:
                near.close()
                continue
            join(near.fileno(), near.fileno(), near, far)


def join(source, target, near, far):
    """Both directions, each ending with its own end of file."""
    def pump(read_from, write_to, shut, _both=(near, far)):
        # `_both`: the sockets stay open as long as either direction runs.
        try:
            while True:
                data = os.read(read_from, 65536)
                if not data:
                    break
                while data:
                    data = data[os.write(write_to, data):]
        except OSError:
            pass
        try:
            shut.shutdown(socket.SHUT_WR)
        except (OSError, AttributeError):
            pass
    up = threading.Thread(target=pump, args=(source, far.fileno(), far), daemon=True)
    down = threading.Thread(target=pump, args=(far.fileno(), target, near), daemon=True)
    up.start()
    down.start()
    return up, down


def hash_of(text):
    value = 0xcbf29ce484222325
    for byte in text.encode(errors="surrogateescape"):
        value = ((value ^ byte) * 0x100000001b3) & 0xffffffffffffffff
    return value


def read(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as handle:
            return handle.read()
    except OSError:
        return ""


def remove(path):
    try:
        os.unlink(path)
    except OSError:
        pass


# --- serve -------------------------------------------------------------------

class Serve:
    def __init__(self, options):
        self.options = options
        self.state_dir = options["state"]
        self.serial = os.path.join(self.state_dir, "logs", "serial.log")
        self.fields = {
            "state": "starting", "pid": os.getpid(), "boot_id": str(uuid.uuid4()), "ready": False,
            "paused": False, "stop_reason": None, "shutdown_graceful": None, "shutdown_ms": None,
            "guest_ip": "", "ssh_port": 22, "serial_log": self.serial,
            "started_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        }
        self.machine = None
        self.lines = []
        self.eof = False
        self.reason = None

    def save(self, **values):
        self.fields.update(values)
        path = os.path.join(self.state_dir, "state.json")
        with open(path + ".tmp", "w", encoding="utf-8") as handle:
            json.dump(self.fields, handle, sort_keys=True, indent=2, ensure_ascii=False)
        os.replace(path + ".tmp", path)

    def run(self):
        for number_, name in ((signal.SIGTERM, "sigterm"), (signal.SIGINT, "sigint")):
            signal.signal(number_, lambda *_, name=name: self.stop(name))
        if self.options["control"]:
            threading.Thread(target=self.listen, daemon=True).start()
        try:
            self.check()
            for name in ("", "control", "logs"):
                os.makedirs(os.path.join(self.state_dir, name), exist_ok=True)
            self.save()
            for name in ("ready", "failed", "ip.txt", "host_ed25519.pub", "bootstrap.log"):
                remove(os.path.join(self.state_dir, "control", name))
            if self.turn():
                return self.teardown()
            disk = self.disk()
            open(self.serial, "wb").close()
            self.machine = Machine(self.options)
            self.machine.launch(disk)
            return self.serve()
        except Failure as failure:
            return self.fail("failed", failure)

    def check(self):
        options = self.options
        if options["cpus"] > 255 or not 64 <= options["memory"] <= 4 * 1024 * 1024:
            usage("--cpus or --memory-mb is out of range")
        if not os.path.isdir(options["image"]):
            raise Failure(3, "image directory not found: " + options["image"])
        for name in ("disk.img", "vmlinuz", "initrd.img"):
            if not os.path.isfile(os.path.join(options["image"], name)):
                raise Failure(3, "image is incomplete: missing " + os.path.join(options["image"], name))
        if os.path.getsize(os.path.join(options["image"], "disk.img")) % 512:
            raise Failure(3, "disk.img size is not a multiple of 512 bytes")
        if options["repo"] and not os.path.isdir(options["repo"]):
            raise Failure(3, "repository directory not found: " + options["repo"])
        for path, _ in options["disks"]:
            if not os.path.lexists(path) or not stat.S_ISREG(os.stat(path).st_mode):
                raise Failure(3, "extra disk is missing or not a regular file: " + path)
        program("SYSEMBLE_VM_QEMU", "qemu-system-x86_64")
        program("SYSEMBLE_VM_VIRTIOFSD", "virtiofsd")
        if options["egress"] and not options["runner"] and not options["net_fd"]:
            program("SYSEMBLE_VM_PASST", "passt")
        kvm = os.environ.get("SYSEMBLE_VM_TEST_KVM", "/dev/kvm")
        if not os.access(kvm, os.R_OK | os.W_OK):
            raise Failure(3, "KVM is not available: cannot open " + kvm)

    def disk(self):
        path = os.path.join(self.state_dir, "vm-disk.img")
        if not os.path.exists(path):
            subprocess.run(["cp", "--sparse=always", os.path.join(self.options["image"], "disk.img"),
                            path + ".new"], check=True)
            os.replace(path + ".new", path)
        return path

    def stop(self, reason):
        self.reason = self.reason or reason

    def listen(self):
        with os.fdopen(0, "rb", closefd=False) as stream:
            for line in stream:
                if line.endswith(b"\n") and line.strip():
                    self.lines.append(line)
        self.eof = True

    def turn(self):
        """Answer what has come in; the reason to end, if there is one."""
        while self.lines:
            self.answer(self.lines.pop(0))
        if self.eof and not self.lines:
            self.stop("stdin-eof")
        return self.reason

    def answer(self, line):
        name = ""
        try:
            try:
                request = json.loads(line)
            except ValueError:
                request = None
            if not isinstance(request, dict):
                raise RuntimeError("malformed command line: expected one JSON object")
            if not isinstance(request.get("cmd"), str):
                raise RuntimeError("malformed command line: missing string field \"cmd\"")
            name = request["cmd"]
            started = time.monotonic()
            extra = {}
            if name in ("pause", "resume"):
                self.set_paused(name == "pause")
            elif name == "stop":
                self.stop("stop-command")
            elif name == "status":
                extra["ready"] = self.fields["ready"]
            elif name == "frame":
                if not request.get("path"):
                    raise RuntimeError("frame needs a string field \"path\"")
                raise RuntimeError("this workspace has no display")
            else:
                raise RuntimeError("unknown command: " + name)
            out(compact({"ok": True, "cmd": name, "ms": int((time.monotonic() - started) * 1000),
                         "state": self.fields["state"], "paused": self.fields["paused"], **extra}))
        except (RuntimeError, OSError) as error:
            out(compact({"ok": False, "cmd": name, "error": str(error)}))

    def set_paused(self, paused):
        if not self.machine or not self.machine.children.get("qemu"):
            raise RuntimeError("no VM")
        if paused != self.fields["paused"]:
            self.machine.execute(*(("stop", "STOP") if paused else ("cont", "RESUME")))
        self.save(paused=paused)

    def serve(self):
        control = os.path.join(self.state_dir, "control")
        deadline = time.monotonic() + self.options["ready"]
        while not self.fields["ready"]:
            if self.turn():
                return self.teardown()
            failed = os.path.join(control, "failed")
            if os.path.exists(failed):
                raise Failure(1, "guest bootstrap failed: " + read(failed).strip())
            if os.path.exists(os.path.join(control, "ready")):
                address = read(os.path.join(control, "ip.txt")).strip()
                if not re.fullmatch(r"\d+(\.\d+){3}", address):
                    raise Failure(1, "guest wrote `%s` to ip.txt, which is not IPv4" % address)
                self.ready(address)
                break
            end = self.machine.poll()
            if end:
                raise Failure(1, "guest stopped before writing ready: " + end[1])
            if time.monotonic() > deadline:
                raise Failure(4, "guest did not write ready within %ds" % self.options["ready"])
            time.sleep(0.01)
        while True:
            if self.turn():
                return self.teardown()
            end = self.machine.poll()
            if end:
                text = "guest stopped while serving" if end[0] == "stopped" else "VM stopped with an error"
                return self.fail(end[0], Failure(1, "%s: %s" % (text, end[1])))
            time.sleep(0.005)

    def ready(self, address):
        if self.machine.ssh_socket:
            self.fields["ssh_socket"] = self.machine.ssh_socket
        if self.machine.warnings:
            self.fields["warnings"] = sorted(self.machine.warnings)
        self.save(state="running", ready=True, guest_ip=address)
        event = {key: self.fields[key] for key in ("state", "pid", "boot_id", "guest_ip", "ssh_port", "serial_log",
                                                   "started_at", "ssh_socket", "warnings") if key in self.fields}
        event["name"] = self.options["name"]
        if self.options["control"]:
            out(compact({"event": "ready", **event}))
        elif self.options["json"]:
            out(json.dumps(event, sort_keys=True, indent=2, ensure_ascii=False))
        else:
            out("ready: " + address)

    def power_off(self, seconds):
        """True when the guest went by itself."""
        if not self.machine or "qemu" not in self.machine.children or self.machine.poll():
            return False
        try:
            if self.fields["paused"]:
                self.set_paused(False)
            self.machine.execute("system_powerdown")
        except (RuntimeError, OSError):
            return bool(self.machine.poll())
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if self.machine.poll():
                return True
            time.sleep(0.005)
        return False

    def teardown(self):
        started = time.monotonic()
        log("sysemble-vm: teardown: " + self.reason)
        graceful = self.power_off(self.options["shutdown"])
        if self.machine:
            self.machine.end()
        spent = int((time.monotonic() - started) * 1000)
        self.save(state="stopped", paused=False, stop_reason=self.reason, shutdown_graceful=graceful,
                  shutdown_ms=spent)
        if self.options["control"]:
            out(compact({"event": "teardown", "reason": self.reason, "graceful": graceful, "ms": spent,
                         "state": "stopped", "paused": False}))
        return 0

    def fail(self, state, failure):
        log("sysemble-vm: error: %s" % failure)
        self.power_off(20)
        if self.machine:
            self.machine.end()
        if os.path.isdir(self.state_dir):
            self.save(state=state, paused=False, error=str(failure))
        return failure.code


def probe():
    missing = [] if os.access("/dev/kvm", os.R_OK | os.W_OK) else ["/dev/kvm"]
    for variable, name in (("SYSEMBLE_VM_QEMU", "qemu-system-x86_64"), ("SYSEMBLE_VM_VIRTIOFSD", "virtiofsd"),
                           ("SYSEMBLE_VM_PASST", "passt")):
        try:
            program(variable, name)
        except Failure:
            missing.append(name)
    return {"supported": not missing, "entitled": True, "arch": os.uname().machine, "macos": "", "os": "Linux",
            "kernel": os.uname().release, "cpus": os.cpu_count(), "rosetta": "notSupported",
            "reason": "missing: " + ", ".join(missing) if missing else "ok: a stand-in"}


def connect(path):
    far = socket.socket(socket.AF_UNIX)
    try:
        far.connect(path)
    except OSError as error:
        raise Failure(3, "cannot connect to %s: %s" % (path, error))
    _, down = join(0, 1, None, far)
    down.join()
    return 0


def main(words):
    if not words:
        usage("missing command")
    command, rest = words[0], words[1:]
    if command in ("--help", "-h"):
        print("Usage: sysemble-vm probe|serve|connect")
        return 0
    if command == "serve":
        options = serve_options(rest)
        if options is None:
            print("Usage: sysemble-vm serve ... sysemble.mode=env")
            return 0
        return Serve(options).run()
    if command == "probe":
        if split(rest, {"--image-dir"}, {"--json"}) is None:
            print("Usage: sysemble-vm probe [--json] [--image-dir <dir>]")
        else:
            print(json.dumps(probe(), sort_keys=True, indent=2))
        return 0
    if command == "connect":
        if len(rest) != 1 or rest[0].startswith("-") or not rest[0]:
            usage("connect takes one socket")
        return connect(rest[0])
    if command in ("run", "recognize"):
        raise Failure(3, command + " is not available on Linux")
    return usage("unknown command: " + command)


if __name__ == "__main__":
    try:
        code = main(sys.argv[1:])
    except Failure as failure_:
        log("sysemble-vm: error: %s" % failure_)
        code = failure_.code
    sys.stdout.flush()
    os._exit(code)
