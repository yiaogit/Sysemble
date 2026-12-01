#!/usr/bin/env python3
"""Automated part of the S11 spike experiments.

Runs the observable checks for a-j and m against the packaged .app and the
headless host. Read-only queries only (lsappinfo, proc_pidinfo, otool); no
AppleEvents, no accessibility APIs.

Usage: python3 exp/run-experiments.py [a|b|c|d|e|f|g|h|i|j|m|all]
Logs go to /tmp/sysemble-spike-s11/logs/.
"""
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASE = "/tmp/sysemble-spike-s11"
APP = f"{BASE}/S11Spike.app"
BIN = f"{APP}/Contents/MacOS/S11Spike"
HEADLESS = f"{BASE}/target/debug/s11-headless"
SOCK = f"{BASE}/run/api.sock"
RUN_DIR = f"{BASE}/run"
LOGS = f"{BASE}/logs"
PROCSTAT = os.path.join(HERE, "exp", "procstat.py")
CLIENT = os.path.join(HERE, "client", "s11-client.sh")
BUNDLE = "tech.sysemble.spike.s11"
CHILDREN = []


def log(msg=""):
    print(msg, flush=True)


def req(method, params=None, timeout=6.0):
    payload = json.dumps({"v": 1, "id": "x", "method": method, "params": params or {}})
    started = time.monotonic()
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(timeout)
    try:
        s.connect(SOCK)
        s.sendall(payload.encode() + b"\n")
        data = b""
        while not data.endswith(b"\n"):
            chunk = s.recv(65536)
            if not chunk:
                break
            data += chunk
    finally:
        s.close()
    parsed = json.loads(data.decode())
    parsed["_elapsed_ms"] = round((time.monotonic() - started) * 1000, 1)
    return parsed


def try_req(method, params=None, timeout=2.0):
    try:
        return req(method, params, timeout)
    except Exception:
        return None


def state():
    answer = try_req("state")
    return answer["result"] if answer and "result" in answer else None


def wait_ping(timeout=3.0):
    started = time.monotonic()
    while time.monotonic() - started < timeout:
        answer = try_req("ping", timeout=0.5)
        if answer and "result" in answer:
            return round((time.monotonic() - started) * 1000, 1)
        time.sleep(0.05)
    return None


def wait_ready(timeout=15.0):
    started = time.monotonic()
    while time.monotonic() - started < timeout:
        answer = try_req("ping", timeout=0.5)
        if answer and answer.get("result", {}).get("ready"):
            return round((time.monotonic() - started) * 1000, 1)
        time.sleep(0.02)
    return None


def wait_windows(count, timeout=8.0):
    """Wait until the app reports `count` live windows; returns elapsed ms."""
    started = time.monotonic()
    while time.monotonic() - started < timeout:
        st = state()
        if st and st.get("windows_open") == count:
            return round((time.monotonic() - started) * 1000, 1)
        time.sleep(0.05)
    return None


def wait_socket_gone(timeout=8.0):
    started = time.monotonic()
    while time.monotonic() - started < timeout:
        if not os.path.exists(SOCK):
            return True
        time.sleep(0.02)
    return not os.path.exists(SOCK)


def app_pid():
    answer = try_req("ping", timeout=1.0)
    return answer["result"]["pid"] if answer and "result" in answer else None


def alive(pid):
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    return True


def info():
    asn = subprocess.run(["lsappinfo", "find", f"bundleID={BUNDLE}"],
                         capture_output=True, text=True).stdout.strip()
    if not asn:
        return "(not registered)"
    body = subprocess.run(["lsappinfo", "info", "-only", "name,pid,ApplicationType", asn],
                          capture_output=True, text=True).stdout.strip()
    return f"{asn}\n{body}"


def front():
    return subprocess.run(["lsappinfo", "front"], capture_output=True, text=True).stdout.strip()


def front_name():
    asn = front()
    if not asn:
        return "(none)"
    return subprocess.run(["lsappinfo", "info", "-only", "name", asn],
                          capture_output=True, text=True).stdout.strip()


def rss(pid):
    out = subprocess.run([sys.executable, PROCSTAT, "rss", str(pid)],
                         capture_output=True, text=True)
    return int(out.stdout.strip()) if out.returncode == 0 else None


def mib(value):
    return f"{value / (1024 * 1024):.1f} MiB ({value} bytes)" if value else "?"


