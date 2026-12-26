#!/usr/bin/env python3
"""Which files to load for a set of drivers, in the order they need each other.

    drivers.py <lib/modules/<release>> <driver>...

Prints one line for every driver asked for, `built-in`, `module` or `missing`
and its name, and `load <file>` for every file, the first to be loaded first.
A driver also takes along what it asks the kernel for by name when it is used
(`modules.softdep`): the reader has no modprobe to fetch that later.
"""
import collections
import os
import sys


def plain(name):
    return name.rsplit("/", 1)[-1].split(".ko")[0].replace("-", "_")


def lines(directory, name):
    try:
        with open(os.path.join(directory, name), encoding="utf-8") as file:
            return [line.split() for line in file if line.strip() and not line.startswith("#")]
    except FileNotFoundError:
        return []


def main(directory, wanted):
    files, needs = {}, {}
    for path, *others in lines(directory, "modules.dep"):
        path = path.rstrip(":")
        files[plain(path)] = path
        needs[path] = others
    built_in = {plain(path) for path, *_ in lines(directory, "modules.builtin")}
    softly, aliases = collections.defaultdict(list), collections.defaultdict(list)
    for word, name, *others in lines(directory, "modules.softdep"):
        if word == "softdep":
            softly[plain(name)] += [other for other in others if not other.endswith(":")]
    for word, alias, name in (line for line in lines(directory, "modules.alias") if len(line) == 3):
        if word == "alias":
            aliases[plain(alias)].append(plain(name))

    loaded, taken = [], set()

    def take(name):
        """Whether the kernel has it. Loads it, behind what it needs."""
        if name in built_in:
            return "built-in"
        if name not in files:
            return "missing"
        path = files[name]
        # modules.dep names the one to be loaded first last. Two may ask for
        # each other softly: each is taken once.
        for one in list(reversed(needs[path])) + [path]:
            if one in taken:
                continue
            taken.add(one)
            for other in softly[plain(one)]:
                for real in [plain(other)] + aliases[plain(other)]:
                    take(real)
            loaded.append(one)
        return "module"

    for name in wanted:
        print(take(plain(name)), name)
    for path in loaded:
        print("load", path)


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2:])
