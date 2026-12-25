#!/usr/bin/env python3
"""Real-machine M1-K5 tests for `sysemble-vm serve`.

This driver is invoked only by `tests/vm_test.sh --control` (never by CI). It
boots one 2048 MiB VM at a time, with its state directories under
/tmp/sysemble-m1-helper-<random>/, and removes that tree at the end.

Covered acceptance rows (task M1-2, session H):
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
 11  --no-repo: either boots without /work, or is reported BLOCKED when the
     guest bootstrap insists on the repo share (do not modify the guest)
 12  helper killed -9: VM disappears, state.json still identifies the boot

And for a peer target (`--mode target`, design 0031 section 7):
 D1  --data-disk, --disc, --usb-disk, --usb-disk-ro: what the guest sees, in
     which order, and what it can write to
 D2  `shutdown`: refused while paused; otherwise the guest powers off, exit 0

Rows 13 (tools/e2e/env_real.sh) and 14 (vm_test.sh --boot) are separate runs;
they are not duplicated here.

The helper detects parent death by reading EOF on stdin. For row 5 the harness
keeps the stdin write end in a throw-away `sleep` process and SIGKILLs that
process: the helper sees the same EOF, while the helper itself stays a child of
this driver so its exit code can be checked. Row 4 closes the pipe directly,
which is exactly what a normally exiting parent does to it.
"""

import base64
import errno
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

HELPER = os.environ.get("SYSEMBLE_VM_HELPER", "")
IMAGE = os.environ.get("SYSEMBLE_VM_IMAGE_DIR", "")
REPO = os.environ.get("SYSEMBLE_VM_REPO", "")

PASS = 0
FAIL = 0
SKIP = 0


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


def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def wait_pid_gone(pid, timeout):
    """Seconds until `pid` is gone, or None on timeout."""
    started = time.perf_counter()
    while time.perf_counter() - started < timeout:
        if not pid_alive(pid):
            return time.perf_counter() - started
        time.sleep(0.005)
    return None


# Why the last connection attempt ended as it did: a refusal by the host (a
# missing permission, no route) looks the same as a silent guest without it.
LAST_CONNECT = "no attempt"


def tcp_open(ip, port=22, timeout=0.35):
    global LAST_CONNECT
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
            sock.settimeout(timeout)
            code = sock.connect_ex((ip, port))
    except OSError as error:
        LAST_CONNECT = "%s: %s" % (type(error).__name__, error)
        return False
    LAST_CONNECT = "%s (%s)" % (errno.errorcode.get(code, code), os.strerror(code)) if code else "connected"
    return code == 0


def read_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def read_text(path):
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as handle:
            return handle.read()
    except OSError:
        return ""


class Guest:
    """SSH access to one booted guest, pinned to its host key."""

    def __init__(self, ip, state_dir, key):
        self.ip = ip
        self.key = key
        self.known_hosts = os.path.join(state_dir, "known_hosts")

    @classmethod
    def prepare(cls, ip, state_dir, key):
        guest = cls(ip, state_dir, key)
        public = read_text(os.path.join(state_dir, "control", "host_ed25519.pub")).strip()
        if not public:
            raise AssertionError("control/host_ed25519.pub is empty")
        with open(guest.known_hosts, "w", encoding="utf-8") as handle:
            handle.write("%s %s\n" % (ip, public))
        return guest

    def ssh(self, command, timeout=30, check_rc=False):
        argv = [
            "ssh",
            "-i", self.key,
            "-p", "22",
            "-o", "BatchMode=yes",
            "-o", "StrictHostKeyChecking=yes",
            "-o", "UserKnownHostsFile=" + self.known_hosts,
            "-o", "ConnectTimeout=3",
            "-o", "LogLevel=ERROR",
            "dev@" + self.ip,
            command,
        ]
        result = subprocess.run(
            argv, capture_output=True, text=True, timeout=timeout
        )
        if check_rc and result.returncode != 0:
            raise AssertionError(
                "ssh command failed rc=%d: %s\nstdout: %s\nstderr: %s"
                % (result.returncode, command, result.stdout, result.stderr)
            )
        return result

    def wait(self, timeout=30):
        deadline = time.perf_counter() + timeout
        last = ""
        while time.perf_counter() < deadline:
            result = self.ssh("true", timeout=5)
            if result.returncode == 0:
                return
            last = result.stderr.strip()
            time.sleep(0.2)
        raise AssertionError("SSH did not become usable within %ss: %s" % (timeout, last))


class Helper:
    """One `sysemble-vm serve` child with its control-channel reader thread."""

    def __init__(self, state_dir, extra_args=(), repo=True, control=True,
                 stdin_fd=None, env_extra=None, repo_path=None):
        self.state_dir = state_dir
        self.ip = None
        self.events = []
        self.returncode = None
        self.stderr_path = os.path.join(state_dir, "helper.log")
        self._stderr = open(self.stderr_path, "ab")

        args = [
            HELPER, "serve",
            "--image-dir", IMAGE,
            "--state-dir", state_dir,
            "--name", "dev",
            "--cpus", "2",
            "--memory-mb", "2048",
            "--ready-timeout", "180",
        ]
        if repo:
            args += ["--repo", repo_path or REPO]
        if control:
            args += ["--control-stdin"]
        args += list(extra_args)
        self._spawn(args, stdin_fd, env_extra)

    def _spawn(self, args, stdin_fd=None, env_extra=None):
        stdin = stdin_fd if stdin_fd is not None else subprocess.PIPE
        env = dict(os.environ)
        if env_extra:
            env.update(env_extra)
        self.proc = subprocess.Popen(
            args,
            stdin=stdin,
            stdout=subprocess.PIPE,
            stderr=self._stderr,
            text=True,
            bufsize=1,
            env=env,
        )
        self._lines = queue.Queue()
        self._reader = threading.Thread(target=self._read_stdout, daemon=True)
        self._reader.name = "helper-stdout-reader"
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
        deadline = time.perf_counter() + timeout
        while True:
            remaining = deadline - time.perf_counter()
            if remaining <= 0:
                raise AssertionError("timed out waiting for a stdout line")
            try:
                line = self._lines.get(timeout=remaining)
            except queue.Empty:
                raise AssertionError("timed out waiting for a stdout line")
            if line is None:
                raise AssertionError("helper stdout reached EOF")
            if not line.strip():
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as error:
                raise AssertionError(
                    "stdout line is not one JSON object (%s): %r" % (error, line)
                )
            if not isinstance(obj, dict):
                raise AssertionError("stdout line is not a JSON object: %r" % line)
            has_cmd = "cmd" in obj
            has_event = "event" in obj
            if has_cmd == has_event:
                raise AssertionError(
                    "stdout line must carry exactly one of cmd/event: %r" % line
                )
            return obj

    def wait_event(self, name, timeout=180):
        deadline = time.perf_counter() + timeout
        while True:
            remaining = deadline - time.perf_counter()
            if remaining <= 0:
                raise AssertionError("timed out waiting for event %r" % name)
            obj = self.read_object(remaining)
            if "event" in obj:
                self.events.append(obj)
                if obj["event"] == name:
                    return obj
            # Replies that arrive before the ready event are kept for the
            # caller (the early-status check) and otherwise ignored here.

    def send(self, command, timeout=10, **fields):
        if self.proc.stdin is None:
            raise AssertionError("this helper has no writable stdin")
        started = now_ms()
        self.proc.stdin.write(json.dumps({"cmd": command, **fields}) + "\n")
        self.proc.stdin.flush()
        deadline = time.perf_counter() + timeout
        while True:
            remaining = deadline - time.perf_counter()
            if remaining <= 0:
                raise AssertionError("timed out waiting for the %r reply" % command)
            obj = self.read_object(remaining)
            if "event" in obj:
                self.events.append(obj)
                continue
            if obj.get("cmd") != command:
                raise AssertionError(
                    "reply cmd=%r does not match request %r" % (obj.get("cmd"), command)
                )
            return obj, now_ms() - started

    def close_stdin(self):
        """Close the write end of the control pipe (what a parent exit does)."""
        if self.proc.stdin is not None:
            try:
                self.proc.stdin.close()
            except OSError:
                pass

    def wait_exit(self, timeout=20):
        if self.returncode is None:
            self.returncode = self.proc.wait(timeout=timeout)
        return self.returncode

    def drain(self, timeout=2.0):
        """Collect stdout lines still buffered after the process exited."""
        self._reader.join(timeout=timeout)
        while True:
            try:
                obj = self.read_object(0.1)
            except AssertionError:
                return
            if "event" in obj:
                self.events.append(obj)

    def state(self):
        return read_json(os.path.join(self.state_dir, "state.json"))

    def wait_state(self, predicate, timeout=5):
        deadline = time.perf_counter() + timeout
        last = None
        while time.perf_counter() < deadline:
            try:
                last = self.state()
                if predicate(last):
                    return last
            except (OSError, json.JSONDecodeError):
                pass
            time.sleep(0.01)
        raise AssertionError("state.json predicate not met; last=%r" % (last,))

    def serial(self):
        return read_text(os.path.join(self.state_dir, "logs", "serial.log"))

    def stderr_text(self):
        return read_text(self.stderr_path)

    def finish(self, timeout=10):
        """Best-effort stop of a helper that a test did not already stop."""
        if self.proc.poll() is None:
            self.close_stdin()
            try:
                self.proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        self.returncode = self.proc.returncode
        try:
            self._stderr.close()
        except OSError:
            pass


class Target(Helper):
    """One `serve --mode target` child. Its disk is prepare_target_image's, so
    the guest has a root shell on the serial port: the only way in there is."""

    def __init__(self, state_dir, disk, extra_args=()):
        self.state_dir = state_dir
        self.events = []
        self.returncode = None
        self.stderr_path = os.path.join(state_dir, "helper.log")
        self._stderr = open(self.stderr_path, "ab")
        self.commands = 0
        self._spawn([
            HELPER, "serve", "--mode", "target",
            "--state-dir", state_dir,
            "--name", "peer",
            "--disk", disk,
            "--cpus", "2",
            "--memory-mb", "2048",
            "--control-stdin",
        ] + list(extra_args))

    def serial(self):
        return read_text(os.path.join(self.state_dir, "serial.log"))

    def wait_shell(self, timeout=150):
        deadline = time.perf_counter() + timeout
        while "root@" not in self.serial():
            if self.proc.poll() is not None:
                raise AssertionError("the helper ended with %r before the shell"
                                     % self.proc.returncode)
            if time.perf_counter() >= deadline:
                raise AssertionError("no root shell on the serial port in %ss: %r"
                                     % (timeout, self.serial()[-600:]))
            time.sleep(0.2)
        # The kernel writes to the same console: not into our answers.
        self.shell("dmesg -n 1")

    def shell(self, command, timeout=60):
        """Run `command` in the guest: its exit code and its output."""
        self.commands += 1
        # The answer is one line that no kernel message, echo or line end can
        # be mistaken for: what is typed has `%s` where the answer has values.
        line = ("o=$( { %s; } 2>&1 ); r=$?; "
                "printf '\\nTS%%s:%%s:%%s:TE\\n' %d $r \"$(printf %%s \"$o\" | base64 -w0)\"\n"
                % (command, self.commands))
        reply, _ = self.send(
            "serial", timeout=timeout,
            data=base64.b64encode(line.encode("utf-8")).decode("ascii"),
        )
        if reply.get("ok") is not True:
            raise AssertionError("the serial port refused a command: %r" % reply)
        wanted = re.compile(r"TS%d:(\d+):([A-Za-z0-9+/=]*):TE" % self.commands)
        deadline = time.perf_counter() + timeout
        while time.perf_counter() < deadline:
            found = wanted.search(self.serial())
            if found:
                output = base64.b64decode(found.group(2)).decode("utf-8", "replace")
                return int(found.group(1)), output
            time.sleep(0.05)
        raise AssertionError("no answer in %ss to %r; the serial port ends with %r"
                             % (timeout, command, self.serial()[-600:]))


