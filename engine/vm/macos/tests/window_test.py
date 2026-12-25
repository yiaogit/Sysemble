#!/usr/bin/env python3
"""Offscreen window-protocol tests for the macOS helper (MV acceptance 13-16).

Run only through `tests/vm_test.sh --window`; the caller sets
SYSEMBLE_VM_HELPER / SYSEMBLE_VM_IMAGE_DIR.  Every helper that can receive an
open command starts with SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN=1 here, so no
window is ever put on a host screen.  One VM boots at a time for the state
machine, the action injections, pre-ready, tracking, screen fitting,
no-window/no-screen paths, the full-screen timeout, typing the clipboard's
text and the peer target.
"""

import datetime
import json
import os
import queue
import signal
import shutil
import subprocess
import sys
import threading
import time

from control_test import Driver, Helper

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


def check(condition, name, detail=""):
    if condition:
        pass_check(name, detail)
    else:
        fail_check(name, detail)
    return condition


def set_switches(offscreen=True, no_screen=False, unstable=False, actions=False):
    names = ("SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN",
             "SYSEMBLE_VM_TEST_WINDOW_NO_SCREEN",
             "SYSEMBLE_VM_TEST_WINDOW_FULLSCREEN_UNSTABLE",
             "SYSEMBLE_VM_TEST_WINDOW_ACTIONS")
    for name in names:
        os.environ.pop(name, None)
    if offscreen:
        os.environ["SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN"] = "1"
    if no_screen:
        os.environ["SYSEMBLE_VM_TEST_WINDOW_NO_SCREEN"] = "1"
    if unstable:
        os.environ["SYSEMBLE_VM_TEST_WINDOW_FULLSCREEN_UNSTABLE"] = "1"
    if actions:
        os.environ["SYSEMBLE_VM_TEST_WINDOW_ACTIONS"] = "1"


class Wire:
    """The helper's line stream with no implicit reply assumptions."""

    def __init__(self, helper):
        self.h = helper
        self.events = []
        self.inbox = []
        self.log = []

    def _record(self, obj):
        self.log.append(obj)
        if "event" in obj:
            self.events.append(obj)
            self.h.events.append(obj)

    def send(self, obj):
        self.h.proc.stdin.write(json.dumps(obj) + "\n")
        self.h.proc.stdin.flush()

    def next(self, timeout=20):
        if not self.inbox:
            obj = self.h.read_object(timeout)
            self._record(obj)
            self.inbox.append(obj)
        return self.inbox.pop(0)

    def wait_for(self, predicate, timeout=20):
        """Return the first matching object, leaving other received ones queued."""
        deadline = time.perf_counter() + timeout
        while True:
            for i, obj in enumerate(self.inbox):
                if predicate(obj):
                    self.inbox.pop(i)
                    return obj
            left = deadline - time.perf_counter()
            if left <= 0:
                raise AssertionError("timed out; inbox has %r" % (self.inbox[-4:],))
            obj = self.h.read_object(left)
            self._record(obj)
            self.inbox.append(obj)

    def rpc(self, obj, timeout=20):
        """Write one command, collect its reply, and return events seen."""
        before_log = len(self.log)
        before_events = len(self.events)
        self.send(obj)
        started = time.perf_counter()
        def matches(got):
            if "event" in got or got.get("cmd") != obj.get("cmd"):
                return False
            if "id" in obj and got.get("id") != obj["id"]:
                return False
            return True
        reply = self.wait_for(matches, timeout)
        return reply, (time.perf_counter() - started) * 1000.0, self.log[before_log:]