def launch_open(*extra):
    subprocess.run(["open", "-g", "-a", APP, *extra], check=False,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def launch_exec(*extra):
    out = open(f"{LOGS}/exec-{time.time():.0f}.log", "w")
    proc = subprocess.Popen([BIN, *extra], stdout=out, stderr=out, start_new_session=True)
    CHILDREN.append(proc)
    return proc


def reap(proc, timeout=8.0):
    """Wait for a directly spawned child; returns the exit code or None."""
    try:
        return proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        return None


def launch_open_retry(*extra, attempts=3, probe_timeout=3.0):
    """macOS 26 `open` occasionally does nothing; retry and report attempts."""
    for used in range(1, attempts + 1):
        launch_open(*extra)
        if wait_ping(probe_timeout) is not None:
            return used
    return 0


def launch_normal():
    subprocess.run(["open", "-a", APP], check=False,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def stop_app(timeout=10.0):
    """Ask the app to quit; fall back to SIGKILL."""
    answer = try_req("quit")
    if answer and answer.get("result", {}).get("refused"):
        try_req("busy.set", {"value": False})
        answer = try_req("quit")
    started = time.monotonic()
    if answer:
        while time.monotonic() - started < timeout:
            if not os.path.exists(SOCK):
                return "quit"
            time.sleep(0.02)
    pid = app_pid()
    if pid:
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass
        time.sleep(0.3)
    for child in list(CHILDREN):
        if child.poll() is not None:
            CHILDREN.remove(child)
    return "killed"


def clean_launch_state():
    stop_app()
    if os.path.exists(SOCK):
        os.remove(SOCK)
    os.makedirs(RUN_DIR, exist_ok=True)
    os.chmod(RUN_DIR, 0o700)


def wait_pid_gone(pid, timeout=8.0):
    started = time.monotonic()
    while time.monotonic() - started < timeout:
        if not alive(pid):
            return True
        time.sleep(0.02)
    return not alive(pid)


def read_launch_log():
    path = f"{RUN_DIR}/last-launch.txt"
    if not os.path.exists(path):
        return "(no launch log)"
    return open(path).read().strip()


def headless_start():
    out = open(f"{LOGS}/headless-run.log", "w")
    proc = subprocess.Popen([HEADLESS], stdout=out, stderr=out, start_new_session=True)
    ready = wait_ready(10)
    return proc, ready


def section(name):
    log()
    log(f"===== {name} =====")


def ex_a():
    section("a. normal launch")
    clean_launch_state()
    started = time.monotonic()
    launch_normal()
    ready = wait_ready(20)
    log(f"open -a S11Spike.app; socket ready after {ready} ms")
    shown = wait_windows(1, 8)
    log(f"first window visible to the host after {shown} ms (state windows_open==1)")
    log(f"launch log:\n{read_launch_log()}")
    log(f"state: {json.dumps(state(), ensure_ascii=False)}")
    log(f"ping: {json.dumps(try_req('ping'))}")
    log(f"lsappinfo:\n{info()}")
    log(f"front: {front()} ({front_name()})")
    log(f"socket: {oct(os.stat(SOCK).st_mode & 0o777)} {SOCK}")
    log(f"run dir: {oct(os.stat(RUN_DIR).st_mode & 0o777)}")
    log(f"rss: {mib(rss(app_pid()))}")


def ex_b():
    section("b. close the window, stay alive")
    pid = app_pid()
    log(f"before: pid={pid} state={json.dumps(state())}")
    log(f"window.close: {json.dumps(try_req('window.close'))}")
    closed = wait_windows(0, 5)
    log(f"windows_open==0 after {closed} ms")
    time.sleep(0.3)
    log(f"after: state={json.dumps(state())}")
    log(f"ping after close: {json.dumps(try_req('ping'))}")
    log(f"process {pid} alive: {alive(pid)}")
    log(f"lsappinfo:\n{info()}")
    log(f"socket: {os.path.exists(SOCK)}")
    log(f"rss: {mib(rss(pid))}")


def ex_c():
    section("c. activation policy accessory / regular")
    log(f"state before: {json.dumps(state())}")
    log(f"policy.set accessory: {json.dumps(try_req('policy.set', {'value': 'accessory'}))}")
    time.sleep(0.8)
    log(f"state accessory: {json.dumps(state())}")
    log(f"lsappinfo accessory:\n{info()}")
    log(f"front: {front()} ({front_name()})")
    log(f"window.show while accessory: {json.dumps(try_req('window.show'))}")
    log(f"windows_open==1 after {wait_windows(1, 8)} ms")
    time.sleep(0.3)
    log(f"state after show: {json.dumps(state())}")
    log(f"lsappinfo after show:\n{info()}")
    log(f"front after show: {front()} ({front_name()})")
    log(f"policy.set regular: {json.dumps(try_req('policy.set', {'value': 'regular'}))}")
    time.sleep(0.6)
    log(f"state regular: {json.dumps(state())}")
    log(f"lsappinfo regular:\n{info()}")


def ex_d():
    section("d. --background launch")
    log("== d1: prescribed open -g -a APP --args --background")
    clean_launch_state()
    before = front()
    started = time.monotonic()
    attempts = launch_open_retry("--args", "--background")
    ready = wait_ready(20)
    log(f"open attempts needed: {attempts}")
    log(f"front before: {before} ({front_name()})")
    log(f"ready after {ready} ms; state={json.dumps(state())}")
    log(f"launch log:\n{read_launch_log()}")
    log(f"lsappinfo:\n{info()}")
    log(f"front after: {front()} ({front_name()})")
    time.sleep(1.5)
    log(f"state after 1.5 s: {json.dumps(state())}")
    log(f"lsappinfo after 1.5 s:\n{info()}")
    log(f"rss: {mib(rss(app_pid()))}")
    log("== d2: direct exec with --background (fallback)")
    clean_launch_state()
    before = front()
    started = time.monotonic()
    proc = launch_exec("--background")
    ready = wait_ready(20)
    log(f"front before: {before} ({front_name()})")
    log(f"ready after {ready} ms; state={json.dumps(state())}")
    log(f"launch log:\n{read_launch_log()}")
    log(f"lsappinfo:\n{info()}")
    log(f"front after: {front()} ({front_name()})")
    time.sleep(1.5)
    log(f"state after 1.5 s: {json.dumps(state())}")
    log(f"pid {proc.pid} alive: {alive(proc.pid)}; rss: {mib(rss(proc.pid))}")


def ex_e():
    section("e. launch-to-ready timing, 5 runs")
    for mode in ("open", "exec"):
        times = []
        for attempt in range(5):
            clean_launch_state()
            started = time.monotonic()
            attempts = 1
            if mode == "open":
                attempts = launch_open_retry("--args", "--background")
            else:
                launch_exec("--background")
            ready = wait_ready(20)
            elapsed = round((time.monotonic() - started) * 1000, 1)
            times.append(elapsed)
            st = state()
            windows_after = wait_windows(1, 2) is not None
            log(f"{mode} run {attempt + 1}: attempts={attempts} ready={ready} ms wall={elapsed} ms "
                f"background={st and st.get('background')} windows_now={st and st.get('windows_open')} "
                f"window_appeared_within_2s={windows_after}")
        ordered = sorted(times)
        log(f"{mode}: min={ordered[0]} median={ordered[len(ordered)//2]} max={ordered[-1]}")
        stop_app()


def ex_f():
    section("f. quit policy and entry points")
    clean_launch_state()
    proc = launch_exec("--background")
    wait_ready(20)
    pid = app_pid()
    log(f"state: {json.dumps(state())}")
    log(f"busy.set true: {json.dumps(try_req('busy.set', {'value': True}))}")
    log(f"quit while busy: {json.dumps(try_req('quit'))}")
    log(f"state after refusal: {json.dumps(state())}")
    log(f"busy.set false: {json.dumps(try_req('busy.set', {'value': False}))}")
    log("== NSApp terminate: probe (see report: this is not a faithful Cmd+Q simulation)")
    log(f"response: {json.dumps(try_req('app.terminate'))}")
    time.sleep(1.0)
    log(f"state 1 s after terminate: {json.dumps(state())}")
    show = try_req("window.show", timeout=3.0)
    log(f"main-thread window.show after terminate: {json.dumps(show)}")
    log(f"process alive: {os.kill(pid, 0) is None}")
    log(f"socket exists: {os.path.exists(SOCK)}")
    os.kill(pid, signal.SIGKILL)
    log(f"after kill -9, exit code: {reap(proc)}")
    if os.path.exists(SOCK):
        os.remove(SOCK)
    log("== SIGTERM (uncatchable by this app: no signal handler)")
    clean_launch_state()
    proc = launch_exec("--background")
    wait_ready(20)
    pid = app_pid()
    os.kill(pid, signal.SIGTERM)
    log(f"SIGTERM exit code: {reap(proc)}")
    log(f"socket after SIGTERM: exists={os.path.exists(SOCK)}")
    log("== clean quit through the interface service")
    clean_launch_state()
    proc = launch_exec("--background")
    wait_ready(20)
    pid = app_pid()
    log(f"quit: {json.dumps(try_req('quit'))}")
    log(f"exit code: {reap(proc)}; socket gone: {wait_socket_gone(8)}")

def ex_g():
    section("g/h. single instance, stale socket, kill -9")
    clean_launch_state()
    launch_exec("--background")
    wait_ready(20)
    pid = app_pid()
    first_proc = [c for c in CHILDREN if c.pid == pid]
    log(f"first instance pid={pid} (reaped by harness: {bool(first_proc)})")
    started = time.monotonic()
    second = subprocess.run([BIN, "--background"], capture_output=True, text=True)
    log(f"second process exit={second.returncode} after "
        f"{round((time.monotonic() - started) * 1000, 1)} ms; stderr={second.stderr.strip()!r}")
    log(f"still pid={app_pid()} (same={app_pid() == pid}); state={json.dumps(state())}")
    log(f"== kill -9")
    os.kill(pid, signal.SIGKILL)
    log(f"kill -9 exit code: {reap(first_proc[0]) if first_proc else 'no handle'}")
    log(f"socket after kill -9: exists={os.path.exists(SOCK)}")
    log(f"ping after kill -9: {json.dumps(try_req('ping', timeout=1))}")
    started = time.monotonic()
    launch_exec("--background")
    ready = wait_ready(20)
    log(f"restart ready after {ready} ms; state={json.dumps(state())}")
    log(f"socket: exists={os.path.exists(SOCK)}")
    log(f"launch log:\n{read_launch_log()}")


def ex_i():
    section("i. sleep does not block other connections or window ops")
    pid = app_pid()
    slow = subprocess.Popen([sys.executable, "-c", f"""
import json, socket
p = json.dumps({{"v":1,"id":"s","method":"sleep","params":{{"ms":5000}}}})
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.connect("{SOCK}")
s.sendall(p.encode()+b"\\n")
data=b""
while not data.endswith(b"\\n"):
    c=s.recv(4096)
    if not c: break
    data+=c
print(data.decode().strip())
"""], stdout=subprocess.PIPE, text=True)
    time.sleep(0.3)
    pings = []
    for _ in range(5):
        pings.append(try_req("ping", timeout=3))
    log(f"ping during sleep: {[p['_elapsed_ms'] if p else None for p in pings]} ms")
    log(f"state during sleep: {json.dumps(state())}")
    show = try_req("window.show", timeout=4)
    log(f"window.show during sleep: {json.dumps(show)}")
    log(f"state after show: {json.dumps(state())}")
    out, _ = slow.communicate(timeout=15)
    log(f"sleep reply: {out.strip()}")
    log(f"process alive: {alive(pid)}")


def ex_j():
    section("j. headless host")
    clean_launch_state()
    log("otool -L s11-headless:")
    log(subprocess.run(["otool", "-L", HEADLESS], capture_output=True, text=True).stdout.strip())
    proc, ready = headless_start()
    log(f"headless pid={proc.pid} ready after {ready} ms")
    log(f"state: {json.dumps(state())}")
    log(f"ping: {json.dumps(try_req('ping'))}")
    log(f"busy.set true: {json.dumps(try_req('busy.set', {'value': True}))}")
    log(f"quit while busy: {json.dumps(try_req('quit'))}")
    log(f"window.show: {json.dumps(try_req('window.show'))}")
    log(f"busy.set false: {json.dumps(try_req('busy.set', {'value': False}))}")
    log(f"rss: {mib(rss(proc.pid))}")
    log(f"quit: {json.dumps(try_req('quit'))}")
    proc.wait(timeout=8)
    log(f"headless exit={proc.returncode}; socket exists={os.path.exists(SOCK)}")


def ex_m():
    section("m. memory")
    clean_launch_state()
    launch_exec("--background")
    ready = wait_ready(20)
    pid = app_pid()
    log(f"app ready in {ready} ms; idle rss with no window: {mib(rss(pid))}")
    log(f"window.show: {json.dumps(try_req('window.show'))}")
    log(f"windows_open==1 after {wait_windows(1, 8)} ms")
    time.sleep(0.5)
    log(f"idle rss with window open: {mib(rss(pid))}")
    log(f"window.close: {json.dumps(try_req('window.close'))}")
    time.sleep(0.8)
    log(f"idle rss window closed: {mib(rss(pid))}")
    stop_app()
    proc, ready = headless_start()
    log(f"headless ready in {ready} ms; rss: {mib(rss(proc.pid))}")
    stop_app()


COMMANDS = {"a": ex_a, "b": ex_b, "c": ex_c, "d": ex_d, "e": ex_e,
            "f": ex_f, "g": ex_g, "i": ex_i, "j": ex_j, "m": ex_m}


def main():
    os.makedirs(LOGS, exist_ok=True)
    which = sys.argv[1] if len(sys.argv) > 1 else "all"
    if which == "all":
        for name in "abcdefghijm":
            if name == "h":
                continue
            COMMANDS[name]()
    elif which in COMMANDS:
        COMMANDS[which]()
    else:
        log(__doc__)
        sys.exit(2)


if __name__ == "__main__":
    main()