class Driver:
    def __init__(self):
        self.root = tempfile.mkdtemp(prefix="sysemble-m1-helper-", dir="/tmp")
        self.key = os.path.join(self.root, "id_ed25519")
        subprocess.run(
            ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", self.key],
            check=True,
        )
        self.key_pub = read_text(self.key + ".pub").strip()
        # prepare_target_image's disk, made by the first case that needs it.
        self.target_image = None

    def state_dir(self, name):
        path = os.path.join(self.root, name)
        control = os.path.join(path, "control")
        os.makedirs(control, exist_ok=True)
        with open(os.path.join(control, "uid_gid"), "w", encoding="utf-8") as handle:
            handle.write("%d:%d:dev\n" % (os.getuid(), os.getgid()))
        with open(os.path.join(control, "authorized_keys"), "w", encoding="utf-8") as handle:
            handle.write(self.key_pub + "\n")
        return path

    def start(self, name, extra_args=(), repo=True, control=True,
              ready_timeout=180, stdin_fd=None, repo_path=None):
        state = self.state_dir(name)
        started = now_ms()
        helper = None
        try:
            helper = Helper(state, extra_args, repo=repo, control=control,
                            stdin_fd=stdin_fd, repo_path=repo_path)
            event = helper.wait_event("ready", timeout=ready_timeout)
            helper.ready_ms = now_ms() - started
            helper.ip = event["guest_ip"]
            guest = Guest.prepare(helper.ip, state, self.key)
            guest.wait(timeout=30)
            helper.guest = guest
            return helper
        except Exception:
            if helper is not None:
                helper.finish()
            shutil.rmtree(state, ignore_errors=True)
            raise


# ---------------------------------------------------------------------------
# Shared assertions
# ---------------------------------------------------------------------------

def shutdown_markers(serial):
    lowered = serial.lower()
    has_shutdown = "systemd-shutdown" in lowered
    has_poweroff = ("powering off" in lowered) or ("poweroff.target" in lowered)
    return has_shutdown, has_poweroff


def check_graceful_stop(name, helper, rc, elapsed_ms, reason):
    state = helper.state()
    serial = helper.serial()
    has_shutdown, has_poweroff = shutdown_markers(serial)
    detail = ("exit=%d, %.1fms, state=%s, stop_reason=%s, graceful=%s, "
              "shutdown_ms=%s, serial shutdown=%s poweroff=%s"
              % (rc, elapsed_ms, state.get("state"), state.get("stop_reason"),
                 state.get("shutdown_graceful"), state.get("shutdown_ms"),
                 has_shutdown, has_poweroff))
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
    )
    check(ok, name, detail)
    return ok


def wait_tcp(ip, timeout=3.0):
    deadline = time.perf_counter() + timeout
    while time.perf_counter() < deadline:
        if tcp_open(ip, timeout=0.5):
            return True
        time.sleep(0.05)
    return False


# ---------------------------------------------------------------------------
# Tests
# ---------------------------------------------------------------------------

def test_1_status(driver):
    state = driver.state_dir("t01-status")
    helper = Helper(state)
    try:
        early, early_ms = helper.send("status", timeout=20)
        check(
            early.get("ok") is True
            and early.get("state") == "starting"
            and early.get("ready") is False
            and early.get("paused") is False,
            "T01 status before ready reports starting/not ready",
            "reply=%s, round trip %s" % (json.dumps(early, sort_keys=True), fmt_ms(early_ms)),
        )

        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        late, late_ms = helper.send("status", timeout=10)
        check(
            late.get("ok") is True
            and late.get("state") == "running"
            and late.get("ready") is True
            and late.get("paused") is False,
            "T01 status after ready reports running/ready",
            "reply=%s, round trip %s"
            % (json.dumps(late, sort_keys=True), fmt_ms(late_ms)),
        )
        state_json = helper.state()
        check(
            state_json.get("state") == "running"
            and state_json.get("ready") is True
            and state_json.get("paused") is False,
            "T01 state.json is running/ready/not paused",
            "state.json state=%s ready=%s paused=%s"
            % (state_json.get("state"), state_json.get("ready"),
               state_json.get("paused")),
        )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_2_3_pause_resume(driver):
    helper = driver.start("t02-pause-resume")
    state = helper.state_dir
    try:
        baseline = tcp_open(helper.ip, timeout=1.0)
        check(baseline, "T02 guest is reachable before the pause loop",
              "TCP 22 connect to %s: %s, by %s" % (helper.ip, LAST_CONNECT, sys.executable))

        pause_times = []
        resume_times = []
        pause_ms = []
        resume_ms = []
        frozen_ok = True
        state_ok = True
        resumed_ok = True
        frozen_detail = []
        for iteration in range(1, 11):
            reply, round_trip = helper.send("pause", timeout=10)
            pause_times.append(round_trip)
            pause_ms.append(reply.get("ms"))
            if not (reply.get("ok") is True and reply.get("paused") is True
                    and reply.get("state") == "running"):
                frozen_ok = False
                frozen_detail.append("pause reply #%d: %s"
                                     % (iteration, json.dumps(reply, sort_keys=True)))
            state_after_pause = helper.state()
            if state_after_pause.get("paused") is not True:
                state_ok = False
                frozen_detail.append("state.json paused != true after pause #%d"
                                     % iteration)
            if tcp_open(helper.ip, timeout=0.35):
                frozen_ok = False
                frozen_detail.append("TCP 22 still answered while paused #%d" % iteration)

            reply, round_trip = helper.send("resume", timeout=10)
            resume_times.append(round_trip)
            resume_ms.append(reply.get("ms"))
            if not (reply.get("ok") is True and reply.get("paused") is False
                    and reply.get("state") == "running"):
                resumed_ok = False
                frozen_detail.append("resume reply #%d: %s"
                                     % (iteration, json.dumps(reply, sort_keys=True)))
            state_after_resume = helper.state()
            if state_after_resume.get("paused") is not False:
                state_ok = False
                frozen_detail.append("state.json paused != false after resume #%d"
                                     % iteration)
            if not wait_tcp(helper.ip, timeout=3.0):
                resumed_ok = False
                frozen_detail.append("TCP 22 did not return after resume #%d: %s" % (iteration, LAST_CONNECT))

        check(frozen_ok, "T02 guest is frozen while paused (10/10, TCP 22 silent)",
              "; ".join(frozen_detail[-3:]))
        check(state_ok, "T03 state.json paused is true while paused and false after resume (10/10)",
              "; ".join(frozen_detail[-3:]))
        check(resumed_ok, "T02 guest is reachable again after every resume (10/10)",
              "; ".join(frozen_detail[-3:]))

        def summary(values):
            return (min(values), statistics.median(values), max(values))

        p_min, p_med, p_max = summary(pause_times)
        r_min, r_med, r_max = summary(resume_times)
        check(
            p_max <= 100.0 and r_max <= 100.0,
            "T02 pause/resume each return within 100 ms (10 repetitions)",
            "pause min/median/max = %.1f/%.1f/%.1f ms (helper ms: %.1f/%.1f/%.1f); "
            "resume min/median/max = %.1f/%.1f/%.1f ms (helper ms: %.1f/%.1f/%.1f)"
            % (p_min, p_med, p_max,
               min(pause_ms), statistics.median(pause_ms), max(pause_ms),
               r_min, r_med, r_max,
               min(resume_ms), statistics.median(resume_ms), max(resume_ms)),
        )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_4_stdin_eof(driver):
    durations = []
    ok_all = True
    details = []
    for rep in range(1, 4):
        state = driver.state_dir("t04-eof-%d" % rep)
        helper = Helper(state)
        try:
            event = helper.wait_event("ready", timeout=180)
            helper.ip = event["guest_ip"]
            helper.guest = Guest.prepare(helper.ip, state, driver.key)
            helper.guest.wait(timeout=30)
            started = now_ms()
            helper.close_stdin()
            rc = helper.wait_exit(timeout=10)
            elapsed = now_ms() - started
            durations.append(elapsed)
            ok = check_graceful_stop(
                "T04 rep %d stdin close: graceful shutdown in %.1f ms" % (rep, elapsed),
                helper, rc, elapsed, "stdin-eof",
            )
            ok_all = ok_all and ok
            if not ok:
                details.append("rep %d state=%s" % (rep, helper.state()))
        finally:
            helper.finish()
            shutil.rmtree(state, ignore_errors=True)
    if durations:
        check(
            ok_all and max(durations) <= 2000.0,
            "T04 all stdin-close teardowns within 2 s (3 repetitions)",
            "min/median/max = %.1f/%.1f/%.1f ms"
            % (min(durations), statistics.median(durations), max(durations)),
        )


