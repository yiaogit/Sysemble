#!/usr/bin/env python3
"""Real-machine tests of `sysemble-vm serve` on Linux: QEMU, KVM, virtiofsd,
passt and the built image. Run by hand, never by CI.

    SYSEMBLE_VM_HELPER=<sysemble-vm> SYSEMBLE_VM_IMAGE_DIR=<image dir> \\
        python3 control_test.py [--list] [test]...

T01 to T13 and V2 to W4 are the tests of `engine/vm/macos/tests/control_test.py`
under the same names, with the same meaning and the same limits; L1 and L2 are
about what only the Linux helper does. What differs:

  - the guest is reached with `ssh` through `sysemble-vm connect <ssh_socket>`,
    not by connecting to its address;
  - "TCP 22 is silent" becomes "the banner does not come through the socket";
  - every end also checks that QEMU, virtiofsd and passt are gone;
  - V3, V5, V6, W2 and W3 write the `net` file, as the runtime does before every
    start. T10 does not, as on macOS: a closed machine must get ready without;
  - each machine has a network of its own, so no free address has to be found
    and no other machine can be in the way. One machine at a time is a matter
    of memory: the whole run holds the lock in SYSEMBLE_VM_LOCK, by default
    /run/user/<uid>/sysemble-vm.lock.

Covered rows (task M1-2):
  1  status before/after ready
  2  pause/resume round trips (10x) and proof the guest is frozen while paused
  3  state.json paused while paused, false after resume
  4  stdin closed (parent exits): graceful guest shutdown, <= 2 s (3x)
  5  stdin writer killed -9: same (3x)
  6  stdin closed while paused: resume then graceful shutdown, <= 2 s
  7  a guest unit ignoring SIGTERM: force stop at --shutdown-timeout 5,
     shutdown_graceful=false, exit 0, total <= timeout + 1 s
  8  `stop` command behaves like closing stdin
  9  --extra-disk rw + :ro: guest sees both sizes, the read-only write fails
 10  --mode runner: /proc/cmdline has both sysemble.mode=env and
     sysemble.runner=1
 11  --no-repo: boots without /work
 12  helper killed -9: VM disappears, state.json still identifies the boot

State directories go below a temporary directory next to the helper, or next to
the image when that is another file system (cloning the disk needs the same
one); SYSEMBLE_VM_TEST_DIR names another place.
"""

import base64
import contextlib
import fcntl
import hashlib
import json
import os
import queue
import re
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time

HELPER = os.path.abspath(os.environ["SYSEMBLE_VM_HELPER"]) if os.environ.get("SYSEMBLE_VM_HELPER") else ""
IMAGE = os.path.abspath(os.environ["SYSEMBLE_VM_IMAGE_DIR"]) if os.environ.get("SYSEMBLE_VM_IMAGE_DIR") else ""

PASS = 0
FAIL = 0
SKIP = 0

# The guest's address where a test sets one; each machine has its own network.
STATIC_ADDRESS = "192.168.64.200"
GATEWAY = "192.168.64.1"


def pass_check(name, detail=""):
    global PASS
    PASS += 1
    print("PASS: " + name + ((" - " + detail) if detail else ""), flush=True)


def fail_check(name, detail=""):
    global FAIL
    FAIL += 1
    print("FAIL: " + name + ((" - " + detail) if detail else ""), flush=True)


def skip_check(name, detail=""):
    global SKIP
    SKIP += 1
    print("SKIP: " + name + ((" - " + detail) if detail else ""), flush=True)


def info(message):
    print("INFO: " + message, flush=True)


def check(condition, name, detail=""):
    if condition:
        pass_check(name, detail)
    else:
        fail_check(name, detail)
    return condition


def now_ms():
    return time.perf_counter() * 1000.0


def fmt_ms(value):
    return "%.1fms" % value


def compact(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False)


def read_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def read_text(path):
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as handle:
            return handle.read()
    except OSError:
        return ""


# ---------------------------------------------------------------------------
# Processes
# ---------------------------------------------------------------------------

def process_stat(pid):
    """(state, parent, start time), or None when there is no such process. The
    start time tells a process from a later one with the same number."""
    try:
        with open("/proc/%d/stat" % pid, encoding="ascii", errors="replace") as handle:
            fields = handle.read().rpartition(")")[2].split()
    except OSError:
        return None
    return fields[0], int(fields[1]), int(fields[19])


def pid_alive(pid):
    found = process_stat(pid)
    return found is not None and found[0] not in "ZX"


def wait_pid_gone(pid, timeout):
    """Seconds until `pid` is gone, or None on timeout."""
    started = time.perf_counter()
    while time.perf_counter() - started < timeout:
        if not pid_alive(pid):
            return time.perf_counter() - started
        time.sleep(0.005)
    return None


class Family:
    """The programs a helper runs, and theirs: QEMU, virtiofsd (two processes
    each, because of its sandbox) and passt."""

    def __init__(self, pid):
        self.members = {}       # (pid, start time): program
        children = {}
        for name in os.listdir("/proc"):
            if name.isdigit():
                found = process_stat(int(name))
                if found:
                    children.setdefault(found[1], []).append((int(name), found[2]))
        waiting = [pid]
        while waiting:
            for child, started in children.get(waiting.pop(), []):
                # A kernel thread or a process that has just ended has no command line.
                program = read_text("/proc/%d/cmdline" % child).split("\0")[0]
                name = os.path.basename(program) or "[%s]" % read_text("/proc/%d/comm" % child).strip()
                self.members[(child, started)] = name
                waiting.append(child)

    def names(self):
        return sorted(self.members.values())

    def alive(self):
        return {pid: name for (pid, started), name in self.members.items()
                if (process_stat(pid) or ("X", 0, 0))[2] == started and pid_alive(pid)}

    def wait_gone(self, timeout):
        """Milliseconds until all are gone, or None."""
        started = now_ms()
        while self.alive():
            if now_ms() - started > timeout * 1000:
                return None
            time.sleep(0.002)
        return now_ms() - started

    def kill(self):
        for pid in self.alive():
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)


# ---------------------------------------------------------------------------
# The guest
# ---------------------------------------------------------------------------

def ssh_answers(path, timeout=0.35):
    """Whether the guest's sshd says its banner through the socket in time."""
    deadline = time.perf_counter() + timeout
    data = b""
    try:
        with socket.socket(socket.AF_UNIX) as connection:
            connection.settimeout(timeout)
            connection.connect(path)
            while b"\n" not in data:
                connection.settimeout(max(0.001, deadline - time.perf_counter()))
                more = connection.recv(256)
                if not more:
                    return False
                data += more
    except OSError:
        return False
    return data.startswith(b"SSH-2.0-")


def wait_ssh_answers(path, timeout=3.0):
    deadline = time.perf_counter() + timeout
    while time.perf_counter() < deadline:
        if ssh_answers(path, timeout=0.5):
            return True
        time.sleep(0.05)
    return False


class Guest:
    """SSH access to one booted guest, pinned to its host key."""

    def __init__(self, ip, ssh_socket, state_dir, key):
        self.ip = ip
        self.ssh_socket = ssh_socket
        self.key = key
        self.known_hosts = os.path.join(state_dir, "known_hosts")
        public = read_text(os.path.join(state_dir, "control", "host_ed25519.pub")).strip()
        if not public:
            raise AssertionError("control/host_ed25519.pub is empty")
        with open(self.known_hosts, "w", encoding="utf-8") as handle:
            handle.write("%s %s\n" % (ip, public))

    def arguments(self):
        """ssh expands % in both options, takes the file name as one word only
        in double quotes, and has the shell run the ProxyCommand."""
        helper = HELPER.replace("'", "'\\''").replace("%", "%%")
        return [
            "ssh", "-F", "none",
            "-i", self.key,
            "-p", "22",
            "-o", "IdentitiesOnly=yes",
            "-o", "BatchMode=yes",
            "-o", "StrictHostKeyChecking=yes",
            "-o", "UserKnownHostsFile=\"%s\"" % self.known_hosts.replace("%", "%%"),
            "-o", "ConnectTimeout=3",
            "-o", "LogLevel=ERROR",
            "-o", "ProxyCommand='%s' connect %s" % (helper, self.ssh_socket),
            "dev@" + self.ip,
        ]

    def ssh(self, command, timeout=30, check_rc=False):
        # The user's shell may be one that quotes differently (fish does).
        result = subprocess.run(self.arguments() + [command], capture_output=True, text=True, timeout=timeout,
                                stdin=subprocess.DEVNULL, env={**os.environ, "SHELL": "/bin/sh"})
        if check_rc and result.returncode != 0:
            raise AssertionError("ssh command failed rc=%d: %s\nstdout: %s\nstderr: %s"
                                 % (result.returncode, command, result.stdout, result.stderr))
        return result

    def wait(self, timeout=30):
        deadline = time.perf_counter() + timeout
        last = ""
        while time.perf_counter() < deadline:
            result = self.ssh("true", timeout=10)
            if result.returncode == 0:
                return
            last = result.stderr.strip()
            time.sleep(0.2)
        raise AssertionError("SSH did not become usable within %ss: %s" % (timeout, last))

    def cmdline(self):
        return self.ssh("cat /proc/cmdline", timeout=10, check_rc=True).stdout.strip()

    def rc(self, command, timeout=15):
        """The command's own exit code, and what it printed."""
        result = self.ssh("%s; echo rc=$?" % command, timeout=timeout)
        match = re.search(r"rc=(\d+)\s*$", result.stdout)
        return int(match.group(1)) if match else None, (result.stdout + result.stderr).strip()


