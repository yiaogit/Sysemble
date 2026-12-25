#!/usr/bin/env python3
"""Source-level route check for the macOS window implementation.

All Swift sources are scanned.  Every call that puts a window on screen,
activates the application, changes its run mode, restores a minimized window
or toggles full screen must be in the one function that may do that work.
`presentOnScreen` itself must be called only from the control-channel open
handler, and the window-open request kind must be produced only by the
validated control-window submit function.
"""

import pathlib
import re
import sys


def enclosing_function(text, position):
    pattern = re.compile(
        r"(?m)^\s*(?:@objc\s+)?(?:(?:private|fileprivate|internal|public|override|static)\s+)*"
        r"func\s+([A-Za-z_][A-Za-z0-9_]*)\s*\("
    )
    found = list(pattern.finditer(text[:position]))
    return found[-1].group(1) if found else "<file scope>"


def function_block(text, name):
    match = re.search(r"\bfunc\s+" + re.escape(name) + r"\s*\(", text)
    if not match:
        raise SystemExit("missing function " + name)
    end = text.index("\n    }\n", match.start())
    return text[match.start():end]


def main():
    source_dir = pathlib.Path(sys.argv[1])
    files = sorted(source_dir.rglob("*.swift"))
    if not files:
        raise SystemExit("no Swift sources under " + str(source_dir))
    texts = {p.name: p.read_text(encoding="utf-8") for p in files}

    # (description, regex, allowed display function)
    rules = [
        ("window shows itself", r"\.makeKeyAndOrderFront\s*\(", "presentOnScreen"),
        ("window orders itself front", r"(?<!KeyAndOrder)\.orderFront(?:Regardless)?\s*\(",
         "presentOnScreen"),
        ("window becomes key", r"\.makeKey\s*\(", "presentOnScreen"),
        ("window becomes main", r"\.makeMain\s*\(", "presentOnScreen"),
        ("window is un-minimized", r"\.deminiaturize\s*\(", "clearMinimizedState"),
        ("application is activated", r"\.activate\s*\(", "presentOnScreen"),
        ("application run mode changes", r"\.setActivationPolicy\s*\(",
         "prepareApplication,presentOnScreen,makeAccessoryAfterClose"),
        ("full screen is toggled", r"\.toggleFullScreen\s*\(", "startFullscreenTransition"),
    ]
    seen_any = {rule[0]: False for rule in rules}
    for basename, text in texts.items():
        for description, pattern, allowed in rules:
            allowed_set = set(allowed.split(","))
            for match in re.finditer(pattern, text):
                seen_any[description] = True
                owner = enclosing_function(text, match.start())
                if not (basename == "Display.swift" and owner in allowed_set):
                    line = text.count("\n", 0, match.start()) + 1
                    raise SystemExit(
                        "%s called at %s:%d in %s (allowed: %s)"
                        % (description, basename, line, owner, allowed)
                    )

    # The checks must not silently become vacuous.  Not every spelling is
    # used by this implementation; a used one is required to exist.
    required = {"window shows itself", "window becomes main", "window is un-minimized",
                "application is activated", "application run mode changes",
                "full screen is toggled"}
    for description in required:
        if not seen_any[description]:
            raise SystemExit("no call found for: " + description)
    display = texts["Display.swift"]

    # The availability test asks only whether any screen object exists.
    availability_start = display.index("private var screenAvailable: Bool {")
    availability_end = display.index("\n    }\n", availability_start)
    availability = display[availability_start:availability_end]
    if "NSScreen.main" in availability or "!NSScreen.screens.isEmpty" not in availability:
        raise SystemExit("screenAvailable still requires a main screen")

    # Only the control-channel open handler may reach presentOnScreen.
    calls = [m for m in re.finditer(r"presentOnScreen\s*\(\s*\)", display)
             if not display[max(0, m.start() - 20):m.start()].rstrip().endswith("func")]
    for match in calls:
        if enclosing_function(display, match.start()) != "executeWindowOpen":
            raise SystemExit("presentOnScreen called from " + enclosing_function(display, match.start()))
    if not calls:
        raise SystemExit("presentOnScreen has no caller")

    open_body = function_block(display, "executeWindowOpen")
    if "presentOnScreen()" not in open_body:
        raise SystemExit("executeWindowOpen does not call presentOnScreen")

    open_callers = [m for m in re.finditer(r"executeWindowOpen\s*\(", display)
                    if not display[max(0, m.start() - 12):m.start()].rstrip().endswith("func")]
    for match in open_callers:
        if enclosing_function(display, match.start()) != "runNextWindowRequest":
            raise SystemExit("executeWindowOpen called from " + enclosing_function(display, match.start()))
    if len(open_callers) != 1:
        raise SystemExit("executeWindowOpen must have one call site")

    if re.search(r"kind\s*:\s*\.open\b", display):
        raise SystemExit("a WindowRequest created with kind .open outside submitWindowCommand")
    # The main loop decides on key events itself, before AppKit has them.
    pump = function_block(display, "pump")
    if "display.dispatch(event)" not in pump:
        raise SystemExit("the main loop does not go through dispatch")
    dispatch = function_block(display, "dispatch")
    if dispatch.index("decide(event)") > dispatch.index("sendEvent(passed)"):
        raise SystemExit("dispatch hands a key to AppKit before deciding on it")
    submit = function_block(display, "submitWindowCommand")
    if "kind: command.action == .open ? .open : .close" not in submit:
        raise SystemExit("control submit does not construct the only open request")

    for basename in ("Serve.swift", "Target.swift"):
        text = texts[basename]
        for match in re.finditer(r"\.submitWindowCommand\s*\(", text):
            owner = enclosing_function(text, match.start())
            expected = "handleWindowCommand" if basename == "Serve.swift" else "windowCommand"
            if owner != expected:
                raise SystemExit(
                    "submitWindowCommand called from %s in %s, expected %s"
                    % (owner, basename, expected)
                )

    print("window source assertion: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