def test_5_parent_kill(driver):
    durations = []
    ok_all = True
    for rep in range(1, 4):
        state = driver.state_dir("t05-kill-%d" % rep)
        read_fd, write_fd = os.pipe()
        helper = Helper(state, stdin_fd=read_fd)
        os.close(read_fd)
        holder = subprocess.Popen(["/bin/sleep", "300"], pass_fds=(write_fd,))
        os.close(write_fd)
        try:
            event = helper.wait_event("ready", timeout=180)
            helper.ip = event["guest_ip"]
            helper.guest = Guest.prepare(helper.ip, state, driver.key)
            helper.guest.wait(timeout=30)

            started = now_ms()
            holder.kill()
            holder.wait(timeout=5)
            rc = helper.wait_exit(timeout=10)
            elapsed = now_ms() - started
            durations.append(elapsed)
            ok = check_graceful_stop(
                "T05 rep %d stdin writer kill -9: graceful shutdown in %.1f ms"
                % (rep, elapsed),
                helper, rc, elapsed, "stdin-eof",
            )
            ok_all = ok_all and ok
        finally:
            try:
                holder.kill()
            except ProcessLookupError:
                pass
            holder.wait(timeout=5)
            helper.finish()
            shutil.rmtree(state, ignore_errors=True)
    if durations:
        check(
            ok_all and max(durations) <= 2000.0,
            "T05 all kill -9 teardowns within 2 s (3 repetitions)",
            "min/median/max = %.1f/%.1f/%.1f ms"
            % (min(durations), statistics.median(durations), max(durations)),
        )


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
    The helper is reparented to launchd, so its exit status is not observable
    here; state.json + the serial log are the evidence. Rows 4/5 do not require
    the exit code, and T04/T05 above already verify exit 0 with a direct child.
    """
    state = driver.state_dir(state_name)
    pidfile = os.path.join(state, "parent.json")
    parent_log_path = os.path.join(state, "parent.log")
    parent_log = open(parent_log_path, "wb")
    parent = subprocess.Popen(
        [sys.executable, os.path.abspath(__file__), "--parent-role",
         state, pidfile, action],
        stdout=parent_log, stderr=subprocess.STDOUT,
    )
    helper_pid = None
    try:
        if not wait_for_file(pidfile, 200):
            fail_check("%s rep %d: the parent did not reach ready" % (label, rep),
                       "no %s; parent log: %s"
                       % (pidfile, read_text(parent_log_path)[-400:]))
            return
        try:
            launch = read_json(pidfile)
            helper_pid = int(launch["helper_pid"])
        except (OSError, ValueError, KeyError, json.JSONDecodeError) as error:
            fail_check("%s rep %d: cannot read the helper pid" % (label, rep),
                       repr(error))
            return

        if action == "exit":
            parent.wait(timeout=30)
        else:
            parent.kill()
            parent.wait(timeout=5)
        started = now_ms()
        gone = wait_pid_gone(helper_pid, 5.0)
        elapsed = now_ms() - started
        if gone is None:
            fail_check("%s rep %d: helper did not exit within 5 s" % (label, rep),
                       "pid %d still alive" % helper_pid)
            return
        state_json = read_json(os.path.join(state, "state.json"))
        serial = read_text(os.path.join(state, "logs", "serial.log"))
        has_shutdown, has_poweroff = shutdown_markers(serial)
        ok = (
            elapsed <= 2000.0
            and state_json.get("state") == "stopped"
            and state_json.get("stop_reason") == "stdin-eof"
            and state_json.get("shutdown_graceful") is True
            and isinstance(state_json.get("shutdown_ms"), int)
            and has_shutdown and has_poweroff
        )
        check(
            ok,
            "%s rep %d: graceful shutdown %.1f ms after the parent %s"
            % (label, rep, elapsed, "exited" if action == "exit" else "was killed -9"),
            "helper %d gone; state=%s stop_reason=%s graceful=%s shutdown_ms=%s "
            "serial shutdown=%s poweroff=%s"
            % (helper_pid, state_json.get("state"), state_json.get("stop_reason"),
               state_json.get("shutdown_graceful"), state_json.get("shutdown_ms"),
               has_shutdown, has_poweroff),
        )
    finally:
        if parent.poll() is None:
            parent.kill()
            parent.wait(timeout=5)
        parent_log.close()
        if helper_pid is not None and pid_alive(helper_pid):
            try:
                os.kill(helper_pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        shutil.rmtree(state, ignore_errors=True)


def test_4b_parent_exit(driver):
    for rep in range(1, 4):
        run_parent_teardown(driver, "T04b parent exit", "exit", rep,
                            "t04b-parent-exit-%d" % rep)


def test_5b_parent_kill(driver):
    for rep in range(1, 4):
        run_parent_teardown(driver, "T05b parent kill -9", "kill", rep,
                            "t05b-parent-kill-%d" % rep)


def test_6_paused_eof(driver):
    state = driver.state_dir("t06-paused-eof")
    helper = Helper(state)
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        reply, _ = helper.send("pause", timeout=10)
        check(reply.get("ok") is True and reply.get("paused") is True,
              "T06 guest is paused before stdin closes",
              "reply=%s" % json.dumps(reply, sort_keys=True))

        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        elapsed = now_ms() - started
        check_graceful_stop(
            "T06 stdin close while paused: resume, then graceful shutdown in %.1f ms"
            % elapsed,
            helper, rc, elapsed, "stdin-eof",
        )
        stderr = helper.stderr_text()
        check(
            "cannot resume" not in stderr,
            "T06 teardown does not report a resume failure",
            "helper.log has no 'cannot resume' line",
        )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_7_ignoring_term(driver):
    state = driver.state_dir("t07-ignore-term")
    helper = Helper(state, ["--shutdown-timeout", "5"])
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        remote = (
            "sudo systemd-run --unit=ignore-term --property=TimeoutStopSec=90 "
            "--property=Type=simple /bin/bash -c "
            "'trap \"\" TERM; while true; do sleep 1; done'"
        )
        encoded = base64.b64encode(remote.encode()).decode()
        result = helper.guest.ssh("echo %s | base64 -d | bash" % encoded, timeout=30)
        if result.returncode != 0:
            fail_check("T07 cannot start the SIGTERM-ignoring guest unit",
                       "rc=%d stderr=%s" % (result.returncode, result.stderr[-400:]))
            return
        active = ""
        for _ in range(20):
            result = helper.guest.ssh("systemctl is-active ignore-term", timeout=10)
            active = result.stdout.strip()
            if active == "active":
                break
            time.sleep(0.1)
        if active != "active":
            fail_check("T07 SIGTERM-ignoring guest unit is active",
                       "systemctl is-active returned %r" % active)
            return
        pass_check("T07 SIGTERM-ignoring guest unit is active",
                   "systemd unit ignore-term with TimeoutStopSec=90")

        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=15)
        elapsed = now_ms() - started
        state_json = helper.state()
        serial = helper.serial()
        has_shutdown, has_poweroff = shutdown_markers(serial)
        ok = (
            rc == 0
            and 4900.0 <= elapsed <= 6000.0
            and state_json.get("state") == "stopped"
            and state_json.get("stop_reason") == "stdin-eof"
            and state_json.get("shutdown_graceful") is False
            and isinstance(state_json.get("shutdown_ms"), int)
            and state_json.get("shutdown_ms") >= 4900
            and "ignore-term" in serial
            and not has_poweroff
        )
        check(
            ok,
            "T07 force stop after --shutdown-timeout 5: exit 0, not graceful",
            "exit=%d, close-to-exit %.1f ms, shutdown_ms=%s, graceful=%s, "
            "serial saw stopping=%s poweroff=%s"
            % (rc, elapsed, state_json.get("shutdown_ms"),
               state_json.get("shutdown_graceful"), "ignore-term" in serial,
               has_poweroff),
        )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_8_stop_command(driver):
    state = driver.state_dir("t08-stop")
    helper = driver.start("t08-stop")
    try:
        started = now_ms()
        reply, _ = helper.send("stop", timeout=10)
        rc = helper.wait_exit(timeout=10)
        elapsed = now_ms() - started
        check(reply.get("ok") is True and reply.get("cmd") == "stop",
              "T08 stop command is acknowledged",
              "reply=%s" % json.dumps(reply, sort_keys=True))
        check_graceful_stop(
            "T08 stop command: graceful shutdown in %.1f ms" % elapsed,
            helper, rc, elapsed, "stop-command",
        )
        helper.drain()
        teardown = [event for event in helper.events
                    if event.get("event") == "teardown"]
        check(
            len(teardown) == 1 and teardown[0].get("reason") == "stop-command",
            "T08 stop emits exactly one teardown event",
            "events=%s" % json.dumps(teardown),
        )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_9_extra_disks(driver):
    state = driver.state_dir("t09-extra-disks")
    rw_path = os.path.join(state, "extra-rw.img")
    ro_path = os.path.join(state, "extra-ro.img")
    for path, size_mb in [(rw_path, 64), (ro_path, 32)]:
        subprocess.run(
            ["dd", "if=/dev/zero", "of=" + path, "bs=1m", "count=%d" % size_mb],
            check=True, capture_output=True,
        )
    helper = Helper(
        state,
        ["--extra-disk", rw_path, "--extra-disk", ro_path + ":ro"],
    )
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        result = helper.guest.ssh(
            "lsblk -bdno NAME,SIZE,RO,TYPE; echo ---; "
            "sudo blockdev --getsize64 /dev/vdb; sudo blockdev --getsize64 /dev/vdc; "
            "echo ---; cat /sys/block/vdb/ro; cat /sys/block/vdc/ro",
            timeout=20,
        )
        if result.returncode != 0:
            fail_check("T09 guest can inspect the extra block devices",
                       "rc=%d stderr=%s" % (result.returncode, result.stderr[-400:]))
            return
        blocks = {}
        for line in result.stdout.splitlines():
            parts = line.split()
            if len(parts) == 4 and parts[0].startswith("vd"):
                blocks[parts[0]] = {
                    "size": int(parts[1]),
                    "ro": parts[2] == "1",
                    "type": parts[3],
                }
        check(
            blocks.get("vdb", {}).get("size") == 64 * 1024 * 1024
            and blocks.get("vdc", {}).get("size") == 32 * 1024 * 1024,
            "T09 guest sees both extra disks with the host file sizes",
            "lsblk: vdb=%r vdc=%r" % (blocks.get("vdb"), blocks.get("vdc")),
        )
        check(
            blocks.get("vdb", {}).get("ro") is False
            and blocks.get("vdc", {}).get("ro") is True,
            "T09 second extra disk is attached read-only",
            "vdb ro=%r vdc ro=%r"
            % (blocks.get("vdb", {}).get("ro"), blocks.get("vdc", {}).get("ro")),
        )

        rw_write = helper.guest.ssh(
            "sudo dd if=/dev/zero of=/dev/vdb bs=512 count=1 conv=fsync status=none",
            timeout=20,
        )
        ro_write = helper.guest.ssh(
            "sudo dd if=/dev/zero of=/dev/vdc bs=512 count=1 conv=fsync status=none",
            timeout=20,
        )
        check(rw_write.returncode == 0,
              "T09 writing to the read-write extra disk succeeds",
              "dd rc=%d" % rw_write.returncode)
        check(ro_write.returncode != 0,
              "T09 writing to the read-only extra disk fails",
              "dd rc=%d stderr=%s"
              % (ro_write.returncode, ro_write.stderr.strip()[-200:]))

        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "T09 helper exits 0 after the extra-disk test",
              "exit=%d, %.1f ms" % (rc, now_ms() - started))
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_13_signals(driver):
    for signal_number, reason in [(signal.SIGTERM, "sigterm"),
                                  (signal.SIGINT, "sigint")]:
        label = "SIGTERM" if signal_number == signal.SIGTERM else "SIGINT"
        state = driver.state_dir("t13-signal-" + reason)
        helper = Helper(state)
        try:
            event = helper.wait_event("ready", timeout=180)
            helper.ip = event["guest_ip"]
            helper.guest = Guest.prepare(helper.ip, state, driver.key)
            helper.guest.wait(timeout=30)
            started = now_ms()
            os.kill(helper.proc.pid, signal_number)
            rc = helper.wait_exit(timeout=10)
            elapsed = now_ms() - started
            check_graceful_stop(
                "T13 %s: same teardown path, graceful shutdown in %.1f ms"
                % (label, elapsed),
                helper, rc, elapsed, reason,
            )
        finally:
            helper.finish()
            shutil.rmtree(state, ignore_errors=True)


def test_10_mode_runner(driver):
    state = driver.state_dir("t10-runner")
    helper = Helper(state, ["--mode", "runner"])
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        result = helper.guest.ssh("cat /proc/cmdline", timeout=10, check_rc=True)
        cmdline = result.stdout.strip()
        tokens = cmdline.split()
        check(
            "sysemble.mode=env" in tokens and "sysemble.runner=1" in tokens,
            "T10 --mode runner keeps sysemble.mode=env and adds sysemble.runner=1",
            "guest /proc/cmdline: %s" % cmdline,
        )
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "T10 runner-mode helper exits 0", "exit=%d" % rc)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_11_no_repo(driver):
    state = driver.state_dir("t11-no-repo")
    started = now_ms()
    helper = Helper(state, ["--no-repo"], repo=False)
    try:
        deadline = time.perf_counter() + 185
        ready = None
        while time.perf_counter() < deadline:
            try:
                obj = helper.read_object(timeout=1.0)
            except AssertionError:
                if helper.proc.poll() is not None:
                    break
                continue
            if obj.get("event") == "ready":
                helper.events.append(obj)
                ready = obj
                break
            if "event" in obj:
                helper.events.append(obj)
            if helper.proc.poll() is not None:
                break

        # M1-2b/M1-2c: the guest kernel command line must carry the no-repo
        # marker, and a marker-aware bootstrap must not pay the 120 s /work
        # wait. T11b covers the diagnostic read on an image without SSH.
        if ready is not None:
            helper.ip = ready["guest_ip"]
            helper.guest = Guest.prepare(helper.ip, state, driver.key)
            helper.guest.wait(timeout=30)
            elapsed = now_ms() - started
            check(
                elapsed <= 30000.0,
                "T11 --no-repo becomes ready without the 120 s /work retry",
                "ready after %.1f ms" % elapsed,
            )
            result = helper.guest.ssh("cat /proc/cmdline", timeout=10, check_rc=True)
            cmdline = result.stdout.strip()
            tokens = cmdline.split()
            check(
                "sysemble.mode=env" in tokens and "sysemble.norepo=1" in tokens,
                "T11 --no-repo kernel cmdline carries sysemble.norepo=1",
                "guest /proc/cmdline after %.1f ms: %s" % (elapsed, cmdline),
            )
            work = helper.guest.ssh("mountpoint -q /work; echo rc=$?", timeout=10)
            login = helper.guest.ssh("id -un", timeout=10)
            pwd = helper.guest.ssh("pwd", timeout=10)
            check(
                "rc=0" not in work.stdout and login.stdout.strip() == "dev"
                and pwd.stdout.strip() == "/home/dev",
                "T11 --no-repo boots without /work, logs in at the home directory",
                "mountpoint rc=%s, login=%r, pwd=%r, ready after %.1f ms"
                % (work.stdout.strip(), login.stdout.strip(),
                   pwd.stdout.strip(), elapsed),
            )
            helper.close_stdin()
            rc = helper.wait_exit(timeout=10)
            check(rc == 0, "T11 --no-repo helper exits 0", "exit=%d" % rc)
            return

        rc = helper.wait_exit(timeout=10)
        elapsed = now_ms() - started
        reason = read_text(os.path.join(state, "control", "failed")).strip()
        state_json = {}
        try:
            state_json = helper.state()
        except (OSError, json.JSONDecodeError):
            pass
        serial = helper.serial()
        timed_out_mount = "timed out after 120s mounting virtiofs tag" in reason
        detail = ("helper exit=%d after %.1f ms, state=%s, failed=%r"
                  % (rc, elapsed, state_json.get("state"), reason[-300:]))
        if rc == 1 and state_json.get("state") == "failed" and timed_out_mount:
            skip_check(
                "T11 --no-repo guest bootstrap is BLOCKED by the image "
                "(it does not know sysemble.norepo=1 yet)",
                detail + "; the bootstrap waited on /work and failed after "
                "120 s - the image session must skip /work for the marker; "
                "T11b reads /proc/cmdline through a diagnostic console boot",
            )
            info("T11 evidence: serial.log has 'sysemble-repo' mount attempts: %s"
                 % ("sysemble-repo" in serial))
        else:
            fail_check(
                "T11 --no-repo neither booted nor failed in the expected way",
                detail,
            )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_11b_no_repo_cmdline(driver):
    """0.3.0 diagnostic boot: read /proc/cmdline without the bootstrap.

    The 0.3.0 bootstrap does not know sysemble.norepo=1 and fails before sshd,
    so this boot uses two documented test-only hooks: a diagnostic
    `init=/bin/sh` cmdline fragment and a FIFO as the serial input. The
    production cmdline markers are unchanged; the extra init only gets us a
    guest shell. The image and the guest scripts are not modified.
    """
    state = driver.state_dir("t11b-no-repo-cmdline")
    fifo = os.path.join(state, "serial-input.fifo")
    os.mkfifo(fifo)
    env_extra = {
        "SYSEMBLE_VM_TEST_EXTRA_CMDLINE": "init=/bin/sh",
        "SYSEMBLE_VM_TEST_SERIAL_INPUT": fifo,
    }
    started = now_ms()
    helper = Helper(state, ["--no-repo", "--shutdown-timeout", "2"],
                    repo=False, env_extra=env_extra)
    try:
        serial_path = os.path.join(state, "logs", "serial.log")

        def serial():
            return read_text(serial_path)

        # Wait for the diagnostic shell before typing: console input sent
        # before the guest opens hvc0 would be dropped.
        deadline = time.perf_counter() + 30
        while time.perf_counter() < deadline:
            text = serial()
            if "/bin/sh:" in text or "\n# " in text:
                break
            time.sleep(0.2)
        else:
            fail_check("T11b diagnostic guest shell did not come up",
                       "serial tail: %s" % serial()[-400:])
            return

        writer = os.open(fifo, os.O_WRONLY)
        try:
            os.write(writer, b"mount -t proc proc /proc\n")
            time.sleep(0.5)
            os.write(writer, b"cat /proc/cmdline\n")
        finally:
            os.close(writer)

        cmdline = None
        deadline = time.perf_counter() + 20
        while time.perf_counter() < deadline:
            for line in serial().splitlines():
                if "root=/dev/vda" in line and "sysemble.norepo=1" in line:
                    cmdline = line.strip()
                    break
            if cmdline:
                break
            time.sleep(0.2)
        elapsed = now_ms() - started
        tokens = (cmdline or "").split()
        check(
            cmdline is not None
            and "sysemble.mode=env" in tokens
            and "sysemble.norepo=1" in tokens,
            "T11b --no-repo guest /proc/cmdline carries sysemble.norepo=1",
            "guest /proc/cmdline after %.1f ms: %s"
            % (elapsed, cmdline or "<not found>"),
        )
        if cmdline is not None:
            info("T11b diagnostic boot used extra fragment init=/bin/sh and a "
                 "FIFO serial input; production markers and order are unchanged")
        try:
            reply, _ = helper.send("stop", timeout=10)
            info("T11b stop reply: %s" % json.dumps(reply, sort_keys=True))
        except AssertionError:
            helper.close_stdin()
        helper.wait_exit(timeout=20)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_12_helper_kill(driver):
    state = driver.state_dir("t12-helper-kill")
    helper = driver.start("t12-helper-kill")
    try:
        before = helper.state()
        pid = before.get("pid")
        boot_id = before.get("boot_id")
        check(
            before.get("state") == "running" and isinstance(pid, int)
            and isinstance(boot_id, str) and len(boot_id) > 0,
            "T12 state.json before kill -9 is running with pid and boot_id",
            "state=%s pid=%s boot_id=%s"
            % (before.get("state"), pid, boot_id),
        )
        os.kill(pid, signal.SIGKILL)
        helper.wait_exit(timeout=10)
        gone = wait_pid_gone(pid, 5)
        check(gone is not None, "T12 helper process disappears after kill -9",
              "pid %s gone%s" % (pid, "" if gone is None else " after %.1f ms" % (gone * 1000)))
        check(not tcp_open(helper.ip, timeout=0.5),
              "T12 VM disappears with the helper (TCP 22 silent)",
              "TCP 22 to %s" % helper.ip)
        after = helper.state()
        check(
            after.get("state") == "running"
            and after.get("pid") == pid
            and after.get("boot_id") == boot_id
            and not pid_alive(pid),
            "T12 state.json after kill -9 identifies an abnormal exit "
            "(state=running, dead pid, boot_id preserved)",
            "state=%s pid=%s boot_id=%s pid_alive=%s"
            % (after.get("state"), after.get("pid"), after.get("boot_id"),
               pid_alive(after.get("pid", -1))),
        )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


# ---------------------------------------------------------------------------
# M1-2c real-machine checks (0.4.0 image: V2-V7)
# ---------------------------------------------------------------------------

def guest_cmdline(guest):
    return guest.ssh("cat /proc/cmdline", timeout=10, check_rc=True).stdout.strip()


def nft_packets(output):
    return sum(int(value) for value in re.findall(r"counter packets (\d+)", output))


def image_rules_version():
    try:
        manifest = read_json(os.path.join(IMAGE, "sysemble-vm.json"))
        return int(manifest.get("dev", {}).get("rules_version", 1))
    except (OSError, ValueError, json.JSONDecodeError):
        return 1


def choose_free_static_address():
    """Pick a host-bridge address in .200-.249 that answers no probe."""
    gateway = "192.168.64.1"
    probes = []
    for last in range(200, 250):
        address = "192.168.64.%d" % last
        if address == gateway:
            continue
        if tcp_open(address, 22, 0.2):
            probes.append("%s: TCP 22 open" % address)
            continue
        result = subprocess.run(
            ["ping", "-c", "1", "-W", "1000", address],
            capture_output=True, text=True, timeout=5,
        )
        if result.returncode != 0:
            return address, gateway, "ping rc=%d, TCP 22 closed" % result.returncode
        probes.append("%s: ping answered" % address)
    raise AssertionError("no free address in 192.168.64.200-.249: %r" % probes)


def guest_global_addresses(guest):
    result = guest.ssh("ip -4 -o addr show scope global", timeout=10, check_rc=True)
    addresses = []
    for line in result.stdout.splitlines():
        parts = line.split()
        if "inet" in parts:
            addresses.append(parts[parts.index("inet") + 1])
    return addresses


def test_14_no_repo_works(driver):
    """V2: --no-repo on 0.4.0: fast boot, no runner rule, normal networking."""
    state = driver.state_dir("t14-no-repo-works")
    helper = Helper(state, ["--no-repo"], repo=False)
    try:
        started = now_ms()
        event = helper.wait_event("ready", timeout=180)
        ready_ms = now_ms() - started
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        check(
            ready_ms <= 30000.0,
            "V2 --no-repo ready without the 120 s /work retry",
            "ready after %.1f ms" % ready_ms,
        )
        cmdline = guest_cmdline(helper.guest)
        tokens = cmdline.split()
        check(
            "sysemble.mode=env" in tokens
            and "sysemble.norepo=1" in tokens
            and "sysemble.runner=1" not in tokens,
            "V2 /proc/cmdline has sysemble.norepo=1 and no sysemble.runner=1",
            cmdline,
        )
        work = helper.guest.ssh("mountpoint -q /work; echo rc=$?", timeout=10)
        pwd = helper.guest.ssh("pwd", timeout=10)
        login = helper.guest.ssh("id -un", timeout=10)
        check(
            "rc=0" not in work.stdout and pwd.stdout.strip() == "/home/dev"
            and login.stdout.strip() == "dev",
            "V2 /work is not mounted and login lands in /home/dev",
            "mountpoint=%s pwd=%r user=%r"
            % (work.stdout.strip(), pwd.stdout.strip(), login.stdout.strip()),
        )
        curl = helper.guest.ssh(
            "curl -sS -I --max-time 20 https://deb.debian.org", timeout=30,
        )
        check(
            curl.returncode == 0 and "HTTP/" in curl.stdout,
            "V2 guest reaches the external network (curl -I https://deb.debian.org)",
            "rc=%d, first line=%r" % (curl.returncode,
                                      (curl.stdout.splitlines() or [""])[0]),
        )
        tables = helper.guest.ssh("sudo nft list tables", timeout=10)
        check(
            "sysemble_runner" not in tables.stdout,
            "V2 --no-repo loads no inet sysemble_runner nft table",
            "nft list tables=%r" % tables.stdout.strip(),
        )
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "V2 --no-repo helper exits 0", "exit=%d" % rc)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_15_runner(driver):
    """V3 + V7: closed runner network isolation, host SSH, and guest tools."""
    state = driver.state_dir("t15-runner")
    helper = Helper(state, ["--mode", "runner", "--no-repo"], repo=False)
    try:
        started = now_ms()
        event = helper.wait_event("ready", timeout=180)
        ready_ms = now_ms() - started
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        check(
            ready_ms <= 30000.0,
            "V3 runner ready without the 120 s /work retry",
            "ready after %.1f ms; host SSH to %s works"
            % (ready_ms, helper.ip),
        )
        cmdline = guest_cmdline(helper.guest)
        tokens = cmdline.split()
        check(
            "sysemble.mode=env" in tokens and "sysemble.runner=1" in tokens
            and "sysemble.norepo=1" in tokens,
            "V3 /proc/cmdline has both sysemble.runner=1 and sysemble.norepo=1",
            cmdline,
        )
        work = helper.guest.ssh("mountpoint -q /work; echo rc=$?", timeout=10)
        check("rc=0" not in work.stdout,
              "V3 runner has no /work mount",
              "mountpoint=%s" % work.stdout.strip())

        table = helper.guest.ssh(
            "sudo nft list table inet sysemble_runner", timeout=10,
        )
        check(
            table.returncode == 0 and "chain output" in table.stdout,
            "V3 inet sysemble_runner table exists",
            "nft rc=%d, output=%r"
            % (table.returncode, table.stdout.strip()[:300]),
        )

        curl = helper.guest.ssh(
            "curl -sS -o /dev/null --max-time 5 https://deb.debian.org",
            timeout=20,
        )
        check(
            curl.returncode != 0,
            "V3 external TCP is blocked (curl --max-time 5 fails)",
            "curl rc=%d stderr=%r"
            % (curl.returncode, curl.stderr.strip()[-200:]),
        )
        ping = helper.guest.ssh(
            "sudo ping -c 1 -W 2 1.1.1.1", timeout=15,
        )
        check(
            ping.returncode != 0,
            "V3 public ICMP is blocked (ping 1.1.1.1 fails)",
            "ping rc=%d output=%r"
            % (ping.returncode, ping.stdout.strip()[-200:]),
        )
        dns = helper.guest.ssh("timeout 8 getent hosts deb.debian.org", timeout=15)
        info("V3 DNS query for deb.debian.org: rc=%d, output=%r "
             "(the DNS server/gateway is inside the allowed subnet)"
             % (dns.returncode, dns.stdout.strip()[:200]))

        loop = helper.guest.ssh("sudo ping -c 1 -W 2 127.0.0.1", timeout=15)
        gateway = helper.guest.ssh(
            "g=$(ip -4 route show default | awk '{print $3}'); "
            "echo gateway=$g; sudo ping -c 1 -W 2 \"$g\"",
            timeout=15,
        )
        if image_rules_version() >= 2:
            # 0.4.1 tightened runner: loopback works, but the guest cannot
            # initiate anything to the host, including ICMP.
            check(
                loop.returncode == 0 and gateway.returncode != 0,
                "V3 loopback works; guest-initiated gateway ICMP is blocked "
                "(tightened runner)",
                "loopback rc=%d; gateway rc=%d; %r"
                % (loop.returncode, gateway.returncode,
                   gateway.stdout.strip()[-250:]),
            )
        else:
            check(
                loop.returncode == 0 and gateway.returncode == 0,
                "V3 loopback and the local subnet (gateway ping) still work",
                "loopback rc=%d; %r"
                % (loop.returncode, gateway.stdout.strip()[-250:]),
            )

        table = helper.guest.ssh(
            "sudo nft list table inet sysemble_runner", timeout=10,
        )
        packets = nft_packets(table.stdout)
        check(
            packets > 0,
            "V3 the runner drop counter grew after the blocked attempts",
            "counter packets=%d" % packets,
        )

        # V7: tooling required by K9.
        sudo = helper.guest.ssh("sudo -n true", timeout=10)
        check(sudo.returncode == 0, "V7 passwordless sudo works in the runner",
              "sudo -n true rc=%d" % sudo.returncode)
        for tool in ("nft", "qemu-img", "qemu-system-x86_64",
                     "qemu-system-aarch64"):
            if tool == "nft":
                # nft lives in /usr/sbin, which is in root's PATH (the K9
                # bootstrap also calls it through root), not in dev's PATH.
                result = helper.guest.ssh(
                    "sudo sh -c 'command -v nft && nft -v'", timeout=20,
                )
            else:
                result = helper.guest.ssh(
                    "command -v %s && %s --version" % (tool, tool), timeout=20,
                )
            output = (result.stdout + result.stderr).strip()
            check(
                result.returncode == 0 and output != "",
                "V7 %s is in PATH and prints its version" % tool,
                output.splitlines()[-1][:160] if output else "no output",
            )
        var_tmp = helper.guest.ssh(
            "touch /var/tmp/sysemble-write-test && "
            "rm -f /var/tmp/sysemble-write-test", timeout=10,
        )
        check(var_tmp.returncode == 0, "V7 /var/tmp is writable",
              "write+remove rc=%d" % var_tmp.returncode)

        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "V3 runner helper exits 0", "exit=%d" % rc)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_16_static_address(driver):
    """V4: runner + --no-repo + a K6 static net file."""
    address, gateway, probe = choose_free_static_address()
    info("V4 chose free static address %s (probe: %s)" % (address, probe))
    state = driver.state_dir("t16-static")
    net_path = os.path.join(state, "control", "net")
    with open(net_path, "w", encoding="utf-8") as handle:
        handle.write("address=%s/24\ngateway=%s\ndns=%s\n"
                     % (address, gateway, gateway))
    helper = Helper(state, ["--mode", "runner", "--no-repo"], repo=False)
    try:
        started = now_ms()
        event = helper.wait_event("ready", timeout=180)
        ready_ms = now_ms() - started
        helper.ip = event["guest_ip"]
        check(
            helper.ip == address,
            "V4 ready event carries the static address",
            "ready after %.1f ms, guest_ip=%s, expected=%s"
            % (ready_ms, helper.ip, address),
        )
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)
        ip_txt = read_text(os.path.join(state, "control", "ip.txt")).strip()
        check(ip_txt == address, "V4 ip.txt is the static address",
              "ip.txt=%r" % ip_txt)

        addresses = guest_global_addresses(helper.guest)
        check(
            addresses == ["%s/24" % address],
            "V4 guest has exactly one global IPv4 address",
            "addresses=%r" % addresses,
        )
        cmdline = guest_cmdline(helper.guest)
        tokens = cmdline.split()
        check(
            "sysemble.runner=1" in tokens and "sysemble.norepo=1" in tokens,
            "V4 static-address runner keeps both cmdline markers",
            cmdline,
        )
        procs = helper.guest.ssh(
            "pgrep -x dhclient || true; "
            "pgrep -x dhcpcd || true; "
            "pgrep -x udhcpc || true", timeout=10,
        )
        check(
            procs.stdout.strip() == "",
            "V4 no DHCP client process is running",
            "pgrep=%r" % procs.stdout.strip(),
        )
        leases = helper.guest.ssh(
            "sudo find /var/lib/dhcp /run/systemd/netif/leases "
            "-type f 2>/dev/null || true", timeout=10,
        )
        check(
            leases.stdout.strip() == "",
            "V4 no DHCP lease file exists",
            "lease files=%r" % leases.stdout.strip(),
        )
        curl = helper.guest.ssh(
            "curl -sS -o /dev/null --max-time 5 https://deb.debian.org",
            timeout=20,
        )
        table = helper.guest.ssh(
            "sudo nft list table inet sysemble_runner", timeout=10,
        )
        check(
            curl.returncode != 0 and table.returncode == 0,
            "V4 runner rule is active on the static address",
            "curl rc=%d, nft table rc=%d, counter packets=%d"
            % (curl.returncode, table.returncode, nft_packets(table.stdout)),
        )
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "V4 runner helper exits 0", "exit=%d" % rc)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def prepare_extra_disk_images(driver):
    """Create two ext4 images with known content from inside a guest.

    Returns (a_path, b_path, prep_state_dir, mode, detail) where mode is
    "ext4" or "raw". Uses the control virtiofs share so the files land on the
    host, then stops the prep VM before the runner attaches them read-only.
    """
    state = driver.state_dir("t17-prep")
    helper = Helper(state, ["--no-repo"], repo=False)
    script = r"""