# ---------------------------------------------------------------------------
# The helper
# ---------------------------------------------------------------------------

def helper_arguments(state_dir, repo, extra=(), cpus="2", control=True):
    args = [HELPER, "serve", "--image-dir", IMAGE, "--state-dir", state_dir, "--name", "dev",
            "--cpus", cpus, "--memory-mb", "2048", "--ready-timeout", "180"]
    if repo:
        args += ["--repo", repo]
    if control:
        args += ["--control-stdin"]
    return args + list(extra)


class Helper:
    """One `sysemble-vm serve` child with its control-channel reader thread."""

    def __init__(self, driver, state_dir, extra_args=(), repo=True, stdin_fd=None, env_extra=None):
        self.driver = driver
        self.state_dir = state_dir
        self.ip = None
        self.ssh_socket = None
        self.guest = None
        self.family = None
        self.events = []
        self.returncode = None
        self.stderr_path = os.path.join(state_dir, "helper.log")
        self._stderr = open(self.stderr_path, "ab")
        path = driver.repo if repo is True else repo or None
        # A session of its own: Ctrl-C at this suite is not a signal to the helper.
        self.proc = subprocess.Popen(
            helper_arguments(state_dir, path, extra_args),
            stdin=stdin_fd if stdin_fd is not None else subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=self._stderr, text=True, bufsize=1, env={**os.environ, **(env_extra or {})},
            start_new_session=True)
        self._lines = queue.Queue()
        self._reader = threading.Thread(target=self._read_stdout, daemon=True)
        self._reader.start()

    def _read_stdout(self):
        try:
            for line in self.proc.stdout:
                self._lines.put(line.rstrip("\n"))
        except (ValueError, OSError):
            pass
        finally:
            self._lines.put(None)

    def read_object(self, timeout):
        try:
            line = self._lines.get(timeout=max(0.001, timeout))
        except queue.Empty:
            raise AssertionError("timed out waiting for a stdout line")
        if line is None:
            self._lines.put(None)
            raise AssertionError("helper stdout reached EOF; its log ends with: %s" % self.stderr_text()[-600:])
        try:
            obj = json.loads(line)
        except json.JSONDecodeError as error:
            raise AssertionError("stdout line is not one JSON object (%s): %r" % (error, line))
        if not isinstance(obj, dict) or ("cmd" in obj) == ("event" in obj):
            raise AssertionError("stdout line must be an object with exactly one of cmd/event: %r" % line)
        return obj

    def wait_event(self, name, timeout=180):
        deadline = time.perf_counter() + timeout
        while True:
            obj = self.read_object(deadline - time.perf_counter())
            if "event" in obj:
                self.events.append(obj)
                if obj["event"] == name:
                    return obj

    def wait_ready(self, timeout=185):
        """Until the guest takes SSH logins."""
        event = self.wait_event("ready", timeout=timeout)
        self.family = self.driver.watch(self.proc.pid)
        self.ip = event["guest_ip"]
        self.ssh_socket = event["ssh_socket"]
        self.guest = Guest(self.ip, self.ssh_socket, self.state_dir, self.driver.key)
        self.guest.wait(timeout=30)
        return event

    def send(self, command, timeout=10):
        started = now_ms()
        self.proc.stdin.write(json.dumps({"cmd": command}) + "\n")
        self.proc.stdin.flush()
        deadline = time.perf_counter() + timeout
        while True:
            obj = self.read_object(deadline - time.perf_counter())
            if "event" in obj:
                self.events.append(obj)
                continue
            if obj.get("cmd") != command:
                raise AssertionError("reply cmd=%r does not match request %r" % (obj.get("cmd"), command))
            return obj, now_ms() - started

    def close_stdin(self):
        """Close the write end of the control pipe (what a parent exit does)."""
        if self.proc.stdin is not None:
            with contextlib.suppress(OSError):
                self.proc.stdin.close()

    def wait_exit(self, timeout=20):
        if self.returncode is None:
            self.returncode = self.proc.wait(timeout=timeout)
        return self.returncode

    def drain(self, timeout=2.0):
        """Collect stdout lines still buffered after the process exited."""
        self._reader.join(timeout=timeout)
        with contextlib.suppress(AssertionError):
            while True:
                obj = self.read_object(0.1)
                if "event" in obj:
                    self.events.append(obj)

    def state(self):
        return read_json(os.path.join(self.state_dir, "state.json"))

    def serial(self):
        return read_text(os.path.join(self.state_dir, "logs", "serial.log"))

    def stderr_text(self):
        return read_text(self.stderr_path)

    def finish(self, timeout=15):
        """Best-effort stop of a helper that a test did not already stop."""
        if self.proc.poll() is None:
            self.close_stdin()
            try:
                self.proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.driver.watch(self.proc.pid)
                self.proc.kill()
                self.proc.wait(timeout=5)
        self.returncode = self.proc.returncode
        with contextlib.suppress(OSError):
            self._stderr.close()


class Driver:
    def __init__(self):
        base = os.environ.get("SYSEMBLE_VM_TEST_DIR")
        if not base:
            beside = os.path.dirname(os.path.realpath(HELPER))
            same = os.stat(beside).st_dev == os.stat(IMAGE).st_dev and os.access(beside, os.W_OK)
            base = beside if same else os.path.dirname(IMAGE)
        self.root = tempfile.mkdtemp(prefix="sysemble-control-", dir=base)
        self.families = []
        self.key = os.path.join(self.root, "id_ed25519")
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", self.key], check=True)
        self.key_pub = read_text(self.key + ".pub").strip()
        self.repo = make_test_repo(self, "仓库")

    def watch(self, pid):
        family = Family(pid)
        self.families.append(family)
        return family

    def state_dir(self, name):
        path = os.path.join(self.root, name)
        control = os.path.join(path, "control")
        os.makedirs(control, exist_ok=True)
        with open(os.path.join(control, "uid_gid"), "w", encoding="utf-8") as handle:
            handle.write("%d:%d:dev\n" % (os.getuid(), os.getgid()))
        with open(os.path.join(control, "authorized_keys"), "w", encoding="utf-8") as handle:
            handle.write(self.key_pub + "\n")
        return path

    @contextlib.contextmanager
    def helper(self, name, extra_args=(), repo=True, ready=True, keep=False, state=None, net=None, **options):
        """One machine for the length of a block, by default one that is ready.
        `net`: the static address to write into its `net` file."""
        state = state or self.state_dir(name)
        if net:
            write_net_file(state, net)
        helper = Helper(self, state, extra_args, repo=repo, **options)
        try:
            helper.started_ms = now_ms()
            if ready:
                helper.wait_ready()
            yield helper
        finally:
            helper.finish()
            if not keep:
                shutil.rmtree(state, ignore_errors=True)

    def close(self):
        """Stop whatever a failed test left behind, and remove the directory."""
        left = {}
        for family in self.families:
            left.update(family.alive())
            family.kill()
        shutil.rmtree(self.root, ignore_errors=True)
        return left


# ---------------------------------------------------------------------------
# Shared assertions
# ---------------------------------------------------------------------------

def shutdown_markers(serial):
    lowered = serial.lower()
    has_shutdown = "systemd-shutdown" in lowered
    has_poweroff = ("powering off" in lowered) or ("poweroff.target" in lowered)
    return has_shutdown, has_poweroff


def check_programs_gone(name, family):
    """An orderly end has taken its programs along before the helper exits."""
    left = family.alive()
    return check(not left and family.members, "%s: QEMU, virtiofsd and passt are gone" % name,
                 "were running: %s; left: %s" % (family.names(), left))


def check_graceful_stop(name, helper, rc, elapsed_ms, reason):
    left = helper.family.alive() if helper.family else "unknown"
    state = helper.state()
    has_shutdown, has_poweroff = shutdown_markers(helper.serial())
    detail = ("exit=%d, %.1fms, state=%s, stop_reason=%s, graceful=%s, shutdown_ms=%s, serial shutdown=%s "
              "poweroff=%s, programs left=%s"
              % (rc, elapsed_ms, state.get("state"), state.get("stop_reason"), state.get("shutdown_graceful"),
                 state.get("shutdown_ms"), has_shutdown, has_poweroff, left or "none"))
    ok = (
        rc == 0
        and elapsed_ms <= 2000.0
        and state.get("state") == "stopped"
        and state.get("stop_reason") == reason
        and state.get("shutdown_graceful") is True
        and isinstance(state.get("shutdown_ms"), int)
        and state.get("paused") is False
        and has_shutdown
        and has_poweroff
        and not left
    )
    check(ok, name, detail)
    return ok


def check_exits_0(name, helper):
    helper.close_stdin()
    rc = helper.wait_exit(timeout=15)
    check(rc == 0, name, "exit=%d" % rc)


