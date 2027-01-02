"""use.py STATE REPO: the first things a user does with an installed Sysemble. Not part of the product."""
import json, os, shutil, signal, subprocess, sys, time
state, source = sys.argv[1:3]
home = os.environ["HOME"]; repo = os.path.join(home, "repo"); failed = []
shutil.copytree(source, repo, dirs_exist_ok=True)
target = os.path.join(repo, "checks/examples/new-system/target.yaml")
text = open(target).read(); open(target, "w").write(text.replace("arch: aarch64\n", "arch: x86_64\n"))
os.makedirs(os.path.join(repo, "out"), exist_ok=True)
subprocess.Popen(["Xvfb", ":77", "-screen", "0", "1400x1000x24", "-nolisten", "tcp"], stderr=subprocess.DEVNULL)
bus = subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
env = dict(os.environ, DISPLAY=":77", DBUS_SESSION_BUS_ADDRESS=bus.stdout.readline().strip(), LANG="C.UTF-8", SYSEMBLE_CONNECT_TIMEOUT="60")
time.sleep(1)
def check(good, what, detail=""):
    print("%s: %s%s" % ("PASS" if good else "FAIL", what, " - %s" % str(detail).strip()[:700] if detail != "" else ""), flush=True)
    if not good: failed.append(what)
    return good
def run(*words, timeout=1200):
    began = time.monotonic()
    line = list(words) if words[0] == "sysemble-verify" else ["sysemble", *words, "--json"]
    if "--" in words: at = words.index("--"); line = ["sysemble", *words[:at], "--json", *words[at:]]
    done = subprocess.run(line, env=env, cwd=repo, capture_output=True, text=True, timeout=timeout)
    try: data = json.loads(done.stdout)
    except ValueError: data = {}
    return done.returncode, data, done.stdout + done.stderr, time.monotonic() - began
def result(data): return (data.get("data") or {}).get("result") or {}
rc, data, said, took = run("env", "list")
check(rc == 0, "the first command starts the app", "%.0f s %s" % (took, said[-600:] if rc else ""))
if not os.environ.get("QUICK"):
    rc, data, said, took = run("env", "up", "--name", "early", "--repo", repo, "--wait=60")
    print("   a workspace asked for at once: %s, %.0f s, %s" % (rc, took, (data.get("error") or {}).get("message", said[-300:]) if rc else "it started"))
    if not rc: run("env", "down", "early"); run("env", "rm", "early")
rc, data, said, took = run("doctor")
bad = [one for one in (data.get("data") or {}).get("checks", []) if one.get("ok") is not True]
first = [one.get("name") or one.get("id") for one in bad]
print("   the doctor right after the start is not content with:", first)
began = time.monotonic()
while bad and time.monotonic() - began < 600:
    time.sleep(2); rc, data, said, took = run("doctor")
    bad = [one for one in (data.get("data") or {}).get("checks", []) if one.get("ok") is not True]
check(rc == 0 and not bad, "the doctor finds nothing wrong", "%.0f s later %s" % (time.monotonic() - began, bad or (said[-600:] if rc else "")))
quick = os.environ.get("QUICK")
if not quick:
    rc, data, said, took = run("env", "up", "--name", "dev", "--repo", repo, "--wait=900")
if not quick and check(rc == 0, "a workspace starts", "%.0f s %s" % (took, said[-900:] if rc else "")):
    print("   warnings:", result(data).get("warnings"))
    rc, data, said, took = run("env", "exec", "dev", "--", "sh", "/work/checks/examples/new-system/build.sh", "careful")
    check(rc == 0 and os.path.exists(repo + "/out/fieldbox.raw"), "it builds the disk of the example", "%.0f s %s" % (took, said[-600:] if rc else ""))
    rc, data, said, took = run("audit", "dev", "out/fieldbox.raw", "--system", "checks/examples/new-system/system.yaml", "--wait=580")
    check(result(data).get("verdict") == "pass", "the disk is looked at", "%.0f s %s" % (took, {k: result(data).get(k) for k in ("verdict", "counts", "detail")} if result(data) else said[-600:]))
    rc, data, said, took = run("verify", "dev", "--file", "checks/examples/new-system/check.yaml", "--wait=840")
    evidence = result(data).get("evidence"); check(result(data).get("verdict") == "pass", "a sealed verdict", "%.0f s %s" % (took, evidence or said[-900:]))
    if evidence:
        rc, data, said, took = run("evidence", "verify", evidence); check(rc == 0, "its evidence is whole", said[-300:] if rc else "")
        rc, data, said, took = run("evidence", "export", evidence, "--out", state + "/bundle"); check(rc == 0, "it can be exported", said[-300:] if rc else "")
        rc, data, said, took = run("sysemble-verify", state + "/bundle"); check(rc == 0, "sysemble-verify accepts it", said[-200:])
    rc, data, said, took = run("env", "down", "dev"); check(rc == 0, "the workspace stops", said[-300:] if rc else "")
    rc, data, said, took = run("env", "rm", "dev"); check(rc == 0, "and is removed", said[-300:] if rc else "")
apps = [int(p) for p in os.listdir("/proc") if p.isdigit() and os.path.exists("/proc/%s/exe" % p) and os.readlink("/proc/%s/exe" % p).endswith("/lib/sysemble/bin/Sysemble")]
for one in apps:
    try: os.kill(one, signal.SIGTERM)
    except OSError: pass
time.sleep(8)
left = subprocess.run("ps -eo args | grep -E 'sysemble-vm|qemu-system|virtiofsd|passt|lib/sysemble' | grep -v grep", shell=True, capture_output=True, text=True).stdout
check(apps and not left, "the app ends and leaves nothing running", left)
bus.kill(); print("FAILED: " + ", ".join(failed) if failed else "all passed"); sys.exit(bool(failed))