set -e
sudo sh -c 'command -v mkfs.ext4 && command -v debugfs'
sudo truncate -s 16M /run/sysemble/extra-a.img
sudo truncate -s 12M /run/sysemble/extra-b.img
sudo mkfs.ext4 -F -q /run/sysemble/extra-a.img
sudo mkfs.ext4 -F -q /run/sysemble/extra-b.img
printf 'sysemble-extra-disk-a\n' >/tmp/a.txt
printf 'sysemble-extra-disk-b\n' >/tmp/b.txt
sudo debugfs -w -R 'write /tmp/a.txt known.txt' /run/sysemble/extra-a.img
sudo debugfs -w -R 'write /tmp/b.txt known.txt' /run/sysemble/extra-b.img
sync
"""
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        guest = Guest.prepare(helper.ip, state, driver.key)
        guest.wait(timeout=30)
        result = guest.ssh(script, timeout=60)
        helper.close_stdin()
        helper.wait_exit(timeout=10)
        if result.returncode != 0:
            return (None, None, state, "raw",
                    "ext4 prep failed rc=%d: stdout=%r stderr=%r"
                    % (result.returncode, result.stdout.strip()[-500:],
                       result.stderr.strip()[-500:]))
        a = os.path.join(state, "control", "extra-a.img")
        b = os.path.join(state, "control", "extra-b.img")
        if not (os.path.isfile(a) and os.path.isfile(b)):
            return (None, None, state, "raw",
                    "ext4 prep produced no host files")
        return (a, b, state, "ext4",
                "ext4 16 MiB/12 MiB with known.txt written by debugfs")
    except Exception as error:  # noqa: BLE001 - fall back to raw disks
        return (None, None, state, "raw", "ext4 prep raised %r" % error)
    finally:
        helper.finish()


def test_17_extra_disks(driver):
    """V5: runner + two read-only extra disks with known content."""
    a, b, prep_state, mode, prep_detail = prepare_extra_disk_images(driver)
    if mode == "ext4" and a and b:
        pass_check("V5 prepared both extra-disk images in the guest",
                   prep_detail)
        known = {"/dev/vdb": "sysemble-extra-disk-a",
                 "/dev/vdc": "sysemble-extra-disk-b"}
        sizes = {"/dev/vdb": 16 * 1024 * 1024,
                 "/dev/vdc": 12 * 1024 * 1024}
    else:
        # Fallback: raw files with known bytes, created on the host.
        info("V5 ext4 preparation unavailable (%s); using raw disks" % prep_detail)
        a = os.path.join(prep_state, "control", "extra-a.img")
        b = os.path.join(prep_state, "control", "extra-b.img")
        for path, size, text in [
            (a, 1024 * 1024, b"SYSE-A-0123456789-"),
            (b, 512 * 1024, b"SYSE-B-0123456789-"),
        ]:
            payload = text * ((size // len(text)) + 1)
            with open(path, "wb") as handle:
                handle.write(payload[:size])
        pass_check("V5 prepared two raw extra disks with known bytes",
                   "host-created %d/%d bytes" % (os.path.getsize(a),
                                                 os.path.getsize(b)))
        known = {"/dev/vdb": "SYSE-A-0123456789-",
                 "/dev/vdc": "SYSE-B-0123456789-"}
        sizes = {"/dev/vdb": 1024 * 1024, "/dev/vdc": 512 * 1024}

    state = driver.state_dir("t17-extra-disks")
    helper = Helper(
        state,
        ["--mode", "runner", "--no-repo",
         "--extra-disk", a + ":ro", "--extra-disk", b + ":ro"],
        repo=False,
    )
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)
        lsblk = helper.guest.ssh(
            "lsblk -bdno NAME,SIZE,RO,TYPE", timeout=10, check_rc=True,
        )
        blocks = {}
        for line in lsblk.stdout.splitlines():
            parts = line.split()
            if len(parts) == 4 and parts[0].startswith("vd"):
                blocks[parts[0]] = {
                    "size": int(parts[1]),
                    "ro": parts[2] == "1",
                }
        check(
            blocks.get("vdb", {}).get("size") == sizes["/dev/vdb"]
            and blocks.get("vdc", {}).get("size") == sizes["/dev/vdc"]
            and blocks.get("vdb", {}).get("ro") is True
            and blocks.get("vdc", {}).get("ro") is True,
            "V5 guest sees /dev/vdb and /dev/vdc with the expected sizes, read-only",
            "lsblk=%r" % blocks,
        )

        if mode == "ext4":
            mount = helper.guest.ssh(
                "sudo mkdir -p /mnt/extra-a /mnt/extra-b && "
                "sudo mount -o ro /dev/vdb /mnt/extra-a && "
                "sudo mount -o ro /dev/vdc /mnt/extra-b && "
                "cat /mnt/extra-a/known.txt; cat /mnt/extra-b/known.txt",
                timeout=30,
            )
            check(
                mount.returncode == 0
                and "sysemble-extra-disk-a" in mount.stdout
                and "sysemble-extra-disk-b" in mount.stdout,
                "V5 ext4 filesystems mount read-only and expose the known content",
                "rc=%d output=%r"
                % (mount.returncode, mount.stdout.strip()),
            )
            touch = helper.guest.ssh(
                "sudo touch /mnt/extra-a/denied; echo rc=$?", timeout=10,
            )
            check("rc=1" in touch.stdout or "Read-only" in touch.stderr,
                  "V5 writing to the mounted read-only filesystem is rejected",
                  "touch output=%r stderr=%r"
                  % (touch.stdout.strip(), touch.stderr.strip()[-160:]))
        else:
            read = helper.guest.ssh(
                "sudo dd if=/dev/vdb bs=1 count=20 status=none 2>/dev/null",
                timeout=10,
            )
            read_b = helper.guest.ssh(
                "sudo dd if=/dev/vdc bs=1 count=20 status=none 2>/dev/null",
                timeout=10,
            )
            check(
                known["/dev/vdb"].encode() in read.stdout.encode()
                and known["/dev/vdc"].encode() in read_b.stdout.encode(),
                "V5 raw extra disks expose the known bytes",
                "vdb=%r vdc=%r" % (read.stdout, read_b.stdout),
            )

        write = helper.guest.ssh(
            "sudo dd if=/dev/zero of=/dev/vdb bs=512 count=1 conv=fsync "
            "status=none; echo rc=$?", timeout=10,
        )
        check("rc=1" in write.stdout or "Operation not permitted" in write.stderr,
              "V5 writing to the read-only block devices is rejected",
              "dd output=%r stderr=%r"
              % (write.stdout.strip(), write.stderr.strip()[-160:]))
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "V5 runner helper exits 0", "exit=%d" % rc)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)
        shutil.rmtree(prep_state, ignore_errors=True)


def test_18_runner_teardown(driver):
    """V6: runner + no-repo, close stdin -> graceful shutdown <= 2 s."""
    state = driver.state_dir("t18-runner-teardown")
    helper = Helper(state, ["--mode", "runner", "--no-repo"], repo=False)
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)
        started = now_ms()
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        elapsed = now_ms() - started
        check_graceful_stop(
            "V6 runner stdin close: graceful shutdown in %.1f ms" % elapsed,
            helper, rc, elapsed, "stdin-eof",
        )
        helper.drain()
        teardown = [event for event in helper.events
                    if event.get("event") == "teardown"]
        check(
            len(teardown) == 1,
            "V6 exactly one teardown event",
            "events=%s" % json.dumps(teardown),
        )
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


# ---------------------------------------------------------------------------
# M1-2d real-machine checks (0.4.1 image: W1-W4)
# ---------------------------------------------------------------------------

def make_test_repo(driver, name):
    path = os.path.join(driver.root, name)
    os.makedirs(os.path.join(path, "sub"), exist_ok=True)
    with open(os.path.join(path, "file.txt"), "w", encoding="utf-8") as handle:
        handle.write("original-content\n")
    with open(os.path.join(path, "sub", "nested.txt"), "w", encoding="utf-8") as handle:
        handle.write("nested-content\n")
    script = os.path.join(path, "script.sh")
    with open(script, "w", encoding="utf-8") as handle:
        handle.write("#!/bin/sh\necho original\n")
    os.chmod(script, 0o755)
    return path


def snapshot_tree(root):
    """Path -> (kind, mode, size, sha256, mtime_ns), excluding atime."""
    snapshot = {}
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        filenames.sort()
        relative_dir = os.path.relpath(dirpath, root)
        if relative_dir != ".":
            stat = os.lstat(dirpath)
            snapshot[relative_dir + "/"] = ("dir", stat.st_mode)
        for name in filenames:
            full = os.path.join(dirpath, name)
            relative = os.path.relpath(full, root)
            stat = os.lstat(full)
            with open(full, "rb") as handle:
                digest = hashlib.sha256(handle.read()).hexdigest()
            snapshot[relative] = ("file", stat.st_mode, stat.st_size,
                                  digest, stat.st_mtime_ns)
    return snapshot


def choose_free_addresses(count):
    """Pick `count` distinct free .200-.249 host-bridge addresses."""
    gateway = "192.168.64.1"
    chosen = []
    for last in range(200, 250):
        address = "192.168.64.%d" % last
        if address == gateway or address in chosen:
            continue
        if tcp_open(address, 22, 0.2):
            continue
        result = subprocess.run(
            ["ping", "-c", "1", "-W", "1000", address],
            capture_output=True, text=True, timeout=5,
        )
        if result.returncode != 0:
            chosen.append(address)
            if len(chosen) == count:
                return chosen, gateway
    raise AssertionError("only %d free addresses in .200-.249" % len(chosen))


def write_net_file(state, address, gateway):
    path = os.path.join(state, "control", "net")
    with open(path, "w", encoding="utf-8") as handle:
        handle.write("address=%s/24\ngateway=%s\ndns=%s\n"
                     % (address, gateway, gateway))


def rc_of(result):
    match = re.search(r"rc=(\d+)", result.stdout + result.stderr)
    return int(match.group(1)) if match else None


def nft_egress_table(guest):
    return guest.ssh("sudo nft list table inet sysemble_egress", timeout=10)


def check_external_blocked(guest, label):
    curl = guest.ssh(
        "curl -sS -o /dev/null --max-time 5 https://deb.debian.org", timeout=20,
    )
    ping = guest.ssh("sudo ping -c 1 -W 2 1.1.1.1", timeout=15)
    dns = guest.ssh("timeout 8 getent hosts deb.debian.org", timeout=15)
    check(
        curl.returncode != 0,
        "%s external TCP is blocked" % label,
        "curl rc=%d stderr=%r" % (curl.returncode, curl.stderr.strip()[-160:]),
    )
    check(
        ping.returncode != 0,
        "%s public ICMP is blocked" % label,
        "ping rc=%d" % ping.returncode,
    )
    check(
        dns.returncode != 0 and dns.stdout.strip() == "",
        "%s DNS resolution fails" % label,
        "getent rc=%d stdout=%r stderr=%r"
        % (dns.returncode, dns.stdout.strip(), dns.stderr.strip()[-160:]),
    )
    return curl, ping, dns


def test_19_repo_ro(driver):
    """W1: --repo --repo-ro is host-enforced read-only, control stays writable."""
    repo = make_test_repo(driver, "w1-repo")
    before = snapshot_tree(repo)
    state = driver.state_dir("w1-repo-ro")
    helper = Helper(state, ["--repo-ro"], repo=True, repo_path=repo)
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        cmdline = guest_cmdline(helper.guest)
        tokens = cmdline.split()
        check(
            "sysemble.repo=ro" in tokens and "sysemble.norepo=1" not in tokens,
            "W1 /proc/cmdline carries sysemble.repo=ro",
            cmdline,
        )
        read = helper.guest.ssh("cat /work/file.txt", timeout=10)
        check(
            read.returncode == 0 and read.stdout == "original-content\n",
            "W1 /work is readable with the original content",
            "rc=%d content=%r" % (read.returncode, read.stdout),
        )
        options = helper.guest.ssh("findmnt -no OPTIONS /work", timeout=10)
        info("W1 /work mount options: %r (host-enforced read-only; the guest "
             "mount may still look rw)" % options.stdout.strip())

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
        errors = []
        all_failed = True
        for label, command in operations.items():
            result = helper.guest.ssh("%s 2>&1; echo rc=$?" % command, timeout=10)
            rc = rc_of(result)
            if rc == 0:
                all_failed = False
                errors.append("%s: unexpectedly succeeded" % label)
            else:
                errors.append("%s: rc=%s %r"
                              % (label, rc, (result.stdout + result.stderr)
                                 .strip()[-100:]))
        check(all_failed, "W1 all guest writes are rejected (dev and root)",
              " | ".join(errors))

        control_write = helper.guest.ssh(
            "printf control-ok > /run/sysemble/w1-control-write; echo rc=$?",
            timeout=10,
        )
        control_file = read_text(os.path.join(state, "control", "w1-control-write"))
        check(
            rc_of(control_write) == 0 and control_file == "control-ok",
            "W1 the control share is still writable",
            "rc=%s host_content=%r" % (rc_of(control_write), control_file),
        )

        after = snapshot_tree(repo)
        check(
            before == after,
            "W1 the host repository is byte-for-byte unchanged",
            "before entries=%d, after entries=%d%s"
            % (len(before), len(after),
               "" if before == after else ", changed=%r"
               % sorted(set(before) ^ set(after))),
        )
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "W1 helper exits 0", "exit=%d" % rc)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_20_egress_off(driver):
    """W2: --egress off with a read-write repo: host reachable, outside blocked."""
    repo = make_test_repo(driver, "w2-repo")
    state = driver.state_dir("w2-egress-off")
    helper = Helper(state, ["--egress", "off"], repo=True, repo_path=repo)
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        helper.guest = Guest.prepare(helper.ip, state, driver.key)
        helper.guest.wait(timeout=30)

        cmdline = guest_cmdline(helper.guest)
        tokens = cmdline.split()
        check(
            "sysemble.egress=off" in tokens and "sysemble.runner=1" not in tokens,
            "W2 /proc/cmdline carries sysemble.egress=off",
            cmdline,
        )
        check_external_blocked(helper.guest, "W2")

        write = helper.guest.ssh(
            "printf rw-ok > /work/w2-write; echo rc=$?", timeout=10,
        )
        host_file = read_text(os.path.join(repo, "w2-write"))
        check(
            rc_of(write) == 0 and host_file == "rw-ok",
            "W2 /work remains writable with --egress off",
            "rc=%s host_content=%r" % (rc_of(write), host_file),
        )
        helper.guest.ssh("rm -f /work/w2-write", timeout=10)

        table = nft_egress_table(helper.guest)
        packets = nft_packets(table.stdout)
        check(
            table.returncode == 0 and packets > 0,
            "W2 inet sysemble_egress exists with a growing drop counter",
            "nft rc=%d counter packets=%d"
            % (table.returncode, packets),
        )
        helper.close_stdin()
        rc = helper.wait_exit(timeout=10)
        check(rc == 0, "W2 helper exits 0", "exit=%d" % rc)
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def test_21_egress_combinations(driver):
    """W3: --egress off combined with --repo-ro and with --no-repo."""
    repo = make_test_repo(driver, "w3-repo")
    before = snapshot_tree(repo)
    state_a = driver.state_dir("w3-repo-ro-egress")
    helper_a = Helper(state_a, ["--repo-ro", "--egress", "off"],
                      repo=True, repo_path=repo)
    try:
        event = helper_a.wait_event("ready", timeout=180)
        helper_a.ip = event["guest_ip"]
        helper_a.guest = Guest.prepare(helper_a.ip, state_a, driver.key)
        helper_a.guest.wait(timeout=30)
        cmdline = guest_cmdline(helper_a.guest)
        tokens = cmdline.split()
        check(
            "sysemble.repo=ro" in tokens and "sysemble.egress=off" in tokens,
            "W3 repo-ro + egress off carries both markers",
            cmdline,
        )
        write = helper_a.guest.ssh(
            "touch /work/w3-denied 2>&1; echo rc=$?", timeout=10,
        )
        check(rc_of(write) != 0,
              "W3 repo-ro + egress off rejects /work writes",
              "rc=%s output=%r"
              % (rc_of(write), (write.stdout + write.stderr).strip()[-120:]))
        check_external_blocked(helper_a.guest, "W3 repo-ro+egress")
        check(before == snapshot_tree(repo),
              "W3 repo-ro + egress off leaves the host repo unchanged",
              "snapshot entries=%d" % len(before))
        helper_a.close_stdin()
        helper_a.wait_exit(timeout=10)
    finally:
        helper_a.finish()
        shutil.rmtree(state_a, ignore_errors=True)

    state_b = driver.state_dir("w3-norepo-egress")
    helper_b = Helper(state_b, ["--no-repo", "--egress", "off"], repo=False)
    try:
        event = helper_b.wait_event("ready", timeout=180)
        helper_b.ip = event["guest_ip"]
        helper_b.guest = Guest.prepare(helper_b.ip, state_b, driver.key)
        helper_b.guest.wait(timeout=30)
        cmdline = guest_cmdline(helper_b.guest)
        tokens = cmdline.split()
        check(
            "sysemble.norepo=1" in tokens and "sysemble.egress=off" in tokens,
            "W3 no-repo + egress off carries both markers",
            cmdline,
        )
        mountpoint = helper_b.guest.ssh(
            "mountpoint -q /work; echo rc=$?", timeout=10,
        )
        check("rc=0" not in mountpoint.stdout,
              "W3 no-repo + egress off has no /work mount",
              "mountpoint=%r" % mountpoint.stdout.strip())
        check_external_blocked(helper_b.guest, "W3 norepo+egress")
        helper_b.close_stdin()
        rc = helper_b.wait_exit(timeout=10)
        check(rc == 0, "W3 no-repo + egress off helper exits 0", "exit=%d" % rc)
    finally:
        helper_b.finish()
        shutil.rmtree(state_b, ignore_errors=True)


def test_22_runner_tight(driver):
    """W4: 0.4.1 closed runner + a normal station on the same bridge."""
    addresses, gateway = choose_free_addresses(2)
    runner_addr, station_addr = addresses
    info("W4 runner=%s station=%s gateway=%s"
         % (runner_addr, station_addr, gateway))
    repo = make_test_repo(driver, "w4-station-repo")

    runner_state = driver.state_dir("w4-runner")
    write_net_file(runner_state, runner_addr, gateway)
    runner = Helper(runner_state, ["--mode", "runner", "--no-repo"], repo=False)
    try:
        event = runner.wait_event("ready", timeout=180)
        runner.ip = event["guest_ip"]
        check(runner.ip == runner_addr,
              "W4 runner is ready on its static address",
              "guest_ip=%s expected=%s" % (runner.ip, runner_addr))
        runner.guest = Guest.prepare(runner.ip, runner_state, driver.key)
        runner.guest.wait(timeout=30)
        cmdline = guest_cmdline(runner.guest)
        tokens = cmdline.split()
        check(
            "sysemble.runner=1" in tokens and "sysemble.norepo=1" in tokens,
            "W4 runner /proc/cmdline has both markers",
            cmdline,
        )
        check_external_blocked(runner.guest, "W4 runner")
        probes = runner.guest.ssh(
            "command -v socat && command -v timeout", timeout=10,
        )
        check(probes.returncode == 0,
              "W4 socat and timeout are available for connect probes",
              "tools=%r" % probes.stdout.strip().replace("\n", " "))
        active = runner.guest.ssh(
            "timeout 6 socat -T 3 - TCP:192.168.64.1:22 </dev/null",
            timeout=20,
        )
        check(active.returncode != 0,
              "W4 runner cannot initiate a connection to the host",
              "socat rc=%d stderr=%r"
              % (active.returncode, active.stderr.strip()[-160:]))
        gateway_ping = runner.guest.ssh(
            "sudo ping -c 1 -W 2 192.168.64.1", timeout=15,
        )
        check(gateway_ping.returncode != 0,
              "W4 runner cannot ping the host gateway (guest-initiated)",
              "ping rc=%d" % gateway_ping.returncode)
        table = runner.guest.ssh(
            "sudo nft list table inet sysemble_runner", timeout=10,
        )
        check(
            table.returncode == 0 and nft_packets(table.stdout) > 0,
            "W4 tightened inet sysemble_runner has a growing counter",
            "packets=%d" % nft_packets(table.stdout),
        )

        station_state = driver.state_dir("w4-station")
        write_net_file(station_state, station_addr, gateway)
        station = Helper(station_state, ["--repo", repo], repo=False)
        try:
            event = station.wait_event("ready", timeout=180)
            station.ip = event["guest_ip"]
            check(station.ip == station_addr,
                  "W4 ordinary station is ready on its static address",
                  "guest_ip=%s expected=%s" % (station.ip, station_addr))
            station.guest = Guest.prepare(station.ip, station_state, driver.key)
            station.guest.wait(timeout=30)

            r_to_s = runner.guest.ssh(
                "timeout 6 socat -T 3 - TCP:%s:22 </dev/null" % station_addr,
                timeout=20,
            )
            s_to_r = station.guest.ssh(
                "timeout 6 socat -T 3 - TCP:%s:22 </dev/null" % runner_addr,
                timeout=20,
            )
            check(r_to_s.returncode != 0,
                  "W4 runner cannot reach the other VM",
                  "runner->station socat rc=%d" % r_to_s.returncode)
            check(s_to_r.returncode != 0,
                  "W4 the other VM cannot reach the runner",
                  "station->runner socat rc=%d" % s_to_r.returncode)
            check(runner.guest.ssh("true", timeout=10).returncode == 0
                  and station.guest.ssh("true", timeout=10).returncode == 0,
                  "W4 host SSH still reaches both VMs",
                  "runner=%s station=%s" % (runner_addr, station_addr))
        finally:
            station.finish()
            shutil.rmtree(station_state, ignore_errors=True)

        started = now_ms()
        runner.close_stdin()
        rc = runner.wait_exit(timeout=10)
        elapsed = now_ms() - started
        state_json = runner.state()
        has_shutdown, has_poweroff = shutdown_markers(runner.serial())
        # W4 only requires a normal teardown here; the strict <=2 s V6 check
        # runs in isolation in the full suite (W5).
        check(
            rc == 0
            and state_json.get("state") == "stopped"
            and state_json.get("stop_reason") == "stdin-eof"
            and state_json.get("shutdown_graceful") is True
            and has_shutdown and has_poweroff,
            "W4 runner teardown after stdin close is a normal shutdown",
            "exit=%d, %.1f ms, graceful=%s, shutdown_ms=%s, serial "
            "shutdown=%s poweroff=%s"
            % (rc, elapsed, state_json.get("shutdown_graceful"),
               state_json.get("shutdown_ms"), has_shutdown, has_poweroff),
        )
    finally:
        runner.finish()
        shutil.rmtree(runner_state, ignore_errors=True)


# ---------------------------------------------------------------------------
# Peer targets: further disks and the power button (design 0031 section 7)
# ---------------------------------------------------------------------------

MIB = 1024 * 1024
TARGET_IMAGE_URL = "https://cloud.debian.org/images/cloud/trixie/latest"
TARGET_IMAGE_NAME = "debian-13-generic-arm64"

# Inside a workspace, as root: the distribution's image, when it is to be
# fetched, and a root login on the serial port put into it. The same steps as
# in tools/e2e/lib/mp_segment.sh.
TARGET_PREPARE = r"""#!/bin/sh
set -eu
cd /run/sysemble
if [ "$1" = fetch ]; then
  curl -fsSL --retry 3 -o SHA512SUMS "@URL@/SHA512SUMS"
  want=$(awk '$2 == "@NAME@.qcow2" { print $1 }' SHA512SUMS)
  [ -n "$want" ] || { echo "the publisher's sums do not name the image" >&2; exit 5; }
  curl -fsSL --retry 3 -o image.qcow2 "@URL@/@NAME@.qcow2"
  got=$(sha512sum image.qcow2 | awk '{ print $1 }')
  [ "$got" = "$want" ] || { echo "digest mismatch" >&2; exit 5; }
  qemu-img convert -O raw image.qcow2 target.img
  rm -f image.qcow2 SHA512SUMS