# ---------------------------------------------------------------------------
# T01 to T13
# ---------------------------------------------------------------------------

def test_1_status(driver):
    with driver.helper("t01-status", ready=False) as helper:
        early, early_ms = helper.send("status", timeout=20)
        check(
            early.get("ok") is True and early.get("state") == "starting"
            and early.get("ready") is False and early.get("paused") is False,
            "T01 status before ready reports starting/not ready",
            "reply=%s, round trip %s" % (compact(early), fmt_ms(early_ms)))
        helper.wait_ready()
        info("T01 ready after %.1f s; the disk: %s" % (
            (now_ms() - helper.started_ms) / 1000,
            next((line for line in helper.stderr_text().splitlines() if "disk" in line.lower()), "(not in the log)")))
        late, late_ms = helper.send("status", timeout=10)
        check(
            late.get("ok") is True and late.get("state") == "running"
            and late.get("ready") is True and late.get("paused") is False,
            "T01 status after ready reports running/ready",
            "reply=%s, round trip %s" % (compact(late), fmt_ms(late_ms)))
        state = helper.state()
        check(
            state.get("state") == "running" and state.get("ready") is True and state.get("paused") is False,
            "T01 state.json is running/ready/not paused",
            "state.json state=%s ready=%s paused=%s" % (state.get("state"), state.get("ready"), state.get("paused")))
        names = set(helper.family.names())
        check({"virtiofsd", "passt"} <= names and any(name.startswith("qemu-") for name in names),
              "T01 the helper runs QEMU, virtiofsd and passt", "programs: %s" % helper.family.names())


def test_2_3_pause_resume(driver):
    with driver.helper("t02-pause-resume") as helper:
        check(ssh_answers(helper.ssh_socket, timeout=1.0), "T02 guest is reachable before the pause loop",
              "SSH banner through %s" % helper.ssh_socket)
        pause_times, resume_times, pause_ms, resume_ms = [], [], [], []
        frozen_ok = state_ok = resumed_ok = True
        details = []
        for iteration in range(1, 11):
            reply, round_trip = helper.send("pause", timeout=10)
            pause_times.append(round_trip)
            pause_ms.append(reply.get("ms"))
            if not (reply.get("ok") is True and reply.get("paused") is True and reply.get("state") == "running"):
                frozen_ok = False
                details.append("pause reply #%d: %s" % (iteration, compact(reply)))
            if helper.state().get("paused") is not True:
                state_ok = False
                details.append("state.json paused != true after pause #%d" % iteration)
            if ssh_answers(helper.ssh_socket, timeout=0.35):
                frozen_ok = False
                details.append("the banner still came while paused #%d" % iteration)

            reply, round_trip = helper.send("resume", timeout=10)
            resume_times.append(round_trip)
            resume_ms.append(reply.get("ms"))
            if not (reply.get("ok") is True and reply.get("paused") is False and reply.get("state") == "running"):
                resumed_ok = False
                details.append("resume reply #%d: %s" % (iteration, compact(reply)))
            if helper.state().get("paused") is not False:
                state_ok = False
                details.append("state.json paused != false after resume #%d" % iteration)
            if not wait_ssh_answers(helper.ssh_socket, timeout=3.0):
                resumed_ok = False
                details.append("the banner did not return after resume #%d" % iteration)

        shown = "; ".join(details[-3:])
        check(frozen_ok, "T02 guest is frozen while paused (10/10, no SSH banner)", shown)
        check(state_ok, "T03 state.json paused is true while paused and false after resume (10/10)", shown)
        check(resumed_ok, "T02 guest is reachable again after every resume (10/10)", shown)

        def summary(values):
            return "%.1f/%.1f/%.1f" % (min(values), statistics.median(values), max(values))
        check(
            max(pause_times) <= 100.0 and max(resume_times) <= 100.0,
            "T02 pause/resume each return within 100 ms (10 repetitions)",
            "pause min/median/max = %s ms (helper ms: %s); resume min/median/max = %s ms (helper ms: %s)"
            % (summary(pause_times), summary(pause_ms), summary(resume_times), summary(resume_ms)))


def summarize_teardowns(name, results):
    """`results`: (ok, milliseconds) of each repetition."""
    if results:
        durations = [elapsed for _, elapsed in results]
        check(all(ok for ok, _ in results) and max(durations) <= 2000.0, name,
              "min/median/max = %.1f/%.1f/%.1f ms" % (min(durations), statistics.median(durations), max(durations)))


def test_4_stdin_eof(driver):
    results = []
    for rep in range(1, 4):
        with driver.helper("t04-eof-%d" % rep) as helper:
            started = now_ms()
            helper.close_stdin()
            rc = helper.wait_exit(timeout=15)
            elapsed = now_ms() - started
            results.append((check_graceful_stop(
                "T04 rep %d stdin close: graceful shutdown in %.1f ms" % (rep, elapsed),
                helper, rc, elapsed, "stdin-eof"), elapsed))
    summarize_teardowns("T04 all stdin-close teardowns within 2 s (3 repetitions)", results)


def test_5_parent_kill(driver):
    results = []
    for rep in range(1, 4):
        read_fd, write_fd = os.pipe()
        holder = subprocess.Popen(["/bin/sleep", "300"], pass_fds=(write_fd,))
        os.close(write_fd)
        try:
            with driver.helper("t05-kill-%d" % rep, stdin_fd=read_fd, ready=False) as helper:
                os.close(read_fd)
                read_fd = None
                try:
                    helper.wait_ready()
                    started = now_ms()
                    holder.kill()
                    holder.wait(timeout=5)
                    rc = helper.wait_exit(timeout=15)
                    elapsed = now_ms() - started
                    results.append((check_graceful_stop(
                        "T05 rep %d stdin writer kill -9: graceful shutdown in %.1f ms" % (rep, elapsed),
                        helper, rc, elapsed, "stdin-eof"), elapsed))
                finally:
                    holder.kill()  # the helper only ends once its stdin does
        finally:
            if read_fd is not None:
                os.close(read_fd)
            holder.kill()
            holder.wait(timeout=5)
    summarize_teardowns("T05 all kill -9 teardowns within 2 s (3 repetitions)", results)


def wait_for_file(path, timeout):
    deadline = time.perf_counter() + timeout
    while time.perf_counter() < deadline:
        if os.path.isfile(path):
            return True
        time.sleep(0.05)
    return False


def run_parent_teardown(driver, label, action, rep, state_name):
    """Start the helper under a real parent process, then end that parent.

    action "exit": the parent closes stdin and exits (os._exit).
    action "kill": the parent is SIGKILLed while holding stdin open.
    The helper is reparented, so its exit status is not observable here;
    state.json + the serial log are the evidence. Rows 4/5 do not require the
    exit code, and T04/T05 above already verify exit 0 with a direct child.
    """
    state = driver.state_dir(state_name)
    pidfile = os.path.join(state, "parent.json")
    parent_log_path = os.path.join(state, "parent.log")
    parent_log = open(parent_log_path, "wb")
    parent = subprocess.Popen(
        [sys.executable, os.path.abspath(__file__), "--parent-role", state, pidfile, action, driver.repo],
        stdout=parent_log, stderr=subprocess.STDOUT, start_new_session=True)
    family = None
    helper_pid = None
    try:
        if not wait_for_file(pidfile, 200):
            fail_check("%s rep %d: the parent did not reach ready" % (label, rep),
                       "no %s; parent log: %s" % (pidfile, read_text(parent_log_path)[-400:]))
            return
        launch = read_json(pidfile)
        if "helper_pid" not in launch:
            fail_check("%s rep %d: the parent did not reach ready" % (label, rep),
                       "%s; helper log: %s" % (launch, read_text(os.path.join(state, "helper.log"))[-400:]))
            return
        helper_pid = int(launch["helper_pid"])
        family = driver.watch(helper_pid)

        # The parent waits for a byte, so that the family is known by now.
        with open(pidfile + ".go", "w", encoding="ascii"):
            pass
        if action == "exit":
            parent.wait(timeout=30)
        else:
            parent.kill()
            parent.wait(timeout=5)
        started = now_ms()
        gone = wait_pid_gone(helper_pid, 5.0)
        elapsed = now_ms() - started
        if gone is None:
            fail_check("%s rep %d: helper did not exit within 5 s" % (label, rep), "pid %d still alive" % helper_pid)
            return
        left = family.alive()
        state_json = read_json(os.path.join(state, "state.json"))
        has_shutdown, has_poweroff = shutdown_markers(read_text(os.path.join(state, "logs", "serial.log")))
        ok = (
            elapsed <= 2000.0
            and state_json.get("state") == "stopped"
            and state_json.get("stop_reason") == "stdin-eof"
            and state_json.get("shutdown_graceful") is True
            and isinstance(state_json.get("shutdown_ms"), int)
            and has_shutdown and has_poweroff
            and not left
        )
        check(
            ok,
            "%s rep %d: graceful shutdown %.1f ms after the parent %s"
            % (label, rep, elapsed, "exited" if action == "exit" else "was killed -9"),
            "helper %d gone; state=%s stop_reason=%s graceful=%s shutdown_ms=%s serial shutdown=%s poweroff=%s "
            "programs left=%s"
            % (helper_pid, state_json.get("state"), state_json.get("stop_reason"),
               state_json.get("shutdown_graceful"), state_json.get("shutdown_ms"), has_shutdown, has_poweroff,
               left or "none"))
    finally:
        if parent.poll() is None:
            parent.kill()
            parent.wait(timeout=5)
        parent_log.close()
        if helper_pid is not None and wait_pid_gone(helper_pid, 15) is None:
            with contextlib.suppress(ProcessLookupError):
                os.kill(helper_pid, signal.SIGKILL)
        shutil.rmtree(state, ignore_errors=True)


