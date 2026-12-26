#!/usr/bin/env python3
"""The app of the Linux package from its tree, with a real workspace. The app
stays in the background: no window is opened and no notice is posted.

  real.py TREE STATE [IMAGE]   STATE: a new directory, on a file system that
                               clones files; IMAGE: a base image's directory.
                               Without it the app has to put the one of the
                               tree's payload in place itself
"""

import json
import os
import shlex
import signal
import subprocess
import sys
import time

failed = []


def check(good, what, detail=""):
    print("%s: %s%s" % ("PASS" if good else "FAIL", what, " - %s" % (str(detail).strip()[:400],) if detail != "" else ""), flush=True)
    if not good:
        failed.append(what)
    return good


def until(condition, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline and not condition():
        time.sleep(0.1)
    return condition()


def command_lines(word):
    found = {}
    for entry in filter(str.isdigit, os.listdir("/proc")):
        try:
            words = open("/proc/%s/cmdline" % entry, "rb").read().decode(errors="replace").split("\0")
        except OSError:
            continue
        if any(word in one for one in words) and int(entry) != os.getpid():
            found[int(entry)] = os.path.basename(words[0])
    return found


def main(tree, state, image=None):
    tree, state = os.path.realpath(tree), os.path.realpath(state)
    app, cli = os.path.join(tree, "usr/lib/sysemble/bin/Sysemble"), os.path.join(tree, "usr/bin/sysemble")
    os.makedirs(os.path.join(state, "images"))
    installed = os.path.join(state, "images/sysemble-vm-0.5.0")
    if image:
        os.symlink(os.path.realpath(image), installed)
    home = os.path.join(state, "home")
    repo = os.path.join(state, "repo")
    os.makedirs(os.path.join(home, ".claude"))
    os.makedirs(repo)
    with open(os.path.join(repo, "word"), "w") as file:
        file.write("from the host\n")
    environment = dict(os.environ, HOME=home, SYSEMBLE_HOME=state, SYSEMBLE_NOTICES="off")

    def run(*command, timeout=300):
        return subprocess.run(command, env=environment, capture_output=True, text=True, timeout=timeout)

    begun = time.monotonic()
    process = subprocess.Popen([app, "--background"], env=environment, stdin=subprocess.DEVNULL,
                               stdout=open(os.path.join(state, "app.out"), "w"), stderr=subprocess.STDOUT, start_new_session=True)
    try:
        # Not asked before it is there: the command line would start another.
        until(lambda: os.path.exists(os.path.join(state, "run/api.sock")))
        check(run(cli, "env", "list").returncode == 0 and process.poll() is None, "the app answers")
        if process.poll() is not None:
            print(open(os.path.join(state, "app.out")).read()[-600:])  # no display, say
            return
        if not image:
            check(until(lambda: os.path.exists(os.path.join(installed, "installed.json")), 600),
                  "the app puts the image of the package in place by itself", "%.0f s" % (time.monotonic() - begun))
            disk = os.stat(os.path.join(installed, "disk.img"))
            check(disk.st_blocks * 512 < disk.st_size / 2, "and leaves its holes empty", "%.1f of %.1f GiB" % (disk.st_blocks * 512 / 2**30, disk.st_size / 2**30))
            check(sorted(os.listdir(installed)) == ["disk.img", "initrd.img", "installed.json", "sysemble-vm.json", "vmlinuz"], "whole, and nothing else", sorted(os.listdir(installed)))
        doctor = json.loads(run(cli, "doctor", "--json").stdout)
        checks = doctor["data"]["checks"]
        bad = [one for one in checks if one["ok"] is not True]
        check(checks and not bad, "the doctor finds nothing wrong", bad or "%d checks" % len(checks))
        begun = time.monotonic()
        up = run(cli, "env", "up", "--name", "dev", "--repo", repo, "--network", "off", "--display", "--wait=280", "--json")
        check(up.returncode == 0, "a workspace starts", "%.0f s %s" % (time.monotonic() - begun, up.stdout if up.returncode else ""))
        ran = run(cli, "env", "exec", "dev", "--", "cat", "/work/word")
        check("from the host" in ran.stdout, "it has the repository", ran.stdout + ran.stderr)
        started = command_lines(state)
        check(any(name == "sysemble-vm" for name in started.values()), "the helper runs", started)
        helper = [pid for pid, name in started.items() if name == "sysemble-vm"]
        check(all(os.readlink("/proc/%d/exe" % pid) == os.path.join(tree, "usr/lib/sysemble/Helpers/sysemble-vm") for pid in helper), "and it is the tree's")
        status = json.loads(run(cli, "env", "status", "dev", "--json").stdout)["data"]
        # As the app's "open a terminal" logs in, without the terminal.
        words = shlex.split(status["ssh"]["command"])
        login = subprocess.run(words[:1] + ["-F", "none", "-o", "StrictHostKeyChecking=yes", "-o", 'UserKnownHostsFile="%s"' % status["ssh"]["known_hosts"],
                                            "-o", "BatchMode=yes"] + words[1:] + ["whoami"], capture_output=True, text=True, timeout=60)
        check(login.stdout.strip() == status["ssh"]["user"], "one can log in the way the terminal does", login.stdout + login.stderr)
        down = run(cli, "env", "down", "dev", "--json")
        check(down.returncode == 0, "it stops", down.stdout if down.returncode else "")
        again = run(cli, "env", "up", "--name", "dev", "--repo", repo, "--network", "off", "--wait=280", "--json")
        check(again.returncode == 0, "it starts again", again.stdout if again.returncode else "")
        os.kill(process.pid, signal.SIGTERM)
        check(until(lambda: process.poll() is not None, 60), "the app ends when it is told to, with a workspace running", process.poll())
        left = {pid: name for pid, name in command_lines(state).items()}
        check(not left, "and nothing of it is left", left)
    finally:
        if process.poll() is None:
            process.kill()


if __name__ == "__main__":
    main(*sys.argv[1:4])
    print("FAILED: " + ", ".join(failed) if failed else "all passed")
    sys.exit(bool(failed))