fi
dev=$(losetup -fP --show /run/sysemble/target.img)
trap 'umount /mnt/target 2>/dev/null || true; losetup -d "$dev" 2>/dev/null || true' EXIT
udevadm settle 2>/dev/null || sleep 1
root=""
for part in "$dev"p*; do
  if [ "$(blkid -o value -s TYPE "$part" 2>/dev/null)" = ext4 ]; then root=$part; break; fi
done
[ -n "$root" ] || { echo "no ext4 partition" >&2; exit 4; }
mkdir -p /mnt/target
mount "$root" /mnt/target
unit=/mnt/target/etc/systemd/system/serial-getty@hvc0.service.d
mkdir -p "$unit"
cat >"$unit/autologin.conf" <<'UNIT'
[Service]
ExecStart=
ExecStart=-/sbin/agetty --autologin root --noclear %I 115200 vt220
UNIT
sync
echo injected
"""


def file_sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(4 * MIB), b""):
            digest.update(block)
    return digest.hexdigest()


def clone_file(source, target):
    if subprocess.run(["cp", "-c", source, target], capture_output=True).returncode != 0:
        shutil.copyfile(source, target)


def kept_target_image():
    """The raw image without a login: the one SYSEMBLE_VM_TARGET_IMAGE names,
    or the one tools/e2e keeps while it still has the digest it was kept
    under. None: it has to be fetched."""
    named = os.environ.get("SYSEMBLE_VM_TARGET_IMAGE", "")
    if named:
        if not os.path.isfile(named):
            raise AssertionError("SYSEMBLE_VM_TARGET_IMAGE is not a file: %s" % named)
        return named
    raw = os.path.join(REPO, "target", "e2e-cache", "mp", TARGET_IMAGE_NAME + ".raw")
    try:
        wanted = read_json(raw[:-len(".raw")] + ".json").get("raw_sha256")
    except (OSError, json.JSONDecodeError):
        return None
    if wanted and os.path.isfile(raw) and file_sha256(raw) == wanted:
        return raw
    return None


def prepare_target_image(driver):
    """A disk that boots through EFI to a root shell on its serial port.

    As the peer target checks of tools/e2e do it: a distribution's arm64 cloud
    image, changed inside a workspace. The image of a workspace itself has no
    boot loader and does not boot as a target.
    """
    if driver.target_image:
        return driver.target_image
    state = driver.state_dir("target-prep")
    control = os.path.join(state, "control")
    disk = os.path.join(control, "target.img")
    kept = kept_target_image()
    if kept:
        clone_file(kept, disk)
        os.chmod(disk, 0o600)
    with open(os.path.join(control, "prepare.sh"), "w", encoding="utf-8") as handle:
        handle.write(TARGET_PREPARE.replace("@URL@", TARGET_IMAGE_URL)
                     .replace("@NAME@", TARGET_IMAGE_NAME))
    helper = Helper(state, ["--no-repo"], repo=False)
    try:
        event = helper.wait_event("ready", timeout=180)
        helper.ip = event["guest_ip"]
        guest = Guest.prepare(helper.ip, state, driver.key)
        guest.wait(timeout=30)
        result = guest.ssh(
            "sudo sh /run/sysemble/prepare.sh " + ("have" if kept else "fetch"), timeout=900,
        )
        if result.returncode != 0 or "injected" not in result.stdout:
            raise AssertionError("preparing the target's image: rc=%d stdout=%r stderr=%r"
                                 % (result.returncode, result.stdout[-300:],
                                    result.stderr[-300:]))
        helper.close_stdin()
        helper.wait_exit(timeout=20)
        prepared = os.path.join(driver.root, "target.img")
        os.rename(disk, prepared)
        driver.target_image = prepared
        info("target image: %s" % (kept or "fetched in a workspace"))
        return prepared
    finally:
        helper.finish()
        shutil.rmtree(state, ignore_errors=True)


def start_target(driver, name, extra_args=()):
    """A target booted to its shell, and what its `ready` event said."""
    image = prepare_target_image(driver)
    state = driver.state_dir(name)
    disk = os.path.join(state, "disk.img")
    clone_file(image, disk)
    target = Target(state, disk, extra_args)
    try:
        ready = target.wait_event("ready", timeout=90)
        target.wait_shell()
        return target, ready
    except Exception as error:
        target.finish()
        log = target.stderr_text()[-600:]
        shutil.rmtree(state, ignore_errors=True)
        raise AssertionError("%s; the helper's log ends with %r" % (error, log)) from error


def text_image(path, text, size_mb):
    """A raw image that begins with `text`."""
    with open(path, "wb") as handle:
        handle.write(text.encode("ascii"))
        handle.truncate(size_mb * MIB)
    return path


def begins_with(path, text):
    with open(path, "rb") as handle:
        return handle.read(len(text)) == text.encode("ascii")


def target_disks(target):
    """Every disk of the guest: name -> bytes, whether it is read-only, and
    for one on USB its place there (controller, bus, ports)."""
    code, output = target.shell(
        "for b in /sys/block/vd* /sys/block/sd*; do [ -e $b ] || continue; "
        "echo $(basename $b) $(cat $b/size) $(cat $b/ro) $(readlink -f $b); done"
    )
    if code != 0:
        raise AssertionError("cannot list the guest's disks: rc=%d %r" % (code, output))
    disks = {}
    for line in output.splitlines():
        name, sectors, read_only, path = line.split(None, 3)
        place = re.search(r"/([^/]+)/usb(\d+)/(?:[^/]+/)*?\d+-([\d.]+)/\d+-[\d.]+:", path)
        disks[name] = {
            "bytes": int(sectors) * 512,
            "ro": read_only == "1",
            "usb": place and (place.group(1), int(place.group(2)),
                              [int(port) for port in place.group(3).split(".")]),
        }
    return disks


def test_23_target_disks(driver):
    """D1: two data disks, a disc and two sticks beside the main disk."""
    files = os.path.join(driver.root, "target-files")
    os.makedirs(files, exist_ok=True)
    data_a = text_image(os.path.join(files, "data-a.img"), "D1-DATA-A", 32)
    data_b = text_image(os.path.join(files, "data-b.img"), "D1-DATA-B", 48)
    disc = text_image(os.path.join(files, "disc.iso"), "D1-DISC", 8)
    stick = text_image(os.path.join(files, "stick.img"), "D1-STICK", 16)
    fixed = text_image(os.path.join(files, "stick-ro.img"), "D1-FIXED", 24)
    untouched = {path: file_sha256(path) for path in (disc, fixed)}
    # Not in the order the guest is to see: the disc first, as the runtime
    # gives it, and the kinds mixed.
    target, ready = start_target(driver, "d1-target-disks", [
        "--disc", disc, "--data-disk", data_a, "--usb-disk", stick,
        "--data-disk", data_b, "--usb-disk-ro", fixed,
    ])
    try:
        # USB is still being looked through when the shell is there.
        deadline = time.perf_counter() + 30
        disks = target_disks(target)
        while (len([name for name in disks if name.startswith("sd")]) < 3
               and time.perf_counter() < deadline):
            time.sleep(0.5)
            disks = target_disks(target)
        info("D1 disks of the guest: %r" % disks)

        main_bytes = os.path.getsize(os.path.join(target.state_dir, "disk.img"))
        virtio = {name: disk["bytes"] for name, disk in disks.items() if name.startswith("vd")}
        check(
            virtio == {"vda": main_bytes, "vdb": 32 * MIB, "vdc": 48 * MIB},
            "D1 the main disk is vda, the data disks are vdb and vdc in the order given",
            "%r" % virtio,
        )
        code, output = target.shell(
            "head -c 9 /dev/vdb; head -c 9 /dev/vdc; "
            "printf D1-WROTE- | dd of=/dev/vdb conv=notrunc,fsync status=none"
        )
        check(code == 0 and output == "D1-DATA-AD1-DATA-B"
              and not disks.get("vdb", {}).get("ro", True),
              "D1 a data disk has its file's content and can be written to",
              "rc=%d output=%r" % (code, output))

        # The names sda, sdb... say which was found first, not which comes
        # first: the disks on USB are told apart by their size.
        removable = {disk["bytes"] // MIB: name for name, disk in disks.items()
                     if name.startswith("sd")}
        if not check(set(removable) == {8, 16, 24},
                     "D1 the disc and both sticks are there as removable storage",
                     "MiB -> name: %r" % removable):
            return
        for size, words, label in [(8, "D1-DISC", "the disc"),
                                   (24, "D1-FIXED", "a stick given with --usb-disk-ro")]:
            name = removable[size]
            code, output = target.shell("head -c %d /dev/%s" % (len(words), name))
            wrote, said = target.shell(
                "printf D1-WROTE- | dd of=/dev/%s conv=notrunc,fsync status=none" % name
            )
            check(code == 0 and output == words and disks[name]["ro"] and wrote != 0,
                  "D1 %s can be read, is read-only to the guest and takes no write" % label,
                  "%s ro=%r read rc=%d %r, dd rc=%d %r"
                  % (name, disks[name]["ro"], code, output, wrote, said[-160:]))
        name = removable[16]
        code, output = target.shell(
            "head -c 8 /dev/%s; printf D1-WROTE- | dd of=/dev/%s conv=notrunc,fsync status=none"
            % (name, name)
        )
        check(code == 0 and output == "D1-STICK" and not disks[name]["ro"],
              "D1 a stick given with --usb-disk can be read and written to",
              "%s rc=%d output=%r" % (name, code, output))

        places = [disks[removable[size]]["usb"] for size in (8, 16, 24)]
        check(None not in places and places == sorted(places),
              "D1 on USB the disc comes first, then the sticks in the order given",
              "disc, stick, read-only stick: %r" % places)

        # Whether this machine's memory can be kept is the framework's to say.
        support = ready.get("save_restore") or {}
        info("D1 save_restore with removable storage: %r" % support)
        check(support.get("supported") is True
              or support.get("kind") == "system"
              or (support.get("kind") == "configuration" and bool(support.get("error"))),
              "D1 save_restore is the framework's answer, a refusal in its words",
              "%r" % support)

        reply, _ = target.send("stop")
        rc = target.wait_exit(timeout=20)
        check(reply.get("ok") is True and rc == 0, "D1 the helper exits 0 when told to stop",
              "exit=%r" % rc)
        check(begins_with(data_a, "D1-WROTE-") and begins_with(stick, "D1-WROTE-"),
              "D1 what the guest wrote is in the files of the data disk and the stick")
        changed = [path for path, digest in untouched.items() if file_sha256(path) != digest]
        check(not changed, "D1 the files of the disc and the read-only stick are as they were",
              "changed: %r" % changed)
    finally:
        target.finish()
        shutil.rmtree(target.state_dir, ignore_errors=True)
        shutil.rmtree(files, ignore_errors=True)


def test_24_target_shutdown(driver):
    """D2: the power button of a target without any further disk."""
    target, _ = start_target(driver, "d2-target-shutdown")
    try:
        disks = target_disks(target)
        check(sorted(disks) == ["vda"], "D2 without the options the guest has one disk",
              "%r" % sorted(disks))
        paused, _ = target.send("pause")
        refused, _ = target.send("shutdown")
        check(paused.get("ok") is True and refused.get("ok") is False
              and refused.get("kind") == "paused" and bool(refused.get("error")),
              "D2 shutdown is refused while the machine is paused", "%r" % refused)
        resumed, _ = target.send("resume")
        # Long enough for a press that had arrived after all to be acted on.
        time.sleep(3)
        code, output = target.shell("echo still-here; systemctl is-system-running")
        check(resumed.get("ok") is True and "still-here" in output and "stopping" not in output,
              "D2 the refused press reached the guest neither then nor later",
              "rc=%d output=%r" % (code, output))

        started = now_ms()
        reply, answered_ms = target.send("shutdown")
        check(reply.get("ok") is True and reply.get("state") == "running" and answered_ms < 1000,
              "D2 shutdown is answered at once, before the guest is down",
              "%r after %s" % (reply, fmt_ms(answered_ms)))
        try:
            rc = target.wait_exit(timeout=60)
        except subprocess.TimeoutExpired:
            rc = None
        elapsed = now_ms() - started
        target.drain()
        reasons = [event.get("reason") for event in target.events
                   if event.get("event") == "teardown"]
        check(rc == 0 and reasons == ["guest-stopped"],
              "D2 the guest powers off and the helper exits 0",
              "exit=%r, %s, teardown reasons %r, serial ends with %r"
              % (rc, fmt_ms(elapsed), reasons, target.serial()[-200:] if rc != 0 else ""))
    finally:
        target.finish()
        shutil.rmtree(target.state_dir, ignore_errors=True)


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def check_preconditions():
    if not HELPER or not os.access(HELPER, os.X_OK):
        raise SystemExit("SYSEMBLE_VM_HELPER is not an executable: %r" % HELPER)
    for name in ("disk.img", "vmlinuz", "initrd.img"):
        path = os.path.join(IMAGE, name)
        if not os.path.isfile(path):
            raise SystemExit("image file missing: %s" % path)
    if not os.path.isdir(REPO):
        raise SystemExit("repository directory missing: %s" % REPO)


def is_helper_command(command):
    """True when an argv actually invokes a sysemble-vm serve binary."""
    tokens = command.split()
    return (len(tokens) >= 2
            and os.path.basename(tokens[0]) == "sysemble-vm"
            and tokens[1] == "serve")


def helper_processes(pattern):
    """(pid, command) for real helpers whose command line matches pattern."""
    result = subprocess.run(
        ["pgrep", "-fl", pattern], capture_output=True, text=True,
    )
    found = []
    for line in result.stdout.splitlines():
        pid, _, command = line.strip().partition(" ")
        if pid and command and is_helper_command(command):
            found.append((int(pid), command))
    return found


def leftover_helpers(root):
    return [str(pid) for pid, command in helper_processes("state-dir " + root)
            if root in command]


def foreign_helpers(root):
    """Other sessions' helpers, which share the VZ NAT subnet with ours."""
    return ["%d %s" % (pid, command)
            for pid, command in helper_processes("sysemble-vm serve")
            if root not in command]