class TargetHelper:
    """A minimal `serve --mode target --control-stdin` child for window tests."""

    def __init__(self, state_dir):
        self.state_dir = state_dir
        self.stderr_path = os.path.join(state_dir, "helper.log")
        self.events = []
        self._stderr = open(self.stderr_path, "wb")
        self.disk = os.path.join(state_dir, "target-disk.img")
        image = os.path.join(os.environ["SYSEMBLE_VM_IMAGE_DIR"], "disk.img")
        subprocess.run(["cp", "-c", image, self.disk], check=True)
        env = dict(os.environ)
        env["SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN"] = "1"
        self.proc = subprocess.Popen(
            [os.environ["SYSEMBLE_VM_HELPER"], "serve", "--mode", "target",
             "--state-dir", state_dir, "--name", "peer", "--disk", self.disk,
             "--display", "1024x768", "--control-stdin"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self._stderr,
            text=True, bufsize=1, env=env,
        )
        self._lines = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            self._lines.put(line.rstrip("\n"))
        self._lines.put(None)

    def read_object(self, timeout):
        try:
            line = self._lines.get(timeout=timeout)
        except queue.Empty:
            raise AssertionError("timed out waiting for a target stdout line")
        if line is None:
            raise AssertionError("target stdout reached EOF")
        obj = json.loads(line)
        if ("cmd" in obj) == ("event" in obj):
            raise AssertionError("target line needs exactly one of cmd/event: %r" % (line,))
        return obj

    def wait_event(self, name, timeout=30):
        deadline = time.perf_counter() + timeout
        while True:
            obj = self.read_object(max(0.01, deadline - time.perf_counter()))
            if "event" in obj:
                self.events.append(obj)
                if obj.get("event") == name:
                    return obj

    def close(self):
        if self.proc.poll() is None:
            try:
                self.proc.kill()
            except OSError:
                pass
        try:
            self.proc.wait(timeout=5)
        except Exception:
            pass
        try:
            self._stderr.close()
        except OSError:
            pass

def start(driver, name, extra=()):
    return driver.start(name, extra_args=["--display", "1024x768", "--no-repo", *extra],
                        repo=False, ready_timeout=180)


def close_and_wait(helper, timeout=30):
    helper.close_stdin()
    return helper.wait_exit(timeout)


def is_window(obj):
    return isinstance(obj.get("window"), dict) and set(obj["window"]) == {
        "seq", "open", "fullscreen", "resizes", "width", "height"
    }


def window_ok(obj, seq, open_, fullscreen, width=1024, height=768):
    return (obj.get("seq") == seq and obj.get("open") is open_
            and obj.get("fullscreen") is fullscreen and obj.get("resizes") is False
            and obj.get("width") == width and obj.get("height") == height)


def event_ok(event, kind, cause, seq, open_, fullscreen, width=1024, height=768):
    return (event.get("event") == "window" and event.get("kind") == kind
            and event.get("cause") == cause and is_window(event)
            and window_ok(event["window"], seq, open_, fullscreen, width, height)
            and "chars" not in event)


def rfc3339(value):
    if not isinstance(value, str):
        return False
    try:
        parsed = datetime.datetime.fromisoformat(value.replace("Z", "+00:00"))
        return parsed.tzinfo is not None
    except ValueError:
        return False


def event_common_ok(event):
    return (isinstance(event.get("at"), str) and rfc3339(event["at"])
            and is_window(event))


def protocol_case(driver):
    """Acceptance 13: the command/state/reply/event sequence without a screen."""
    h = start(driver, "protocol")
    try:
        ready = h.events[0] if h.events else None
        check(ready is not None and ready.get("event") == "ready"
              and is_window(ready) and window_ok(ready["window"], 0, False, False),
              "ready already carries window:seq 0, closed, windowed, resizes false",
              json.dumps(ready.get("window") if ready else None, sort_keys=True))
        check(not [e for e in h.events if e.get("event") == "window"],
              "window events begin only after a window command")

        w = Wire(h)
        status, _, _ = w.rpc({"cmd": "status"})
        check(status.get("ok") is True and is_window(status)
              and window_ok(status["window"], 0, False, False),
              "status before any window command has the initial W")
        check(status.get("display", {}).get("shown") is False,
              "display.shown is false before any window command (offscreen)")
        unknown, _, _ = w.rpc({"cmd": "test-window", "do": "state"})
        check(unknown.get("ok") is False
              and unknown.get("error") == "unknown command: test-window",
              "test-window is an unknown command without its environment switch")

        # 1: closed, no fullscreen -> one open transition.
        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 1, "action": "open", "cause": "app",
            "title": "First", "lang": "en",
        })
        evs = [x for x in seen if x.get("event") == "window"]
        check(reply.get("ok") is True and reply.get("cmd") == "window"
              and reply.get("id") == 1 and isinstance(reply.get("ms"), int)
              and reply.get("window") is not None,
              "window open success reply has ok/cmd/id/ms/window")
        check(len(evs) == 1 and event_common_ok(evs[0])
              and event_ok(evs[0], "open", "app", 1, True, False),
              "first open emits exactly open seq 1 before its reply")
        check(seen[-1].get("cmd") == "window" and seen[-1].get("id") == 1,
              "window open reply is after the open event, not before it")
        check("First — guest screen; input goes to the guest" in h.stderr_text()
              and "window-title=" in h.stderr_text(),
              "title is the command's title plus the English guest-screen suffix")

        # 2: close; 3: close again is a success with no event.
        reply, ms, seen = w.rpc({"cmd": "window", "id": 2, "action": "close", "cause": "system"})
        evs = [x for x in seen if x.get("event") == "window"]
        check(len(evs) == 1 and event_ok(evs[0], "close", "system", 2, False, False),
              "close emits close seq 2 with the command's cause before the reply")
        check(reply.get("ok") is True and window_ok(reply.get("window"), 2, False, False),
              "close reply carries the closed W")

        reply, ms, seen = w.rpc({"cmd": "window", "id": 3, "action": "close", "cause": "app"})
        check(not [x for x in seen if x.get("event") == "window"]
              and reply.get("ok") is True and window_ok(reply.get("window"), 2, False, False),
              "repeated close succeeds without an event and leaves seq alone")
        check(ms < 1000, "repeated close is immediate", "%.1fms" % ms)

        # 4: open fullscreen: exactly open then fullscreen_enter, seq +2.
        trace_before = h.stderr_text()
        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 4, "action": "open", "fullscreen": True,
            "cause": "app", "title": "全屏", "lang": "zh",
        })
        evs = [x for x in seen if x.get("event") == "window"]
        check(len(evs) == 2
              and event_ok(evs[0], "open", "app", 3, True, False)
              and event_ok(evs[1], "fullscreen_enter", "app", 4, True, True),
              "open fullscreen is two transitions: open seq 3, fullscreen_enter seq 4")
        check(reply.get("ok") is True and window_ok(reply.get("window"), 4, True, True),
              "open fullscreen reply carries the fullscreen W seq 4")
        trace = h.stderr_text()[len(trace_before):]
        check(trace.find("window-visible") >= 0
              and trace.find("window-visible") < trace.find("fullscreen-toggle"),
              "full screen is requested only after the window is recorded visible")
        check("全屏 — 客户机画面，输入会送进客户机" in h.stderr_text(),
              "open lang zh sets the Chinese title suffix")
        check("编辑" in h.stderr_text() and "视图" in h.stderr_text(),
              "open lang zh rebuilds the Edit and View menus")

        # 5: open without `fullscreen` while open stays fullscreen.
        trace_before = h.stderr_text()
        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 5, "action": "open", "cause": "system",
            "title": "Again", "lang": "en",
        })
        check(not [x for x in seen if x.get("event") == "window"]
              and reply.get("ok") is True and window_ok(reply.get("window"), 4, True, True),
              "repeated open while fullscreen sends no event and keeps fullscreen")
        check("Again — guest screen; input goes to the guest" in h.stderr_text()
              and "Edit" in h.stderr_text(),
              "repeated open resets title and menu language")

        check("activation-policy=" not in h.stderr_text()[len(trace_before):],
              "repeated open does not set the application's run mode again")

        # 6: open fullscreen:true while already fullscreen -> no event.
        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 6, "action": "open", "fullscreen": True,
            "cause": "app", "title": "Again2", "lang": "en",
        })
        check(not [x for x in seen if x.get("event") == "window"]
              and window_ok(reply.get("window"), 4, True, True),
              "open fullscreen:true while already fullscreen is a no-op")

        # 7: open fullscreen:false exits fullscreen, one transition.
        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 7, "action": "open", "fullscreen": False,
            "cause": "app", "title": "Windowed", "lang": "en",
        })
        evs = [x for x in seen if x.get("event") == "window"]
        check(len(evs) == 1 and event_ok(evs[0], "fullscreen_exit", "app", 5, True, False)
              and window_ok(reply.get("window"), 5, True, False),
              "open fullscreen:false emits only fullscreen_exit seq 5")

        # 8: close; 9: repeated close; 10: open full; 11: close full.
        reply, ms, seen = w.rpc({"cmd": "window", "id": 8, "action": "close", "cause": "app"})
        evs = [x for x in seen if x.get("event") == "window"]
        check(len(evs) == 1 and event_ok(evs[0], "close", "app", 6, False, False),
              "close from windowed is one close seq 6")
        reply, ms, seen = w.rpc({"cmd": "window", "id": 9, "action": "close", "cause": "system"})
        check(not [x for x in seen if x.get("event") == "window"]
              and window_ok(reply.get("window"), 6, False, False),
              "close while closed again leaves seq 6")

        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 10, "action": "open", "fullscreen": True,
            "cause": "system", "title": "Full", "lang": "en",
        })
        evs = [x for x in seen if x.get("event") == "window"]
        check([x.get("kind") for x in evs] == ["open", "fullscreen_enter"]
              and [x.get("window", {}).get("seq") for x in evs] == [7, 8]
              and [x.get("cause") for x in evs] == ["system", "system"],
              "closed -> open fullscreen is still open seq 7 then enter seq 8")

        reply, ms, seen = w.rpc({"cmd": "window", "id": 11, "action": "close", "cause": "app"})
        evs = [x for x in seen if x.get("event") == "window"]
        check([x.get("kind") for x in evs] == ["fullscreen_exit", "close"]
              and [x.get("window", {}).get("seq") for x in evs] == [9, 10]
              and all(event_common_ok(x) for x in evs)
              and window_ok(reply.get("window"), 10, False, False),
              "close from fullscreen exits fullscreen seq 9 then closes seq 10")

        status, _, _ = w.rpc({"cmd": "status"})
        check(window_ok(status.get("window"), 10, False, False)
              and status.get("display", {}).get("shown") is False,
              "status follows W seq 10 and display.shown is false offscreen")

        # Acceptance 14's application-mode part: ten open/close cycles.
        previous_seq = 10
        regular_before = h.stderr_text().count("activation-policy=regular")
        accessory_before = h.stderr_text().count("activation-policy=accessory")
        all_ordered = True
        for i in range(10):
            title = "Cycle %d" % i
            trace_before = h.stderr_text()
            reply, ms, seen = w.rpc({
                "cmd": "window", "id": 20 + 2 * i, "action": "open",
                "cause": "app", "title": title, "lang": "en",
            })
            trace_after = h.stderr_text()[len(trace_before):]
            evs = [x for x in seen if x.get("event") == "window"]
            previous_seq += 1
            if not (len(evs) == 1 and evs[0].get("kind") == "open"
                    and evs[0].get("window", {}).get("seq") == previous_seq
                    and reply.get("ok") is True
                    and reply.get("window", {}).get("seq") == previous_seq):
                all_ordered = False
            # This slice must contain this cycle's own screen-side record, not
            # merely a matching line from the first cycle.
            if not ("menu-titles=" in trace_after and "focus-view" in trace_after
                    and "activation-policy=regular" in trace_after
                    and "order-front" in trace_after):
                all_ordered = False
            before_close = h.stderr_text()
            reply, ms, seen = w.rpc({
                "cmd": "window", "id": 21 + 2 * i, "action": "close", "cause": "app",
            })
            trace_close = h.stderr_text()[len(before_close):]
            if "activation-policy=accessory" not in trace_close:
                all_ordered = False
            previous_seq += 1
            if not (reply.get("ok") is True
                    and reply.get("window", {}).get("seq") == previous_seq):
                all_ordered = False
        check(all_ordered, "ten open/close cycles keep seq correct and menu/focus/policy records present")
        check(h.stderr_text().count("activation-policy=regular") - regular_before == 10
              and h.stderr_text().count("activation-policy=accessory") - accessory_before == 10,
              "each of ten opens switches to regular, each close switches back to accessory")
        check(previous_seq == 30 and window_ok((lambda r: r[0].get("window"))(w.rpc({"cmd": "status"})),
                                                         30, False, False),
              "state after ten cycles is seq 30, closed")

        # The final stream still tracks the last window state.
        stderr = h.stderr_text()
        check("window is on screen" not in stderr,
              "with the offscreen switch no on-screen log is written")
        check("Enter Full Screen" in stderr and "Close Window" in stderr,
              "the app menu has the fullscreen and close items")

        rc = close_and_wait(h)
        check(rc == 0, "window-protocol helper stops cleanly", "exit=%r" % rc)
    finally:
        if h is not None and h.proc.poll() is None:
            h.finish()



def tw(w, verb, timeout=10, **extra):
    request = {"cmd": "test-window", "do": verb}
    request.update(extra)
    reply, _, _ = w.rpc(request, timeout)
    return reply


def tw_state(w):
    reply = tw(w, "state")
    if not reply.get("ok") or not isinstance(reply.get("info"), dict):
        raise AssertionError("test-window state failed: %r" % (reply,))
    return reply["info"]


def tw_events(w, clear=False):
    reply = tw(w, "events", clear=clear)
    if not reply.get("ok"):
        raise AssertionError("test-window events failed: %r" % (reply,))
    return reply.get("events", [])


def wait_phase(w, wanted, timeout=2.5):
    deadline = time.perf_counter() + timeout
    while time.perf_counter() < deadline:
        if tw_state(w)["phase"] == wanted:
            return True
        time.sleep(0.01)
    return False


def ordered_substrings(text, parts):
    at = 0
    for part in parts:
        found = text.find(part, at)
        if found < 0:
            return False
        at = found + len(part)
    return True


