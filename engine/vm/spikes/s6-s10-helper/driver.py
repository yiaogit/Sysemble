#!/usr/bin/env python3
"""Spike S6 (checkpoint) + S10 (parent-death teardown) driver.

This script is the *host*: it prepares an env-mode state directory, starts the
spike helper (`serve` with a stdin control pipe), waits for the guest to become
SSH-reachable, and then runs the two experiment batteries.

  ./driver.py preflight                 # tools + clock + mount facts (1 boot)
  ./driver.py s6      [--reps 5]        # checkpoint experiments a-g
  ./driver.py s10                       # teardown experiments h-l
  ./driver.py all     [--reps 5]

The helper's control protocol (implemented in Sources/sysemble-vm/Control.swift
and Serve.swift of this directory) is one JSON object per line in both
directions:

  -> {"cmd":"pause"} {"cmd":"resume"} {"cmd":"stop"} {"cmd":"status"}
  <- {"cmd":"pause","ok":true,"ms":3,"state":"paused"}
  <- {"event":"teardown","graceful":true,"ms":1843,...}

Everything runtime (state dirs, cloned disks, results) lives under
/tmp/sysemble-spike-s6/ and is deleted by `./driver.py cleanup`.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time
import queue
import traceback

ROOT = "/tmp/sysemble-spike-s6"
IMAGE = os.path.join(
    os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(
        os.path.dirname(os.path.abspath(__file__)))))),
    "engine", "vm", "image", "build",
)
HELPER = os.path.join(ROOT, "bin", "sysemble-vm-spike")
REPO = os.path.join(ROOT, "repo")
# Any local arm64 image with e2fsprogs; the Debian base image has no e2fsck.
DOCKER_IMAGE = "verify-tools:local"

GUEST_USER = "dev"
WORK = "/var/tmp/spike"
TEMPLATE = os.path.join(ROOT, "templates", "disk-250.img")
STATIC_IP = "192.168.64.250"
NETWORK_FILE = os.path.join(ROOT, "work", "20-wired.network")
STATIC_NETWORK = f"""# Spike S6/S10 only: static address. Every VZ NAT VM on this host gets its own
# vmnet with its own DHCP server on the same 192.168.64.0/24 bridge, so all
# concurrent VMs claim 192.168.64.7 and the host ARP cache keeps pointing at a
# dead VM. A static address keeps the spike's SSH deterministic.
[Match]
Name=en*

