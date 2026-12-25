#!/usr/bin/env python3
"""A stand-in for the helper process whose behaviour a test scripts.

It speaks the control channel of a helper with a window: the answers of
`status`, `frame`, `pause`, `resume`, `keys`, `pointer`, `serial`, `stop` and
`window`, the window's events, `save` and `--restore`. Without `--display` it is a helper without
a window. Everything it shares with the test is beside this file, in the
test's own directory; NAME is the helper's `--name` (`dev`, `dev.t1`):

  timeline.jsonl      one JSON line for every command received and every line
                      sent, by every helper of the test, in order:
                      {"who": NAME, "got": COMMAND} or {"who": NAME, "sent": LINE}
  helpers/NAME/rules/*.json    how to answer a command, see below
  helpers/NAME/events/*.json   what to do without any command, see below
  frame.png           the picture `frame` gives; without it "no picture yet"
  helpers/NAME/save_restore.json   what the ready event and `status` say of
                      saving; without it {"supported": true}
  helpers/NAME/restore-fails       the next start with `--restore` writes to the
                      disk, says this file's text and ends; used once
  helpers/NAME/start-fails         the next start says this file's text and ends;
                      used once
  helpers/NAME/start-held          while it is there a helper that starts has
                      its `state.json` and no machine yet
  helpers/NAME/outlives            while it is there the helper goes on when its
                      runtime is gone, until it is told by a signal
  guest-writes        while it is there the guest writes a line to its disk
                      whenever it is shut down (not when its power is cut)

The guest's memory is a word made when it boots, which `status` tells
("memory"). `save` writes it to a file and `--restore` brings it back.

Rules and events are read in the order of their names, at any time; write a
file under another name first and rename it. A file is removed when it is
used.

A rule: {"cmd": "window", "match": {"action": "open"}, ...}. The first one
whose `cmd` is the command's and whose `match` fields the command all has is
used, once, or every time with "keep": true. What it can say:
  "delay_ms": N       answer that much later
  "until": FILE       answer only once FILE is beside this file
  "never": true       do not answer (and, for `window`, change nothing)
  "error": TEXT       fail with this, changing nothing ("kind": TEXT too)
  "window": {...}     fields to replace in the window state of the answer
  "drop": [NAME...]   fields to leave out of the answer
`shutdown` (a target's power button) ends the helper after its answer, as a
guest that powers off does; a rule with "stay": true makes the guest take no
notice, and one with "error" never lets it hear of it. In the target mode a variable store is made where there is none.
A rule for `stop` says one thing only:
  "events": [{"kind": K, "cause": C}...]   what happens to the window first
Meanwhile every other command is answered, but `window` commands are carried
out one after the other, each one's events before its answer: a late one
holds up those behind it, and until then `status` tells the state from
before it.

An event: {"after_ms": N, ...}, counted from when the file is seen, with
  "kind": K, "cause": C, "window": {...}, "chars": N
                      change the window state so, count `seq` up and send the
                      event (K `open`, `close`, `fullscreen_enter` and
                      `fullscreen_exit` change `open` and `fullscreen`
                      themselves)
  "line": {...}       or: send this line as it is
  "exit": CODE        or: end at once
"""

import json
import os
import queue
import struct
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
STEP = 0.005


def options(argv):
    found = {}
    for index, word in enumerate(argv):
        if word.startswith("--"):
            follows = argv[index + 1] if index + 1 < len(argv) else ""
            found[word[2:]] = "" if follows.startswith("--") else follows
    return found


def now():
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


def write(path, text):
    with open(path + ".tmp", "w") as file:
        file.write(text)
    os.rename(path + ".tmp", path)