def test_4b_parent_exit(driver):
    for rep in range(1, 4):
        run_parent_teardown(driver, "T04b parent exit", "exit", rep, "t04b-parent-exit-%d" % rep)


def test_5b_parent_kill(driver):
    for rep in range(1, 4):
        run_parent_teardown(driver, "T05b parent kill -9", "kill", rep, "t05b-parent-kill-%d" % rep)


def test_6_paused_eof(driver):
    with driver.helper("t06-paused-eof") as helper:
        reply, _ = helper.send("pause", timeout=10)
        check(reply.get("ok") is True and reply.get("paused") is True, "T06 guest is paused before stdin closes",
              "reply=%s" % compact(reply))
        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=15)
        elapsed = now_ms() - started
        check_graceful_stop("T06 stdin close while paused: resume, then graceful shutdown in %.1f ms" % elapsed,
                            helper, rc, elapsed, "stdin-eof")
        check("cannot resume" not in helper.stderr_text(), "T06 teardown does not report a resume failure",
              "helper.log has no 'cannot resume' line")


def test_7_ignoring_term(driver):
    with driver.helper("t07-ignore-term", ["--shutdown-timeout", "5"]) as helper:
        remote = ("sudo systemd-run --unit=ignore-term --property=TimeoutStopSec=90 --property=Type=simple "
                  "/bin/bash -c 'trap \"\" TERM; while true; do sleep 1; done'")
        encoded = base64.b64encode(remote.encode()).decode()
        result = helper.guest.ssh("echo %s | base64 -d | bash" % encoded, timeout=30)
        if result.returncode != 0:
            fail_check("T07 cannot start the SIGTERM-ignoring guest unit",
                       "rc=%d stderr=%s" % (result.returncode, result.stderr[-400:]))
            return
        active = ""
        for _ in range(20):
            active = helper.guest.ssh("systemctl is-active ignore-term", timeout=10).stdout.strip()
            if active == "active":
                break
            time.sleep(0.1)
        if not check(active == "active", "T07 SIGTERM-ignoring guest unit is active",
                     "systemd unit ignore-term with TimeoutStopSec=90: %r" % active):
            return

        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=15)
        elapsed = now_ms() - started
        state = helper.state()
        serial = helper.serial()
        _, has_poweroff = shutdown_markers(serial)
        ok = (
            rc == 0
            and 4900.0 <= elapsed <= 6000.0
            and state.get("state") == "stopped"
            and state.get("stop_reason") == "stdin-eof"
            and state.get("shutdown_graceful") is False
            and isinstance(state.get("shutdown_ms"), int)
            and state.get("shutdown_ms") >= 4900
            and "ignore-term" in serial
            and not has_poweroff
        )
        check(ok, "T07 force stop after --shutdown-timeout 5: exit 0, not graceful",
              "exit=%d, close-to-exit %.1f ms, shutdown_ms=%s, graceful=%s, serial saw stopping=%s poweroff=%s"
              % (rc, elapsed, state.get("shutdown_ms"), state.get("shutdown_graceful"), "ignore-term" in serial,
                 has_poweroff))
        check_programs_gone("T07 after the force stop", helper.family)


def test_8_stop_command(driver):
    with driver.helper("t08-stop") as helper:
        started = now_ms()
        reply, _ = helper.send("stop", timeout=10)
        rc = helper.wait_exit(timeout=15)
        elapsed = now_ms() - started
        check(reply.get("ok") is True and reply.get("cmd") == "stop", "T08 stop command is acknowledged",
              "reply=%s" % compact(reply))
        check_graceful_stop("T08 stop command: graceful shutdown in %.1f ms" % elapsed, helper, rc, elapsed,
                            "stop-command")
        helper.drain()
        teardown = [event for event in helper.events if event.get("event") == "teardown"]
        check(len(teardown) == 1 and teardown[0].get("reason") == "stop-command",
              "T08 stop emits exactly one teardown event", "events=%s" % json.dumps(teardown))


def guest_blocks(guest):
    """{name: size, ro} of the guest's virtio disks."""
    result = guest.ssh("lsblk -bdno NAME,SIZE,RO,TYPE", timeout=20, check_rc=True)
    blocks = {}
    for line in result.stdout.splitlines():
        parts = line.split()
        if len(parts) == 4 and parts[0].startswith("vd"):
            blocks[parts[0]] = {"size": int(parts[1]), "ro": parts[2] == "1"}
    return blocks


def test_9_extra_disks(driver):
    state = driver.state_dir("t09-extra-disks")
    rw_path = os.path.join(state, "extra-rw.img")
    ro_path = os.path.join(state, "extra-ro.img")
    for path, size_mb in [(rw_path, 64), (ro_path, 32)]:
        with open(path, "wb") as handle:
            handle.write(bytes(size_mb * 1024 * 1024))
    with driver.helper("t09-extra-disks", ["--extra-disk", rw_path, "--extra-disk", ro_path + ":ro"]) as helper:
        blocks = guest_blocks(helper.guest)
        vdb, vdc = blocks.get("vdb", {}), blocks.get("vdc", {})
        check(vdb.get("size") == 64 * 1024 * 1024 and vdc.get("size") == 32 * 1024 * 1024,
              "T09 guest sees both extra disks with the host file sizes", "lsblk: vdb=%r vdc=%r" % (vdb, vdc))
        check(vdb.get("ro") is False and vdc.get("ro") is True, "T09 second extra disk is attached read-only",
              "vdb ro=%r vdc ro=%r" % (vdb.get("ro"), vdc.get("ro")))
        write = "sudo dd if=/dev/urandom of=/dev/%s bs=512 count=1 conv=fsync status=none"
        rw_write = helper.guest.ssh(write % "vdb", timeout=20)
        ro_write = helper.guest.ssh(write % "vdc", timeout=20)
        check(rw_write.returncode == 0, "T09 writing to the read-write extra disk succeeds",
              "dd rc=%d" % rw_write.returncode)
        check(ro_write.returncode != 0, "T09 writing to the read-only extra disk fails",
              "dd rc=%d stderr=%s" % (ro_write.returncode, ro_write.stderr.strip()[-200:]))
        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=15)
        check(rc == 0, "T09 helper exits 0 after the extra-disk test", "exit=%d, %.1f ms" % (rc, now_ms() - started))
        with open(rw_path, "rb") as rw, open(ro_path, "rb") as ro:
            check(any(rw.read(512)) and not any(ro.read(512)),
                  "T09 the host files show the one write and not the other", "first sectors of both files")


def test_10_mode_runner(driver):
    with driver.helper("t10-runner", ["--mode", "runner"]) as helper:
        cmdline = helper.guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.mode=env" in tokens and "sysemble.runner=1" in tokens,
              "T10 --mode runner keeps sysemble.mode=env and adds sysemble.runner=1",
              "guest /proc/cmdline: %s" % cmdline)
        check_exits_0("T10 runner-mode helper exits 0", helper)


def test_11_no_repo(driver):
    with driver.helper("t11-no-repo", ["--no-repo"], repo=None) as helper:
        elapsed = now_ms() - helper.started_ms
        check(elapsed <= 30000.0, "T11 --no-repo becomes ready without the 120 s /work retry",
              "ready after %.1f ms" % elapsed)
        cmdline = helper.guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.mode=env" in tokens and "sysemble.norepo=1" in tokens,
              "T11 --no-repo kernel cmdline carries sysemble.norepo=1",
              "guest /proc/cmdline after %.1f ms: %s" % (elapsed, cmdline))
        check_no_work(helper, "T11 --no-repo boots without /work, logs in at the home directory")
        check_exits_0("T11 --no-repo helper exits 0", helper)


def check_no_work(helper, name):
    work = helper.guest.ssh("mountpoint -q /work; echo rc=$?", timeout=10).stdout.strip()
    login = helper.guest.ssh("id -un", timeout=10).stdout.strip()
    pwd = helper.guest.ssh("pwd", timeout=10).stdout.strip()
    check("rc=0" not in work and login == "dev" and pwd == "/home/dev", name,
          "mountpoint %s, login=%r, pwd=%r" % (work, login, pwd))