def actions_case(driver):
    """The env-gated injection hook and the non-fullscreen review fixes."""
    set_switches(offscreen=True, actions=True)
    h = start(driver, "actions")
    w = Wire(h)
    try:
        info = tw_state(w)
        check(info.get("viewHost") == "placeholder",
              "the initial view is in the placeholder window, not the display window")
        check(info.get("phase") == "windowed"
              and info.get("windowState", {}).get("seq") == 0,
              "initial test-window state is windowed, seq 0")
        check(info.get("dictationMenuDisabled") is True
              and info.get("characterPaletteMenuDisabled") is True,
              "the dictation and character-palette menu defaults are set before finishLaunching")
        items = info.get("menuItems", [])
        check(all("quit" not in title.lower() and "退出" not in title for title in items)
              and any("Close Window" in title for title in items)
              and any("Enter Full Screen" in title for title in items),
              "the app menu has Close Window and no Quit item")

        # Simulate the system adding its own edit-menu entries inside the
        # action that opens the menu, so the periodic cleanup cannot mask it.
        title_clean = tw(w, "menu-inject-and-will-open", menu="edit",
                         title="Writing Tools")
        check("Writing Tools" in title_clean.get("before", [])
              and "Writing Tools" not in title_clean.get("after", []),
              "menuWillOpen removes a system-added item from that menu by title")
        action_clean = tw(w, "menu-inject-and-will-open", menu="edit",
                          title="Not a tab item", action="toggleTabBar:")
        check("Not a tab item" in action_clean.get("before", [])
              and "Not a tab item" not in action_clean.get("after", []),
              "menuWillOpen removes a system-added item from that menu by action")

        # #14/#15: activation order and a visible-check record.
        trace_before = h.stderr_text()
        reply, _, _ = w.rpc({
            "cmd": "window", "id": 1, "action": "open", "cause": "app",
            "title": "Actions", "lang": "en",
        })
        trace = h.stderr_text()[len(trace_before):]
        check(reply.get("ok") is True and reply.get("window", {}).get("open") is True,
              "window open succeeds in the action-driven case")
        check(ordered_substrings(trace, [
            "activation-policy=regular", "window-test: activate", "order-front",
            "main-window", "focus-view", "window-visible",
        ]),
            "open switches to regular, activates, orders front as main, focuses and confirms visibility")
        info = tw_state(w)
        check(info.get("viewHost") == "display" and info.get("firstResponderIsView") is True
              and info.get("windowState", {}).get("open") is True,
              "after open the view is in the display window and is first responder")

        # #16/#20: go through the stored local-monitor closure itself.  The
        # shortcut key code remains swallowed until its key-up after the
        # modifier keys have already gone up.
        tw(w, "events", clear=True)
        down_replies = []
        for code, mods in [(59, ["control"]), (55, ["control", "command"])]:
            down_replies.append(tw(w, "key", type="flagsChanged", keyCode=code,
                                   modifiers=mods).get("consumed"))
        check(down_replies == [False, False],
              "modifier-down flagsChanged events reach the view before the shortcut")
        reply = tw(w, "key", down=True, keyCode=3, characters="f",
                   charactersIgnoringModifiers="f", modifiers=["control", "command"])
        check(reply.get("consumed") is True,
              "ctrl-command-F keyDown is claimed through the monitor closure entry")
        check(wait_phase(w, "fullscreen"), "claimed ctrl-command-F toggles full screen")
        modifier_events = tw_events(w, clear=True)
        released_flags = [e for e in modifier_events
                          if e.get("type") == "flagsChanged" and e.get("flags") == 0x100]
        check(len(modifier_events) == 10
              and len(released_flags) == 8
              and set(e.get("keyCode") for e in released_flags)
                  == {56, 60, 59, 62, 58, 61, 55, 54},
              "intercepting the shortcut sends all eight modifier key-ups with no-modifier flags")
        for code, mods in [(55, ["control"]), (59, [])]:
            reply = tw(w, "key", type="flagsChanged", keyCode=code, modifiers=mods)
            check(reply.get("consumed") is True,
                  "the real modifier release after a shortcut is swallowed (key %d)" % code)
        check(tw_events(w) == [],
              "the swallowed modifier releases do not also reach the view")
        reply = tw(w, "key", type="flagsChanged", keyCode=56, modifiers=["shift"])
        check(reply.get("consumed") is False,
              "after all modifiers are up, a new flagsChanged event passes again")
        tw(w, "key", type="flagsChanged", keyCode=56, modifiers=[])
        tw_events(w, clear=True)
        reply = tw(w, "key", down=True, isARepeat=True, keyCode=3,
                   characters="f", charactersIgnoringModifiers="f", modifiers=[])
        check(reply.get("consumed") is True,
              "a repeated F after the modifiers leave is still swallowed")
        reply = tw(w, "key", down=False, keyCode=3, characters="f",
                   charactersIgnoringModifiers="f", modifiers=[])
        check(reply.get("consumed") is True, "the shortcut key's keyUp is swallowed too")
        check(tw_events(w) == [], "the shortcut tail never reaches the view")
        reply = tw(w, "key", down=True, keyCode=3, characters="f",
                   charactersIgnoringModifiers="f", modifiers=[])
        check(reply.get("consumed") is False, "after keyUp a plain F reaches the view again")
        tw(w, "key", down=False, keyCode=3, characters="f",
           charactersIgnoringModifiers="f", modifiers=[])

        # The other claimed shortcut uses shift as well; its modifier
        # downs are already in the view, so the same cleanup applies.
        tw(w, "events", clear=True)
        check(tw(w, "key", type="flagsChanged", keyCode=56,
                 modifiers=["shift"]).get("consumed") is False,
              "shift-down flagsChanged reaches the view before command-shift-V")
        check(tw(w, "key", type="flagsChanged", keyCode=55,
                 modifiers=["command", "shift"]).get("consumed") is False,
              "command-down flagsChanged reaches the view before command-shift-V")
        reply = tw(w, "key", down=True, keyCode=9, characters="v",
                   charactersIgnoringModifiers="v", modifiers=["command", "shift"])
        check(reply.get("consumed") is True,
              "command-shift-V is claimed through the monitor closure entry")
        cv_events = tw_events(w, clear=True)
        check(len([e for e in cv_events if e.get("type") == "flagsChanged"
                   and e.get("flags") == 0x100]) == 8
              and any(e.get("type") == "flagsChanged" and e.get("flags") != 0x100
                      for e in cv_events),
              "command-shift-V also releases all modifiers it intercepted")
        for code, mods in [(55, ["shift"]), (56, [])]:
            check(tw(w, "key", type="flagsChanged", keyCode=code, modifiers=mods)
                  .get("consumed") is True,
                  "command-shift-V modifier releases are swallowed")
        check(tw(w, "key", down=False, keyCode=9, characters="v",
                 charactersIgnoringModifiers="v", modifiers=[]).get("consumed") is True,
              "the command-shift-V keyUp is swallowed")
        check(tw_events(w) == [],
              "command-shift-V and its modifier cleanup do not reach the view")

        # #5 menu path: source is window and it exits the same state machine.
        before_events = len(h.events)
        tw(w, "menu-fullscreen")
        new_events = [e for e in h.events[before_events:] if e.get("event") == "window"]
        check(len(new_events) == 1 and new_events[0].get("kind") == "fullscreen_exit"
              and new_events[0].get("cause") == "window",
              "menu full-screen actions use the window source and exit full screen")
        check(wait_phase(w, "windowed"), "menu full-screen returned to windowed")

        # #17/#22: losing main-window status returns all modifiers unless
        # the queryable switch says this moment must not be interrupted.
        info = tw_state(w)
        check(info.get("resignMainReleasesModifiers") is True,
              "resign-main modifier release is on by default and queryable")
        tw(w, "events", clear=True)
        tw(w, "set-resign-main-release", enabled=False)
        tw(w, "resign-main")
        check(tw_events(w) == [],
              "the resign-main modifier-release switch can hold back the release")
        tw(w, "set-resign-main-release", enabled=True)
        tw(w, "events", clear=True)
        tw(w, "resign-main")
        rele = tw_events(w, clear=True)
        flags_events = [e for e in rele if e.get("type") == "flagsChanged"]
        check(len(flags_events) == 8
              and all(e.get("flags") == 0x100 for e in flags_events),
              "resigning main sends all eight modifier key-ups with no-modifier flags")

        # #4: a user-initiated termination cancels and uses the window close
        # path (cause window), leaving the helper and VM alive.
        reply = tw(w, "application-terminate")
        check(reply.get("terminationReply") == "cancel",
              "a user termination request answers terminateCancel")
        w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "close", 2)
        info = tw_state(w)
        check(info.get("windowState", {}).get("open") is False
              and info.get("viewHost") == "placeholder" and h.proc.poll() is None,
              "user termination hides the window by cause window and the helper stays alive")
        check(any(e.get("event") == "window" and e.get("kind") == "close"
                  and e.get("cause") == "window" for e in h.events),
              "the termination-triggered close event has cause window")
        alive, _, _ = w.rpc({"cmd": "status"})
        check(alive.get("ok") is True, "helper still answers status after cancelled termination")

        # #1 and the pointer-location small fix: inspect the actual events that
        # the close path sent to the view.
        r, _, _ = w.rpc({
            "cmd": "window", "id": 2, "action": "open", "cause": "app",
            "title": "Flags", "lang": "en",
        })
        tw(w, "events", clear=True)
        tw(w, "pointer", x=123, y=45)
        reply = tw(w, "close-button")
        check(reply.get("handled") is False, "the close button is intercepted, not a normal close")
        w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "close", 2)
        rele = tw_events(w, clear=True)
        flags_events = [e for e in rele if e.get("type") == "flagsChanged"]
        check(len(flags_events) == 16
              and set(e.get("keyCode") for e in flags_events) == {56, 60, 59, 62, 58, 61, 55, 54}
              and all(e.get("flags") == 0x100 for e in flags_events),
              "both close-time release batches send all eight modifier key-ups with no-modifier raw flags")
        ups = [e for e in rele if e.get("type") in ("leftMouseUp", "rightMouseUp", "otherMouseUp")]
        check(ups and all(e.get("location") == [123.0, 45.0] for e in ups),
              "close mouse-ups use the last pointer location, not the view centre")

        # #9: an ordinary key still down is given a key-up when closing.
        r, _, _ = w.rpc({
            "cmd": "window", "id": 3, "action": "open", "cause": "app",
            "title": "Held key", "lang": "en",
        })
        tw(w, "events", clear=True)
        reply = tw(w, "key", down=True, keyCode=0, characters="a",
                   charactersIgnoringModifiers="a", modifiers=[])
        check(reply.get("consumed") is False, "a plain keyDown reaches the view")
        close_reply, _, _ = w.rpc({"cmd": "window", "id": 4, "action": "close", "cause": "app"})
        rele = tw_events(w, clear=True)
        check(close_reply.get("ok") is True and any(
            e.get("type") == "keyUp" and e.get("keyCode") == 0 for e in rele
        ), "close sends a key-up for an ordinary key still held without a release")

        # #10: current picture size is used in the placeholder layout too.
        before_seq = tw_state(w)["windowState"]["seq"]
        tw(w, "display-size", width=1280, height=800)
        resize_event = w.wait_for(
            lambda x: x.get("event") == "window" and x.get("kind") == "resize", 2
        )
        check(resize_event.get("window", {}).get("width") == 1280
              and resize_event.get("window", {}).get("height") == 800
              and resize_event.get("window", {}).get("seq") == before_seq + 1,
              "helper resize reaches the wire and its W follows the new size")
        info = tw_state(w)
        check(info.get("viewFrame") == [0, 0, 1280, 800],
              "placeholder layout uses origin and current picture size after a resize")
        r, _, _ = w.rpc({
            "cmd": "window", "id": 5, "action": "open", "cause": "app",
            "title": "Resized", "lang": "en",
        })
        r, _, _ = w.rpc({"cmd": "window", "id": 6, "action": "close", "cause": "app"})
        check(tw_state(w).get("viewFrame") == [0, 0, 1280, 800],
              "returning to the placeholder keeps current-size layout, not baseline")
        tw(w, "display-size", width=1024, height=768)
        w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "resize", 2)

        # #18: open restores a minimized window; close removes the thumbnail.
        r, _, _ = w.rpc({
            "cmd": "window", "id": 7, "action": "open", "cause": "app",
            "title": "Minimised", "lang": "en",
        })
        tw(w, "minimize")
        check(tw_state(w).get("windowMiniaturized") is True,
              "the test action marks the window minimized")
        r, _, _ = w.rpc({
            "cmd": "window", "id": 8, "action": "open", "cause": "app",
            "title": "Restore", "lang": "en",
        })
        check(tw_state(w).get("windowMiniaturized") is False,
              "a repeated open explicitly restores a minimized window")
        tw(w, "minimize")
        r, _, _ = w.rpc({"cmd": "window", "id": 9, "action": "close", "cause": "app"})
        check(r.get("ok") is True and tw_state(w).get("windowMiniaturized") is False,
              "close deminiaturizes the window so no Dock thumbnail remains")

        # #4 system termination: shutdown/logout posts the workspace
        # notification first, then asks the app to terminate.  The termination
        # must go through the orderly SIGTERM-like stop, not terminate early.
        reply = tw(w, "system-terminate")
        check(reply.get("terminationReply") == "later",
              "after the power-off notification, application termination waits (terminateLater)")
        teardown = w.wait_for(lambda x: x.get("event") == "teardown", 10)
        check(teardown.get("reason") == "sigterm",
              "system termination takes the same orderly stop reason as SIGTERM")
        rc = h.wait_exit(20)
        check(rc == 0, "system-termination helper exits cleanly", "exit=%r" % rc)
        final_state = h.state()
        check(final_state.get("stop_reason") == "sigterm"
              and final_state.get("shutdown_graceful") is True,
              "system termination leaves the same final state.json as SIGTERM")
    finally:
        if h is not None and h.proc.poll() is None:
            h.finish()

