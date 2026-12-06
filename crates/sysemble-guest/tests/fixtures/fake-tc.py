#!/usr/bin/env python3
"""A small, stateful stand-in for tc used by the link tests."""
import json
import os
import sys

STATE = os.environ.get("FAKE_TC_STATE")
LOG = os.environ.get("FAKE_TC_LOG")


def load():
    try:
        with open(STATE, encoding="utf-8") as handle:
            return json.load(handle)
    except (OSError, ValueError):
        return {}


def save(value):
    if STATE:
        with open(STATE, "w", encoding="utf-8") as handle:
            json.dump(value, handle)


def main():
    if LOG:
        with open(LOG, "a", encoding="utf-8") as handle:
            handle.write(json.dumps(sys.argv[1:]) + "\n")
    args = sys.argv[1:]
    state = load()
    if args[:3] == ["qdisc", "add", "dev"]:
        if len(args) < 4:
            return 1
        dev = args[3]
        kind = "netem" if "netem" in args else "ingress"
        if kind == "ingress":
            line = "qdisc ingress ffff: parent ffff:fff1"
        else:
            params = args[args.index("netem") + 1 :]
            for param in params:
                if any(character.isspace() for character in param):
                    sys.stderr.write('What is "%s"?\n' % param)
                    return 1
            line = "qdisc netem 8001: root refcnt 2 %s" % " ".join(params)
        state.setdefault(dev, []).append(line)
        save(state)
        return 0
    if args[:3] == ["qdisc", "del", "dev"]:
        if len(args) >= 4:
            state.pop(args[3], None)
            save(state)
        return 0
    if args[:3] == ["qdisc", "show", "dev"]:
        if len(args) >= 4:
            for line in state.get(args[3], []):
                print(line)
        return 0
    if args[:2] == ["filter", "add"]:
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
