#!/usr/bin/env python3
"""LX24, second half: the same in the app's window. The rules are loosened on
the page Settings, by the mouse, and polkit asks.

  window.py TREE OUT     as root, on a system that may be thrown away; TREE as
                         package-linux.sh makes it, pictures go to OUT

The app runs as a user of its own on a virtual screen. polkit has no session
to show a dialog in, so its agent for a terminal takes the password; what is
looked at is what the app does with the answer.
"""

import json
import os
import pty
import secrets
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time

import run as first
from run import RULES, USER, as_user, check, failed, has_polkit, rule, until

HERE = os.path.dirname(os.path.abspath(__file__))
# On a window of 1100 by 760, in English.
# What is switched is "Open a port of a machine on this computer".
SETTINGS, RULES_TAB, GATE, SAVE = (60, 737), (721, 52), (469, 127), (737, 306)


class App:
    def __init__(self, tree, work, out):
        self.out, self.state = out, os.path.join(work, "state")
        number = next(n for n in range(60, 99) if not os.path.exists("/tmp/.X11-unix/X%d" % n))
        self.screen = subprocess.Popen(["Xvfb", ":%d" % number, "-screen", "0", "1400x1000x24", "-nolisten", "tcp", "-ac"], stderr=subprocess.DEVNULL)
        until(lambda: os.path.exists("/tmp/.X11-unix/X%d" % number))
        self.environment = {"HOME": os.path.join(work, "home"), "PATH": "/usr/bin:/bin", "DISPLAY": ":%d" % number, "LANG": "C.UTF-8",
                            "XDG_RUNTIME_DIR": os.path.join(work, "run"), "SYSEMBLE_HOME": self.state, "SYSEMBLE_NOTICES": "off",
                            "LIBGL_ALWAYS_SOFTWARE": "1"}
        for name in ("home", "run", "state"):
            os.makedirs(os.path.join(work, name), mode=0o700)
            shutil.chown(os.path.join(work, name), USER)
        bus = subprocess.Popen(as_user("dbus-daemon", "--session", "--nofork", "--print-address"), env=self.environment,
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.environment["DBUS_SESSION_BUS_ADDRESS"] = bus.stdout.readline().strip()
        manager = subprocess.Popen(as_user("openbox"), env=self.environment, stderr=subprocess.DEVNULL)
        self.process = subprocess.Popen(as_user(os.path.join(tree, "usr/lib/sysemble/bin/Sysemble")), env=self.environment,
                                        stdout=open(os.path.join(work, "app.out"), "w"), stderr=subprocess.STDOUT)
        self.others = [manager, bus, self.screen]
        self.window = until(lambda: self.tool("search", "--onlyvisible", "--name", "^Sysemble$").split(), 30)

    def tool(self, *words):
        return subprocess.run(["xdotool", *words], env=self.environment, capture_output=True, text=True).stdout

    def click(self, place):
        self.tool("mousemove", "--window", self.window[0], str(place[0]), str(place[1]), "click", "1")
        time.sleep(0.6)

    def picture(self, name):
        subprocess.run(["import", "-window", self.window[0], os.path.join(self.out, name + ".png")], env=self.environment)

    def gate(self, name):
        try:
            with open(os.path.join(self.state, "policy.json")) as file:
                return json.load(file)["gates"][name]
        except (OSError, KeyError):
            return None  # not saved yet: as it came

    def said(self):
        """What became of each decision, from the app's own log."""
        with open(os.path.join(self.state, "run/app.log")) as file:
            return [line.strip() for line in file if " gate.set" in line]

    def end(self):
        self.process.send_signal(signal.SIGTERM)
        try:
            self.process.wait(20)
        except subprocess.TimeoutExpired:
            self.process.kill()
        for one in self.others:
            one.terminate()


def cases(app, work, password):
    check(bool(app.window), "the app shows its window")
    if failed:
        return
    time.sleep(6)
    app.tool("windowmove", app.window[0], "0", "0", "windowsize", app.window[0], "1100", "760")
    time.sleep(1)
    app.click(SETTINGS)
    app.click(RULES_TAB)
    app.picture("1-before")

    def save(name, agent, expected, opened):
        """Untick the rule and save, while `agent` is there to answer. When
        nothing was sent the page ticks it again."""
        app.click(GATE)
        before = len(app.said())
        with agent:
            app.click(SAVE)
            agent.answer()
            said = until(lambda: app.said()[before:], 20)
            time.sleep(0.7)
        app.picture(name)
        check(len(said) == 1 and said[0].endswith(expected), "%s: %s" % (name, expected), said)
        check((app.gate("forward") is False) == opened, "the rule is %s" % ("off" if opened else "as it was"), app.gate("forward"))
        time.sleep(5)  # the words go away by themselves

    pid = str(app.process.pid)
    save("2-nobody-to-ask", Nobody(), "not sent (Unavailable)", False)
    save("3-closed", Listener(work, pid), "not sent (Cancelled)", False)
    save("4-wrong-password", Typist(pid, "wrong " + password), "not sent (Failed)", False)
    save("5-right-password", Typist(pid, password), "ok", True)
    app.click(GATE)
    before = len(app.said())
    app.click(SAVE)
    said = until(lambda: app.said()[before:], 10)
    app.picture("6-on-again")
    check(said and said[0].endswith("ok") and app.gate("forward") is True, "a rule is put on again without a question", said)


class Nobody:
    def __enter__(self):
        return self

    def __exit__(self, *_):
        pass

    def answer(self):
        pass


class Listener(Nobody):
    """Closes the dialog (agent.py)."""

    def __init__(self, work, pid):
        self.told = os.path.join(work, "told")
        self.command = as_user(first.PYTHON, "-B", os.path.join(work, "agent.py"), pid, "C", self.told, "dismiss")

    def __enter__(self):
        self.process = subprocess.Popen(self.command, stdout=subprocess.PIPE, text=True)
        self.process.stdout.readline()
        return self

    def __exit__(self, *_):
        self.process.terminate()
        self.process.wait()
        with open(self.told) as file:
            told = json.load(file)
        check(told["action"] == "tech.sysemble.desktop.gate-off", "it was asked for what is being done", told["message"])


class Typist(Nobody):
    """polkit's agent for a terminal, and a password typed into it."""

    def __init__(self, pid, password):
        self.pid, self.password = pid, password

    def __enter__(self):
        self.agent, self.terminal = pty.fork()
        if self.agent == 0:
            os.execvp("setpriv", as_user("pkttyagent", "--process", self.pid))
        time.sleep(1)
        return self

    def answer(self):
        said, deadline = b"", time.monotonic() + 15
        while b"assword" not in said and time.monotonic() < deadline:
            if select.select([self.terminal], [], [], 0.5)[0]:
                said += os.read(self.terminal, 4096)
        os.write(self.terminal, self.password.encode() + b"\n")

    def __exit__(self, *_):
        os.kill(self.agent, signal.SIGTERM)
        os.waitpid(self.agent, 0)
        os.close(self.terminal)


def main(tree, out):
    if os.geteuid() != 0 or os.environ.get("SYSEMBLE_THROWAWAY_SYSTEM") != "yes":
        sys.exit("as root, with SYSEMBLE_THROWAWAY_SYSTEM=yes: this changes the system it runs on")
    os.makedirs(out, exist_ok=True)
    work = tempfile.mkdtemp(prefix="lx24-")
    password = secrets.token_hex(12)
    subprocess.run(["useradd", "--no-create-home", USER], check=True)
    app = None
    try:
        subprocess.run(["chpasswd"], input="%s:%s" % (USER, password), text=True, check=True)
        os.chmod(work, 0o755)
        shutil.copy(os.path.join(HERE, "agent.py"), work)
        shutil.chown(work, USER)
        first.system()
        shutil.copy(os.path.join(tree, "usr/share/polkit-1/actions/tech.sysemble.desktop.policy"), first.INSTALLED)
        rule("AUTH_SELF")
        app = App(tree, work, out)
        cases(app, work, password)
    finally:
        if app:
            app.end()
        for left in (RULES, first.INSTALLED):
            if os.path.exists(left):
                os.unlink(left)
        subprocess.run(["pkill", "-u", USER], check=False)
        until(lambda: subprocess.run(["pgrep", "-u", USER], capture_output=True).returncode != 0, 10)
        subprocess.run(["userdel", USER], check=False)
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main(*sys.argv[1:3])
    print("%d failed" % len(failed))
    sys.exit(1 if failed else 0)
