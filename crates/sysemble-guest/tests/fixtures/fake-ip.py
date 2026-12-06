#!/usr/bin/env python3
"""A small, stateful stand-in for ip used by the network tests."""
import json
import os
import sys

STATE = os.environ.get("FAKE_IP_STATE")
LOG = os.environ.get("FAKE_IP_LOG")


def load():
    try:
        with open(STATE, encoding="utf-8") as handle:
            return json.load(handle)
    except (OSError, ValueError):
        return {"links": {}, "namespaces": [], "addresses": {}}


def save(value):
    if STATE:
        with open(STATE, "w", encoding="utf-8") as handle:
            json.dump(value, handle)


def record():
    if LOG:
        with open(LOG, "a", encoding="utf-8") as handle:
            handle.write(json.dumps(sys.argv[1:]) + "\n")


def fail(message):
    sys.stderr.write(message + "\n")
    return 1


def main():
    record()
    args = sys.argv[1:]
    if not args:
        return 1
    state = load()
    links = state["links"]
    if args[0] == "tuntap" and len(args) >= 3 and args[1] == "add":
        index = args.index("dev") if "dev" in args else 3
        name = args[index + 1]
        links[name] = {"tap": True}
        save(state)
        return 0
    if args[0] == "link":
        if len(args) >= 3 and args[1] == "show":
            if args[2] == "master" and len(args) >= 4:
                bridge = args[3]
                names = [name for name, info in links.items() if info.get("master") == bridge]
                for name in sorted(names):
                    # A veth end is listed with its peer, as the real ip does.
                    shown = name + "@if9" if links[name].get("veth") else name
                    print("1: %s: <UP>" % shown)
                return 0
            name = args[2]
            if name not in links:
                return fail("Device \"%s\" does not exist." % name)
            print("1: %s: <UP>" % name)
            return 0
        if len(args) >= 3 and args[1] == "add":
            name = args[2]
            links[name] = {}
            if "peer" in args:
                links[name]["veth"] = True
                peer = args[args.index("peer") + 2] if "name" in args else None
                if peer:
                    links[peer] = {"veth": True}
            save(state)
            return 0
        if len(args) >= 3 and args[1] == "del":
            name = args[2]
            links.pop(name, None)
            for item in list(links):
                if links[item].get("peer") == name:
                    links.pop(item, None)
            save(state)
            return 0
        if len(args) >= 4 and args[1] == "set":
            name = args[2]
            info = links.setdefault(name, {})
            if "master" in args:
                info["master"] = args[args.index("master") + 1]
            if "up" in args:
                info["up"] = True
            if "netns" in args:
                info["netns"] = args[args.index("netns") + 1]
            save(state)
            return 0
        return fail("fake ip: unsupported link command %r" % (args,))
    if args[0] == "netns":
        if len(args) >= 2 and args[1] == "list":
            for name in state["namespaces"]:
                print("%s (id: 0)" % name)
            return 0
        if len(args) >= 3 and args[1] in ("add", "del"):
            name = args[2]
            if args[1] == "add" and name not in state["namespaces"]:
                state["namespaces"].append(name)
            if args[1] == "del":
                state["namespaces"] = [item for item in state["namespaces"] if item != name]
            save(state)
            return 0
        if len(args) >= 5 and args[1] == "exec":
            # net up uses this only for the internal disable-ipv6 helper.
            if "disable-ipv6" in args:
                return 0
            if "probe-connect" in args:
                try:
                    os.execv(args[3], args[3:])
                except OSError as error:
                    return fail(str(error))
            return 0
        return fail("fake ip: unsupported netns command %r" % (args,))
    if args[0] == "addr":
        if len(args) >= 2 and args[1] in ("add", "del"):
            address = args[2]
            dev = args[args.index("dev") + 1] if "dev" in args else ""
            addresses = state["addresses"].setdefault(dev, [])
            if args[1] == "add" and address not in addresses:
                addresses.append(address)
            if args[1] == "del":
                state["addresses"][dev] = [item for item in addresses if item != address]
            save(state)
            return 0
    if args[0] == "-4" and "addr" in args and "show" in args:
        dev = args[args.index("dev") + 1] if "dev" in args else ""
        for address in state["addresses"].get(dev, []):
            print("2: %s    inet %s scope global" % (dev, address))
        return 0
    return fail("fake ip: unsupported command %r" % (args,))


if __name__ == "__main__":
    sys.exit(main())