def test_11b_no_repo_cmdline(driver):
    """Read /proc/cmdline without the bootstrap, SSH or the network.

    Two documented test-only hooks: a diagnostic `init=/bin/sh` cmdline fragment
    and a FIFO as the serial input. The production cmdline markers are
    unchanged; the extra init only gets us a guest shell.
    """
    state = driver.state_dir("t11b-no-repo-cmdline")
    fifo = os.path.join(state, "serial-input.fifo")
    os.mkfifo(fifo)
    hooks = {"SYSEMBLE_VM_TEST_EXTRA_CMDLINE": "init=/bin/sh", "SYSEMBLE_VM_TEST_SERIAL_INPUT": fifo}
    with driver.helper("t11b-no-repo-cmdline", ["--no-repo", "--shutdown-timeout", "2"], repo=None, ready=False,
                       env_extra=hooks) as helper:
        # Wait for the diagnostic shell before typing: console input sent
        # before the guest opens hvc0 would be dropped.
        deadline = time.perf_counter() + 30
        while "/bin/sh:" not in helper.serial() and "\n# " not in helper.serial():
            if time.perf_counter() > deadline or helper.proc.poll() is not None:
                fail_check("T11b diagnostic guest shell did not come up",
                           "serial tail: %s; helper log: %s" % (helper.serial()[-400:], helper.stderr_text()[-400:]))
                return
            time.sleep(0.2)
        driver.watch(helper.proc.pid)
        writer = os.open(fifo, os.O_WRONLY | os.O_NONBLOCK)
        try:
            os.write(writer, b"mount -t proc proc /proc\n")
            time.sleep(0.5)
            os.write(writer, b"cat /proc/cmdline\n")
        finally:
            os.close(writer)

        cmdline = None
        deadline = time.perf_counter() + 20
        while cmdline is None and time.perf_counter() < deadline:
            # The kernel prints its command line as well; that is not the shell's answer.
            cmdline = next((line.strip() for line in helper.serial().splitlines()
                            if "root=/dev/vda" in line and "sysemble.norepo=1" in line
                            and "ommand line:" not in line), None)
            time.sleep(0.2)
        tokens = (cmdline or "").split()
        check("sysemble.mode=env" in tokens and "sysemble.norepo=1" in tokens,
              "T11b --no-repo guest /proc/cmdline carries sysemble.norepo=1",
              "guest /proc/cmdline after %.1f ms: %s" % (now_ms() - helper.started_ms, cmdline or "<not found>"))
        reply, _ = helper.send("stop", timeout=10)
        info("T11b stop reply: %s" % compact(reply))
        helper.wait_exit(timeout=20)


def test_12_helper_kill(driver):
    with driver.helper("t12-helper-kill") as helper:
        before = helper.state()
        pid = before.get("pid")
        boot_id = before.get("boot_id")
        check(before.get("state") == "running" and isinstance(pid, int) and isinstance(boot_id, str) and boot_id,
              "T12 state.json before kill -9 is running with pid and boot_id",
              "state=%s pid=%s boot_id=%s" % (before.get("state"), pid, boot_id))
        os.kill(pid, signal.SIGKILL)
        helper.wait_exit(timeout=10)
        gone = wait_pid_gone(pid, 5)
        check(gone is not None, "T12 helper process disappears after kill -9",
              "pid %s gone%s" % (pid, "" if gone is None else " after %.1f ms" % (gone * 1000)))
        spent = helper.family.wait_gone(1.0)
        check(spent is not None and helper.family.members, "T12 QEMU, virtiofsd and passt disappear with it",
              "%s gone after %s ms; left: %s" % (helper.family.names(), spent and round(spent, 1),
                                                 helper.family.alive()))
        check(not ssh_answers(helper.ssh_socket, timeout=0.5), "T12 VM disappears with the helper (no SSH banner)",
              "through %s" % helper.ssh_socket)
        after = helper.state()
        check(after.get("state") == "running" and after.get("pid") == pid and after.get("boot_id") == boot_id
              and not pid_alive(pid),
              "T12 state.json after kill -9 identifies an abnormal exit (state=running, dead pid, boot_id preserved)",
              "state=%s pid=%s boot_id=%s pid_alive=%s"
              % (after.get("state"), after.get("pid"), after.get("boot_id"), pid_alive(after.get("pid", -1))))


def test_13_signals(driver):
    for signal_number, reason in [(signal.SIGTERM, "sigterm"), (signal.SIGINT, "sigint")]:
        with driver.helper("t13-signal-" + reason) as helper:
            started = now_ms()
            os.kill(helper.proc.pid, signal_number)
            rc = helper.wait_exit(timeout=15)
            elapsed = now_ms() - started
            check_graceful_stop("T13 %s: same teardown path, graceful shutdown in %.1f ms"
                                % (reason.upper(), elapsed), helper, rc, elapsed, reason)


# ---------------------------------------------------------------------------
# V2 to W4 (T14 to T22)
# ---------------------------------------------------------------------------

def nft_packets(output):
    return sum(int(value) for value in re.findall(r"counter packets (\d+)", output))


def image_rules_version():
    try:
        return int(read_json(os.path.join(IMAGE, "sysemble-vm.json")).get("dev", {}).get("rules_version", 1))
    except (OSError, ValueError, json.JSONDecodeError):
        return 1


def write_net_file(state, address):
    with open(os.path.join(state, "control", "net"), "w", encoding="utf-8") as handle:
        handle.write("address=%s/24\ngateway=%s\ndns=%s\n" % (address, GATEWAY, GATEWAY))


@contextlib.contextmanager
def host_service(address):
    """Something on this machine for a guest to reach, or not. Yields the port."""
    with socket.create_server((address, 0)) as listener:
        def serve():
            with contextlib.suppress(OSError):
                while True:
                    connection, _ = listener.accept()
                    with connection:
                        connection.sendall(b"HOST-SERVICE\n")
        threading.Thread(target=serve, daemon=True).start()
        try:
            yield listener.getsockname()[1]
        finally:
            with contextlib.suppress(OSError):
                listener.shutdown(socket.SHUT_RDWR)


