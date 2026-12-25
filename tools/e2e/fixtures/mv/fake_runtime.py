#!/usr/bin/env python3
"""For mv_segment_selftest.sh: a stand-in for the runtime, its command line,
the machines and the person, just enough for the MV segment to go through.
Nothing here is a virtual machine and nothing comes on a screen.

    fake_runtime.py host --home <dir> ...   the test host (serves the sockets)
    fake_runtime.py cli <args>              the command line
    fake_runtime.py ssh <args>              a login to the workspace
    fake_runtime.py person <run dir>        reads the suite's output on stdin
                                            and does what DO and ASK lines say

MV_FAKE_FAULT names one thing that this runtime gets wrong, so that the test
sees the check for it fail: shown, socket, resized, lost-character,
window-stays, letter."""
import hashlib
import json
import os
import re
import socket
import subprocess
import sys
import threading
import time

FAULT = os.environ.get("MV_FAKE_FAULT", "")
NOW = "2026-12-24T10:00:00.000Z"
# What the guest's shells find instead of their machine.
STUBS = """systemctl(){ echo active; }; sleep(){ :; }; pkill(){ :; }
stty(){ [ "$1" != size ] || echo 50 160; }
ps(){ echo one; }; mp-events(){ echo "MP-EV-READY /dev/input/event3 0 32767 0 32767"; }
"""


class Refusal(Exception):
    def __init__(self, code, message="", following="", details=None):
        super().__init__(code)
        self.body = {"code": code, "message": message, "next": following}
        if details is not None:
            self.body["details"] = details