def never_window_case(driver):
    """Acceptance 14's real-flow rule: never receive a window command."""
    set_switches(offscreen=False)
    h = start(driver, "never-window")
    try:
        check(bool(h.events) and is_window(h.events[0]) and h.events[0]["window"]["seq"] == 0,
              "never-window helper starts at W seq 0")
        ok = True
        for _ in range(3):
            reply, ms, _ = Wire(h).rpc({"cmd": "status"})
            ok = ok and reply.get("display", {}).get("shown") is False
            ok = ok and window_ok(reply.get("window"), 0, False, False)
            time.sleep(0.05)
        check(ok, "display.shown stays false and W stays closed through three statuses")
        check(not [e for e in h.events if e.get("event") == "window"],
              "never-window helper writes no window event")
        reply, ms, _ = Wire(h).rpc({"cmd": "stop"})
        check(reply.get("ok") is True and ms < 1000, "stop answers within one second")
        rc = h.wait_exit(20)
        check(rc == 0, "never-window helper exits 0", "exit=%r" % rc)
        stderr = h.stderr_text()
        check("window is on screen" not in stderr
              and "window-test: activation-policy=regular" not in stderr,
              "never-window log has no on-screen record and no regular-app switch")
    finally:
        if h is not None and h.proc.poll() is None:
            h.finish()



def pre_ready_case(driver):
    """#12: a picture-size change before ready must not emit or advance seq."""
    set_switches(offscreen=True, actions=True)
    h = Helper(driver.state_dir("pre-ready"),
               extra_args=["--display", "1024x768", "--no-repo"], repo=False)
    w = Wire(h)
    try:
        deadline = time.perf_counter() + 20
        info = None
        while time.perf_counter() < deadline:
            reply, _, _ = w.rpc({"cmd": "test-window", "do": "state"}, 5)
            if reply.get("ok") and isinstance(reply.get("info"), dict):
                info = reply["info"]
                break
            time.sleep(0.02)
        check(info is not None, "the display object exists before the guest is ready")
        check(info is not None and info.get("displayIsReady") is False
              and info.get("windowState", {}).get("seq") == 0,
              "before ready the display is in its initial seq 0 state")
        tw(w, "display-size", width=1280, height=800)
        info = tw_state(w)
        check(info["windowState"].get("seq") == 0
              and info["windowState"].get("width") == 1280
              and info["windowState"].get("height") == 800,
              "pre-ready size is adopted without a seq transition")
        check(not [e for e in h.events if e.get("event") == "window"],
              "pre-ready size produces no window event")
        before_ready = len(h.events)
        ready = h.wait_event("ready", 180)
        later = h.events[before_ready:]
        check(not [e for e in later if e.get("event") == "window" and e is not ready],
              "no pre-ready resize event arrived before the ready event")
        check(ready.get("window", {}).get("seq") == 0
              and ready.get("window", {}).get("width") == 1280
              and ready.get("window", {}).get("height") == 800,
              "ready reports seq 0 with the quietly adopted size")
        h.close_stdin()
        rc = h.wait_exit(20)
        check(rc == 0, "pre-ready helper stops cleanly", "exit=%r" % rc)
    finally:
        set_switches()
        if h is not None and h.proc.poll() is None:
            h.finish()


def queued_keys_case(driver):
    """Keys that come through the application's queue and the main loop, as
    real ones do, with and without AppKit calling the local monitor."""
    set_switches(offscreen=True, actions=True)
    h = start(driver, "queued-keys")
    w = Wire(h)
    f_key = {"keyCode": 3, "characters": "f", "modifiers": ["control", "command"]}

    def decided(wanted, timeout=2.5):
        deadline = time.perf_counter() + timeout
        while time.perf_counter() < deadline:
            if tw_state(w).get("keyDecisions") >= wanted:
                break
            time.sleep(0.01)
        # A second decision on the same event would come right after it.
        time.sleep(0.1)
        return tw_state(w).get("keyDecisions") == wanted

    try:
        w.rpc({"cmd": "window", "id": 1, "action": "open", "cause": "app",
               "title": "Queue", "lang": "en"})
        tw(w, "events", clear=True)
        count = tw_state(w).get("keyDecisions")
        tw(w, "post-key", down=True, **f_key)
        check(wait_phase(w, "fullscreen"), "a queued ctrl-command-F toggles full screen")
        check(decided(count + 1), "a queued shortcut is decided on once")
        tw(w, "post-key", down=False, **f_key)
        check(decided(count + 2), "its key-up is decided on once")
        tw(w, "post-key", down=True, keyCode=11, characters="b")
        tw(w, "post-key", down=False, keyCode=11, characters="b")
        check(decided(count + 4), "a plain key handed on to AppKit is not decided on again")

        # What was seen on the screen of macOS 27.3: AppKit gave the keys to
        # the view and called no monitor.  The shortcut must not depend on it.
        check(tw(w, "drop-local-monitor").get("ok") is True, "the local monitor is gone")
        tw(w, "events", clear=True)
        count = tw_state(w).get("keyDecisions")
        tw(w, "post-key", down=True, **f_key)
        check(wait_phase(w, "windowed"),
              "without AppKit's monitor a queued ctrl-command-F still toggles full screen")
        tw(w, "post-key", down=False, **f_key)
        check(decided(count + 2), "without AppKit's monitor the main loop decides on each key once")
        check([e for e in tw_events(w) if e.get("type") in ("keyDown", "keyUp")] == [],
              "without AppKit's monitor the shortcut does not reach the view")
        tw(w, "restore-local-monitor")
        w.rpc({"cmd": "window", "id": 2, "action": "close", "cause": "app"})
    except AssertionError as exc:
        check(False, "queued keys control call failed", repr(exc))
    finally:
        set_switches()
        if h is not None and h.proc.poll() is None:
            h.finish()


