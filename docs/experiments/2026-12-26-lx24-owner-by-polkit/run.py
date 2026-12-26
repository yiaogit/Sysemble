#!/usr/bin/env python3
"""LX24: the app's device-owner check against a real polkit.

  run.py TEST-BINARY POLICY     as root, on a system that may be thrown away

TEST-BINARY is the desktop app's test program (`cargo test --no-run`); its
test `the_system_is_asked` makes the check that the app makes and writes down
the answer. This starts the system bus and polkitd, puts POLICY where a
package puts it, makes a user with a password, and answers in his place: with
polkit's own agent for a terminal, which checks the password through PAM, and
with one that only listens (agent.py).

There is no login session here, so `allow_active` never applies; a rule says
`auth_self` for our actions instead, where the case is not about sessions.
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

USER = "lx24"
RULES = "/etc/polkit-1/rules.d/00-lx24.rules"
INSTALLED = "/usr/share/polkit-1/actions/tech.sysemble.desktop.policy"
SOCKET = "/run/dbus/system_bus_socket"
TEST = "host::owner_linux::tests::the_system_is_asked"
HERE = os.path.dirname(os.path.abspath(__file__))
PYTHON = os.environ.get("PYTHON_DBUS", sys.executable)
failed = []


def check(good, what, detail=""):
    print("%s: %s%s" % ("PASS" if good else "FAIL", what, " - %s" % (detail,) if detail != "" else ""), flush=True)
    if not good:
        failed.append(what)


def until(condition, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        got = condition()
        if got:
            return got
        time.sleep(0.1)
    return condition()


def as_user(*command):
    return ["setpriv", "--reuid", USER, "--regid", USER, "--init-groups", *command]


def has_polkit():
    """Whether it runs; asking it anything would start it."""
    said = subprocess.run(["dbus-send", "--system", "--print-reply", "--dest=org.freedesktop.DBus",
                           "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner",
                           "string:org.freedesktop.PolicyKit1"], capture_output=True, text=True)
    return "boolean true" in said.stdout


def rule(answer):
    """What polkit is to say of our actions; None: what the policy file says."""
    if answer is None:
        if os.path.exists(RULES):
            os.unlink(RULES)
    else:
        with open(RULES, "w") as file:
            file.write('polkit.addRule(function(action, subject) {\n'
                       '  if (action.id.indexOf("tech.sysemble.") === 0) return polkit.Result.%s;\n});\n' % answer)
        os.chmod(RULES, 0o644)
    time.sleep(1.5)  # polkitd reads its rules again by itself


class Asked:
    """The check, held back until whoever is to answer is in place."""

    def __init__(self, work, binary, environment=None):
        self.out = os.path.join(work, "answer")
        if os.path.exists(self.out):
            os.unlink(self.out)
        self.began = None
        self.process = subprocess.Popen(
            as_user("sh", "-c", 'read go; exec "$0" --exact "$1" --ignored', binary, TEST),
            stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            env={"PATH": "/usr/bin:/bin", "HOME": work, "LANG": "C.UTF-8", "SYSEMBLE_LX24_OUT": self.out,
                 **(environment or {})})
        time.sleep(0.3)

    def go(self):
        self.began = time.monotonic()
        self.process.stdin.write(b"go\n")
        self.process.stdin.close()

    def answer(self, timeout=30):
        try:
            self.process.wait(timeout)
        except subprocess.TimeoutExpired:
            self.process.kill()
            return "no answer"
        with open(self.out) as file:
            return file.read()


def typed(asked, password):
    """polkit's agent for a terminal, and `password` typed into it."""
    pid, terminal = pty.fork()
    if pid == 0:
        os.execvp("setpriv", as_user("pkttyagent", "--process", str(asked.process.pid)))
    time.sleep(1.0)
    asked.go()
    said = b""

    def read(wait):
        nonlocal said
        if select.select([terminal], [], [], wait)[0]:
            try:
                said += os.read(terminal, 4096)
            except OSError:
                return False
        return True

    deadline = time.monotonic() + 15
    while b"assword" not in said and time.monotonic() < deadline and read(0.5):
        pass
    if b"assword" in said:
        os.write(terminal, password.encode() + b"\n")
    answer = asked.answer()
    read(0.5)
    os.kill(pid, signal.SIGTERM)
    os.waitpid(pid, 0)
    os.close(terminal)
    return answer, said.decode(errors="replace")


def listened(work, asked, lang, what, timeout=30):
    """An agent that only listens; what it was told, with the answer."""
    out = os.path.join(work, "told")
    if os.path.exists(out):
        os.unlink(out)
    agent = subprocess.Popen(as_user(PYTHON, "-B", os.path.join(work, "agent.py"), str(asked.process.pid), lang, out, what),
                             stdout=subprocess.PIPE, text=True)
    agent.stdout.readline()
    asked.go()
    answer = asked.answer(timeout)
    took = time.monotonic() - asked.began
    told = until(lambda: os.path.exists(out) and json.load(open(out)), 3) or {}
    if what == "wait":
        told = until(lambda: json.load(open(out))["cancelled"] and json.load(open(out)), 5) or told
    agent.terminate()
    agent.wait()
    return answer, told, took