def event_digest(kind, cause):
    return hashlib.sha256(json.dumps({"kind": kind, "cause": cause}, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


class Host:
    def __init__(self, home):
        self.home = home
        self.lock = threading.RLock()
        self.envs, self.rows, self.jobs = {}, [], {}
        self.checkpoints = 0
        self.frames = 0

    # -------------------------------------------------------- small parts
    def env(self, name):
        if name not in self.envs:
            raise Refusal("SYSEMBLE_NOT_FOUND")
        return self.envs[name]

    def guest(self, name, file):
        path = os.path.join(self.home, "guest", name)
        os.makedirs(path, exist_ok=True)
        return os.path.join(path, file)

    def peer_dir(self, env, name):
        return os.path.join(self.home, "targets", env, name, "peer")

    def row(self, session, actor, method, target, summary, result="ok", kind=None):
        digest = event_digest(kind, "window" if session == "ui:window" else "system") if kind else "0" * 64
        self.rows.append({"seq": len(self.rows) + 1, "session": session, "actor": actor, "method": method, "target": target, "summary": summary, "result": result, "params_sha256": digest, "duration_ms": 0})

    def event(self, env, name, kind, sentence, system=False):
        method = "target.window" if name else "env.window"
        words = "%s: %s" % (name, sentence) if name else sentence
        self.row("system" if system else "ui:window", "system" if system else "user", method, env, words, kind=kind)

    def window(self, env, name):
        machine = self.env(env)
        return machine["targets"][name]["window"] if name else machine["window"]

    def shape(self, window):
        width = 1024 if FAULT == "resized" and window["open"] else 1280
        return width, 800

    def close_all(self, env, sentence):
        machine = self.env(env)
        for name in [None] + list(machine["targets"]):
            window = self.window(env, name)
            if window and window["open"] and FAULT != "window-stays":
                window.update(open=False, fullscreen=False)
                self.event(env, name, "close", sentence, system=True)

    # ------------------------------------------------------------ methods
    def call(self, method, params, actor, door):
        params = params or {}
        name = params.get("env")
        if method in ("env.window", "target.window", "env.takeover", "env.handback") and not door:
            if FAULT != "socket":
                raise Refusal("SYSEMBLE_USER_IN_CONTROL")
        if method in ("env.window", "target.window"):
            return self.window_call(method, params)
        machine = self.env(name)
        if method == "env.takeover":
            machine["owner"] = "user"
            return {"owner": "user", "checkpoint": self.checkpoint(name, "handover"), "warnings": []}
        if method == "env.handback":
            self.close_all(name, "窗口关闭了（交还）")
            machine["owner"] = "agent"
            return {"owner": "agent", "checkpoint": self.checkpoint(name, "handover"), "warnings": []}
        if method == "env.checkpoint":
            self.close_all(name, "窗口关闭了（检查点）")
            made = self.checkpoint(name, "manual")
            self.row("app" if door else "m1", actor, method, name, "-> " + made)
            return {"checkpoint": made, "kind": "manual", "freeze_ms": 5, "pause_ms": 1, "clone_ms": 0}
        if method in ("env.frame", "target.frame"):
            window = self.window(name, params.get("name"))
            width, height = self.shape(window)
            self.frames += 1
            return {"frame": {"width": width, "height": height, "digest": str(self.frames), "taken_at": "%020d" % time.time_ns()}, "png_base64": "eA=="}
        if method == "testhost.window":
            window = machine["window"]
            return {"snapshot": dict(window), "gate": "open" if window["open"] else "closed"}
        if method == "target.input":
            return self.input(name, params, door)
        if method == "fake.person":
            return self.person(name, params)
        raise Refusal("SYSEMBLE_INTERNAL", "the fake has no " + method)

    def checkpoint(self, env, kind):
        self.checkpoints += 1
        made = "c%d" % self.checkpoints
        self.env(env)["checkpoints"][made] = {"id": made, "kind": kind, "files": dict(self.env(env)["files"]), "typed": self.read(self.guest(env, "mv-typed"))}
        return made

    @staticmethod
    def read(path):
        try:
            with open(path, "rb") as stream:
                return stream.read()
        except OSError:
            return b""

    def window_call(self, method, params):
        env, name = params["env"], params.get("name")
        machine = self.env(env)
        if method == "env.window" and not machine["display"]:
            raise Refusal("SYSEMBLE_INVALID_ARGUMENT", "这台工位没有显示器", "用带 display 的定义重新起")
        if name and machine["targets"][name]["backend"] == "emulated":
            raise Refusal("SYSEMBLE_INVALID_ARGUMENT", "", "用工位页里的画面", {"backend": "emulated", "method": method, "available": "never", "package": None})
        if machine["owner"] != "user":
            raise Refusal("SYSEMBLE_INVALID_ARGUMENT", "", "先接管")
        if os.environ.get("MV_FAKE_NO_SCREEN") and params["action"] == "open":
            raise Refusal("SYSEMBLE_HOST_UNSUPPORTED", "no graphical session")
        window, full = self.window(env, name), params.get("fullscreen")
        window["open"] = params["action"] == "open"
        window["fullscreen"] = window["open"] and (window["fullscreen"] if full is None else full)
        said = [name, params["action"], None if full is None else "fullscreen on" if full else "fullscreen off"]
        self.row("app", "user", method, env, "window: " + " ".join(part for part in said if part))
        return dict(window, resizes=False, width=1280, height=800)

    def input(self, env, params, door):
        machine, name = self.env(env), params["name"]
        if machine["owner"] == "user" and not door:
            raise Refusal("SYSEMBLE_USER_IN_CONTROL")
        log = os.path.join(self.peer_dir(env, name), "serial.log")
        if params.get("to") == "serial":
            text = params["text"].replace("/dev/tty1", self.guest(env, "tty1")).replace("/tmp/mv-typed", self.guest(env, "peer-typed"))
            open(self.guest(env, "tty1"), "a").close()
            with open(log, "ab") as out:
                out.write(params["text"].encode())
                done = subprocess.run(["bash", "-c", STUBS + text], stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=20)
                out.write(done.stdout.replace(b"\n", b"\r\n"))
            return {"sent": len(text)}
        if machine["owner"] == "user" and self.window(env, name)["open"]:
            raise Refusal("SYSEMBLE_BUSY", "", "在窗口里操作，或先关窗口")
        places = [re.fullmatch(r"(\w+):(-?\d+)(?:,(\d+))?", action).groups() for action in params["pointer"]]
        for action, x, y in places:
            if y is not None and (int(x) >= 1280 or int(y) >= 800):
                raise Refusal("SYSEMBLE_INVALID_ARGUMENT", "outside the 1280x800 screen")
        with open(log, "a") as out:
            for action, x, y in places:
                if action == "scroll":
                    out.write("E 2 8 -%s\r\nE 0 0 0\r\n" % x)
                    continue
                self.pointer(out, int(x), int(y), action == "click")
        return {"screen": {"width": 1280, "height": 800}, "sent": len(places)}

    @staticmethod
    def pointer(out, x, y, click):
        out.write("E 3 0 %d\r\nE 3 1 %d\r\nE 0 0 0\r\n" % ((x + 0.5) * 32768 / 1280, (y + 0.5) * 32768 / 800))
        if click:
            out.write("E 1 272 1\r\nE 0 0 0\r\nE 1 272 0\r\nE 0 0 0\r\n")

    def person(self, env, params):
        act, name = params["act"], params.get("name")
        window = self.window(env, name)
        typed = self.guest(env, "peer-typed" if name else "mv-typed")
        if not window["open"]:
            raise Refusal("SYSEMBLE_BUSY", "the person has no window to act on")
        if act == "close":
            window.update(open=False, fullscreen=False)
            self.event(env, name, "close", "窗口关闭了（关闭按钮）")
        elif act in ("enter", "leave"):
            window["fullscreen"] = act == "enter"
            self.event(env, name, "fullscreen_" + act, "进入全屏" if act == "enter" else "退出全屏")
        elif act == "type":
            text = self.read(os.environ["MV_FAKE_CLIPBOARD"])
            count = len(text)
            with open(typed, "ab") as out:
                out.write(text.replace(b"\n", b"\r")[: -1 if FAULT == "lost-character" else None])
            self.event(env, name, "typed", "敲入了 %d 个字符" % count)
        elif act == "keys":
            with open(typed, "ab") as out:
                out.write(params["keys"].encode())
        elif act == "click":
            with open(os.path.join(self.peer_dir(env, name), "serial.log"), "a") as out:
                self.pointer(out, params["x"], params["y"], True)
        return {}

    # --------------------------------------------------- the command line
    def status(self, window):
        width, height = self.shape(window)
        return {"open": window["open"], "fullscreen": window["fullscreen"], "resizes": False, "current_width": width, "current_height": height}

    def cli(self, args):
        flags, words, rest = {}, [], []
        args = list(args)
        while args:
            word = args.pop(0)
            if word == "--":
                rest = args
                break
            if word.startswith("--"):
                key, _, value = word[2:].partition("=")
                if not value and args and not args[0].startswith("--") and key not in ("json", "display", "keep", "wait"):
                    value = args.pop(0)
                flags.setdefault(key, []).append(value)
            else:
                words.append(word)
        one = lambda key: flags.get(key, [None])[0]
        verb = " ".join(words[:2])
        name = words[2] if len(words) > 2 else None
        if verb == "env up":
            name = one("name")
            source = one("from")
            made = {"display": "display" in flags, "owner": "agent", "targets": {}, "checkpoints": {}, "files": {}, "window": {"open": False, "fullscreen": False}, "repo": one("repo")}
            self.envs.setdefault(name, made)
            if source:
                origin, _, point = source.partition(":")
                with open(self.guest(name, "mv-typed"), "wb") as out:
                    out.write(self.env(origin)["checkpoints"][point]["typed"])
            log = os.path.join(self.home, "workspaces", name, "logs")
            os.makedirs(log, exist_ok=True)
            open(os.path.join(log, "helper.log"), "a").close()
            self.listing()
            return {"result": {"state": "ready"}}
        if words and words[0] == "history":
            rows = [row for row in self.rows if row["target"] == one("env") and one("method") in (None, row["method"])]
            return {"records": rows}
        if words and words[0] == "job":
            job = words[-1]
            if words[1] == "logs":
                return {"stdout": "verdict machine ready\n"}
            if words[1] == "cancel":
                self.jobs[job]["state"] = "cancelled"
                log = self.jobs[job]["log"]
                with open(log, "a") as out:
                    out.write("sysemble-vm: display: %s\n" % ("was shown" if FAULT == "shown" else "never shown"))
                os.remove(log)
            return {"state": self.jobs[job]["state"]}
        if words and words[0] == "verify":
            directory = os.path.join(self.home, "runners", "r1-1", "peer")
            os.makedirs(directory, exist_ok=True)
            log = os.path.join(directory, "helper.log")
            open(log, "w").close()
            self.jobs["j1"] = {"state": "running", "log": log}
            return {"job": "j1"}
        if verb == "env checkpoint" and name == "list":
            return {"checkpoints": [{"id": each["id"], "kind": each["kind"]} for each in self.env(words[3])["checkpoints"].values()]}
        machine = self.env(name)
        if verb == "env status":
            answer = {"state": "ready", "owner": machine["owner"], "ssh": {"host": name, "user": "dev", "key": "k", "port": 22}}
            if machine["display"]:
                window = self.status(machine["window"])
                window["window_open"] = window.pop("open")
                answer["display"] = dict(window, width=1280, height=800, window_known=True, window_as_of=NOW)
            return answer
        if verb == "env rm":
            del self.envs[name]
            self.listing()
            return {}
        if verb == "env down":
            return {}
        if verb == "env checkpoint":
            return self.call("env.checkpoint", {"env": name}, "agent", False)
        if verb == "env restore":
            machine["files"] = dict(machine["checkpoints"][words[3]]["files"])
            return {"state": "ready"}
        if verb == "env frame":
            return self.call("env.frame", {"env": name}, "agent", False)
        if verb == "env exec":
            if machine["owner"] == "user":
                raise Refusal("SYSEMBLE_USER_IN_CONTROL")
            command = " ".join(rest)
            wrote = re.search(r"echo (\w+) > (/home/dev/\S+)", command)
            if wrote:
                machine["files"][wrote.group(2)] = wrote.group(1)
            if "fetch.sh" in command:
                with open(os.path.join(machine["repo"], "mp", "debian.raw"), "w") as out:
                    out.write("a small image")
                return {"stdout": "qcow2_sha512=00\n"}
            if "inject" in command:
                return {"stdout": "injected\n"}
            if rest[0] == "cat":
                return {"stdout": machine["files"].get(rest[1], "")}
            if rest[0] == "od":
                return {"stdout": self.read(self.guest(name, "mv-typed")).hex(" ")}
            return {"stdout": "", "exit_code": 0}
        if words[0] == "target":
            return self.cli_target(words[1], name, machine, one, flags)
        raise Refusal("SYSEMBLE_INTERNAL", "the fake has no " + " ".join(words))

    def cli_target(self, verb, env, machine, one, flags):
        targets, which = machine["targets"], one("name")
        if verb == "list":
            return {"targets": [{"name": each} for each in targets]}
        if verb == "up":
            if machine["owner"] == "user":
                raise Refusal("SYSEMBLE_USER_IN_CONTROL")
            backend = "peer" if "peer" in one("file") else "emulated"
            targets[which] = {"backend": backend, "state": "running", "window": {"open": False, "fullscreen": False} if backend == "peer" else None}
            if backend == "peer":
                os.makedirs(self.peer_dir(env, which), exist_ok=True)
                with open(os.path.join(self.peer_dir(env, which), "serial.log"), "w") as out:
                    out.write("root@debian:~# ")
            return {"backend": backend}
        if which not in targets:
            raise Refusal("SYSEMBLE_NOT_FOUND")
        target = targets[which]
        log = os.path.join(self.peer_dir(env, which), "serial.log")
        if verb == "down":
            if "keep" in flags:
                target["state"] = "stopped"
                with open(os.path.join(self.peer_dir(env, which), "helper.log"), "w") as out:
                    out.write("sysemble-vm: display: %s\n" % ("was shown" if FAULT == "shown" else "never shown"))
            else:
                del targets[which]
            return {}
        if verb == "status":
            answer = {"state": target["state"], "backend": target["backend"]}
            if target["window"]:
                answer["window"] = dict(self.status(target["window"]), known=True, as_of=NOW)
            return answer
        if verb == "wait":
            if one("serial") == "MP-EV-END":
                with open(log, "a") as out:
                    out.write("MP-EV-END\r\n")
            return {}
        if verb == "input":
            return self.call("target.input", {"env": env, "name": which, "pointer": flags["pointer"]}, "agent", False)
        if verb == "serial":
            return {"text": self.read(log).decode()}
        raise Refusal("SYSEMBLE_INTERNAL", "the fake has no target " + verb)

    # For the stand-in of pgrep: the helpers' command lines.
    def listing(self):
        with open(os.path.join(self.home, "run", "helpers"), "w") as out:
            for number, (name, machine) in enumerate(self.envs.items()):
                out.write("%d sysemble-vm serve --name %s%s\n" % (4000000 + number, name, " --display 1280x800" if machine["display"] else ""))


def serve(path, answer):
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    listener.bind(path)
    listener.listen(16)

    def one(stream):
        with stream, stream.makefile("r", encoding="utf-8") as reader:
            line = reader.readline()
            if line:
                stream.sendall((json.dumps(answer(json.loads(line))) + "\n").encode())

    def loop():
        while True:
            stream, _ = listener.accept()
            threading.Thread(target=one, args=(stream,), daemon=True).start()

    threading.Thread(target=loop, daemon=True).start()


def host(args):
    home = args[args.index("--home") + 1]
    run = os.path.join(home, "run")
    os.makedirs(run, exist_ok=True)
    fake = Host(home)

    def frame(door):
        def answer(request):
            try:
                with fake.lock:
                    actor = "user" if door else "agent"
                    return {"id": request["id"], "result": fake.call(request["method"], request["params"], actor, door)}
            except Refusal as refusal:
                return {"id": request["id"], "error": refusal.body}
        return answer

    def command(request):
        try:
            with fake.lock:
                return {"ok": True, "data": fake.cli(request["args"])}
        except Refusal as refusal:
            return {"ok": False, "error": refusal.body}

    for name, answer in (("api.sock", frame(False)), ("user-door.sock", frame(True)), ("cli.sock", command)):
        path = os.path.join(run, name)
        if os.path.exists(path):
            os.remove(path)
        serve(path, answer)
    print("ready " + os.path.join(run, "api.sock"), flush=True)
    while True:
        time.sleep(60)


def ask(path, request):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
        stream.connect(path)
        stream.sendall((json.dumps(request) + "\n").encode())
        with stream.makefile("r", encoding="utf-8") as reader:
            return json.loads(reader.readline())


def cli(args):
    answer = ask(os.path.join(os.environ["SYSEMBLE_HOME"], "run", "cli.sock"), {"args": args})
    print(json.dumps(answer))
    return 0 if answer["ok"] else 64


def ssh(args):
    env, command = args[-2].split("@")[1], args[-1]
    home = os.environ["SYSEMBLE_HOME"]
    if "desktop-window.sh" in command:
        return 0
    directory = os.path.join(home, "guest", env)
    os.makedirs(directory, exist_ok=True)
    command = command.replace("/home/dev/", directory + "/")
    return subprocess.run(["bash", "-c", STUBS + command]).returncode


def person(run):
    home = os.path.join(run, "mv", "home")
    door = os.path.join(home, "run", "user-door.sock")

    def act(**params):
        ask(door, {"id": "p", "method": "fake.person", "params": params})

    for line in sys.stdin:
        print(line, end="", flush=True)
        asked = re.match(r"     (DO  |ASK ) (R\d+) (.*)", line)
        if not asked:
            continue
        kind, check, text = asked.groups()
        env = "mv-" + re.search(r"mv-([0-9a-f]{6})", open(os.path.join(home, "run", "helpers")).read()).group(1)
        time.sleep(0.2)
        if kind.strip() == "ASK":
            path = re.search(r"echo (\S+) > (\S+)", text)
            with open(path.group(2), "w") as out:
                out.write("28\n" if path.group(1) == "NUMBER" else "yes\n")
        elif "green button" in text:
            act(env=env, act="enter")
        elif "Leave full screen" in text or "Control-Command-F" in text:
            act(env=env, act="leave")
            if FAULT == "letter" and "Control" in text:
                act(env=env, act="keys", keys="\x06")
        elif "close button" in text:
            act(env=env, act="close")
        elif "CLICK ME" in text:
            act(env=env, act="click", name="pe", x=640, y=395)
        elif "type the text" in text or "Command-Shift-V" in text:
            act(env=env, act="type", name="pe" if check == "R617" else None)
        elif "hold down the J key" in text:
            act(env=env, act="keys", keys="j" * 40)
        elif "press the A key" in text:
            act(env=env, act="keys", keys="a")
        else:
            print("the fake person does not know what to do", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit({"host": host, "cli": cli, "ssh": ssh}[sys.argv[1]](sys.argv[2:]) if sys.argv[1] != "person" else person(sys.argv[2]))