def tracking_case(driver):
    """#3: a common-mode run-loop timer services commands during tracking."""
    set_switches(offscreen=True, actions=True)
    h = start(driver, "tracking")
    w = Wire(h)
    try:
        tw(w, "event-tracking", seconds=3.0)
        time.sleep(0.05)
        started = time.perf_counter()
        w.send({"cmd": "status"})
        status = None
        try:
            status = w.wait_for(lambda x: x.get("cmd") == "status", 0.9)
            status_ms = (time.perf_counter() - started) * 1000.0
        except AssertionError:
            status_ms = (time.perf_counter() - started) * 1000.0
            status = w.wait_for(lambda x: x.get("cmd") == "status", 3.0)
        check(status is not None and status.get("ok") is True and status_ms < 1000,
              "status answers in <1s while a tracking-style run loop is blocked", "%.1fms" % status_ms)

        started = time.perf_counter()
        w.send({"cmd": "stop"})
        stop_reply = w.wait_for(lambda x: x.get("cmd") == "stop", 0.9)
        stop_ms = (time.perf_counter() - started) * 1000.0
        check(stop_reply.get("ok") is True and stop_ms < 1000,
              "stop answers in <1s while a tracking-style run loop is blocked", "%.1fms" % stop_ms)
        try:
            rc = h.wait_exit(2.0)
        except Exception:
            rc = None
        check(rc == 0 and (time.perf_counter() - started) < 2.5,
              "receiving stop cancels the tracking loop and lets the main loop continue")
    except AssertionError as exc:
        check(False, "event-tracking control call failed", repr(exc))
    finally:
        set_switches()
        if h is not None and h.proc.poll() is None:
            h.finish()



def tracking_exit_case(driver):
    """EOF and SIGTERM also cancel the tracking loop through the timer path."""
    set_switches(offscreen=True, actions=True)
    for label in ("eof", "sigterm"):
        h = start(driver, "tracking-" + label)
        w = Wire(h)
        try:
            tw(w, "event-tracking", seconds=3.0)
            time.sleep(0.05)
            started = time.perf_counter()
            if label == "eof":
                h.close_stdin()
            else:
                os.kill(h.proc.pid, signal.SIGTERM)
            try:
                rc = h.wait_exit(2.0)
            except Exception:
                rc = None
            check(rc == 0 and (time.perf_counter() - started) < 1.5,
                  "%s answers/cancels a tracking-style block within the limit" % label)
        except AssertionError as exc:
            check(False, "%s tracking-exit case failed" % label, repr(exc))
        finally:
            if h is not None and h.proc.poll() is None:
                h.finish()

def screen_fit_case(driver):
    """#19: first open fits and centres a large baseline in the screen area."""
    set_switches(offscreen=True, actions=True)
    h = driver.start("screen-fit", extra_args=["--display", "1920x1080", "--no-repo"],
                     repo=False, ready_timeout=180)
    w = Wire(h)
    try:
        ready = h.events[0] if h.events else None
        check(ready is not None and ready.get("window", {}).get("width") == 1920
              and ready.get("window", {}).get("height") == 1080,
              "large-baseline helper starts at the 1920x1080 window state")
        tw(w, "screen-size", width=1512, height=900)
        before = h.stderr_text()
        reply, _, _ = w.rpc({
            "cmd": "window", "id": 1, "action": "open", "cause": "app",
            "title": "Big", "lang": "en",
        })
        trace = h.stderr_text()[len(before):]
        info = tw_state(w)
        content = info.get("windowContentSize", [0, 0])
        check(reply.get("ok") is True and "window-fit-and-center" in trace,
              "the first open fits to the screen's visible area and centres the window")
        check(content[0] < 1920 and content[1] < 1080
              and content[0] <= 1512 and content[1] <= 900
              and abs(content[0] / content[1] - 1920.0 / 1080.0) < 0.01,
              "the fitted window is smaller than the baseline and keeps its aspect ratio", repr(content))
        check(info.get("windowState", {}).get("width") == 1920
              and info.get("windowState", {}).get("height") == 1080
              and info.get("windowState", {}).get("resizes") is False,
              "screen fitting does not change the guest display resolution")
        before2 = h.stderr_text()
        r2, _, _ = w.rpc({
            "cmd": "window", "id": 2, "action": "open", "cause": "app",
            "title": "Big again", "lang": "en",
        })
        check(r2.get("ok") is True
              and "window-fit-and-center" not in h.stderr_text()[len(before2):],
              "later opens do not fit or centre the window again")
        w.rpc({"cmd": "window", "id": 3, "action": "close", "cause": "app"})
        h.close_stdin()
        rc = h.wait_exit(20)
        check(rc == 0, "large-baseline helper stops cleanly", "exit=%r" % rc)
    finally:
        set_switches()
        if h is not None and h.proc.poll() is None:
            h.finish()

def no_screen_case(driver):
    """The no-screen switch turns only window open into 'no screen'."""
    set_switches(offscreen=True, no_screen=True)
    h = start(driver, "no-screen")
    try:
        check(bool(h.events) and window_ok(h.events[0]["window"], 0, False, False),
              "no-screen helper starts at W seq 0")
        w = Wire(h)
        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 1, "action": "open", "fullscreen": True,
            "cause": "app", "title": "No screen", "lang": "en",
        })
        check(reply.get("ok") is False and reply.get("error") == "no screen"
              and reply.get("id") == 1 and is_window(reply)
              and window_ok(reply["window"], 0, False, False),
              "window open with the no-screen switch answers no screen and carries the unchanged W")
        check(not [x for x in seen if x.get("event") == "window"],
              "no-screen open emits no window event")
        reply2, _, _ = w.rpc({"cmd": "status"})
        check(window_ok(reply2.get("window"), 0, False, False),
              "failed no-screen open leaves W at seq 0")
        close, _, seen = w.rpc({"cmd": "window", "id": 2, "action": "close", "cause": "app"})
        check(close.get("ok") is True and window_ok(close.get("window"), 0, False, False)
              and not [x for x in seen if x.get("event") == "window"],
              "close without an open window still succeeds without an event")
        rc = close_and_wait(h)
        check(rc == 0, "no-screen helper stops cleanly", "exit=%r" % rc)
    finally:
        set_switches()
        if h is not None and h.proc.poll() is None:
            h.finish()


