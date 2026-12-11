#!/usr/bin/env python3
"""Measure target.frame / target.input over one-request-per-connection unix sockets."""
import argparse, base64, ctypes, json, math, os, socket, statistics, struct, subprocess, threading, time

def rpc(path, method, params, timeout=60):
    start = time.perf_counter()
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(timeout)
    s.connect(path)
    req = {"v": 2, "id": "s28-%d" % time.time_ns(), "method": method,
           "params": params, "client": {"cli": "s28", "session": "m1", "agent": "s28", "cwd": "/tmp"}}
    s.sendall((json.dumps(req) + "\n").encode())
    data = b""
    try:
        f = s.makefile("rb")
        while True:
            line = f.readline()
            if not line:
                break
            data += line
            try:
                obj = json.loads(line)
            except Exception:
                continue
            if "result" in obj or "error" in obj:
                return time.perf_counter() - start, obj
        raise RuntimeError("no final frame: %r" % data[:300])
    finally:
        s.close()

def pct(v, q):
    v = sorted(v)
    return v[min(len(v)-1, int(math.ceil(q*len(v)))-1)]

def summarize(vals):
    return {"n": len(vals), "median_ms": statistics.median(vals)*1000,
            "p95_ms": pct(vals, .95)*1000, "mean_ms": statistics.mean(vals)*1000,
            "min_ms": min(vals)*1000, "max_ms": max(vals)*1000,
            "rate_per_s": 1/statistics.mean(vals) if vals else 0}

LIBPROC = ctypes.CDLL("/usr/lib/libproc.dylib")
LIBPROC.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
def cpu_ns(pid):
    buf = ctypes.create_string_buffer(4096)
    if LIBPROC.proc_pid_rusage(pid, 4, ctypes.byref(buf)) != 0:
        return None
    user, sys = struct.unpack_from("<QQ", buf.raw, 16)
    return user + sys

def sampler(stop, pids, out):
    last = {k: cpu_ns(v) for k, v in pids.items()}
    last_t = time.perf_counter()
    while not stop.wait(1.0):
        now_t = time.perf_counter(); row = {}
        for name, pid in pids.items():
            cur = cpu_ns(pid)
            if cur is None or last.get(name) is None:
                row[name] = None
            else:
                row[name] = (cur - last[name]) / (now_t - last_t) / 1e9 * 100
            last[name] = cur
        last_t = now_t
        out.append(row)

def measure(path, env, n, region=None, scale=1, changing=False):
    params = {"env": env}
    if region: params["region"] = region; params["scale"] = scale
    if changing: changing_trace = []
    stop = threading.Event()
    input_errors = []
    def poke():
        while not stop.wait(0.03):
            try:
                _, r = rpc(path, "target.input", {"env": env, "keys": ["a"]}, timeout=15)
                if "error" in r: input_errors.append(r["error"])
            except Exception as e:
                input_errors.append(str(e)); time.sleep(0.2)
    t = None
    if changing:
        t = threading.Thread(target=poke, daemon=True); t.start()
    times, bytes_seen, dims = [], [], []
    for _ in range(n):
        dt, r = rpc(path, "target.frame", params, timeout=60)
        if "error" in r:
            raise RuntimeError(r["error"])
        times.append(dt)
        res = r.get("result", r.get("data"))
        png = base64.b64decode(res["png_base64"])
        bytes_seen.append(len(png)); dims.append((res["width"], res["height"]))
    if t:
        stop.set(); t.join(timeout=2)
    return times, bytes_seen, dims, input_errors

def cli_frame(cli, home, outdir, n, env):
    times, sizes = [], []
    for i in range(n):
        out = os.path.join(outdir, "cli-frame-%d.png" % i)
        t0 = time.perf_counter()
        p = subprocess.run([cli, "target", "frame", env, "--out", out, "--json"],
                           env=dict(os.environ, SYSEMBLE_HOME=home), capture_output=True, text=True)
        dt = time.perf_counter() - t0
        if p.returncode != 0: raise RuntimeError(p.stderr[:300])
        times.append(dt)
        try: obj = json.loads(p.stdout); sizes.append(obj["data"]["bytes"])
        except Exception: sizes.append(os.path.getsize(out))
    return times, sizes

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--socket", required=True); ap.add_argument("--home", required=True)
    ap.add_argument("--cli", required=True); ap.add_argument("--env", default="m2e2e")
    ap.add_argument("--label", required=True); ap.add_argument("--outdir", required=True)
    ap.add_argument("--helper-pid", type=int); ap.add_argument("--host-pid", type=int)
    ap.add_argument("--mode", choices=["full"], default="full")
    a = ap.parse_args()
    os.makedirs(a.outdir, exist_ok=True)
    result = {"label": a.label, "env": a.env, "socket": a.socket}
    if a.mode == "full":
        cpu = []
        stop = threading.Event()
        pids = {"host": a.host_pid, "helper": a.helper_pid}
        cpu_thread = threading.Thread(target=sampler, args=(stop, pids, cpu), daemon=True); cpu_thread.start()
        static_t, static_b, static_d, _ = measure(a.socket, a.env, 200)
        result["static"] = summarize(static_t); result["static_bytes"] = sorted(static_b)[len(static_b)//2]; result["static_dim"] = static_d[0]
        region_t, region_b, region_d, _ = measure(a.socket, a.env, 100, "0,0,320,200", 2)
        result["region"] = summarize(region_t); result["region_bytes"] = sorted(region_b)[len(region_b)//2]; result["region_dim"] = region_d[0]
        change_t, change_b, change_d, input_err = measure(a.socket, a.env, 200, changing=True)
        result["changing"] = summarize(change_t); result["changing_bytes"] = sorted(change_b)[len(change_b)//2]; result["changing_dim"] = change_d[0]
        result["changing_input_errors"] = input_err[:3]
        input_t = []
        for _ in range(100):
            dt, r = rpc(a.socket, "target.input", {"env": a.env, "keys": ["a"]}, timeout=30)
            if "error" in r: raise RuntimeError(r["error"])
            input_t.append(dt)
        result["input"] = summarize(input_t)
        stop.set(); cpu_thread.join(timeout=2)
        result["cpu_samples"] = cpu
        vals = [x for x in cpu if x.get("helper") is not None]
        if vals:
            result["helper_cpu_median"] = statistics.median(x["helper"] for x in vals)
            result["helper_cpu_p95"] = pct([x["helper"] for x in vals], .95)
        vals = [x for x in cpu if x.get("host") is not None]
        if vals:
            result["host_cpu_median"] = statistics.median(x["host"] for x in vals)
            result["host_cpu_p95"] = pct([x["host"] for x in vals], .95)
        cli_t, cli_sizes = cli_frame(a.cli, a.home, a.outdir, 20, a.env)
        result["cli_frame"] = summarize(cli_t); result["cli_frame_bytes_median"] = sorted(cli_sizes)[len(cli_sizes)//2]
    with open(os.path.join(a.outdir, a.label + ".json"), "w") as f:
        json.dump(result, f, indent=2, sort_keys=True)
    print(json.dumps(result, indent=2, sort_keys=True))

if __name__ == "__main__":
    main()