def parent_main(argv):
    """Hidden role: run the helper as a child, then exit (or wait for SIGKILL)."""
    state_dir, pidfile, action = argv
    args = [
        HELPER, "serve",
        "--image-dir", IMAGE,
        "--state-dir", state_dir,
        "--name", "dev",
        "--cpus", "4",
        "--memory-mb", "2048",
        "--ready-timeout", "180",
        "--repo", REPO,
        "--control-stdin",
    ]
    stderr_path = os.path.join(state_dir, "helper.log")
    stderr = open(stderr_path, "ab")
    child = subprocess.Popen(
        args, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=stderr
    )
    state_json = os.path.join(state_dir, "state.json")
    deadline = time.perf_counter() + 190
    while time.perf_counter() < deadline:
        if child.poll() is not None:
            with open(pidfile, "w", encoding="utf-8") as handle:
                json.dump({"error": "helper exited before ready",
                           "rc": child.returncode}, handle)
            os._exit(1)
        try:
            with open(state_json, "r", encoding="utf-8") as handle:
                state = json.load(handle)
        except (OSError, json.JSONDecodeError):
            state = {}
        if state.get("state") == "running" and state.get("ready") is True:
            temporary = pidfile + ".tmp"
            with open(temporary, "w", encoding="utf-8") as handle:
                json.dump({"helper_pid": child.pid, "state": "running"}, handle)
            os.replace(temporary, pidfile)
            if action == "exit":
                child.stdin.close()
                os._exit(0)
            while True:
                time.sleep(1)
        time.sleep(0.05)
    with open(pidfile, "w", encoding="utf-8") as handle:
        json.dump({"error": "timed out waiting for ready"}, handle)
    os._exit(1)