def timeout_case(driver):
    """Acceptance 16 plus signal-16's five-second path and state corrections."""
    set_switches(offscreen=True, unstable=True, actions=True)
    h = start(driver, "timeout")
    w = Wire(h)
    try:
        reply, _, _ = w.rpc({"cmd": "status"})
        check(reply.get("ok") is True and window_ok(reply["window"], 0, False, False),
              "timeout helper starts at W seq 0")

        # Open fullscreen; the switch makes the transition never settle.
        started = time.perf_counter()
        w.send({"cmd": "window", "id": 1, "action": "open", "fullscreen": True,
                "cause": "system", "title": "Timeout", "lang": "en"})
        event = w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "open", 2)
        check(event_ok(event, "open", "system", 1, True, False),
              "unstable fullscreen still emits the open event seq 1 at once")

        slow = []
        def timed(cmd_obj, timeout=0.99):
            t0 = time.perf_counter()
            reply, _, _ = w.rpc(cmd_obj, timeout)
            elapsed = (time.perf_counter() - t0) * 1000.0
            if elapsed >= 1000:
                slow.append((cmd_obj["cmd"], elapsed))
            return reply, elapsed

        st, e = timed({"cmd": "status"})
        check(st.get("ok") is True and e < 1000,
              "status answers in <1s while fullscreen is pending", "%.1fms" % e)
        path = os.path.join(h.state_dir, "window-frame.png")
        fr, e = timed({"cmd": "frame", "path": path})
        check(e < 1000, "frame answers in <1s while fullscreen is pending", "%.1fms" % e)
        check(fr.get("ok") is True and fr.get("width") == 1024 and fr.get("height") == 768,
              "frame while a fullscreen transition waits succeeds with the picture size", repr(fr)[:300])
        pa, e = timed({"cmd": "pause"})
        check(pa.get("ok") is True and e < 1000,
              "pause answers in <1s while fullscreen is pending", "%.1fms" % e)
        rs, e = timed({"cmd": "resume"})
        check(rs.get("ok") is True and e < 1000,
              "resume answers in <1s while fullscreen is pending", "%.1fms" % e)

        timeout_reply = w.wait_for(
            lambda x: x.get("cmd") == "window" and x.get("id") == 1, 8
        )
        elapsed = time.perf_counter() - started
        check(timeout_reply.get("ok") is False
              and timeout_reply.get("error") == "fullscreen did not settle"
              and window_ok(timeout_reply.get("window"), 1, True, False),
              "after 5s the unsettled fullscreen command fails with W still windowed")
        check(4.5 <= elapsed <= 7.0, "the fullscreen timeout is about five seconds", "%.2fs" % elapsed)
        check(not [x for x in h.events if x.get("event") == "window"
                   and x.get("kind") == "fullscreen_enter"],
              "the never-settling switch never emits fullscreen_enter")
        check(not slow, "no status/frame/pause/resume reply took one second or more", repr(slow))

        info = tw_state(w)
        check(info.get("phase") == "entering"
              and info.get("windowState", {}).get("fullscreen") is False
              and info.get("fullscreenWaiter") is False,
              "after the timeout the transition is still entering and no waiter remains")

        # Retry after timeout: wait for the in-flight direction instead of
        # toggling again, and keep the original command's cause on the event.
        toggle_before = info.get("fullscreenToggleCount")
        w.send({"cmd": "window", "id": 2, "action": "open", "fullscreen": True,
                "cause": "app", "title": "Retry", "lang": "en"})
        deadline = time.perf_counter() + 2
        retry_info = None
        while time.perf_counter() < deadline:
            retry_info = tw_state(w)
            if retry_info.get("fullscreenWaiter"):
                break
            time.sleep(0.01)
        check(retry_info is not None and retry_info.get("fullscreenWaiter") is True
              and retry_info.get("fullscreenToggleCount") == toggle_before,
              "a retry after timeout waits for the entering transition instead of toggling again")

        tw(w, "fullscreen-will-enter")
        tw(w, "fullscreen-did-enter")
        enter_event = w.wait_for(
            lambda x: x.get("event") == "window" and x.get("kind") == "fullscreen_enter", 2
        )
        check(enter_event.get("cause") == "system"
              and enter_event.get("window", {}).get("seq") == 2,
              "a late fullscreen notification keeps the original command cause, not window")
        retry_reply = w.wait_for(lambda x: x.get("cmd") == "window" and x.get("id") == 2, 2)
        check(retry_reply.get("ok") is True
              and retry_reply.get("window", {}).get("fullscreen") is True,
              "the waiting retry succeeds when the late enter notification arrives")

        # A close waits for an in-flight exit; an opposite notification is ignored.
        w.send({"cmd": "window", "id": 3, "action": "close", "cause": "app"})
        check(wait_phase(w, "exiting"), "close puts the state machine into exiting")
        check(tw_state(w).get("firstResponderIsView") is False,
              "closing makes the view cease to be first responder immediately")
        tw(w, "fullscreen-did-enter")  # wrong direction while exiting
        info = tw_state(w)
        check(info.get("phase") == "exiting"
              and info.get("windowState", {}).get("fullscreen") is True,
              "an opposite-direction fullscreen notification does not consume the exit wait")

        tw(w, "fullscreen-failed-exit")
        failed_close = w.wait_for(
            lambda x: x.get("cmd") == "window" and x.get("id") == 3, 2
        )
        info = tw_state(w)
        check(failed_close.get("ok") is False
              and failed_close.get("error") == "fullscreen did not settle"
              and info.get("phase") == "fullscreen"
              and info.get("windowState", {}).get("open") is True
              and info.get("windowState", {}).get("fullscreen") is True
              and info.get("firstResponderIsView") is True,
              "a failed exit restores fullscreen state and the view's first-responder status")

        # Finish the exit normally so the window can close.
        w.send({"cmd": "window", "id": 4, "action": "open", "fullscreen": False,
                "cause": "app", "title": "Leave", "lang": "en"})
        check(wait_phase(w, "exiting"), "fullscreen:false starts from the window's real full state")
        tw(w, "fullscreen-did-exit")
        exit_event = w.wait_for(
            lambda x: x.get("event") == "window" and x.get("kind") == "fullscreen_exit", 2
        )
        reply4 = w.wait_for(lambda x: x.get("cmd") == "window" and x.get("id") == 4, 2)
        check(exit_event.get("window", {}).get("seq") == 3 and reply4.get("ok") is True,
              "the successful fullscreen exit completes the waiting open command")
        reply5, _, _ = w.rpc({"cmd": "window", "id": 5, "action": "close", "cause": "app"})
        check(reply5.get("ok") is True and reply5.get("window", {}).get("open") is False,
              "window closes normally after the fullscreen exit")

        # #2: a shortcut queued behind a close must not reopen the closed window.
        w.send({"cmd": "window", "id": 6, "action": "open", "fullscreen": True,
                "cause": "app", "title": "No reopen", "lang": "en"})
        w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "open", 2)
        check(wait_phase(w, "entering"), "the no-reopen setup is entering fullscreen")
        tw(w, "fullscreen-did-enter")
        w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "fullscreen_enter", 2)
        w.wait_for(lambda x: x.get("cmd") == "window" and x.get("id") == 6, 2)

        events_before = len(h.events)
        w.send({"cmd": "window", "id": 7, "action": "close", "cause": "app"})
        check(wait_phase(w, "exiting"), "the close-to-no-reopen is in fullscreen exit")
        key_reply = tw(w, "key", down=True, keyCode=3, characters="f",
                       charactersIgnoringModifiers="f", modifiers=["control", "command"])
        check(key_reply.get("consumed") is True,
              "the shortcut during a close is claimed by the monitor")
        tw(w, "fullscreen-did-exit")
        w.wait_for(lambda x: x.get("cmd") == "window" and x.get("id") == 7, 2)
        info = tw_state(w)
        new_window_events = [e for e in h.events[events_before:]
                             if e.get("event") == "window"]
        check(info.get("windowState", {}).get("open") is False
              and info.get("viewHost") == "placeholder"
              and [e.get("kind") for e in new_window_events].count("open") == 0,
              "a fullscreen shortcut queued behind close does not reopen the closed window")
        tw(w, "key", down=False, keyCode=3, characters="f",
           charactersIgnoringModifiers="f", modifiers=[])

        # A failed enter callback returns the state to windowed and fails the
        # waiting command without emitting a fullscreen event.
        w.send({"cmd": "window", "id": 10, "action": "open", "fullscreen": True,
                "cause": "app", "title": "Failed enter", "lang": "en"})
        w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "open", 2)
        check(wait_phase(w, "entering"), "failed-enter setup is entering fullscreen")
        tw(w, "fullscreen-failed-enter")
        failed_enter = w.wait_for(lambda x: x.get("cmd") == "window" and x.get("id") == 10, 2)
        info = tw_state(w)
        check(failed_enter.get("ok") is False
              and failed_enter.get("error") == "fullscreen did not settle"
              and info.get("phase") == "windowed"
              and info.get("windowState", {}).get("open") is True
              and info.get("windowState", {}).get("fullscreen") is False,
              "the enter failure callback returns to windowed and fails the waiting command")
        w.rpc({"cmd": "window", "id": 11, "action": "close", "cause": "app"})

        # #7: both the active and the queued window command get a reply before
        # teardown, and they all say the machine has stopped.
        w.send({"cmd": "window", "id": 8, "action": "open", "fullscreen": True,
                "cause": "app", "title": "Slow stop", "lang": "en"})
        w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "open", 2)
        check(wait_phase(w, "entering"), "the last window command is waiting in fullscreen")
        w.send({"cmd": "window", "id": 9, "action": "close", "cause": "app"})
        stop_reply, stop_ms, _ = w.rpc({"cmd": "stop"}, 2)
        check(stop_reply.get("ok") is True and stop_ms < 1000,
              "stop answers in <1s while fullscreen is pending", "%.1fms" % stop_ms)
        r8 = w.wait_for(lambda x: x.get("cmd") == "window" and x.get("id") == 8, 3)
        r9 = w.wait_for(lambda x: x.get("cmd") == "window" and x.get("id") == 9, 3)
        teardown = w.wait_for(lambda x: x.get("event") == "teardown", 3)
        check(r8.get("ok") is False and r8.get("error") == "the machine has stopped"
              and r9.get("ok") is False and r9.get("error") == "the machine has stopped",
              "the active and queued window commands both get the machine-stopped failure")
        index_of = lambda predicate: next(
            i for i, x in enumerate(w.log) if predicate(x)
        )
        check(index_of(lambda x: x.get("cmd") == "window" and x.get("id") == 8)
              < index_of(lambda x: x.get("event") == "teardown")
              and index_of(lambda x: x.get("cmd") == "window" and x.get("id") == 9)
              < index_of(lambda x: x.get("event") == "teardown")
              and index_of(lambda x: x.get("cmd") == "window" and x.get("id") == 8)
              < index_of(lambda x: x.get("cmd") == "window" and x.get("id") == 9),
              "both stopped replies are before teardown and keep command order")
        rc = h.wait_exit(20)
        check(rc == 0, "the stop during a pending window command exits cleanly", "exit=%r" % rc)
    finally:
        set_switches()
        if h is not None and h.proc.poll() is None:
            h.finish()

TYPING_MENU = {"en": "Type the Clipboard's Text into the Guest", "zh": "把剪贴板里的文字敲进去"}


def typing(w, action, **extra):
    """One `typing-*` test action; the reply's `typing` state."""
    reply = tw(w, "typing-" + action, **extra)
    if not reply.get("ok"):
        raise AssertionError("typing-%s failed: %r" % (action, reply))
    return reply["typing"]


def typing_ended(obj):
    return obj.get("event") == "window" and obj.get("kind") in ("typed", "type_cancelled")


def typing_event_ok(event, kind, chars, seq):
    return (event.get("kind") == kind and event.get("cause") == "window"
            and event_common_ok(event) and event["window"]["seq"] == seq
            and event.get("chars") == chars)


def typing_open(w, number, lang="en"):
    reply, _, _ = w.rpc({"cmd": "window", "id": number, "action": "open", "cause": "app",
                         "title": "Typing", "lang": lang})
    if reply.get("ok") is not True:
        raise AssertionError("window open failed: %r" % (reply,))
    return reply["window"]["seq"]


def typing_begin(w, text):
    """Start a run from the menu item and wait until some of it was sent."""
    tw(w, "events", clear=True)
    typing(w, "clipboard", text=text)
    state = typing(w, "choose")
    deadline = time.perf_counter() + 5
    while state["active"] and state["sent"] < 2 and time.perf_counter() < deadline:
        time.sleep(0.005)
        state = typing(w, "state")
    check(state["active"] and state["sent"] >= 2 and state["total"] == len(text),
          "a %d-character run is in progress" % len(text), repr(state))


def log_position(w, obj):
    """By identity: two replies of the same action can be equal."""
    return next(i for i, seen in enumerate(w.log) if seen is obj)