class Helper:
    def __init__(self, argv):
        self.options = options(argv)
        self.name = self.options["name"]
        self.state_dir = self.options["state-dir"]
        self.control = os.path.join(self.state_dir, "control")
        self.script = os.path.join(HERE, "helpers", self.name)
        for path in (
            self.control,
            os.path.join(self.state_dir, "logs"),
            os.path.join(self.script, "rules"),
            os.path.join(self.script, "events"),
        ):
            os.makedirs(path, exist_ok=True)
        self.boot_id = "%d-%d" % (os.getpid(), time.time_ns())
        self.started_at = now()
        self.paused = False
        self.saved = False
        self.memory = "memory-" + self.boot_id
        self.lock = threading.RLock()
        self.commands = queue.Queue()
        self.timeline = os.open(
            os.path.join(HERE, "timeline.jsonl"),
            os.O_WRONLY | os.O_APPEND | os.O_CREAT,
            0o600,
        )
        self.window = None
        if self.options.get("display"):
            width, height = self.options["display"].split("x")
            self.window = {
                "seq": 0,
                "open": False,
                "fullscreen": False,
                "resizes": False,
                "width": int(width),
                "height": int(height),
            }
        write(os.path.join(self.state_dir, "helper-args.txt"), " ".join(argv) + "\n")
        variables = os.path.join(self.state_dir, "efi-vars.fd")
        if self.options.get("mode") == "target" and not os.path.exists(variables):
            write(variables, "fresh variables")

    # ---- What it says.

    def note(self, what, line):
        text = json.dumps({"who": self.name, what: line}) + "\n"
        os.write(self.timeline, text.encode())

    def say(self, line):
        """One line, in one write, in the timeline in the same order."""
        with self.lock:
            self.note("sent", line)
            os.write(1, (json.dumps(line) + "\n").encode())

    def write_state(self, state, reason=None):
        write(
            os.path.join(self.state_dir, "state.json"),
            json.dumps(
                {
                    "state": state,
                    "pid": os.getpid(),
                    "boot_id": self.boot_id,
                    "ready": True,
                    "paused": self.paused,
                    "stop_reason": reason,
                    "shutdown_graceful": True if reason else None,
                    "shutdown_ms": 1 if reason else None,
                    "guest_ip": self.address,
                    "ssh_port": 22,
                    "serial_log": os.path.join(self.state_dir, "logs/serial.log"),
                    "started_at": self.started_at,
                    "error": None,
                }
            )
            + "\n",
        )

    def disk(self):
        return self.options.get("disk") or os.path.join(self.state_dir, "vm-disk.img")

    def write_to_disk(self, text):
        with open(self.disk(), "a") as file:
            file.write(text + "\n")

    def save_restore(self):
        try:
            with open(os.path.join(self.script, "save_restore.json")) as file:
                return json.load(file)
        except OSError:
            return {"supported": True}

    def restore(self, path):
        """The memory in the file at `path`, or the end."""
        fails = os.path.join(self.script, "restore-fails")
        if os.path.exists(fails):
            with open(fails) as file:
                why = file.read().strip()
            os.remove(fails)
            self.write_to_disk("a resume that failed")
        else:
            try:
                with open(path) as file:
                    self.memory = json.load(file)["memory"]
                return
            except (OSError, ValueError, KeyError) as error:
                why = str(error)
        print("sysemble-vm: error: cannot restore the saved memory: " + why, file=sys.stderr, flush=True)
        os._exit(4)

    def told_to(self, what):
        return os.path.exists(os.path.join(self.script, what))

    def begin(self):
        """What a start comes to before there is a machine."""
        if self.told_to("start-fails"):
            path = os.path.join(self.script, "start-fails")
            with open(path) as file:
                why = file.read().strip()
            os.remove(path)
            print("sysemble-vm: error: " + why, file=sys.stderr, flush=True)
            os._exit(4)
        if self.told_to("start-held"):
            self.write_state("starting")
            while self.told_to("start-held"):
                time.sleep(STEP)

    def start(self):
        self.address = "192.168.64.200"
        self.begin()
        try:
            with open(os.path.join(self.control, "net")) as file:
                for line in file:
                    if line.startswith("address="):
                        self.address = line[len("address=") :].split("/")[0].strip()
        except OSError:
            pass
        disk = os.path.join(self.state_dir, "vm-disk.img")
        if self.options.get("restore"):
            # The guest is past writing its address and key: they are there.
            self.restore(self.options["restore"])
        else:
            if not os.path.exists(disk):
                open(disk, "w").close()
            key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeHostKeyForTests fake@test\n"
            write(os.path.join(self.control, "ready"), self.started_at + " ready\n")
            write(os.path.join(self.control, "ip.txt"), self.address + "\n")
            write(os.path.join(self.control, "host_ed25519.pub"), key)
        self.write_state("running")
        ready = {
            "event": "ready",
            "state": "running",
            "name": self.name,
            "pid": os.getpid(),
            "boot_id": self.boot_id,
            "guest_ip": self.address,
            "ssh_port": 22,
            "started_at": self.started_at,
            "save_restore": self.save_restore(),
        }
        if self.window:
            ready["window"] = dict(self.window)
        self.say(ready)

    def end(self, reason):
        with self.lock:
            # Stopped after a save, or a peer target: the power is cut.
            cut = self.saved or self.options.get("mode") == "target"
            if not cut and os.path.exists(os.path.join(HERE, "guest-writes")):
                self.write_to_disk("shut down")
            self.write_state("stopped", reason)
            self.say(
                {
                    "event": "teardown",
                    "reason": reason,
                    "graceful": not cut,
                    "ms": 1,
                    "state": "stopped",
                    "paused": False,
                }
            )
            os._exit(0)

    # ---- What the test tells it to do.

    def files(self, kind):
        directory = os.path.join(self.script, kind)
        for name in sorted(os.listdir(directory)):
            if name.endswith(".json"):
                path = os.path.join(directory, name)
                with open(path) as file:
                    yield path, json.load(file)

    def rule_for(self, command):
        for path, rule in self.files("rules"):
            if rule["cmd"] == command.get("cmd") and all(
                command.get(field) == value
                for field, value in rule.get("match", {}).items()
            ):
                if not rule.get("keep"):
                    os.remove(path)
                return rule
        return {}

    def act_by_itself(self):
        while True:
            for path, event in self.files("events"):
                os.remove(path)
                at = time.monotonic() + event.get("after_ms", 0) / 1000
                threading.Thread(target=self.act, args=(at, event), daemon=True).start()
            time.sleep(STEP)

    def act(self, at, event):
        time.sleep(max(0, at - time.monotonic()))
        if "exit" in event:
            with self.lock:
                os._exit(event["exit"])
        if "line" in event:
            return self.say(event["line"])
        self.change(
            event["kind"],
            event.get("cause"),
            event.get("window", {}),
            event.get("chars"),
        )

    # ---- The window.

    def change(self, kind, cause, fields=None, chars=None):
        """One change of the window: its state, `seq` and event as one."""
        with self.lock:
            if kind == "open":
                self.window["open"] = True
            if kind == "close":
                self.window.update(open=False, fullscreen=False)
            if kind in ("fullscreen_enter", "fullscreen_exit"):
                self.window["fullscreen"] = kind == "fullscreen_enter"
            self.window.update(fields or {})
            self.window["seq"] += 1
            event = {"event": "window", "kind": kind, "at": now()}
            if cause is not None:
                event["cause"] = cause
            if chars is not None:
                event["chars"] = chars
            event["window"] = dict(self.window)
            self.say(event)

    def move_window(self, command):
        cause = command["cause"]
        if command["action"] == "close":
            if self.window["fullscreen"]:
                self.change("fullscreen_exit", cause)
            if self.window["open"]:
                self.change("close", cause)
            return
        if not self.window["open"]:
            self.change("open", cause)
        wanted = command.get("fullscreen")
        if wanted is not None and wanted != self.window["fullscreen"]:
            self.change("fullscreen_enter" if wanted else "fullscreen_exit", cause)

    # ---- The commands.

    def work(self, command):
        """What a command's answer holds besides `ok` and `cmd`."""
        name = command.get("cmd")
        if name == "window":
            self.move_window(command)
            return {"ms": 1}
        if name == "status":
            return {
                "ms": 1,
                "state": "running",
                "paused": self.paused,
                "ready": True,
                "memory": self.memory,
                "save_restore": self.save_restore(),
            }
        if name in ("pause", "resume"):
            self.paused = name == "pause"
            self.saved = False
            self.write_state("running")
            return {"ms": 1, "state": "running", "paused": self.paused}
        if name == "save":
            return self.save(command)
        if name == "frame":
            return self.frame(command)
        if name == "keys":
            return {"sent": len(command.get("presses", []))}
        if name == "pointer":
            return {
                "sent": len(command.get("actions", [])),
                "width": self.window["width"],
                "height": self.window["height"],
            }
        if name == "shutdown":
            return {"state": "running", "paused": self.paused}
        if name == "serial":
            data = command.get("data", "")
            return {"sent": len(data) // 4 * 3 - data.count("=")}
        return {"error": "unknown command"}

    def save(self, command):
        path = command["path"]
        if os.path.dirname(path) != os.path.join(self.state_dir, "suspending"):
            return {"error": "the path is not a file in `suspending`", "kind": "invalid"}
        with open(path, "x") as file:
            json.dump({"memory": self.memory}, file)
        self.paused = self.saved = True
        self.write_state("running")
        return {
            "ms": 7,
            "pause_ms": 1,
            "bytes": os.path.getsize(path),
            "state": "running",
            "paused": True,
        }

    def frame(self, command):
        try:
            with open(os.path.join(HERE, "frame.png"), "rb") as file:
                picture = file.read()
        except OSError:
            return {"error": "no picture yet", "kind": "no_picture"}
        with open(command["path"] + ".tmp", "wb") as file:
            file.write(picture)
        os.rename(command["path"] + ".tmp", command["path"])
        width, height = struct.unpack(">II", picture[16:24])
        return {"ms": 1, "seed": str(time.time_ns()), "width": width, "height": height}

    def answer(self, command, rule):
        if rule.get("never"):
            return
        time.sleep(rule.get("delay_ms", 0) / 1000)
        if "until" in rule:
            while not os.path.exists(os.path.join(HERE, rule["until"])):
                time.sleep(STEP)
        with self.lock:
            line = {"ok": True, "cmd": command.get("cmd")}
            if "id" in command:
                line["id"] = command["id"]
            if self.window is None and command.get("cmd") == "window":
                line["error"] = "this machine has no display"
            elif "error" in rule:
                line.update(error=rule["error"])
                if "kind" in rule:
                    line["kind"] = rule["kind"]
            else:
                line.update(self.work(command))
            line["ok"] = "error" not in line
            if self.window and command.get("cmd") in ("status", "window"):
                line["window"] = {**self.window, **rule.get("window", {})}
            for name in rule.get("drop", []):
                line.pop(name, None)
            self.say(line)

    def carry_out_window_commands(self):
        while True:
            self.answer(*self.commands.get())

    def serve(self):
        self.start()
        for loop in (self.act_by_itself, self.carry_out_window_commands):
            threading.Thread(target=loop, daemon=True).start()
        for line in sys.stdin:
            command = json.loads(line)
            with self.lock:
                self.note("got", command)
            if command.get("cmd") == "stop":
                for event in self.rule_for(command).get("events", []):
                    self.change(event["kind"], event["cause"], None, event.get("chars"))
                self.end("stop-command")
            rule = self.rule_for(command)
            if command.get("cmd") == "window":
                self.commands.put((command, rule))
            elif "delay_ms" in rule or "until" in rule:
                threading.Thread(
                    target=self.answer, args=(command, rule), daemon=True
                ).start()
            else:
                self.answer(command, rule)
                heard = "stay" not in rule and "error" not in rule
                if command.get("cmd") == "shutdown" and heard:
                    self.end("guest-stopped")
        while self.told_to("outlives"):
            time.sleep(STEP)
        self.end("stdin-eof")


Helper(sys.argv[1:]).serve()