def lan_address():
    """This machine's address on its own network, if it has one."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        try:
            probe.connect(("192.0.2.1", 9))
            return probe.getsockname()[0]
        except OSError:
            return None


def reaches(guest, address, port):
    command = "timeout 3 bash -c 'exec 3<>/dev/tcp/%s/%d && head -c 12 <&3'" % (address, port)
    return "HOST-SERVICE" in guest.ssh(command, timeout=15).stdout


def test_14_no_repo_works(driver):
    """V2: --no-repo: fast boot, no runner rule, normal networking."""
    with driver.helper("t14-no-repo-works", ["--no-repo"], repo=None) as helper:
        ready_ms = now_ms() - helper.started_ms
        check(ready_ms <= 30000.0, "V2 --no-repo ready without the 120 s /work retry", "ready after %.1f ms" % ready_ms)
        cmdline = helper.guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.mode=env" in tokens and "sysemble.norepo=1" in tokens and "sysemble.runner=1" not in tokens,
              "V2 /proc/cmdline has sysemble.norepo=1 and no sysemble.runner=1", cmdline)
        check_no_work(helper, "V2 /work is not mounted and login lands in /home/dev")
        curl = helper.guest.ssh("curl -sS -I --max-time 20 https://deb.debian.org", timeout=30)
        check(curl.returncode == 0 and "HTTP/" in curl.stdout,
              "V2 guest reaches the external network (curl -I https://deb.debian.org)",
              "rc=%d, first line=%r, stderr=%r" % (curl.returncode, (curl.stdout.splitlines() or [""])[0],
                                                   curl.stderr.strip()[-160:]))
        with host_service("127.0.0.1") as port:
            check(not reaches(helper.guest, GATEWAY, port),
                  "V2 the gateway does not lead to services of this machine on 127.0.0.1", "port %d" % port)
        # So that "not reached", here and in W2 and W4, is known to mean something.
        if lan_address():
            with host_service("0.0.0.0") as port:
                check(reaches(helper.guest, lan_address(), port),
                      "V2 the same probe does reach this machine's address on the local network (known limit)",
                      "%s port %d" % (lan_address(), port))
        else:
            skip_check("V2 the same probe reaches this machine's address on the local network", "it has none")
        tables = helper.guest.ssh("sudo nft list tables", timeout=10)
        check("sysemble_runner" not in tables.stdout, "V2 --no-repo loads no inet sysemble_runner nft table",
              "nft list tables=%r" % tables.stdout.strip())
        check_exits_0("V2 --no-repo helper exits 0", helper)


def test_15_runner(driver):
    """V3 + V7: closed runner network isolation, host SSH, and guest tools."""
    with driver.helper("t15-runner", ["--mode", "runner", "--no-repo"], repo=None, net=STATIC_ADDRESS) as helper:
        guest = helper.guest
        ready_ms = now_ms() - helper.started_ms
        check(ready_ms <= 30000.0, "V3 runner ready without the 120 s /work retry",
              "ready after %.1f ms; host SSH to %s works" % (ready_ms, helper.ip))
        cmdline = guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.mode=env" in tokens and "sysemble.runner=1" in tokens and "sysemble.norepo=1" in tokens,
              "V3 /proc/cmdline has both sysemble.runner=1 and sysemble.norepo=1", cmdline)
        check("passt" not in helper.family.names(), "V3 a closed runner runs no passt",
              "programs: %s" % helper.family.names())
        work = guest.ssh("mountpoint -q /work; echo rc=$?", timeout=10)
        check("rc=0" not in work.stdout, "V3 runner has no /work mount", "mountpoint=%s" % work.stdout.strip())
        table = guest.ssh("sudo nft list table inet sysemble_runner", timeout=10)
        check(table.returncode == 0 and "chain output" in table.stdout, "V3 inet sysemble_runner table exists",
              "nft rc=%d, output=%r" % (table.returncode, table.stdout.strip()[:300]))
        curl = guest.ssh("curl -sS -o /dev/null --max-time 5 https://deb.debian.org", timeout=20)
        check(curl.returncode != 0, "V3 external TCP is blocked (curl --max-time 5 fails)",
              "curl rc=%d stderr=%r" % (curl.returncode, curl.stderr.strip()[-200:]))
        ping = guest.ssh("sudo ping -c 1 -W 2 1.1.1.1", timeout=15)
        check(ping.returncode != 0, "V3 public ICMP is blocked (ping 1.1.1.1 fails)", "ping rc=%d" % ping.returncode)

        loop = guest.ssh("sudo ping -c 1 -W 2 127.0.0.1", timeout=15)
        gateway = guest.ssh("g=$(ip -4 route show default | awk '{print $3}'); echo gateway=$g; "
                            "sudo ping -c 1 -W 2 \"$g\"", timeout=15)
        if image_rules_version() >= 2:
            check(loop.returncode == 0 and gateway.returncode != 0,
                  "V3 loopback works; guest-initiated gateway ICMP is blocked (tightened runner)",
                  "loopback rc=%d; gateway rc=%d; %r" % (loop.returncode, gateway.returncode,
                                                         gateway.stdout.strip()[-250:]))
        else:
            check(loop.returncode == 0 and gateway.returncode == 0,
                  "V3 loopback and the local subnet (gateway ping) still work",
                  "loopback rc=%d; %r" % (loop.returncode, gateway.stdout.strip()[-250:]))
        table = guest.ssh("sudo nft list table inet sysemble_runner", timeout=10)
        check(nft_packets(table.stdout) > 0, "V3 the runner drop counter grew after the blocked attempts",
              "counter packets=%d" % nft_packets(table.stdout))

        sudo = guest.ssh("sudo -n true", timeout=10)
        check(sudo.returncode == 0, "V7 passwordless sudo works in the runner", "sudo -n true rc=%d" % sudo.returncode)
        for tool in ("nft", "qemu-img", "qemu-system-x86_64", "qemu-system-aarch64"):
            # nft lives in /usr/sbin, which is in root's PATH, not in dev's.
            command = "sudo sh -c 'command -v nft && nft -v'" if tool == "nft" \
                else "command -v %s && %s --version" % (tool, tool)
            result = guest.ssh(command, timeout=20)
            output = (result.stdout + result.stderr).strip()
            check(result.returncode == 0 and output != "", "V7 %s is in PATH and prints its version" % tool,
                  output.splitlines()[-1][:160] if output else "no output")
        var_tmp = guest.ssh("touch /var/tmp/sysemble-write-test && rm -f /var/tmp/sysemble-write-test", timeout=10)
        check(var_tmp.returncode == 0, "V7 /var/tmp is writable", "write+remove rc=%d" % var_tmp.returncode)
        check_exits_0("V3 runner helper exits 0", helper)


def test_16_static_address(driver):
    """V4: runner + --no-repo + a K6 static net file."""
    with driver.helper("t16-static", ["--mode", "runner", "--no-repo"], repo=None, net=STATIC_ADDRESS) as helper:
        guest = helper.guest
        check(helper.ip == STATIC_ADDRESS, "V4 ready event carries the static address",
              "guest_ip=%s, expected=%s" % (helper.ip, STATIC_ADDRESS))
        ip_txt = read_text(os.path.join(helper.state_dir, "control", "ip.txt")).strip()
        check(ip_txt == STATIC_ADDRESS, "V4 ip.txt is the static address", "ip.txt=%r" % ip_txt)
        result = guest.ssh("ip -4 -o addr show scope global", timeout=10, check_rc=True)
        addresses = re.findall(r"\binet (\S+)", result.stdout)
        check(addresses == [STATIC_ADDRESS + "/24"], "V4 guest has exactly one global IPv4 address",
              "addresses=%r" % addresses)
        cmdline = guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.runner=1" in tokens and "sysemble.norepo=1" in tokens,
              "V4 static-address runner keeps both cmdline markers", cmdline)
        procs = guest.ssh("pgrep -x dhclient || true; pgrep -x dhcpcd || true; pgrep -x udhcpc || true", timeout=10)
        check(procs.stdout.strip() == "", "V4 no DHCP client process is running", "pgrep=%r" % procs.stdout.strip())
        leases = guest.ssh("sudo find /var/lib/dhcp /run/systemd/netif/leases -type f 2>/dev/null || true", timeout=10)
        check(leases.stdout.strip() == "", "V4 no DHCP lease file exists", "lease files=%r" % leases.stdout.strip())
        curl = guest.ssh("curl -sS -o /dev/null --max-time 5 https://deb.debian.org", timeout=20)
        table = guest.ssh("sudo nft list table inet sysemble_runner", timeout=10)
        check(curl.returncode != 0 and table.returncode == 0, "V4 runner rule is active on the static address",
              "curl rc=%d, nft table rc=%d, counter packets=%d"
              % (curl.returncode, table.returncode, nft_packets(table.stdout)))
        check_exits_0("V4 runner helper exits 0", helper)


def test_17_extra_disks(driver):
    """V5: runner + two read-only extra disks with known content.

    The macOS suite needs a guest to make the file systems; here the host can.
    """
    if not shutil.which("mkfs.ext4"):
        skip_check("V5 two read-only extra ext4 disks", "this machine has no mkfs.ext4 to make them with")
        return
    state = driver.state_dir("t17-extra-disks")
    paths = []
    for name, size_mb in (("a", 16), ("b", 12)):
        content = os.path.join(state, "content-" + name)
        os.mkdir(content)
        with open(os.path.join(content, "known.txt"), "w", encoding="ascii") as handle:
            handle.write("sysemble-extra-disk-%s\n" % name)
        path = os.path.join(state, "extra-%s.img" % name)
        with open(path, "wb") as handle:
            handle.truncate(size_mb * 1024 * 1024)
        subprocess.run(["mkfs.ext4", "-q", "-F", "-d", content, path], check=True, capture_output=True)
        paths.append(path)
    digests = [hashlib.sha256(open(path, "rb").read()).hexdigest() for path in paths]
    with driver.helper("t17-extra-disks", ["--mode", "runner", "--no-repo", "--extra-disk", paths[0] + ":ro",
                                           "--extra-disk", paths[1] + ":ro"], repo=None,
                       net=STATIC_ADDRESS) as helper:
        blocks = guest_blocks(helper.guest)
        vdb, vdc = blocks.get("vdb", {}), blocks.get("vdc", {})
        check(vdb == {"size": 16 * 1024 * 1024, "ro": True} and vdc == {"size": 12 * 1024 * 1024, "ro": True},
              "V5 guest sees /dev/vdb and /dev/vdc with the expected sizes, read-only", "lsblk=%r" % blocks)
        mount = helper.guest.ssh(
            "sudo mkdir -p /mnt/extra-a /mnt/extra-b && sudo mount -o ro /dev/vdb /mnt/extra-a && "
            "sudo mount -o ro /dev/vdc /mnt/extra-b && cat /mnt/extra-a/known.txt /mnt/extra-b/known.txt", timeout=30)
        check(mount.returncode == 0 and mount.stdout == "sysemble-extra-disk-a\nsysemble-extra-disk-b\n",
              "V5 ext4 filesystems mount read-only and expose the known content",
              "rc=%d output=%r stderr=%r" % (mount.returncode, mount.stdout, mount.stderr.strip()[-160:]))
        rc, output = helper.guest.rc("sudo touch /mnt/extra-a/denied")
        check(rc != 0, "V5 writing to the mounted read-only filesystem is rejected", output[-160:])
        rc, output = helper.guest.rc("sudo dd if=/dev/zero of=/dev/vdb bs=512 count=1 conv=fsync status=none")
        check(rc != 0, "V5 writing to the read-only block devices is rejected", output[-160:])
        check_exits_0("V5 runner helper exits 0", helper)
        check(digests == [hashlib.sha256(open(path, "rb").read()).hexdigest() for path in paths],
              "V5 the host's files are unchanged", "sha256 of both")


def test_18_runner_teardown(driver):
    """V6: runner + no-repo, close stdin -> graceful shutdown <= 2 s."""
    with driver.helper("t18-runner-teardown", ["--mode", "runner", "--no-repo"], repo=None,
                       net=STATIC_ADDRESS) as helper:
        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=15)
        elapsed = now_ms() - started
        check_graceful_stop("V6 runner stdin close: graceful shutdown in %.1f ms" % elapsed, helper, rc, elapsed,
                            "stdin-eof")
        helper.drain()
        teardown = [event for event in helper.events if event.get("event") == "teardown"]
        check(len(teardown) == 1, "V6 exactly one teardown event", "events=%s" % json.dumps(teardown))


def make_test_repo(driver, name):
    path = os.path.join(driver.root, name)
    os.makedirs(os.path.join(path, "sub"), exist_ok=True)
    for relative, text in (("file.txt", "original-content\n"), ("sub/nested.txt", "nested-content\n"),
                           ("script.sh", "#!/bin/sh\necho original\n")):
        with open(os.path.join(path, relative), "w", encoding="utf-8") as handle:
            handle.write(text)
    os.chmod(os.path.join(path, "script.sh"), 0o755)
    return path


def snapshot_tree(root):
    """Path -> (kind, mode, size, sha256, mtime_ns), excluding atime."""
    snapshot = {}
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        relative_dir = os.path.relpath(dirpath, root)
        if relative_dir != ".":
            snapshot[relative_dir + "/"] = ("dir", os.lstat(dirpath).st_mode)
        for name in sorted(filenames):
            full = os.path.join(dirpath, name)
            stat = os.lstat(full)
            with open(full, "rb") as handle:
                digest = hashlib.sha256(handle.read()).hexdigest()
            snapshot[os.path.relpath(full, root)] = ("file", stat.st_mode, stat.st_size, digest, stat.st_mtime_ns)
    return snapshot


def check_external_blocked(guest, label):
    curl = guest.ssh("curl -sS -o /dev/null --max-time 5 https://deb.debian.org", timeout=20)
    ping = guest.ssh("sudo ping -c 1 -W 2 1.1.1.1", timeout=15)
    dns = guest.ssh("timeout 8 getent hosts deb.debian.org", timeout=15)
    check(curl.returncode != 0, "%s external TCP is blocked" % label,
          "curl rc=%d stderr=%r" % (curl.returncode, curl.stderr.strip()[-160:]))
    check(ping.returncode != 0, "%s public ICMP is blocked" % label, "ping rc=%d" % ping.returncode)
    check(dns.returncode != 0 and dns.stdout.strip() == "", "%s DNS resolution fails" % label,
          "getent rc=%d stdout=%r stderr=%r" % (dns.returncode, dns.stdout.strip(), dns.stderr.strip()[-160:]))


def test_19_repo_ro(driver):
    """W1: --repo --repo-ro is host-enforced read-only, control stays writable."""
    repo = make_test_repo(driver, "w1-repo")
    before = snapshot_tree(repo)
    with driver.helper("w1-repo-ro", ["--repo-ro"], repo=repo) as helper:
        guest = helper.guest
        cmdline = guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.repo=ro" in tokens and "sysemble.norepo=1" not in tokens,
              "W1 /proc/cmdline carries sysemble.repo=ro", cmdline)
        read = guest.ssh("cat /work/file.txt", timeout=10)
        check(read.returncode == 0 and read.stdout == "original-content\n",
              "W1 /work is readable with the original content", "rc=%d content=%r" % (read.returncode, read.stdout))
        options = guest.ssh("findmnt -no OPTIONS /work", timeout=10)
        info("W1 /work mount options: %r (host-enforced read-only; the guest mount may still look rw)"
             % options.stdout.strip())
        rc, _ = guest.rc("sudo mount -o remount,rw /work")
        info("W1 the guest's root remounts /work read-write first: rc=%s" % rc)
        operations = {
            "create (dev)": "touch /work/new-dev",
            "create (root)": "sudo touch /work/new-root",
            "modify (dev)": "printf hacked >> /work/file.txt",
            "modify (root)": "sudo sh -c 'printf hacked >> /work/file.txt'",
            "delete (dev)": "rm -f /work/file.txt",
            "delete (root)": "sudo rm -f /work/file.txt",
            "chmod (dev)": "chmod 777 /work/file.txt",
            "chmod (root)": "sudo chmod 777 /work/file.txt",
        }
        outcomes = {label: guest.rc("{ %s; } 2>&1" % command) for label, command in operations.items()}
        check(all(rc not in (0, None) for rc, _ in outcomes.values()),
              "W1 all guest writes are rejected (dev and root)",
              " | ".join("%s: rc=%s %r" % (label, rc, output[-100:]) for label, (rc, output) in outcomes.items()))
        rc, _ = guest.rc("printf control-ok > /run/sysemble/w1-control-write")
        content = read_text(os.path.join(helper.state_dir, "control", "w1-control-write"))
        check(rc == 0 and content == "control-ok", "W1 the control share is still writable",
              "rc=%s host_content=%r" % (rc, content))
        after = snapshot_tree(repo)
        check(before == after, "W1 the host repository is byte-for-byte unchanged",
              "before entries=%d, after entries=%d, changed=%r"
              % (len(before), len(after), sorted(key for key in set(before) | set(after)
                                                 if before.get(key) != after.get(key))))
        check_exits_0("W1 helper exits 0", helper)


def test_20_egress_off(driver):
    """W2: --egress off with a read-write repo: outside blocked, and on Linux
    this machine as well."""
    repo = make_test_repo(driver, "w2-repo")
    with driver.helper("w2-egress-off", ["--egress", "off"], repo=repo, net=STATIC_ADDRESS) as helper:
        guest = helper.guest
        cmdline = guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.egress=off" in tokens and "sysemble.runner=1" not in tokens,
              "W2 /proc/cmdline carries sysemble.egress=off", cmdline)
        check_external_blocked(guest, "W2")
        with host_service("0.0.0.0") as port:
            check(not reaches(guest, GATEWAY, port), "W2 this machine is not reached at the gateway's address either",
                  "port %d" % port)
        rc, _ = guest.rc("printf rw-ok > /work/w2-write")
        host_file = read_text(os.path.join(repo, "w2-write"))
        check(rc == 0 and host_file == "rw-ok", "W2 /work remains writable with --egress off",
              "rc=%s host_content=%r" % (rc, host_file))
        table = guest.ssh("sudo nft list table inet sysemble_egress", timeout=10)
        packets = nft_packets(table.stdout)
        check(table.returncode == 0 and packets > 0, "W2 inet sysemble_egress exists with a growing drop counter",
              "nft rc=%d counter packets=%d" % (table.returncode, packets))
        guest.ssh("sudo nft flush ruleset", timeout=10)
        with host_service("0.0.0.0") as port:
            check(not reaches(guest, GATEWAY, port), "W2 nor once the guest has dropped its own rules",
                  "port %d" % port)
        check_external_blocked(guest, "W2 without the guest's rules:")
        check_exits_0("W2 helper exits 0", helper)


def test_21_egress_combinations(driver):
    """W3: --egress off combined with --repo-ro and with --no-repo."""
    repo = make_test_repo(driver, "w3-repo")
    before = snapshot_tree(repo)
    with driver.helper("w3-repo-ro-egress", ["--repo-ro", "--egress", "off"], repo=repo,
                       net=STATIC_ADDRESS) as helper:
        cmdline = helper.guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.repo=ro" in tokens and "sysemble.egress=off" in tokens,
              "W3 repo-ro + egress off carries both markers", cmdline)
        rc, output = helper.guest.rc("touch /work/w3-denied")
        check(rc not in (0, None), "W3 repo-ro + egress off rejects /work writes",
              "rc=%s output=%r" % (rc, output[-120:]))
        check_external_blocked(helper.guest, "W3 repo-ro+egress")
        check(before == snapshot_tree(repo), "W3 repo-ro + egress off leaves the host repo unchanged",
              "snapshot entries=%d" % len(before))
        check_exits_0("W3 repo-ro + egress off helper exits 0", helper)
    with driver.helper("w3-norepo-egress", ["--no-repo", "--egress", "off"], repo=None, net=STATIC_ADDRESS) as helper:
        cmdline = helper.guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.norepo=1" in tokens and "sysemble.egress=off" in tokens,
              "W3 no-repo + egress off carries both markers", cmdline)
        check_no_work(helper, "W3 no-repo + egress off has no /work mount")
        check_external_blocked(helper.guest, "W3 norepo+egress")
        check_exits_0("W3 no-repo + egress off helper exits 0", helper)


def test_22_runner_tight(driver):
    """W4: closed runner. On macOS a second station shares its bridge."""
    with driver.helper("w4-runner", ["--mode", "runner", "--no-repo"], repo=None, net=STATIC_ADDRESS) as runner:
        guest = runner.guest
        check(runner.ip == STATIC_ADDRESS, "W4 runner is ready on its static address",
              "guest_ip=%s expected=%s" % (runner.ip, STATIC_ADDRESS))
        cmdline = guest.cmdline()
        tokens = cmdline.split()
        check("sysemble.runner=1" in tokens and "sysemble.norepo=1" in tokens,
              "W4 runner /proc/cmdline has both markers", cmdline)
        check_external_blocked(guest, "W4 runner")
        with host_service("0.0.0.0") as port:
            check(not reaches(guest, GATEWAY, port), "W4 runner cannot initiate a connection to the host",
                  "port %d on every address of this machine" % port)
        ping = guest.ssh("sudo ping -c 1 -W 2 " + GATEWAY, timeout=15)
        check(ping.returncode != 0, "W4 runner cannot ping the host gateway (guest-initiated)",
              "ping rc=%d" % ping.returncode)
        table = guest.ssh("sudo nft list table inet sysemble_runner", timeout=10)
        check(table.returncode == 0 and nft_packets(table.stdout) > 0,
              "W4 tightened inet sysemble_runner has a growing counter", "packets=%d" % nft_packets(table.stdout))
        skip_check("W4 runner and an ordinary station cannot reach each other",
                   "one machine at a time here; on Linux each has a network of its own, with no bridge between them")
        check_exits_0("W4 runner helper exits 0", runner)


# ---------------------------------------------------------------------------
# Only on Linux
# ---------------------------------------------------------------------------

def test_l1_start_again(driver):
    """L1: the disk outlives a kill -9 of the helper, and so does the way in."""
    state = driver.state_dir("l1-again")
    with driver.helper("l1-again", state=state, keep=True) as helper:
        rc, output = helper.guest.rc("echo kept > ~/kept && sync")
        check(rc == 0, "L1 a file on the machine's own disk", output)
        disk = os.stat(os.path.join(state, "vm-disk.img"))
        host_key = read_text(os.path.join(state, "control", "host_ed25519.pub"))
        first = helper.state()
        os.kill(helper.proc.pid, signal.SIGKILL)
        helper.wait_exit(timeout=10)
        check(helper.family.wait_gone(1.0) is not None, "L1 nothing is left after kill -9",
              "left: %s" % helper.family.alive())
    with driver.helper("l1-again", state=state) as helper:
        second = helper.state()
        check(second.get("boot_id") != first.get("boot_id") and second.get("ssh_socket") == helper.ssh_socket,
              "L1 the next start works, past the files of the one that was killed", compact(second))
        kept = helper.guest.ssh("cat ~/kept", timeout=10).stdout.strip()
        check(kept == "kept" and os.stat(os.path.join(state, "vm-disk.img")).st_ino == disk.st_ino,
              "L1 it is the same disk", "~/kept=%r" % kept)
        check(read_text(os.path.join(state, "control", "host_ed25519.pub")) == host_key, "L1 with the same host key",
              host_key.strip()[:60])
        check_exits_0("L1 helper exits 0", helper)


def test_l2_work_ownership(driver):
    """L2: files in /work belong to this user, whoever made them in the guest."""
    repo = make_test_repo(driver, "l2-repo")
    with driver.helper("l2-ownership", repo=repo) as helper:
        rc, output = helper.guest.rc(
            "touch /work/by-dev && sudo touch /work/by-root && sudo chown root:root /work/by-root "
            "&& sudo install -m 0644 -o root /etc/hostname /work/installed && stat -c %U /work/by-dev")
        paths = [os.path.join(repo, name) for name in ("by-dev", "by-root", "installed")]
        owners = [os.stat(path).st_uid for path in paths if os.path.exists(path)]
        check(rc == 0 and owners == [os.getuid()] * 3, "L2 dev's and root's files belong to the user of this machine",
              "rc=%s, owners=%s, %r" % (rc, owners, output[-200:]))
        with open(os.path.join(repo, "from-host"), "w", encoding="ascii") as handle:
            handle.write("host\n")
        seen = helper.guest.ssh("cat /work/from-host; rm /work/from-host", timeout=10)
        check(seen.stdout == "host\n" and not os.path.exists(os.path.join(repo, "from-host")),
              "L2 both sides see what the other does", "rc=%d %r" % (seen.returncode, seen.stderr.strip()[-160:]))
        check_exits_0("L2 helper exits 0", helper)


TESTS = [
    ("T01", test_1_status), ("T02/T03", test_2_3_pause_resume), ("T04", test_4_stdin_eof),
    ("T04b", test_4b_parent_exit), ("T05", test_5_parent_kill), ("T05b", test_5b_parent_kill),
    ("T06", test_6_paused_eof), ("T07", test_7_ignoring_term), ("T08", test_8_stop_command),
    ("T09", test_9_extra_disks), ("T10", test_10_mode_runner), ("T11", test_11_no_repo),
    ("T11b", test_11b_no_repo_cmdline), ("T12", test_12_helper_kill), ("T13", test_13_signals),
    ("V2", test_14_no_repo_works), ("V3/V7", test_15_runner), ("V4", test_16_static_address),
    ("V5", test_17_extra_disks), ("V6", test_18_runner_teardown), ("W1", test_19_repo_ro),
    ("W2", test_20_egress_off), ("W3", test_21_egress_combinations), ("W4", test_22_runner_tight),
    ("L1", test_l1_start_again), ("L2", test_l2_work_ownership),
]


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def check_preconditions():
    if not HELPER or not os.access(HELPER, os.X_OK):
        raise SystemExit("SYSEMBLE_VM_HELPER is not an executable: %r" % HELPER)
    for name in ("disk.img", "vmlinuz", "initrd.img"):
        path = os.path.join(IMAGE, name)
        if not os.path.isfile(path):
            raise SystemExit("image file missing: %s (SYSEMBLE_VM_IMAGE_DIR)" % path)
    if not os.access("/dev/kvm", os.R_OK | os.W_OK):
        raise SystemExit("/dev/kvm cannot be opened; this suite needs KVM")


def take_lock():
    """One machine at a time on this host. Returns the open lock file."""
    path = os.environ.get("SYSEMBLE_VM_LOCK") or "/run/user/%d/sysemble-vm.lock" % os.getuid()
    lock = open(path, "a", encoding="ascii")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return lock
    except BlockingIOError:
        pass
    # `flock <file> python3 control_test.py`: we have inherited the lock.
    for name in os.listdir("/proc/self/fd"):
        with contextlib.suppress(OSError):
            if int(name) != lock.fileno() and os.path.samestat(os.fstat(int(name)), os.fstat(lock.fileno())):
                fcntl.flock(int(name), fcntl.LOCK_EX | fcntl.LOCK_NB)
                return lock
    info("waiting for %s: another machine is running" % path)
    fcntl.flock(lock, fcntl.LOCK_EX)
    return lock


def parent_main(argv):
    """Hidden role: run the helper as a child, then exit (or wait for SIGKILL)."""
    state_dir, pidfile, action, repo = argv

    def tell(values):
        with open(pidfile + ".tmp", "w", encoding="utf-8") as handle:
            json.dump(values, handle)
        os.replace(pidfile + ".tmp", pidfile)
    with open(os.path.join(state_dir, "helper.log"), "ab") as stderr:
        child = subprocess.Popen(helper_arguments(state_dir, repo, cpus="4"), stdin=subprocess.PIPE,
                                 stdout=subprocess.DEVNULL, stderr=stderr)
    deadline = time.perf_counter() + 190
    while time.perf_counter() < deadline:
        if child.poll() is not None:
            tell({"error": "helper exited before ready", "rc": child.returncode})
            os._exit(1)
        try:
            state = read_json(os.path.join(state_dir, "state.json"))
        except (OSError, json.JSONDecodeError):
            state = {}
        if state.get("state") == "running" and state.get("ready") is True:
            tell({"helper_pid": child.pid, "state": "running"})
            if action == "exit":
                wait_for_file(pidfile + ".go", 60)
                child.stdin.close()
                os._exit(0)
            while True:
                time.sleep(1)
        time.sleep(0.05)
    tell({"error": "timed out waiting for ready"})
    os._exit(1)


def main(argv):
    wanted = [word.upper() for word in argv if not word.startswith("-")]
    if "--list" in argv:
        print("\n".join("%-8s %s" % (name, function.__name__) for name, function in TESTS))
        return 0
    chosen = [(name, function) for name, function in TESTS
              if not wanted or any(part in wanted for part in [name.upper(), *name.upper().split("/")])]
    if not chosen or len(argv) != len(wanted):
        raise SystemExit("no such test or option: %s; --list shows the tests" % " ".join(argv))
    check_preconditions()
    lock = take_lock()
    manifest = {}
    with contextlib.suppress(OSError, json.JSONDecodeError):
        manifest = read_json(os.path.join(IMAGE, "sysemble-vm.json"))
    info("helper: %s" % HELPER)
    info("image: %s (%s), disk sha256 %s, packages=%s"
         % (manifest.get("version"), manifest.get("arch"), str(manifest.get("disk", {}).get("sha256", ""))[:16],
            manifest.get("packages")))

    def interrupted(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, interrupted)
    driver = Driver()
    info("state root: %s" % driver.root)
    try:
        for name, function in chosen:
            info("running %s" % name)
            started = time.monotonic()
            try:
                function(driver)
            except Exception as error:  # noqa: BLE001 - a crash is a test failure
                fail_check("%s raised an exception" % name, repr(error))
            info("%s took %.1f s" % (name, time.monotonic() - started))
    except KeyboardInterrupt:
        fail_check("the run was interrupted")
    finally:
        left = driver.close()
        check(not left, "no processes left behind", "%s" % (left or "none of those that were started"))
        info("removed state root %s" % driver.root)
        lock.close()
    print("\nCONTROL SUMMARY: %d passed, %d failed, %d skipped" % (PASS, FAIL, SKIP), flush=True)
    return 1 if FAIL else 0


if __name__ == "__main__":
    if len(sys.argv) >= 2 and sys.argv[1] == "--parent-role":
        parent_main(sys.argv[2:])
    sys.exit(main(sys.argv[1:]))