def guest_keys(events):
    """What the view was given: the characters, and what is still down."""
    text, keys, modifiers = "", set(), set()
    for event in events:
        kind, code = event.get("type"), event.get("keyCode")
        if kind == "keyDown":
            keys.add(code)
            text += event.get("characters", "")
        elif kind == "keyUp":
            keys.discard(code)
        elif kind == "flagsChanged":
            (modifiers.add if event.get("modifiers") else modifiers.discard)(code)
    return text, keys, modifiers


def typing_case(driver):
    """Contract 2.8, acceptance 16: typing from a pretended clipboard."""
    set_switches(offscreen=True, actions=True)
    h = start(driver, "typing")
    w = Wire(h)
    try:
        typing(w, "clipboard", text="abc")
        check(not typing(w, "choose")["active"] and not typing(w, "state")["sheet"],
              "without a window the item does nothing")
        seq = typing_open(w, 1)
        check(TYPING_MENU["en"] in tw_state(w)["menuItems"], "the item is worded in English")

        # One line, with a shifted character and a tab.
        tw(w, "events", clear=True)
        plain_title = tw_state(w)["windowTitle"]
        typing(w, "clipboard", text="aB\tc")
        check(typing(w, "choose")["sheet"] is False, "text without a newline does not ask")
        event = w.wait_for(typing_ended, 5)
        check(typing_event_ok(event, "typed", 4, seq),
              "typed has cause window, the character count and an unchanged seq", repr(event))
        events = tw_events(w, clear=True)
        keyboard = [(e["type"], e["keyCode"]) for e in events if "keyCode" in e]
        check(keyboard[-10:] == [
            ("keyDown", 0), ("keyUp", 0),
            ("flagsChanged", 56), ("keyDown", 11), ("keyUp", 11), ("flagsChanged", 56),
            ("keyDown", 48), ("keyUp", 48), ("keyDown", 8), ("keyUp", 8),
        ], "the keys reach the view one by one in order", repr(keyboard))
        check([kind for kind, _ in keyboard[:-10]] == ["flagsChanged"] * 8,
              "held modifiers are released before the first key")
        check(guest_keys(events) == ("aB\tc", set(), set()), "nothing is left down after a run")
        check(tw_state(w)["windowTitle"] == plain_title, "the title is plain again after a run")

        # A newline asks first.
        typing(w, "clipboard", text="ls\r\npwd\r")
        state = typing(w, "choose")
        check(state["sheet"] and state["sheetConfirms"] and "2 lines" in state["sheetMessage"]
              and not state["active"],
              "text with newlines asks first and says the number of lines", repr(state))
        reply = tw(w, "key", down=True, keyCode=0, characters="a",
                   charactersIgnoringModifiers="a", modifiers=[])
        check(reply.get("consumed") is False and typing(w, "state")["sheet"],
              "a key for the sheet is left alone and does not end it")
        tw(w, "key", down=False, keyCode=0, characters="a",
           charactersIgnoringModifiers="a", modifiers=[])
        tw(w, "events", clear=True)
        before = len(w.log)
        typing(w, "answer", confirm=False)
        time.sleep(0.2)
        state = typing(w, "state")
        check(not state["active"] and not state["sheet"] and guest_keys(tw_events(w))[0] == ""
              and not [x for x in w.log[before:] if typing_ended(x)],
              "declining the sheet sends no key and no event")
        typing(w, "choose")
        typing(w, "answer", confirm=True)
        event = w.wait_for(typing_ended, 5)
        check(typing_event_ok(event, "typed", 7, seq)
              and guest_keys(tw_events(w, clear=True)) == ("ls\npwd\n", set(), set()),
              "confirming types it all with normalised newlines", repr(event))

        # Each refusal says why and sends nothing.
        before = len(w.log)
        for name, message, clipboard in (
            ("601 characters", "too long", {"text": "x" * 601}),
            ("a character outside the table", "cannot be typed", {"text": "caf\u00e9"}),
            ("no plain text", "no text", {"types": ["public.png"]}),
            ("a copied file with its name as text", "no text",
             {"text": "a.txt", "types": ["public.file-url"]}),
        ):
            tw(w, "events", clear=True)
            typing(w, "clipboard", **clipboard)
            state = typing(w, "choose")
            check(state["sheet"] and not state["sheetConfirms"] and not state["active"]
                  and message in state["sheetMessage"], name + " is refused with the reason",
                  repr(state))
            typing(w, "answer")
            check(guest_keys(tw_events(w))[0] == "" and not typing(w, "state")["sheet"],
                  name + " sends no key")
        check(not [x for x in w.log[before:] if typing_ended(x)], "a refusal emits no event")

        # The channel during a whole 600-character run.
        typing_begin(w, "x" * 600)
        info = tw_state(w)
        check(info["windowTitle"].startswith("Typing ") and "/600" in info["windowTitle"]
              and info["windowTitle"].endswith(plain_title)
              and info["barTitle"] == info["windowTitle"],
              "the title shows progress during a run", info["windowTitle"])
        check(info["resignMainReleasesModifiers"] is False,
              "losing main-window status is told not to interrupt a run")
        releases = len([e for e in tw_events(w) if e.get("flags") == 0x100])
        tw(w, "resign-main")
        check(len([e for e in tw_events(w) if e.get("flags") == 0x100]) == releases
              and typing(w, "state")["active"],
              "losing main-window status releases nothing during a run")
        slowest = {"status": 0.0, "frame": 0.0}
        rounds = 0
        while typing(w, "state")["active"] and rounds < 200:
            for name in slowest:
                command = {"cmd": name}
                if name == "frame":
                    command["path"] = os.path.join(h.state_dir, "typing.png")
                _, ms, _ = w.rpc(command)
                slowest[name] = max(slowest[name], ms)
            rounds += 1
            time.sleep(0.05)
        check(rounds > 1 and max(slowest.values()) < 1000,
              "status and frame are answered within one second during a 600-character run",
              "%d rounds, %r" % (rounds, slowest))
        event = w.wait_for(typing_ended, 30)
        check(typing_event_ok(event, "typed", 600, seq)
              and guest_keys(tw_events(w, clear=True)) == ("x" * 600, set(), set()),
              "all 600 characters reach the view", repr(event))
        check(tw_state(w)["resignMainReleasesModifiers"] is True,
              "losing main-window status releases modifiers again after a run")

        # Every way to stop.
        def stopped(name, request):
            """Send the stopping command; the event comes within 100 ms."""
            started = time.perf_counter()
            w.send(request)
            event = w.wait_for(typing_ended, 3)
            took = (time.perf_counter() - started) * 1000.0
            reply = w.wait_for(lambda x: x.get("cmd") == request["cmd"], 10)
            check(took < 100, name + " stops a run within 100 ms", "%.1fms" % took)
            check(log_position(w, event) < log_position(w, reply) and reply.get("ok") is True,
                  name + ": type_cancelled comes before the reply")
            chars = event.get("chars")
            check(typing_event_ok(event, "type_cancelled", chars, seq)
                  and isinstance(chars, int) and 2 <= chars < 600,
                  name + " reports the characters sent", repr(event))
            return reply, chars

        def left_behind(name, chars, ordinary="", modifiers=frozenset()):
            """`ordinary` and `modifiers` are what the stopping key itself gives."""
            time.sleep(0.1)
            text, keys, held = guest_keys(tw_events(w, clear=True))
            check(text == "X" * chars + ordinary and held == set(modifiers)
                  and keys == ({0} if ordinary else set()),
                  name + ": no key follows and nothing is left down",
                  "%d characters, keys %r, modifiers %r" % (len(text), keys, held))
            state = typing(w, "state")
            check(not state["active"] and not state["sheet"] and state["sent"] == chars,
                  name + " leaves no run")

        text = "X" * 600
        typing_begin(w, text)
        reply, chars = stopped("a key press", {
            "cmd": "test-window", "do": "key", "down": True, "keyCode": 0, "characters": "a",
            "charactersIgnoringModifiers": "a", "modifiers": [],
        })
        check(reply.get("consumed") is False, "the stopping key itself goes on to the guest")
        left_behind("a key press", chars, ordinary="a")
        check(tw(w, "key", down=False, keyCode=0, characters="a",
                 charactersIgnoringModifiers="a", modifiers=[]).get("consumed") is False,
              "the stopping key's release goes on to the guest")

        typing_begin(w, text)
        reply, chars = stopped("a modifier press", {
            "cmd": "test-window", "do": "key", "type": "flagsChanged", "keyCode": 58,
            "modifiers": ["option"],
        })
        check(reply.get("consumed") is False, "the stopping modifier goes on to the guest")
        left_behind("a modifier press", chars, modifiers={58})
        tw(w, "key", type="flagsChanged", keyCode=58, modifiers=[])

        typing_begin(w, text)
        reply, chars = stopped("a second request", {"cmd": "test-window", "do": "typing-choose"})
        check(reply["typing"]["active"] is False and reply["typing"]["cancelCause"] == "menu",
              "a second request during a run starts nothing")
        left_behind("a second request", chars)

        typing_begin(w, text)
        _, chars = stopped("pause", {"cmd": "pause"})
        left_behind("pause", chars)
        state = typing(w, "choose")
        check(state["sheet"] and not state["sheetConfirms"]
              and "not running" in state["sheetMessage"], "a paused machine is not typed into")
        typing(w, "answer")
        check(w.rpc({"cmd": "resume"})[0].get("ok") is True, "the machine resumes after typing")

        # Hiding: the run ends first, then the window closes.
        typing_begin(w, text)
        reply, chars = stopped("hiding", {
            "cmd": "window", "id": 2, "action": "close", "cause": "system",
        })
        closed = w.wait_for(lambda x: x.get("event") == "window" and x.get("kind") == "close", 2)
        ends = [x for x in w.log if typing_ended(x)]
        check(log_position(w, ends[-1]) < log_position(w, closed),
              "hiding: type_cancelled comes before close")
        left_behind("hiding", chars)
        seq = typing_open(w, 3, lang="zh")
        items = tw_state(w)["menuItems"]
        check(TYPING_MENU["zh"] in items and TYPING_MENU["en"] not in items,
              "the item follows the language of the latest open")
        typing(w, "clipboard", text="a\nb")
        state = typing(w, "choose")
        check(state["sheet"] and "2 行" in state["sheetMessage"], "the sheet is in Chinese too")
        before = len(w.log)
        w.rpc({"cmd": "window", "id": 4, "action": "close", "cause": "app"})
        check(not typing(w, "state")["sheet"]
              and not [x for x in w.log[before:] if typing_ended(x)],
              "hiding takes a sheet away without a typing event")
        seq = typing_open(w, 5)

        # The shortcut, through the monitor closure, with the modifiers still
        # held when the run begins.
        tw(w, "events", clear=True)
        typing(w, "clipboard", text="b" * 200)
        tw(w, "key", type="flagsChanged", keyCode=55, modifiers=["command"])
        tw(w, "key", type="flagsChanged", keyCode=56, modifiers=["command", "shift"])
        reply = tw(w, "key", down=True, keyCode=9, characters="v",
                   charactersIgnoringModifiers="v", modifiers=["command", "shift"])
        check(reply.get("consumed") is True and typing(w, "state")["active"],
              "command-shift-V starts a run")
        tail = [
            tw(w, "key", type="flagsChanged", keyCode=56, modifiers=["command"]),
            tw(w, "key", down=False, keyCode=9, characters="v",
               charactersIgnoringModifiers="v", modifiers=["command"]),
            tw(w, "key", type="flagsChanged", keyCode=55, modifiers=[]),
        ]
        check(all(x.get("consumed") is True for x in tail) and typing(w, "state")["active"],
              "releasing the shortcut neither stops the run nor reaches the guest")
        event = w.wait_for(typing_ended, 20)
        check(typing_event_ok(event, "typed", 200, seq)
              and guest_keys(tw_events(w, clear=True)) == ("b" * 200, set(), set()),
              "the shortcut's run gives the guest its text, no v and no held modifier",
              repr(event))

        # Pressing the shortcut again stops the run and starts no other.
        typing_begin(w, text)
        tw(w, "key", type="flagsChanged", keyCode=55, modifiers=["command"])
        event = w.wait_for(typing_ended, 3)
        tw(w, "key", type="flagsChanged", keyCode=56, modifiers=["command", "shift"])
        reply = tw(w, "key", down=True, keyCode=9, characters="v",
                   charactersIgnoringModifiers="v", modifiers=["command", "shift"])
        check(reply.get("consumed") is True and not typing(w, "state")["active"],
              "the shortcut during a run stops it and starts no other")
        tw(w, "key", type="flagsChanged", keyCode=56, modifiers=["command"])
        tw(w, "key", type="flagsChanged", keyCode=55, modifiers=[])
        tw(w, "key", down=False, keyCode=9, characters="v",
           charactersIgnoringModifiers="v", modifiers=[])
        left_behind("the shortcut again", event.get("chars"))

        # Stop is last.  The text is in no event and no log line.
        typing_begin(w, "Zq9" + text[3:])
        stopped("stop", {"cmd": "stop"})
        check(h.wait_exit(30) == 0, "a helper stopped during a run exits cleanly")
        written = json.dumps([x for x in w.log if "event" in x]) + h.stderr_text()
        check("Zq9" not in written and "XXXX" not in written and "xxxx" not in written,
              "the typed text is in no event and no log line")
        check(not [x for x in w.inbox if typing_ended(x)], "every run ended exactly once")
    finally:
        set_switches()
        if h is not None and h.proc.poll() is None:
            h.finish()