def system():
    """The system bus and polkitd, where neither runs."""
    if not os.path.exists(SOCKET):
        os.makedirs(os.path.dirname(SOCKET), exist_ok=True)
        subprocess.run(["dbus-daemon", "--system", "--fork"], check=True)
    if has_polkit():
        sys.exit("polkit runs here already: this is a machine somebody uses")
    subprocess.Popen(["/usr/lib/polkit-1/polkitd", "--no-debug"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not until(has_polkit):
        sys.exit("polkitd does not answer")


def cases(work, binary, policy, password):
    if not os.path.exists(SOCKET):
        asked = Asked(work, binary)
        asked.go()
        check(asked.answer() == "Unavailable", "no system bus: there is no check here")
    system()

    def at_once(what, environment=None):
        asked = Asked(work, binary, environment)
        asked.go()
        answer = asked.answer()
        check(answer == "Unavailable", what, answer)

    at_once("not installed by a package: there is no check here")
    shutil.copy(policy, INSTALLED)
    os.chmod(INSTALLED, 0o644)
    seen = until(lambda: subprocess.run(["pkaction", "--action-id", "tech.sysemble.desktop.release"],
                                        capture_output=True).returncode == 0)
    check(seen, "polkit reads the package's policy file")
    at_once("a program outside the session in front of the screen: no")

    rule("AUTH_SELF")
    at_once("nobody on this desktop to ask: there is no check here")
    answer, said = typed(Asked(work, binary), password)
    check(answer == "Passed", "the user's own password passes", answer)
    check("confirm that a release may be signed" in said, "the dialog says what is confirmed")
    check(password not in said, "the password is not shown")
    answer, _ = typed(Asked(work, binary), password)
    check(answer == "Passed", "and it is asked for again the next time", answer)
    answer, _ = typed(Asked(work, binary), "wrong " + password)
    check(answer == "Failed", "a wrong password does not", answer)
    answer, _ = typed(Asked(work, binary, {"DBUS_SYSTEM_BUS_ADDRESS": "unix:path=/nowhere"}), password)
    check(answer == "Passed", "another bus named in the environment is not the one that is asked", answer)

    for lang, word in (("zh_CN.UTF-8", "请确认是你本人"), ("es_ES.UTF-8", "confirme"), ("de_DE.UTF-8", "confirm")):
        answer, told, _ = listened(work, Asked(work, binary), lang, "dismiss")
        check(answer == "Cancelled", "closed by the user (%s)" % lang, answer)
        check(word in told.get("message", ""), "in the desktop's language", told.get("message"))
    check([kind for kind, _ in told["identities"]] == ["unix-user"]
          and told["identities"][0][1]["uid"] == int(subprocess.check_output(["id", "-u", USER])),
          "nobody else's password will do", told["identities"])
    answer, _, _ = listened(work, Asked(work, binary), "C", "answer")
    check(answer == "Failed", "an agent that says it asked, without a password that was checked", answer)

    rule("YES")
    at_once("a rule by which nobody is asked is not somebody who confirmed")
    rule("NO")
    at_once("a rule that says no")

    rule("AUTH_SELF")
    answer, told, took = listened(work, Asked(work, binary), "C", "wait", 330)
    check(answer == "Cancelled" and 295 < took < 315, "nobody answers for five minutes", "%s after %d s" % (answer, took))
    check(told.get("cancelled") is True, "and the dialog is taken down")


def main(binary, policy):
    if os.geteuid() != 0 or os.environ.get("SYSEMBLE_THROWAWAY_SYSTEM") != "yes":
        sys.exit("as root, with SYSEMBLE_THROWAWAY_SYSTEM=yes: this changes the system it runs on")
    work = tempfile.mkdtemp(prefix="lx24-")
    password = secrets.token_hex(12)
    subprocess.run(["useradd", "--no-create-home", USER], check=True)
    try:
        subprocess.run(["chpasswd"], input="%s:%s" % (USER, password), text=True, check=True)
        os.chmod(work, 0o755)
        shutil.copy(binary, os.path.join(work, "check"))
        shutil.copy(os.path.join(HERE, "agent.py"), work)
        shutil.chown(work, USER)
        cases(work, os.path.join(work, "check"), policy, password)
    finally:
        for left in (RULES, INSTALLED):
            if os.path.exists(left):
                os.unlink(left)
        subprocess.run(["userdel", USER], check=False)
        shutil.rmtree(work, ignore_errors=True)
    print("%d failed" % len(failed))
    return 1 if failed else 0


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