def main():
    check_preconditions()
    try:
        manifest = read_json(os.path.join(IMAGE, "sysemble-vm.json"))
        info("image: %s (%s), disk sha256 %s, packages=%s"
             % (manifest.get("version"), manifest.get("ref"),
                str(manifest.get("disk", {}).get("sha256", ""))[:16],
                manifest.get("packages")))
    except (OSError, json.JSONDecodeError):
        info("image: %s (no readable sysemble-vm.json)" % IMAGE)
    driver = Driver()
    info("state root: %s" % driver.root)
    foreign = foreign_helpers(driver.root)
    if foreign:
        skip_check(
            "control suite needs the host's VZ NAT subnet to itself",
            "another sysemble-vm serve is already running (known M1 address "
            "conflict); stop it and rerun. Process(es): " + " | ".join(foreign),
        )
        shutil.rmtree(driver.root, ignore_errors=True)
        print("\nCONTROL SUMMARY: 0 passed, 0 failed, 1 blocked", flush=True)
        return 0

    try:
        only = [item for item in os.environ.get(
            "SYSEMBLE_VM_CONTROL_ONLY", "").split(",") if item]
        for name, function in [
            ("T01", test_1_status),
            ("T02/T03", test_2_3_pause_resume),
            ("T04", test_4_stdin_eof),
            ("T04b", test_4b_parent_exit),
            ("T05", test_5_parent_kill),
            ("T05b", test_5b_parent_kill),
            ("T06", test_6_paused_eof),
            ("T07", test_7_ignoring_term),
            ("T08", test_8_stop_command),
            ("T09", test_9_extra_disks),
            ("T10", test_10_mode_runner),
            ("T11", test_11_no_repo),
            ("T11b", test_11b_no_repo_cmdline),
            ("T12", test_12_helper_kill),
            ("T13", test_13_signals),
            ("V2", test_14_no_repo_works),
            ("V3/V7", test_15_runner),
            ("V4", test_16_static_address),
            ("V5", test_17_extra_disks),
            ("V6", test_18_runner_teardown),
            ("W1", test_19_repo_ro),
            ("W2", test_20_egress_off),
            ("W3", test_21_egress_combinations),
            ("W4", test_22_runner_tight),
            ("D1", test_23_target_disks),
            ("D2", test_24_target_shutdown),
        ]:
            if only and name not in only:
                continue
            foreign = foreign_helpers(driver.root)
            if foreign:
                skip_check(
                    "control suite stopped before %s: another VM appeared" % name,
                    "known M1 VZ NAT address conflict; rerun with the host to "
                    "itself. Process(es): " + " | ".join(foreign),
                )
                break
            info("running %s" % name)
            try:
                function(driver)
            except Exception as error:  # noqa: BLE001 - a crash is a test failure
                fail_check("%s raised an exception" % name, repr(error))

        leftovers = leftover_helpers(driver.root)
        if leftovers:
            fail_check("no helper processes left behind", "pids: %r" % leftovers)
            for pid in leftovers:
                try:
                    os.kill(int(pid), signal.SIGTERM)
                except (ProcessLookupError, ValueError):
                    pass
            deadline = time.time() + 5
            while time.time() < deadline and leftover_helpers(driver.root):
                time.sleep(0.1)
            for pid in leftover_helpers(driver.root):
                try:
                    os.kill(int(pid), signal.SIGKILL)
                except (ProcessLookupError, ValueError):
                    pass
        else:
            check(True, "no helper processes left behind",
                  "pgrep found no helper for %s" % driver.root)
    finally:
        shutil.rmtree(driver.root, ignore_errors=True)
        info("removed state root %s" % driver.root)

    print("\nCONTROL SUMMARY: %d passed, %d failed, %d blocked"
          % (PASS, FAIL, SKIP), flush=True)
    return 1 if FAIL else 0


if __name__ == "__main__":
    if len(sys.argv) >= 2 and sys.argv[1] == "--parent-role":
        parent_main(sys.argv[2:])
    sys.exit(main())