def target_case(driver):
    """The same window command reaches a peer target (--mode target)."""
    set_switches(offscreen=True, actions=True)
    state = driver.state_dir("target-window")
    h = TargetHelper(state)
    try:
        ready = h.wait_event("ready", 30)
        check(is_window(ready) and window_ok(ready["window"], 0, False, False),
              "target ready carries the same initial window W")

        w = Wire(h)
        paused, ms, _ = w.rpc({"cmd": "pause"}, 10)
        check(paused.get("ok") is True,
              "target pauses immediately after ready so the test window does not race boot")

        reply, ms, seen = w.rpc({
            "cmd": "window", "id": 1, "action": "open", "fullscreen": True,
            "cause": "app", "title": "Peer window", "lang": "en",
        })
        evs = [x for x in seen if x.get("event") == "window"]
        check(len(evs) == 2 and event_ok(evs[0], "open", "app", 1, True, False)
              and event_ok(evs[1], "fullscreen_enter", "app", 2, True, True)
              and reply.get("ok") is True
              and window_ok(reply.get("window"), 2, True, True),
              "target window open fullscreen has the same two events and reply")
        typing(w, "clipboard", text="x" * 600)
        state = typing(w, "choose")
        check(state["sheet"] and not state["active"] and "not running" in state["sheetMessage"],
              "a paused target is not typed into", repr(state))
        typing(w, "answer")
        resumed, _, _ = w.rpc({"cmd": "resume"}, 10)
        check(resumed.get("ok") is True, "target resumes briefly to deliver a pointer press")
        pressed, _, _ = w.rpc({
            "cmd": "pointer", "actions": [{"action": "press", "button": "left"}],
            "gap_ms": 1,
        }, 10)
        check(pressed.get("ok") is True, "target pointer press is accepted")
        held_before = tw(w, "state").get("targetHeld")
        check(held_before == ["left"], "target records the held mouse button", repr(held_before))
        check(typing(w, "choose")["active"], "a run starts in a target's window")
        held_after = tw(w, "state").get("targetHeld")
        check(held_after == [], "the start of typing clears Target's held buttons, which it released",
              repr(held_after))
        repaused, _, seen = w.rpc({"cmd": "pause"}, 10)
        check(repaused.get("ok") is True, "target pauses again before the bound check")
        ended = [x for x in seen if typing_ended(x)]
        check(len(ended) == 1 and ended[0]["kind"] == "type_cancelled"
              and typing_event_ok(ended[0], "type_cancelled", ended[0].get("chars"), 2)
              and 0 <= ended[0].get("chars", -1) < 600,
              "pausing a target stops the run before the reply", repr(ended))

        def press_left(why):
            resumed, _, _ = w.rpc({"cmd": "resume"}, 10)
            pressed, _, _ = w.rpc({
                "cmd": "pointer", "actions": [{"action": "press", "button": "left"}],
                "gap_ms": 1,
            }, 10)
            repaused, _, _ = w.rpc({"cmd": "pause"}, 10)
            held = tw(w, "state").get("targetHeld")
            check(resumed.get("ok") is True and pressed.get("ok") is True
                  and repaused.get("ok") is True and held == ["left"],
                  "a button is held again before " + why, repr(held))

        press_left("the window stops being main")
        tw(w, "set-resign-main-release", enabled=False)
        tw(w, "resign-main")
        check(tw(w, "state").get("targetHeld") == ["left"],
              "without a release Target still remembers the button")
        tw(w, "set-resign-main-release", enabled=True)
        tw(w, "resign-main")
        check(tw(w, "state").get("targetHeld") == [],
              "losing main-window status clears Target's held buttons")
        press_left("the window closes")

        reply, ms, seen = w.rpc({"cmd": "window", "id": 2, "action": "close", "cause": "app"})
        evs = [x for x in seen if x.get("event") == "window"]
        check([x.get("kind") for x in evs] == ["fullscreen_exit", "close"]
              and [x.get("window", {}).get("seq") for x in evs] == [3, 4]
              and window_ok(reply.get("window"), 4, False, False),
              "target window close exits fullscreen then closes in order")
        check(tw(w, "state").get("targetHeld") == [],
              "closing the window clears Target's remembered held-button state")
        stopped, ms, _ = w.rpc({"cmd": "stop"}, 10)
        check(stopped.get("ok") is True and ms < 1000,
              "target window stop answers within one second")
        rc = h.proc.wait(timeout=15)
        check(rc == 0, "target window helper stops cleanly", "exit=%r" % rc)
    finally:
        h.close()

def main():
    # The caller's environment supplies helper/image path; this driver sets
    # every window switch explicitly for each child.
    set_switches()
    driver = Driver()
    try:
        protocol_case(driver)
        actions_case(driver)
        queued_keys_case(driver)
        pre_ready_case(driver)
        tracking_case(driver)
        tracking_exit_case(driver)
        screen_fit_case(driver)
        never_window_case(driver)
        no_screen_case(driver)
        timeout_case(driver)
        typing_case(driver)
        target_case(driver)
    except Exception as exc:  # a crash is a failed test, never a traceback-only exit
        fail_check("window-test raised an exception", repr(exc))
        import traceback
        traceback.print_exc()
    finally:
        shutil.rmtree(driver.root, ignore_errors=True)
    print("\nWINDOW SUMMARY: %d passed, %d failed" % (PASS, FAIL), flush=True)
    return 0 if FAIL == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