[Network]
Address={STATIC_IP}/24
Gateway=192.168.64.1
DNS=192.168.64.1
IPv6AcceptRA=no
"""
SEQ = WORK + "/seq.log"
AFTER = WORK + "/after-ckpt"


def after_path(rep: int) -> str:
    """Witness file written *after* checkpoint `rep`; must not be in its clone."""
    return f"{WORK}/after-{rep}"


def now() -> float:
    return time.monotonic()


def log(msg: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)


def wait_for(predicate, timeout: float, interval: float = 0.01):
    """Return (ok, elapsed_seconds)."""
    started = now()
    while now() - started < timeout:
        if predicate():
            return True, now() - started
        time.sleep(interval)
    return False, now() - started


def ssh_args(key: str, ip: str) -> list[str]:
    return [
        "ssh", "-i", key, "-p", "22",
        "-o", "StrictHostKeyChecking=no",
        "-o", "UserKnownHostsFile=/dev/null",
        "-o", "LogLevel=ERROR",
        "-o", "BatchMode=yes",
        "-o", "ConnectTimeout=5",
        "-o", "ServerAliveInterval=5",
        "-o", "ControlMaster=no",
        f"{GUEST_USER}@{ip}",
    ]


def pct(values, q):
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    index = min(len(ordered) - 1, max(0, round(q * (len(ordered) - 1))))
    return ordered[index]


def summary(values):
    vals = [v for v in values if v is not None]
    if not vals:
        return {"n": 0}
    return {
        "n": len(vals),
        "min": round(min(vals), 1),
        "median": round(statistics.median(vals), 1),
        "max": round(max(vals), 1),
    }


def build_disk_template() -> str:
    """A base disk clone whose guest network config is static (see STATIC_NETWORK)."""
    if os.path.exists(TEMPLATE):
        return TEMPLATE
    os.makedirs(os.path.dirname(TEMPLATE), exist_ok=True)
    os.makedirs(os.path.dirname(NETWORK_FILE), exist_ok=True)
    with open(NETWORK_FILE, "w") as handle:
        handle.write(STATIC_NETWORK)
    subprocess.run(["/bin/cp", "-c", os.path.join(IMAGE, "disk.img"), TEMPLATE],
                   check=True)
    result = subprocess.run(
        ["docker", "run", "--rm",
         "-v", f"{TEMPLATE}:/d.img",
         "-v", f"{NETWORK_FILE}:/n.network:ro",
         DOCKER_IMAGE, "bash", "-c",
         'debugfs -w -R "rm /etc/systemd/network/20-wired.network" /d.img && '
         'debugfs -w -R "write /n.network /etc/systemd/network/20-wired.network" '
         '/d.img && e2fsck -pf /d.img'],
        capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(f"cannot build the disk template: {result.stderr}")
    return TEMPLATE


def mac_for_name(name: str) -> str:
    """A stable, locally administered MAC per state name.

    VZ NAT hands out DHCP leases on one shared 192.168.64.0/24 bridge; a random
    MAC per boot (the helper's default) churns through addresses and collides
    with the other VMs running on this host.
    """
    digest = hashlib.sha256(name.encode()).hexdigest()
    return "02:53:" + ":".join(digest[i:i + 2] for i in (0, 2, 4, 6))


class Emulator:
    """One `serve` helper + its guest, driven over stdin/SSH."""

    def __init__(self, name: str, shutdown_timeout: int = 20,
                 capture_stdout: bool = True, cpus: int = 4, memory_mb: int = 2048):
        self.name = name
        self.state_dir = os.path.join(ROOT, "state", name)
        self.control_dir = os.path.join(self.state_dir, "control")
        self.disk = os.path.join(self.state_dir, "vm-disk.img")
        self.serial = os.path.join(self.state_dir, "logs", "serial.log")
        self.key = os.path.join(self.state_dir, "id_ed25519")
        self.shutdown_timeout = shutdown_timeout
        self.cpus = cpus
        self.memory_mb = memory_mb
        self.capture_stdout = capture_stdout
        self.proc: subprocess.Popen | None = None
        self.stdin_w: int | None = None
        self.ip: str | None = None
        self.pid: int | None = None
        self.mac = mac_for_name(name)
        self.stdout_lines: list[str] = []
        self.responses: queue.Queue = queue.Queue()
        self._threads: list[threading.Thread] = []
        self._deferred: list[dict] = []
        os.makedirs(os.path.join(self.state_dir, "logs"), exist_ok=True)
        self._stdout_log = open(os.path.join(self.state_dir, "helper.out"), "wb")
        self._stderr_log = open(os.path.join(self.state_dir, "helper.err"), "wb")
        self.timings: dict = {}

    # -- setup -----------------------------------------------------------
    def prepare(self) -> None:
        os.makedirs(self.control_dir, exist_ok=True)
        if not os.path.exists(self.disk):
            template = build_disk_template()
            subprocess.run(["/bin/cp", "-c", template, self.disk], check=True)
        os.makedirs(os.path.join(self.state_dir, "logs"), exist_ok=True)
        if not os.path.exists(self.key):
            subprocess.run(
                ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "spike-s6",
                 "-f", self.key],
                check=True,
            )
        with open(self.key + ".pub") as handle:
            public = handle.read().strip()
        with open(os.path.join(self.control_dir, "authorized_keys"), "w") as handle:
            handle.write(public + "\n")
        os.chmod(os.path.join(self.control_dir, "authorized_keys"), 0o600)
        with open(os.path.join(self.control_dir, "uid_gid"), "w") as handle:
            handle.write(f"{os.getuid()}:{os.getgid()}:{GUEST_USER}\n")
        os.makedirs(REPO, exist_ok=True)

    def helper_argv(self) -> list[str]:
        return [
            HELPER, "serve",
            "--mac", self.mac,
            "--image-dir", IMAGE,
            "--repo", REPO,
            "--state-dir", self.state_dir,
            "--name", "spike",
            "--cpus", str(self.cpus),
            "--memory-mb", str(self.memory_mb),
            "--ready-timeout", "180",
            "--shutdown-timeout", str(self.shutdown_timeout),
        ]

    # -- lifecycle -------------------------------------------------------
    def start(self, wait_ssh: bool = True, timeout: float = 180) -> dict:
        """Start the helper and (optionally) wait until SSH accepts a command."""
        self.prepare()
        # A previous helper still holding this state dir's disk makes VZ reject
        # the attachment; kill it first (only processes naming this directory).
        lister = subprocess.run(["pgrep", "-f", self.state_dir],
                                capture_output=True, text=True)
        for pid in lister.stdout.split():
            try:
                os.kill(int(pid), signal.SIGKILL)
            except (ValueError, ProcessLookupError):
                pass
        time.sleep(0.2)
        for stale in ("ready", "failed", "ip.txt", "host_ed25519.pub"):
            path = os.path.join(self.control_dir, stale)
            if os.path.exists(path):
                os.unlink(path)
        started = now()
        read_fd, write_fd = os.pipe()
        self.proc = subprocess.Popen(
            self.helper_argv(),
            stdin=read_fd,
            stdout=subprocess.PIPE if self.capture_stdout else self._stdout_log,
            stderr=self._stderr_log,
        )
        os.close(read_fd)
        self.stdin_w = write_fd
        self.pid = self.proc.pid
        if self.capture_stdout:
            thread = threading.Thread(target=self._read_stdout, daemon=True)
            thread.start()
            self._threads.append(thread)

        def ready_seen():
            if self.proc.poll() is not None:
                return True
            return (os.path.exists(os.path.join(self.control_dir, "ready"))
                    and os.path.exists(os.path.join(self.control_dir, "ip.txt")))

        ok, elapsed = wait_for(ready_seen, timeout)
        if self.proc.poll() is not None:
            raise RuntimeError(
                f"{self.name}: helper exited before ready ({self.proc.returncode}); "
                f"see {self.state_dir}/helper.err")
        if not ok:
            raise RuntimeError(f"{self.name}: guest never wrote ready")
        self.timings["helper_to_ready_ms"] = round(elapsed * 1000, 1)
        with open(os.path.join(self.control_dir, "ip.txt")) as handle:
            self.ip = handle.read().strip()
        if wait_ssh:
            self.wait_ssh(timeout=timeout - elapsed)
        self.timings["helper_to_start_ms"] = round((now() - started) * 1000, 1)
        return self.timings

    def guest_host_key(self) -> str:
        """The base64 ed25519 host key the guest wrote before `ready`."""
        try:
            with open(os.path.join(self.control_dir, "host_ed25519.pub")) as handle:
                parts = handle.read().split()
            return parts[1] if len(parts) >= 2 else ""
        except OSError:
            return ""

    def ssh_host_key_of(self, ip: str) -> str:
        try:
            result = subprocess.run(
                ["ssh-keyscan", "-T", "1", "-t", "ed25519", ip],
                capture_output=True, text=True, timeout=4,
            )
        except subprocess.TimeoutExpired:
            return ""
        for line in result.stdout.splitlines():
            parts = line.split()
            if len(parts) >= 3 and parts[1] == "ssh-ed25519":
                return parts[2]
        return ""

    def resolve_ip(self, timeout: float = 45) -> str:
        """Find the guest by its host key.

        All VZ NAT VMs share 192.168.64.0/24 on the same host bridge and other
        sessions run their own VMs there, so `ip.txt` (written once at boot) can
        point at a *different* guest. The guest's ed25519 host key is unique per
        clone and published in the control directory, so it is the reliable
        identity check.
        """
        wanted = self.guest_host_key()
        started = now()
        candidates = []
        if self.ip:
            candidates.append(self.ip)
        candidates += [f"192.168.64.{i}" for i in range(2, 61)]
        candidates = list(dict.fromkeys(candidates))

        def probe(ip: str) -> str | None:
            key = self.ssh_host_key_of(ip)
            if key and (not wanted or key == wanted):
                return ip
            return None

        while now() - started < timeout:
            results = []
            threads = []
            lock = threading.Lock()

            def worker(ip):
                found = probe(ip)
                if found:
                    with lock:
                        results.append(found)

            for ip in candidates:
                thread = threading.Thread(target=worker, args=(ip,), daemon=True)
                thread.start()
                threads.append(thread)
                if len(threads) >= 24:
                    for t in threads:
                        t.join(timeout=5)
                    threads = []
            for t in threads:
                t.join(timeout=5)
            if results:
                self.ip = results[0]
                return self.ip
            time.sleep(0.5)
        raise RuntimeError(f"{self.name}: no guest on 192.168.64.0/24 matches host key")

    def wait_ssh(self, timeout: float = 60) -> float:
        started = now()
        self.resolve_ip(timeout=timeout)

        def probe():
            try:
                result = subprocess.run(
                    ssh_args(self.key, self.ip) + ["true"],
                    capture_output=True, timeout=10,
                )
                return result.returncode == 0
            except subprocess.TimeoutExpired:
                return False

        ok, _ = wait_for(probe, timeout, 0.3)
        if not ok:
            self.resolve_ip(timeout=10)
            ok, _ = wait_for(probe, timeout, 0.3)
        if not ok:
            raise RuntimeError(f"{self.name}: guest never accepted SSH at {self.ip}")
        self.timings["ready_to_ssh_ms"] = round((now() - started) * 1000, 1)
        self.timings["helper_to_ssh_ms"] = round(
            self.timings["helper_to_ready_ms"] + self.timings["ready_to_ssh_ms"], 1)
        return self.timings["ready_to_ssh_ms"]

    def _read_stdout(self) -> None:
        assert self.proc and self.proc.stdout
        for raw in self.proc.stdout:
            line = raw.decode("utf-8", "replace").rstrip("\n")
            self.stdout_lines.append(line)
            try:
                obj = json.loads(line)
            except ValueError:
                continue
            if isinstance(obj, dict) and ("cmd" in obj or "event" in obj):
                self.responses.put(obj)

    # -- control channel -------------------------------------------------
    def control(self, cmd: str, timeout: float = 30) -> dict:
        assert self.stdin_w is not None
        started = now()
        for index, message in enumerate(self._deferred):
            if message.get("cmd") == cmd:
                self._deferred.pop(index)
                message["host_rtt_ms"] = round((now() - started) * 1000, 1)
                return message
        os.write(self.stdin_w, (json.dumps({"cmd": cmd}) + "\n").encode())
        deadline = started + timeout
        while now() < deadline:
            try:
                message = self.responses.get(timeout=deadline - now())
            except queue.Empty:
                break
            if message.get("cmd") == cmd:
                message["host_rtt_ms"] = round((now() - started) * 1000, 1)
                return message
            # A teardown event or another command's answer: keep it aside.
            self._deferred.append(message)
        raise RuntimeError(f"{cmd}: no control response within {timeout}s")

    def close_stdin(self) -> None:
        if self.stdin_w is not None:
            os.close(self.stdin_w)
            self.stdin_w = None

    def wait_exit(self, timeout: float = 120) -> dict:
        started = now()
        while now() - started < timeout:
            if self.proc.poll() is not None:
                return {"rc": self.proc.returncode,
                        "ms": round((now() - started) * 1000, 1)}
            time.sleep(0.01)
        return {"rc": None, "ms": round((now() - started) * 1000, 1)}

    def read_state(self) -> dict:
        path = os.path.join(self.state_dir, "state.json")
        try:
            with open(path) as handle:
                return json.load(handle)
        except (OSError, ValueError):
            return {}

    def ssh(self, command: str, timeout: float = 120, check: bool = False,
            stdin=None) -> subprocess.CompletedProcess:
        result = subprocess.run(
            ssh_args(self.key, self.ip) + [command],
            capture_output=True, text=True, timeout=timeout, stdin=stdin,
        )
        if check and result.returncode != 0:
            raise RuntimeError(
                f"ssh failed ({result.returncode}): {command}\n{result.stderr}")
        return result

    def popen_ssh(self, command: str) -> subprocess.Popen:
        return subprocess.Popen(
            ssh_args(self.key, self.ip) + [command],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, bufsize=1,
        )

    def upload(self, path: str, content: str) -> None:
        blob = base64.b64encode(content.encode()).decode()
        self.ssh(
            f"mkdir -p {os.path.dirname(path)} && "
            f"printf %s {blob} | base64 -d > {path} && chmod +x {path}", check=True)

    def serial_text(self) -> str:
        try:
            with open(self.serial, "r", errors="replace") as handle:
                return handle.read()
        except OSError:
            return ""

    def wait_serial(self, marker: str, timeout: float, start_offset: int = 0):
        started = now()

        def found():
            return marker in self.serial_text()[start_offset:]

        ok, elapsed = wait_for(found, timeout, 0.01)
        return ok, elapsed

    def serial_size(self) -> int:
        try:
            return os.path.getsize(self.serial)
        except OSError:
            return 0

    # -- cleanup ---------------------------------------------------------
    def kill9(self) -> None:
        if self.proc and self.proc.poll() is None:
            os.kill(self.proc.pid, signal.SIGKILL)
            self.proc.wait(timeout=10)

    def close(self, timeout: float = 120) -> dict:
        self.close_stdin()
        result = self.wait_exit(timeout=timeout)
        return result

    def kill_disk_repair(self) -> None:
        """Kill the helper and let e2fsck repair the (possibly frozen) disk."""
        self.kill9()
        fsck(self.disk, label=f"{self.name}-kill-repair")


# ---------------------------------------------------------------------------
# APFS clone / fsck / clone introspection


def apfs_clone(source: str, destination: str) -> float:
    if os.path.exists(destination):
        os.unlink(destination)
    started = now()
    result = subprocess.run(["/bin/cp", "-c", source, destination],
                            capture_output=True, text=True)
    elapsed = now() - started
    if result.returncode != 0:
        raise RuntimeError(f"cp -c failed: {result.stderr.strip()}")
    return round(elapsed * 1000, 1)


def docker(args: list[str], timeout: float = 120) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["docker", "run", "--rm", "-v", f"{args[0]}:/d.img:rw", DOCKER_IMAGE]
        + args[1:],
        capture_output=True, text=True, timeout=timeout,
    )


def e2fsck_readonly(image: str) -> dict:
    result = docker([image, "e2fsck", "-fn", "/d.img"])
    return {
        "rc": result.returncode,
        "out": (result.stdout + result.stderr).strip(),
    }


def fsck(image: str, label: str = "", keep_replay: bool = False) -> dict:
    """Three-phase check: read-only verdict, journal replay on a copy, clean? """
    first = e2fsck_readonly(image)
    report = {
        "label": label,
        "first_rc": first["rc"],
        "first_out": first["out"],
        "needed_recovery": bool(re.search(r"recover|journal", first["out"], re.I)),
    }
    replay = image + ".replay"
    try:
        subprocess.run(["/bin/cp", "-c", image, replay], check=True)
    except subprocess.CalledProcessError:
        shutil.copyfile(image, replay)
    # -p: preen (replay the journal, fix safe problems); -f: force a check.
    preen = docker([replay, "e2fsck", "-pf", "/d.img"])
    after = docker([replay, "e2fsck", "-fn", "/d.img"])
    report["preen_rc"] = preen.returncode
    report["preen_out"] = (preen.stdout + preen.stderr).strip()
    report["after_rc"] = after.returncode
    report["after_out"] = (after.stdout + after.stderr).strip()
    report["recovered"] = (report["after_rc"] == 0
                           and re.search(r"\bclean\b", report["after_out"], re.I) is not None)
    if keep_replay:
        report["replay_path"] = replay
    else:
        os.unlink(replay)
    return report


def debugfs_cat(image: str, path: str) -> str:
    result = docker([image, "debugfs", "-R", f"cat {path}", "/d.img"])
    return result.stdout


def validate_seq(text: str) -> dict:
    """Check the numbered append log: contiguous, checksummed, no torn line."""
    lines = [line for line in text.splitlines() if line.strip()]
    ok = True
    last = 0
    reason = ""
    for index, line in enumerate(lines, start=1):
        parts = line.split()
        if len(parts) != 3:
            ok, reason = False, f"line {index} has {len(parts)} fields: {line!r}"
            break
        try:
            seq = int(parts[0])
            check = int(parts[1])
        except ValueError:
            ok, reason = False, f"line {index} is not numeric: {line!r}"
            break
        if seq != index:
            ok, reason = False, f"line {index} has sequence {seq}"
            break
        if check != (seq * 2654435761) % (2 ** 32):
            ok, reason = False, f"line {seq} checksum mismatch"
            break
        last = seq
    return {
        "lines": len(lines),
        "last_seq": last,
        "contiguous": ok,
        "reason": reason,
        "last_timestamp": lines[-1].split()[2] if lines and ok else None,
    }


# ---------------------------------------------------------------------------
# Guest scripts


WRITER_SH = """#!/bin/bash
# Append a numbered, checksummed line and fdatasync it, forever.
f=%s
i=0
exec 3>>"$f"
while :; do
  i=$((i+1))
  h=$(( (i*2654435761) %% 4294967296 ))
  printf '%%d %%d %%s\\n' "$i" "$h" "$EPOCHREALTIME" >&3
  sync -d "$f" 2>/dev/null || sync
  sleep 0.002
done
""" % SEQ

TREE_SH = """#!/bin/bash
# Keep rewriting a directory tree: continuous data + metadata churn.
src=%s/tree
dst=%s/copy
while :; do
  rm -rf "$dst"
  cp -a "$src" "$dst"
done
""" % (WORK, WORK)

FREEZE_PY = '''#!/usr/bin/env python3
"""sync, freeze the root fs with FIFREEZE, report the exact line count while
frozen, sleep, thaw with FITHAW.  Pure ioctl: nothing is exec'd after the
freeze, so this measures the design's own mechanism, not exec-on-frozen-fs."""
import fcntl, os, sys, time

FIFREEZE = 0xC0045877
FITHAW = 0xC0045878
seq = "%s"
hold = float(sys.argv[1]) if len(sys.argv) > 1 else 4.0
marker = sys.argv[2] if len(sys.argv) > 2 else "SPIKE"

os.sync()
fd = os.open("/", os.O_RDONLY)
fcntl.ioctl(fd, FIFREEZE, 0)
count = 0
try:
    with open(seq) as handle:
        for _ in handle:
            count += 1
except OSError as error:
    print("COUNT-ERROR %%s" %% error, flush=True)
print("%%s-FROZEN count=%%d" %% (marker, count), flush=True)
time.sleep(hold)
fcntl.ioctl(fd, FITHAW, 0)
print("%%s-THAWED" %% marker, flush=True)
''' % SEQ

FREEZE_ONLY_PY = '''#!/usr/bin/env python3
"""Freeze the root fs and exit; the thaw comes from elsewhere."""
import fcntl, os, sys
FIFREEZE = 0xC0045877
marker = sys.argv[1] if len(sys.argv) > 1 else "SPIKE"
os.sync()
fd = os.open("/", os.O_RDONLY)
fcntl.ioctl(fd, FIFREEZE, 0)
print("%s-FROZEN" % marker, flush=True)
'''

THAW_PY = '''#!/usr/bin/env python3
"""One-shot FITHAW, run by a systemd transient timer."""
import fcntl, os
fd = os.open("/", os.O_RDONLY)
fcntl.ioctl(fd, 0xC0045878, 0)
print("thawed", flush=True)
'''

FSFREEZE_SH = """#!/bin/bash
# The design's literal recipe: sync + fsfreeze -f /, wait with a bash builtin,
# then fsfreeze -u / (which execs a binary from the frozen filesystem).
set -u
marker="$1"
fsfreeze -f /
printf '%s-FROZEN\\n' "$marker"
read -t 6 -r _
fsfreeze -u /
printf '%s-THAWED\\n' "$marker"
"""

SYSTEMD_RUN_SH = """#!/bin/bash
# Try a transient systemd timer as the thaw mechanism.
set -u
marker="$1"
systemd-run --unit="spike-thaw-$marker" --on-active=4 /usr/sbin/fsfreeze -u / || exit 9
fsfreeze -f /
echo "%s-FROZEN" | tee /dev/console >/dev/null
read -t 10 -r _
echo "%s-THAWED" | tee /dev/console >/dev/null
""" % ("$marker", "$marker")


# ---------------------------------------------------------------------------
# Helpers shared by the experiments


def save_results(name: str, payload) -> str:
    path = os.path.join(ROOT, "results", name + ".json")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as handle:
        json.dump(payload, handle, indent=2, sort_keys=True)
    return path


def stuck_process(em: "Emulator") -> dict:
    """A guest service that ignores SIGTERM, so a graceful stop cannot finish."""
    em.ssh("systemctl reset-failed spike-stuck 2>/dev/null || true")
    result = em.ssh(
        "sudo systemd-run --unit=spike-stuck --property=Type=simple "
        "/bin/bash -c 'trap \"\" TERM INT HUP; while :; do sleep 30; done'",
        timeout=30,
    )
    check = em.ssh("systemctl is-active spike-stuck", timeout=30)
    return {
        "run_rc": result.returncode,
        "run_out": (result.stdout + result.stderr).strip(),
        "active": check.stdout.strip(),
    }


def seq_count(em: "Emulator") -> int:
    result = em.ssh(f"wc -l < {SEQ}", timeout=30)
    try:
        return int(result.stdout.strip())
    except ValueError:
        return -1


def wait_ready_and_ssh(state_dir: str, key: str, timeout: float = 180) -> dict:
    control = os.path.join(state_dir, "control")
    started = now()
    ok, elapsed = wait_for(
        lambda: os.path.exists(os.path.join(control, "ready"))
        and os.path.exists(os.path.join(control, "ip.txt")),
        timeout,
    )
    if not ok:
        raise RuntimeError(f"{state_dir}: guest never wrote ready")
    with open(os.path.join(control, "ip.txt")) as handle:
        ip = handle.read().strip()
    ssh_started = now()

    try:
        with open(os.path.join(control, "host_ed25519.pub")) as handle:
            wanted = handle.read().split()[1]
    except (OSError, IndexError):
        wanted = ""

    def matches(candidate: str) -> bool:
        try:
            result = subprocess.run(
                ["ssh-keyscan", "-T", "1", "-t", "ed25519", candidate],
                capture_output=True, text=True, timeout=4)
        except subprocess.TimeoutExpired:
            return False
        return any(len(line.split()) >= 3 and line.split()[2] == wanted
                   for line in result.stdout.splitlines())

    deadline = now() + timeout
    while not matches(ip) and now() < deadline:
        for index in range(2, 61):
            candidate = f"192.168.64.{index}"
            if candidate != ip and matches(candidate):
                ip = candidate
                break
        else:
            time.sleep(0.5)
    ok, _ = wait_for(
        lambda: subprocess.run(ssh_args(key, ip) + ["true"],
                               capture_output=True).returncode == 0,
        timeout, 0.3,
    )
    if not ok:
        raise RuntimeError(f"{state_dir}: no SSH at {ip}")
    return {
        "ip": ip,
        "helper_to_ready_ms": round(elapsed * 1000, 1),
        "ready_to_ssh_ms": round((now() - ssh_started) * 1000, 1),
        "helper_to_ssh_ms": round((now() - started) * 1000, 1),
    }


class LineStream:
    """Non-blocking line reader for an ssh child process."""

    def __init__(self, proc: subprocess.Popen):
        self.proc = proc
        self.queue: queue.Queue = queue.Queue()
        self.lines: list[str] = []
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        assert self.proc.stdout
        for raw in self.proc.stdout:
            line = raw.rstrip("\n")
            self.lines.append(line)
            self.queue.put(line)
        self.queue.put(None)

    def wait_line(self, needle: str, timeout: float):
        started = now()
        while now() - started < timeout:
            try:
                line = self.queue.get(timeout=timeout - (now() - started))
            except queue.Empty:
                break
            if line is None:
                return False, now() - started, None
            if needle in line:
                return True, now() - started, line
        return False, now() - started, None


# ---------------------------------------------------------------------------
# S6: checkpoint


def setup_guest(em: "Emulator") -> dict:
    em.upload(WORK + "/writer.sh", WRITER_SH)
    em.upload(WORK + "/tree.sh", TREE_SH)
    em.upload(WORK + "/freeze.py", FREEZE_PY)
    em.upload(WORK + "/fsfreeze.sh", FSFREEZE_SH)
    em.upload(WORK + "/systemd_run.sh", SYSTEMD_RUN_SH)
    em.upload(WORK + "/freeze_only.py", FREEZE_ONLY_PY)
    em.upload(WORK + "/thaw.py", THAW_PY)
    # The churn services run as root, so their directories belong to root.
    em.ssh(f"sudo mkdir -p {WORK} && sudo rm -rf {WORK}/tree {WORK}/copy {SEQ} "
           f"{AFTER} {WORK}/after-* {WORK}/before-ckpt && "
           f"sudo mkdir -p {WORK}/tree && sudo chown -R {os.getuid()}:{os.getgid()} "
           f"{WORK}", check=True)
    em.ssh(f"cd {WORK} && for i in $(seq 1 32); do head -c 4194304 "
           f"/dev/urandom > tree/f$i.bin; done", timeout=300, check=True)
    em.ssh(f"echo before-checkpoint | sudo tee {WORK}/before-ckpt >/dev/null",
           check=True)
    probe = em.ssh(
        "python3 -c 'print(1)'; command -v fsfreeze; command -v systemd-run; "
        "sync -d /etc/hostname && echo sync-d-ok; "
        "grep ' / ' /proc/mounts | head -1; date +%s.%N", timeout=30)
    return {"probe": probe.stdout.strip()}


def start_churn(em: "Emulator") -> None:
    # Transient systemd services survive the SSH session (a background `&`
    # process keeps sshd's channel open and hangs the caller).
    em.ssh("sudo systemctl reset-failed spike-writer spike-tree 2>/dev/null || true",
           timeout=20)
    em.ssh(f"sudo systemd-run --unit=spike-writer --property=Type=simple "
           f"/bin/bash {WORK}/writer.sh", timeout=30)
    em.ssh(f"sudo systemd-run --unit=spike-tree --property=Type=simple "
           f"/bin/bash {WORK}/tree.sh", timeout=30)
    time.sleep(2.0)


def stop_churn(em: "Emulator") -> None:
    em.ssh("sudo systemctl stop spike-writer spike-tree 2>/dev/null || true",
           timeout=30)


def checkpoint_freeze_ioctl(em: "Emulator", rep: int, clone_path: str) -> dict:
    """Freeze with FIFREEZE (no exec after the freeze), pause, clone, resume."""
    marker = f"SPIKE{rep}"
    n_pre = seq_count(em)
    baseline = em.ssh("true")
    proc = em.popen_ssh(f"sudo python3 {WORK}/freeze.py 2 {marker}")
    stream = LineStream(proc)
    started = now()
    ok, elapsed, line = stream.wait_line(marker + "-FROZEN", 30)
    if not ok:
        raise RuntimeError(f"freeze never reported FROZEN: {stream.lines}")
    frozen_at = now()
    count_at_freeze = int(re.search(r"count=(\d+)", line).group(1))
    t0 = now()
    pause = em.control("pause")
    if not pause.get("ok"):
        raise RuntimeError(f"pause failed: {pause}")
    t_pause_done = now()
    clone_ms = apfs_clone(em.disk, clone_path)
    t_clone_done = now()
    resume = em.control("resume")
    if not resume.get("ok"):
        raise RuntimeError(f"resume failed: {resume}")
    t_resume_done = now()
    thawed, thaw_elapsed, _ = stream.wait_line(marker + "-THAWED", 30)
    thaw_at = now()
    rc = proc.wait(timeout=30)
    n_post = seq_count(em)
    witness = after_path(rep)
    em.ssh(f"echo after-{rep} > {witness}", timeout=30)
    return {
        "mode": "freeze-ioctl", "rep": rep, "after_path": witness,
        "n_pre": n_pre, "count_at_freeze": count_at_freeze, "n_post": n_post,
        "freeze_ms": round((frozen_at - started) * 1000, 1),
        "pause_ms": pause.get("ms"), "resume_ms": resume.get("ms"),
        "clone_ms": clone_ms,
        "paused_ms": resume.get("paused_ms"),
        "unresponsive_ms": round((t_resume_done - t0) * 1000, 1),
        "frozen_total_ms": round((thaw_at - frozen_at) * 1000, 1),
        "resume_to_thaw_ms": round((thaw_at - t_resume_done) * 1000, 1),
        "thawed_seen": thawed,
        "thaw_wait_ms": round(thaw_elapsed * 1000, 1),
        "ssh_rc": rc,
        "clone_path": clone_path,
        "ssh_baseline_ms": None,
    }


def checkpoint_freeze_fsfreeze(em: "Emulator", rep: int, clone_path: str) -> dict:
    """The literal recipe: `fsfreeze -f / && sleep && fsfreeze -u /` over SSH."""
    marker = f"FS{rep}"
    n_pre = seq_count(em)
    proc = em.popen_ssh(f"sudo bash {WORK}/fsfreeze.sh {marker}")
    stream = LineStream(proc)
    started = now()
    ok, freeze_elapsed, _ = stream.wait_line(marker + "-FROZEN", 30)
    if not ok:
        error = proc.stderr.read() if proc.poll() is not None else ""
        proc.kill()
        raise RuntimeError(f"fsfreeze never reported FROZEN: {stream.lines} {error}")
    frozen_at = now()
    t0 = now()
    pause = em.control("pause")
    if not pause.get("ok"):
        raise RuntimeError(f"pause failed: {pause}")
    clone_ms = apfs_clone(em.disk, clone_path)
    resume = em.control("resume")
    if not resume.get("ok"):
        raise RuntimeError(f"resume failed: {resume}")
    t_resume_done = now()
    thawed, thaw_wait, _ = stream.wait_line(marker + "-THAWED", 25)
    thaw_at = now()
    rc = None
    if thawed:
        try:
            rc = proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            proc.kill()
    else:
        proc.kill()
    witness = after_path(rep)
    n_post = seq_count(em)
    em.ssh(f"echo after-{rep} > {witness}", timeout=30)
    return {
        "mode": "freeze-fsfreeze", "rep": rep, "after_path": witness,
        "n_pre": n_pre, "n_post": n_post,
        "freeze_ms": round((frozen_at - started) * 1000, 1),
        "pause_ms": pause.get("ms"), "resume_ms": resume.get("ms"),
        "clone_ms": clone_ms,
        "paused_ms": resume.get("paused_ms"),
        "unresponsive_ms": round((t_resume_done - t0) * 1000, 1),
        "frozen_total_ms": round((thaw_at - frozen_at) * 1000, 1),
        "resume_to_thaw_ms": round((thaw_at - t_resume_done) * 1000, 1),
        "thawed_seen": thawed,
        "ssh_rc": rc,
        "clone_path": clone_path,
        "wedged": not thawed,
    }


def checkpoint_sync(em: "Emulator", rep: int, clone_path: str) -> dict:
    """Control: sync only, no freeze."""
    marker = f"SY{rep}"
    n_pre = seq_count(em)
    offset = em.serial_size()
    proc = em.popen_ssh(f"sync; echo {marker}-SYNCED")
    stream = LineStream(proc)
    ok, sync_elapsed, _ = stream.wait_line(marker + "-SYNCED", 20)
    if not ok:
        error = proc.stderr.read() if proc.poll() is not None else ""
        proc.kill()
        raise RuntimeError(f"sync never reported: {error}")
    t0 = now()
    pause = em.control("pause")
    if not pause.get("ok"):
        raise RuntimeError(f"pause failed: {pause}")
    clone_ms = apfs_clone(em.disk, clone_path)
    resume = em.control("resume")
    if not resume.get("ok"):
        raise RuntimeError(f"resume failed: {resume}")
    t_resume_done = now()
    rc = proc.wait(timeout=30)
    n_post = seq_count(em)
    witness = after_path(rep)
    em.ssh(f"echo after-{rep} > {witness}", timeout=30)
    return {
        "mode": "sync", "rep": rep, "after_path": witness,
        "n_pre": n_pre, "n_post": n_post,
        "freeze_ms": round(sync_elapsed * 1000, 1),
        "pause_ms": pause.get("ms"), "resume_ms": resume.get("ms"),
        "clone_ms": clone_ms,
        "paused_ms": resume.get("paused_ms"),
        "unresponsive_ms": round((t_resume_done - t0) * 1000, 1),
        "ssh_rc": rc,
        "clone_path": clone_path,
    }


def checkpoint_shutdown(em: "Emulator", rep: int, clone_path: str) -> dict:
    """Control: normal shutdown, clone the clean disk, boot again."""
    n_pre = seq_count(em)
    t0 = now()
    exit_info = em.close()
    shutdown_ms = round((now() - t0) * 1000, 1)
    state = em.read_state()
    t1 = now()
    clone_ms = apfs_clone(em.disk, clone_path)
    em.start()
    boot = dict(em.timings)
    total_ms = round((now() - t0) * 1000, 1)
    n_after_boot = seq_count(em)
    return {
        "mode": "shutdown", "rep": rep,
        "n_pre": n_pre, "n_after_boot": n_after_boot,
        "shutdown_ms": shutdown_ms,
        "shutdown_graceful": state.get("shutdown_graceful"),
        "helper_reported_shutdown_ms": state.get("shutdown_ms"),
        "clone_ms": clone_ms,
        "shutdown_to_clone_ms": round((t1 - t0) * 1000, 1),
        "boot_ms": boot.get("helper_to_ssh_ms"),
        "total_ms": total_ms,
        "helper_rc": exit_info.get("rc"),
        "clone_path": clone_path,
    }


def verify_clone(row: dict, name: str) -> dict:
    """fsck the clone and check the numbered log + the after-checkpoint marker."""
    clone = row["clone_path"]
    if not os.path.exists(clone):
        row["verify"] = {"error": "no clone (checkpoint failed)"}
        return row
    report = fsck(clone, label=name)
    report["bytes"] = os.path.getsize(clone)
    replay = clone + ".replay2"
    subprocess.run(["/bin/cp", "-c", clone, replay], check=True)
    # Read the numbered log from the *journal-replayed* copy: that is what a
    # boot of the clone would see.
    preen = docker([replay, "e2fsck", "-pf", "/d.img"])
    report["readback_preen_rc"] = preen.returncode
    text = debugfs_cat(replay, SEQ)
    seq = validate_seq(text)
    after_stat = docker([replay, "debugfs", "-R",
                         f"stat {row.get('after_path', AFTER)}", "/d.img"])
    after_text = after_stat.stdout + after_stat.stderr
    seq["after_ckpt_present"] = "File not found" not in after_text
    before_stat = docker([replay, "debugfs", "-R", f"stat {WORK}/before-ckpt", "/d.img"])
    seq["before_ckpt_present"] = "File not found" not in (
        before_stat.stdout + before_stat.stderr)
    os.unlink(replay)

    expect_exact = row.get("count_at_freeze")
    if expect_exact is not None:
        seq["matches_freeze_count"] = (seq["last_seq"] == expect_exact)
    if row.get("n_pre") is not None:
        seq["no_lost_fsynced_line"] = seq["last_seq"] >= row["n_pre"]
    if row.get("n_post") is not None:
        seq["not_beyond_resume"] = seq["last_seq"] <= row["n_post"]
    row["verify"] = report
    row["seq"] = seq
    return row


# ---------------------------------------------------------------------------
# S6 orchestration


def repair_disk(image: str) -> dict:
    """Replay the journal / fix the real disk offline (no copy)."""
    preen = docker([image, "e2fsck", "-pf", "/d.img"])
    check = docker([image, "e2fsck", "-fn", "/d.img"])
    return {
        "preen_rc": preen.returncode,
        "preen_out": (preen.stdout + preen.stderr).strip(),
        "after_rc": check.returncode,
        "after_out": (check.stdout + check.stderr).strip(),
    }


def ensure_booted(em: "Emulator", churn: bool = True) -> None:
    if em.proc is None or em.proc.poll() is not None:
        em.start()
    if churn:
        running = em.ssh("systemctl is-active spike-writer")
        if running.stdout.strip() != "active":
            start_churn(em)


def experiment_ssh_during_pause(em: "Emulator", pause_s: float = 3.0) -> dict:
    proc = em.popen_ssh(
        "for i in 1 2 3 4 5 6 7 8; do date +%s.%N; sleep 1; done")
    stream = LineStream(proc)
    arrivals, values = [], []
    for _ in range(2):
        line = stream.queue.get(timeout=20)
        arrivals.append(now())
        values.append(line)
    pause = em.control("pause")
    time.sleep(pause_s)
    during = stream.queue.qsize()
    resume = em.control("resume")
    for _ in range(6):
        try:
            line = stream.queue.get(timeout=30)
        except queue.Empty:
            break
        if line is None:
            break
        arrivals.append(now())
        values.append(line)
    rc = proc.wait(timeout=30)
    gaps = [round((b - a) * 1000, 1) for a, b in zip(arrivals, arrivals[1:])]
    return {
        "pause_s": pause_s,
        "pause_ms": pause.get("ms"),
        "resume_ms": resume.get("ms"),
        "lines": len(values),
        "ssh_rc": rc,
        "max_gap_ms": max(gaps) if gaps else None,
        "gaps_ms": gaps,
        "survived": rc == 0 and len(values) == 8,
    }


def experiment_clock(em: "Emulator", pause_s: float = 30.0) -> dict:
    def guest_clock():
        result = em.ssh("date +%s.%N")
        host = time.time()
        return float(result.stdout.strip()), host

    guest_before, host_before = guest_clock()
    pause = em.control("pause")
    time.sleep(pause_s)
    resume = em.control("resume")
    guest_after, host_after = guest_clock()
    time.sleep(5)
    guest_5, host_5 = guest_clock()
    time.sleep(25)
    guest_30, host_30 = guest_clock()
    ntp = em.ssh(
        "systemctl is-active systemd-timesyncd 2>/dev/null; "
        "command -v timedatectl >/dev/null && timedatectl show -p NTPSynchronized "
        "--value 2>/dev/null; grep -h '^NTP=' /etc/systemd/timesyncd.conf 2>/dev/null; "
        "pgrep -a chronyd ntpd 2>/dev/null; true", timeout=30).stdout.strip()
    return {
        "pause_s": pause_s,
        "pause_ms": pause.get("ms"),
        "resume_ms": resume.get("ms"),
        "guest_minus_host_before_ms": round((guest_before - host_before) * 1000, 1),
        "guest_minus_host_after_ms": round((guest_after - host_after) * 1000, 1),
        "guest_minus_host_5s_ms": round((guest_5 - host_5) * 1000, 1),
        "guest_minus_host_30s_ms": round((guest_30 - host_30) * 1000, 1),
        "ntp": ntp,
    }


def experiment_restore(em: "Emulator", clone_path: str, count_at_freeze: int,
                       rep: int) -> dict:
    """Replace the VM disk with the checkpoint clone and measure the boot."""
    n_before = seq_count(em)
    em.close()
    original = em.disk + ".pre-restore"
    if os.path.exists(original):
        os.unlink(original)
    os.replace(em.disk, original)
    apfs_clone(clone_path, em.disk)
    started = now()
    em.start()
    restore_ms = round((now() - started) * 1000, 1)
    n_restored = seq_count(em)
    after_present = em.ssh(
        f"test -e {after_path(rep)} && echo yes || echo no").stdout.strip()
    later_present = em.ssh(
        f"test -e {AFTER} && echo yes || echo no").stdout.strip()
    before_present = em.ssh(
        f"test -e {WORK}/before-ckpt && echo yes || echo no").stdout.strip()
    ssh_works = em.ssh("echo ok").stdout.strip()
    row = {
        "rep": rep,
        "checkpoint_count_at_freeze": count_at_freeze,
        "n_before_restore": n_before,
        "n_restored": n_restored,
        "after_ckpt_present": after_present,
        "older_after_ckpt_present": later_present,
        "before_ckpt_present": before_present,
        "ssh": ssh_works,
        "restore_ms": restore_ms,
        "boot": dict(em.timings),
        "clone_path": clone_path,
    }
    # Put the original disk back so later experiments keep their history.
    em.close()
    os.unlink(em.disk)
    os.replace(original, em.disk)
    em.start()
    row["recovered_original_boot_ms"] = dict(em.timings).get("helper_to_ssh_ms")
    return row


def run_s6(reps: int) -> dict:
    em = Emulator("s6", shutdown_timeout=20, capture_stdout=True)
    em.start()
    results: dict = {"checkpoints": [], "shutdown": [], "a1_fsfreeze": [],
                     "a2_systemd_run": [], "notes": []}
    results["boot"] = dict(em.timings)
    results["guest"] = setup_guest(em)
    baseline = []
    for _ in range(3):
        started = now()
        em.ssh("true")
        baseline.append(round((now() - started) * 1000, 1))
    results["ssh_baseline_ms"] = summary(baseline)
    start_churn(em)

    for rep in range(1, reps + 1):
        for function, tag in ((checkpoint_freeze_ioctl, "freeze"),
                              (checkpoint_sync, "sync")):
            clone = os.path.join(ROOT, "clones", f"{tag}-{rep}.img")
            os.makedirs(os.path.dirname(clone), exist_ok=True)
            try:
                row = function(em, rep, clone)
                row = verify_clone(row, f"{tag}-{rep}")
                results["checkpoints"].append(row)
                log(f"{tag} rep {rep}: clone={row.get('clone_ms')}ms "
                    f"unresponsive={row.get('unresponsive_ms')}ms "
                    f"fsck={row['verify'].get('first_rc')} "
                    f"replay={row['verify'].get('needed_recovery')} "
                    f"seq={row['seq'].get('last_seq')}/"
                    f"{row.get('count_at_freeze', '?')} "
                    f"after={row['seq'].get('after_ckpt_present')}")
            except Exception as error:  # keep going: a wedged guest is data
                log(f"{tag} rep {rep} FAILED: {error}")
                results["checkpoints"].append(
                    {"mode": tag, "rep": rep, "error": str(error),
                     "traceback": traceback.format_exc()})
                ensure_booted(em)
            finally:
                if os.path.exists(clone) and tag != "freeze":
                    os.unlink(clone)
        # keep the first freeze clone for the restore experiment

    # (a1) the literal recipe from the task: `fsfreeze -f /`, wait in bash,
    # `fsfreeze -u /` (which execs a binary from the frozen filesystem).
    for rep in range(1, 3):
        clone = os.path.join(ROOT, "clones", f"fsfreeze-{rep}.img")
        try:
            row = checkpoint_freeze_fsfreeze(em, rep, clone)
            row = verify_clone(row, f"fsfreeze-{rep}")
            results["a1_fsfreeze"].append(row)
            log(f"fsfreeze rep {rep}: frozen={row.get('frozen_total_ms')}ms "
                f"thawed={row.get('thawed_seen')} fsck={row['verify'].get('first_rc')}")
        except Exception as error:
            log(f"fsfreeze rep {rep} FAILED: {error}")
            results["a1_fsfreeze"].append(
                {"rep": rep, "error": str(error), "traceback": traceback.format_exc()})
            ensure_booted(em)
        finally:
            if os.path.exists(clone):
                os.unlink(clone)
        if results["a1_fsfreeze"][-1].get("wedged"):
            results["notes"].append({"after": "a1", "rep": rep,
                                     "repair": repair_disk(em.disk)})
            em.kill9()
            em.start()
        ensure_booted(em)

    # (a2) a transient systemd timer as the thaw mechanism (needs a thaw binary;
    # the image has no fsfreeze, so use a python FITHAW one-shot).
    for rep in range(1, 3):
        clone = os.path.join(ROOT, "clones", f"systemdrun-{rep}.img")
        marker = f"SR{rep}"
        try:
            em.ssh(f"sudo systemctl reset-failed spike-thaw-{marker} 2>/dev/null || true")
            scheduled = em.ssh(
                f"sudo systemd-run --unit=spike-thaw-{marker} --on-active=4 "
                f"/usr/bin/python3 {WORK}/thaw.py", timeout=30)
            offset = em.serial_size()
            proc = em.popen_ssh(f"sudo python3 {WORK}/freeze_only.py {marker}")
            stream = LineStream(proc)
            ok, freeze_elapsed, line = stream.wait_line(marker + "-FROZEN", 30)
            if not ok:
                raise RuntimeError(
                    f"could not freeze: {scheduled.stdout} {stream.lines}")
            t0 = now()
            pause = em.control("pause")
            clone_ms = apfs_clone(em.disk, clone)
            resume = em.control("resume")
            t_resume_done = now()
            thawed = False
            try:
                proc.wait(timeout=25)
                thawed = True
            except subprocess.TimeoutExpired:
                proc.kill()
            thaw_at = now()
            row = {
                "rep": rep,
                "timer": (scheduled.stdout + scheduled.stderr).strip(),
                "freeze_ms": round(freeze_elapsed * 1000, 1),
                "pause_ms": pause.get("ms"), "resume_ms": resume.get("ms"),
                "clone_ms": clone_ms, "paused_ms": resume.get("paused_ms"),
                "unresponsive_ms": round((t_resume_done - t0) * 1000, 1),
                "thawed_seen": thawed,
                "resume_to_thaw_ms": round((thaw_at - t_resume_done) * 1000, 1),
                "clone_path": clone,
            }
            if thawed:
                row = verify_clone(row, f"systemdrun-{rep}")
            else:
                row["wedged"] = True
                row["repair"] = repair_disk(em.disk)
                em.kill9()
                em.start()
            results["a2_systemd_run"].append(row)
            log(f"systemd-run rep {rep}: thawed={thawed} "
                f"resume_to_thaw={row.get('resume_to_thaw_ms')}ms")
        except Exception as error:
            log(f"systemd-run rep {rep} FAILED: {error}")
            results["a2_systemd_run"].append({"rep": rep, "error": str(error)})
            ensure_booted(em)
        finally:
            if os.path.exists(clone):
                os.unlink(clone)

    # (g) SSH behaviour during pause + guest clock across a long pause
    ensure_booted(em)
    results["ssh_during_pause"] = experiment_ssh_during_pause(em, 3.0)
    log(f"ssh during pause: {results['ssh_during_pause']}")
    results["clock"] = experiment_clock(em, 30.0)
    log(f"clock: {results['clock']}")

    # (c) shutdown -> clone -> boot, timed end to end
    ensure_booted(em, churn=False)
    for rep in range(1, reps + 1):
        clone = os.path.join(ROOT, "clones", f"shutdown-{rep}.img")
        try:
            row = checkpoint_shutdown(em, rep, clone)
            row = verify_clone(row, f"shutdown-{rep}")
            results["shutdown"].append(row)
            log(f"shutdown rep {rep}: shutdown={row['shutdown_ms']}ms "
                f"boot={row['boot_ms']}ms total={row['total_ms']}ms "
                f"fsck={row['verify'].get('first_rc')}")
        except Exception as error:
            log(f"shutdown rep {rep} FAILED: {error}")
            results["shutdown"].append({"rep": rep, "error": str(error)})
        finally:
            if os.path.exists(clone):
                os.unlink(clone)

    # (f) restore from a freeze checkpoint
    freeze_rows = [row for row in results["checkpoints"]
                   if row.get("mode") == "freeze-ioctl" and row.get("clone_path")
                   and os.path.exists(row["clone_path"])]
    if freeze_rows:
        chosen = freeze_rows[0]
        try:
            results["restore"] = experiment_restore(
                em, chosen["clone_path"], chosen["count_at_freeze"], chosen["rep"])
            log(f"restore: {results['restore'].get('restore_ms')}ms, "
                f"seq {results['restore'].get('n_restored')} "
                f"after={results['restore'].get('after_ckpt_present')}")
        except Exception as error:
            results["restore"] = {"error": str(error),
                                  "traceback": traceback.format_exc()}
    else:
        results["restore"] = {"error": "no freeze clone available"}

    em.close()
    return results


# ---------------------------------------------------------------------------
# S10: parent death and teardown


def helper_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def process_list(pattern: str = "sysemble-vm") -> str:
    result = subprocess.run(["pgrep", "-fl", pattern], capture_output=True, text=True)
    return result.stdout.strip()


def shutdown_evidence(text: str) -> dict:
    patterns = {
        "systemd_shutdown": r"systemd-shutdown",
        "power_down": r"reboot: Power down|Powering off|Power down",
        "reached_poweroff": r"Reached target.*(Power|Shutdown)",
        "stopping_units": r"Stopping .*\.service",
        "ssh_stopped": r"Stopped target.*(Multi-User|Network|Remote)",
        "acpi": r"ACPI|power button",
    }
    return {name: bool(re.search(pattern, text, re.I | re.M))
            for name, pattern in patterns.items()}


def state_dir_listing(state_dir: str) -> list:
    found = []
    for base, dirs, files in os.walk(state_dir):
        for name in sorted(files):
            path = os.path.join(base, name)
            try:
                size = os.path.getsize(path)
            except OSError:
                size = -1
            found.append({
                "path": os.path.relpath(path, state_dir),
                "bytes": size,
            })
    return found


def wait_helper_gone(pid: int, timeout: float):
    started = now()
    while now() - started < timeout:
        if not helper_alive(pid):
            return True, round((now() - started) * 1000, 1)
        time.sleep(0.01)
    return False, round((now() - started) * 1000, 1)


def run_parent_case(name: str, stop_mode: str, stuck: bool,
                    shutdown_timeout: int = 20) -> dict:
    state_name = f"s10-{name}"
    em = Emulator(state_name, shutdown_timeout=shutdown_timeout,
                  capture_stdout=False)
    em.prepare()
    exit_marker = os.path.join(em.state_dir, "parent.exit")
    parent_json = os.path.join(em.state_dir, "parent.json")
    for path in (exit_marker, parent_json):
        if os.path.exists(path):
            os.unlink(path)
    parent_log = open(os.path.join(em.state_dir, "parent.log"), "wb")
    parent = subprocess.Popen(
        [sys.executable, os.path.abspath(__file__), "parent",
         "--name", state_name,
         "--shutdown-timeout", str(shutdown_timeout),
         "--exit-marker", exit_marker],
        stdout=parent_log, stderr=parent_log,
    )
    ok, _ = wait_for(lambda: os.path.exists(parent_json), 30, 0.01)
    if not ok:
        raise RuntimeError("parent never wrote parent.json")
    with open(parent_json) as handle:
        helper_pid = json.load(handle)["helper_pid"]
    info = wait_ready_and_ssh(em.state_dir, em.key)
    em.ip = info["ip"]
    stuck_info = stuck_process(em) if stuck else None
    before = {
        "state": em.read_state(),
        "helper_pid": helper_pid,
        "serial_bytes": em.serial_size(),
    }

    # The moment of "parent gone": exit the parent normally, or kill -9 it.
    t0 = now()
    if stop_mode == "normal":
        with open(exit_marker, "w") as handle:
            handle.write("exit\n")
        parent_rc = parent.wait(timeout=30)
        parent_exit_ms = round((now() - t0) * 1000, 1)
    else:
        os.kill(parent.pid, signal.SIGKILL)
        parent_rc = parent.wait(timeout=30)
        parent_exit_ms = round((now() - t0) * 1000, 1)

    helper_ok, helper_gone_ms = wait_helper_gone(helper_pid, 180)
    final_state = em.read_state()
    serial = em.serial_text()[before["serial_bytes"]:]
    evidence = shutdown_evidence(em.serial_text())
    still_ours = [line for line in process_list().splitlines()
                  if state_name in line]
    row = {
        "case": name,
        "stop_mode": stop_mode,
        "stuck": stuck,
        "shutdown_timeout_s": shutdown_timeout,
        "helper_pid": helper_pid,
        "parent_exit_ms": parent_exit_ms,
        "parent_rc": parent_rc,
        "helper_gone": helper_ok,
        "helper_exit_ms": helper_gone_ms,
        "state_before": before["state"],
        "state_after": final_state,
        "shutdown_graceful": final_state.get("shutdown_graceful"),
        "helper_reported_shutdown_ms": final_state.get("shutdown_ms"),
        "stop_reason": final_state.get("stop_reason"),
        "serial_shutdown": evidence,
        "serial_bytes_this_run": len(serial),
        "serial_tail": "\n".join(
            [line for line in em.serial_text().splitlines()
             if re.search(r"systemd|power|shutdown|Shutdown", line, re.I)][-12:]),
        "helper_still_listed": still_ours,
        "state_dir_files": state_dir_listing(em.state_dir),
        "boot": dict(em.timings),
        "stuck_info": stuck_info,
        "ip": em.ip,
    }
    return row


def run_kill_helper() -> dict:
    """k: kill -9 the helper itself; the VM must die with it."""
    em = Emulator("s10-k", shutdown_timeout=20, capture_stdout=False)
    em.start()
    em.ssh(f"echo k > {WORK}/k-file; sync", check=True)
    pid = em.pid
    ip = em.ip
    os.kill(pid, signal.SIGKILL)
    em.proc.wait(timeout=10)
    gone_ok, gone_ms = wait_helper_gone(pid, 10)
    ssh_alive = subprocess.run(
        ["nc", "-z", "-w", "2", ip, "22"], capture_output=True).returncode == 0
    leftovers = state_dir_listing(em.state_dir)
    state_after_kill = em.read_state()
    disk_fsck = fsck(em.disk, label="s10-k-killed")
    # Restart on the same (dirty) disk: does the stale state get replaced?
    restart_error = None
    try:
        em.start()
        restarted = {"boot": dict(em.timings), "state": em.read_state(),
                     "ready_marker_removed_then_rewritten":
                         os.path.exists(os.path.join(em.control_dir, "ready"))}
        em.close()
    except Exception as error:
        restart_error = str(error)
        restarted = {}
        em.kill9()
    return {
        "helper_pid": pid,
        "helper_gone": gone_ok,
        "helper_gone_ms": gone_ms,
        "vm_process_gone": not helper_alive(pid),
        "ssh_unreachable_after_kill": not ssh_alive,
        "state_after_kill": state_after_kill,
        "leftovers": leftovers,
        "disk_after_kill": disk_fsck,
        "restart": restarted,
        "restart_error": restart_error,
        "our_processes": [line for line in process_list().splitlines()
                          if "s10-k" in line],
    }


def run_s10() -> dict:
    results = {"cases": [], "kill_helper": {}, "disk_after_shutdown": {},
               "processes_globally": process_list()}
    for name, mode, stuck, timeout in (
        ("h1", "normal", False, 20),
        ("h2", "normal", False, 20),
        ("i1", "kill9", False, 20),
        ("j1", "normal", True, 20),
    ):
        log(f"S10 case {name} ({mode}, stuck={stuck}, N={timeout})")
        try:
            row = run_parent_case(name, mode, stuck, timeout)
            results["cases"].append(row)
            log(f"  helper gone={row['helper_gone']} after {row['helper_exit_ms']}ms; "
                f"graceful={row['shutdown_graceful']} "
                f"state={row['state_after'].get('state')}")
        except Exception as error:
            log(f"  FAILED: {error}")
            results["cases"].append(
                {"case": name, "error": str(error),
                 "traceback": traceback.format_exc()})

    # l: the disk of a gracefully shut down guest must be clean.
    for name in ("h1", "h2", "i1", "j1"):
        state_dir = os.path.join(ROOT, "state", f"s10-{name}")
        disk = os.path.join(state_dir, "vm-disk.img")
        if os.path.exists(disk):
            results["disk_after_shutdown"][name] = fsck(disk, label=f"after-{name}")

    log("S10 case k (kill -9 the helper)")
    try:
        results["kill_helper"] = run_kill_helper()
    except Exception as error:
        results["kill_helper"] = {"error": str(error),
                                  "traceback": traceback.format_exc()}
    results["processes_globally_after"] = process_list()
    return results


# ---------------------------------------------------------------------------
# subcommands


def cmd_preflight(_args) -> int:
    em = Emulator("preflight", shutdown_timeout=20, capture_stdout=True)
    em.start()
    info = {"boot": dict(em.timings)}
    info["guest_tools"] = em.ssh(
        "uname -r; nproc; free -m | head -2; "
        "command -v python3; command -v fsfreeze; command -v systemd-run; "
        "command -v sync; command -v e2fsck; "
        "sync -d /etc/hostname && echo sync-d-ok || echo sync-d-missing; "
        "grep -E ' / ext4' /proc/mounts; "
        "systemctl is-active systemd-timesyncd 2>/dev/null || true; "
        "timedatectl 2>/dev/null | head -6 || true; "
        "grep -h '^NTP=' /etc/systemd/timesyncd.conf 2>/dev/null || true",
        timeout=60).stdout
    # Does pause/resume work at all on this host?
    pause = em.control("pause")
    paused_state = em.control("status")
    time.sleep(1.0)
    resume = em.control("resume")
    info["pause"] = pause
    info["status_while_paused"] = paused_state
    info["resume"] = resume
    info["ssh_after_resume"] = em.ssh("echo ok").stdout.strip()
    info["guest_clock_vs_host_ms"] = experiment_clock_offset(em)
    info["run_rc"] = em.close()
    info["state_after"] = em.read_state()
    path = save_results("preflight", info)
    print(json.dumps(info, indent=2, sort_keys=True))
    log(f"saved {path}")
    return 0


def experiment_clock_offset(em: "Emulator") -> float:
    """guest wall clock minus host wall clock, in ms (negative = guest behind)."""
    guest = float(em.ssh("date +%s.%N").stdout.strip())
    host = time.time()
    return round((guest - host) * 1000, 1)


def cmd_s6(args) -> int:
    results = run_s6(args.reps)
    path = save_results("s6", results)
    log(f"saved {path}")
    return 0


def cmd_s10(_args) -> int:
    results = run_s10()
    path = save_results("s10", results)
    log(f"saved {path}")
    return 0


def cmd_parent(args) -> int:
    """The stand-in for the App: starts the helper, holds the pipe, then exits."""
    em = Emulator(args.name, shutdown_timeout=args.shutdown_timeout,
                  capture_stdout=False)
    em.prepare()
    for stale in ("ready", "failed", "ip.txt", "host_ed25519.pub"):
        path = os.path.join(em.control_dir, stale)
        if os.path.exists(path):
            os.unlink(path)
    read_fd, write_fd = os.pipe()
    proc = subprocess.Popen(em.helper_argv(), stdin=read_fd,
                            stdout=em._stdout_log, stderr=em._stderr_log)
    os.close(read_fd)
    # write_fd stays open here and is closed by the kernel when this process
    # exits or is killed: that is the whole parent-death signal.
    with open(os.path.join(em.state_dir, "parent.json"), "w") as handle:
        json.dump({"pid": os.getpid(), "helper_pid": proc.pid}, handle)
    while not os.path.exists(args.exit_marker):
        time.sleep(0.02)
    return 0


def cmd_cleanup(_args) -> int:
    killed = []
    for line in process_list("sysemble-vm-spike").splitlines():
        pid = int(line.split()[0])
        try:
            os.kill(pid, signal.SIGKILL)
            killed.append(pid)
        except ProcessLookupError:
            pass
    shutil.rmtree(ROOT, ignore_errors=True)
    print(json.dumps({"killed": killed, "removed": ROOT}))
    return 0


def cmd_status(_args) -> int:
    print(process_list())
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("preflight")

    s6 = sub.add_parser("s6")
    s6.add_argument("--reps", type=int, default=5)

    sub.add_parser("s10")
    sub.add_parser("cleanup")
    sub.add_parser("status")

    parent = sub.add_parser("parent")
    parent.add_argument("--name", required=True)
    parent.add_argument("--shutdown-timeout", type=int, default=20)
    parent.add_argument("--exit-marker", required=True)

    args = parser.parse_args()
    handlers = {
        "preflight": cmd_preflight,
        "s6": cmd_s6,
        "s10": cmd_s10,
        "parent": cmd_parent,
        "cleanup": cmd_cleanup,
        "status": cmd_status,
    }
    return handlers[args.command](args) or 0


if __name__ == "__main__":
    sys.exit(main())
