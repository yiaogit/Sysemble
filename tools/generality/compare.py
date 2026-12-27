#!/usr/bin/env python3
"""What a look at a disk says, against the same system when it runs.

    python3 -I compare.py <results>/<system>

(docs/plan/generality-test.md, section 3, step 7.) Reads three things below
that directory and prints a table:

    first.json        the report of the disk, and findings.jsonl all it found
    outside/          what outside.sh read from the disk
    inside/answers/   what inside.sh wrote down in the running system

Every difference is one of these:

    said    the report says so: a sentence that names this one and is about
            this kind of difference
    twice   the same is shown a second time at another place, and is there on
            both sides
    ours    we brought it in with us
    new     the start made or changed it: it is newer than the start, or lies
            in memory. Whether the report should have known that no program can
            say, so all of these go to to-read.json for people (judging.py)
    OTHER   none of these: what was read from outside is not what runs

A mount is never new: each one is made by the start. Ends with 1 when there is
one of the last kind, with 2 when something is missing. What is here about
settings is written from the manuals and not taken from the rules, so that a
mistake in them can show.
"""

import json
import re
import sys
from pathlib import Path

ASKS_FOR_PARTITIONS = "fstab-points-at-this-disk"
OURS = ("/run/inside", "/tmp/run/inside", "/var/tmp/look", "/tmp/tmp/look",
        "/etc/local.d/inside.start", "/etc/what-is-there", "/etc/ssh/ssh_host_ed25519_key")
OUR_UNIT = "what-is-there"
# With this a finding goes on where something makes another thing of it when the
# system starts. What it says of the disk alone stands in front.
IS_CHANGED = re.compile(r" `[^`]+` changes that file at the start, by a list| What `[^`]+` sets `[^`]+` to is known only once it runs\.")
IN_MEMORY = {"tmpfs", "devtmpfs", "proc", "sysfs", "ramfs", "cgroup2", "cgroup", "devpts",
             "mqueue", "securityfs", "debugfs", "tracefs", "bpf", "pstore", "efivarfs", "configfs",
             "fusectl", "hugetlbfs", "autofs", "binfmt_misc", "nsfs", "selinuxfs"}


def number(text):
    try:
        return int(text, 0)
    except ValueError:
        return -1


# By the row of `kernel-runtime-settings`: the settings, and which values do.
RUNTIME = {
    "addresses": (["kernel/randomize_va_space"], lambda v: v == "2"),
    "kernel-pointers": (["kernel/kptr_restrict"], lambda v: v in ("1", "2")),
    "kernel-messages": (["kernel/dmesg_restrict"], lambda v: v == "1"),
    "performance-counters": (["kernel/perf_event_paranoid"], lambda v: number(v) >= 2),
    "other-programs": (["kernel/yama/ptrace_scope"], lambda v: number(v) >= 1),
    "programs-for-the-kernel": (["kernel/unprivileged_bpf_disabled"], lambda v: number(v) >= 1),
    "translated-programs": (["net/core/bpf_jit_harden"], lambda v: number(v) >= 1),
    "first-addresses": (["vm/mmap_min_addr"], lambda v: number(v) >= 32768),
    "after-a-mistake": (["kernel/panic_on_oops"], lambda v: v == "1"),
    "emergency-keys": (["kernel/sysrq"], lambda v: number(v) >= 0 and number(v) & 0b1001001 == 0),
    "links": (["fs/protected_symlinks", "fs/protected_hardlinks"], lambda v: v == "1"),
    "files-of-others": (["fs/protected_regular", "fs/protected_fifos"], lambda v: v in ("1", "2")),
    "memory-dumps": (["fs/suid_dumpable"], lambda v: v in ("0", "2")),
    "redirects": ([f"net/ipv{ip}/conf/{of}/accept_redirects" for ip in (4, 6) for of in ("all", "default")],
                  lambda v: v == "0"),
    "ways-of-the-sender": (["net/ipv4/conf/all/accept_source_route", "net/ipv6/conf/all/accept_source_route",
                            "net/ipv6/conf/default/accept_source_route"], lambda v: number(v) <= 0),
    "wrong-senders": (["net/ipv4/conf/default/rp_filter"], lambda v: v in ("1", "2")),
    "own-addresses": (["net/ipv4/conf/all/route_localnet", "net/ipv4/conf/default/route_localnet"],
                      lambda v: v == "0"),
    "questions-to-all": (["net/ipv4/icmp_echo_ignore_broadcasts"], lambda v: v == "1"),
    "floods": (["net/ipv4/tcp_syncookies"], lambda v: number(v) >= 1),
}


def none_of(*weak):
    return lambda v: not any(word in one for one in v.split(",") for word in weak)


def between(low, high):
    return lambda v: low <= number(v) <= high


# By the row of `ssh-server-settings`: what `sshd -T` calls it, and which
# values do.
SSH = {
    "PermitEmptyPasswords": ("permitemptypasswords", lambda v: v == "no"),
    "PasswordAuthentication": ("passwordauthentication", lambda v: v == "no"),
    "KbdInteractiveAuthentication": ("kbdinteractiveauthentication", lambda v: v == "no"),
    "PermitRootLogin": ("permitrootlogin", lambda v: v == "no"),
    "HostbasedAuthentication": ("hostbasedauthentication", lambda v: v == "no"),
    "IgnoreRhosts": ("ignorerhosts", lambda v: v == "yes"),
    "StrictModes": ("strictmodes", lambda v: v == "yes"),
    "PermitUserEnvironment": ("permituserenvironment", lambda v: v == "no"),
    "GSSAPIAuthentication": ("gssapiauthentication", lambda v: v == "no"),
    "Ciphers": ("ciphers", none_of("des", "arcfour", "blowfish", "cast128", "cbc")),
    "MACs": ("macs", none_of("md5", "sha1", "umac-64", "ripemd")),
    "KexAlgorithms": ("kexalgorithms", none_of("group1-", "sha1", "gss-")),
    "MaxAuthTries": ("maxauthtries", between(1, 4)),
    "LoginGraceTime": ("logingracetime", between(1, 60)),
    "MaxSessions": ("maxsessions", between(0, 10)),
    "ClientAliveInterval": ("clientaliveinterval", between(1, 300)),
    "ClientAliveCountMax": ("clientalivecountmax", between(1, 3)),
    "X11Forwarding": ("x11forwarding", lambda v: v == "no"),
    "LogLevel": ("loglevel", lambda v: v.upper() in ("INFO", "VERBOSE")),
}


# What every running system has something of.
NEVER_EMPTY = ("first", "kernel-line", "mounts", "processes", "passwd", "group", "passwords", "rights", "settings")
KINDS = ("said", "twice", "ours", "new", "OTHER")
# What a sentence of the report has to say so that it is about a difference of
# this kind. A name in a sentence about something else excuses nothing.
ABOUT = {
    "files": r"not looked at|not searched|not read\b|left out",
    "mounts": r"was not looked at|cannot be told from the disk|comes from other machines",
    "starts": r"\bstart(s|ed)?\b.*\b(not read|not known)\b|\bnot (read|known)\b.*\bstart(s|ed)?\b",
    "rights": r"\bgives? rights\b|\bwho may use\b",
    "accounts": r"\bmakes the account\b|\bsets the password of\b",
    "the kernel's line": r"\bthe kernel is told\b.*\bnot known\b|whether that entry is the one that starts is not known",
}
# Programs that do what a file says: which file, that is what runs.
READS_A_FILE = re.compile(r"(ba|da|a|z|k|mk|)sh|python[\d.]*|perl[\d.]*|ruby[\d.]*|lua[\d.]*|php[\d.]*|node|[gm]?awk|ucode")
# One program with many names: the name says what it does.
MANY_IN_ONE = {"busybox", "toybox", "coreutils"}
# Below these the kernel and the first program put memory in every system.
OF_THE_KERNEL = ("/proc", "/sys", "/dev", "/run", "/tmp")


class Missing(Exception):
    pass


def report_in(value):
    """The report, wherever it stands in what a command printed."""
    if isinstance(value, dict):
        if isinstance(value.get("rules"), list) and "disk" in value:
            return value
        value = list(value.values())
    if isinstance(value, list):
        for one in value:
            found = report_in(one)
            if found:
                return found
    return None


def report_of(path):
    try:
        found = report_in(json.loads(path.read_text()))
    except (OSError, ValueError) as error:
        raise Missing(f"{path}: {error}") from None
    if not found:
        raise Missing(f"{path}: there is no report in it")
    return found


def text(path):
    try:
        return path.read_text(errors="replace")
    except OSError:
        return None


def lines(path):
    return [line for line in (text(path) or "").splitlines() if line.strip()]


def announced(sentence):
    """What a finding says of the disk alone, where it goes on to say that
    something makes another thing of that when the system starts; `None` when it
    does not say so."""
    found = IS_CHANGED.search(sentence)
    return sentence[:found.start()] if found else None


def is_below(path, place):
    return path == place or path.startswith(place.rstrip("/") + "/")


def sentences(report):
    """What a report says besides its findings, one sentence at a time."""
    notes = [rule.get("note") or "" for rule in report["rules"]]
    parts = (re.split(r"(?<=[.;])\s+(?=[A-Z0-9`])", one) for one in report.get("limits", []) + notes)
    return [one for part in parts for one in part if one]


def one_place(path):
    """`/bin` and `/usr/sbin` are the same place in most systems."""
    return re.sub(r"^/s?bin/", "/bin/", path.removeprefix("/usr"))


class Comparison:
    def __init__(self, directory):
        self.directory = directory
        self.outside, self.inside = directory / "outside", directory / "inside" / "answers"
        self.report = report_of(directory / "first.json")
        if text(self.inside / "finished") is None:
            raise Missing(f"{self.inside}: the system did not start, or not to the end")
        if not lines(self.outside / "starts") or not lines(self.outside / "passwd"):
            raise Missing(f"{self.outside}: the disk was not read")
        # What is empty compares with nothing, and would look as if it agreed.
        for name in NEVER_EMPTY:
            if not lines(self.inside / name):
                raise Missing(f"{self.inside / name}: nothing is in it, so nothing was compared with it")
        if text(self.inside / "units") is not None and "systemd" in (text(self.inside / "first") or "") and not lines(self.inside / "units-more"):
            raise Missing(f"{self.inside}: systemd did not say which services it has started")
        self.rules = {rule["id"]: rule for rule in self.report["rules"]}
        self.sentences = sentences(self.report)
        self.started = number((text(self.inside / "started") or "0").strip())
        self.changed, self.real = {}, {}
        for line in lines(self.inside / "changed"):
            when, path, real = line.split("\t")
            self.changed[path], self.real[path] = number(when), real
        self.mounts = [self.mount(line) for line in lines(self.inside / "mounts")]
        self.partitions, self.names = {}, {}
        for line in lines(self.inside / "partitions"):
            device, partition, name = (line.split() + [""])[:3]
            self.partitions[device] = self.names[f"/dev/{name}"] = int(partition)
        self.table, self.others = [], 0

    @staticmethod
    def mount(line):
        left, _, right = line.partition(" - ")
        left, right = left.split(), right.split()
        return {"device": left[2], "shows": left[3], "at": left[4], "kind": right[0], "source": right[1], "more": right[-1].split(",")}

    def kind_at(self, path):
        """The kind of the file system that `path` lies in."""
        best = None
        for mount in self.mounts:
            at = mount["at"].rstrip("/")
            if (path == mount["at"] or path.startswith(at + "/")) and (best is None or len(at) >= len(best[0])):
                best = (at, mount["kind"])
        return best[1] if best else ""

    def says(self, about, *names):
        """Whether a sentence of the report names one of these and is about
        this kind of difference. For a file a directory above it will do."""
        names = {name for name in names if name}
        if about == "files":
            names |= {str(above) for name in names if name.startswith("/") for above in Path(name).parents if str(above) != "/"}
        return any(re.search(ABOUT[about], one) and any(f"`{name}`" in one for name in names) for one in self.sentences)

    def why(self, about, path, *names):
        """Which kind of difference it is that something of `path` is another."""
        if any(is_below(path, one) for one in OURS):
            return "ours"
        if self.says(about, path, *names):
            return "said"
        new = self.started > 0 and self.changed.get(path, 0) >= self.started
        if new or path and self.kind_at(self.real.get(path, path)) in IN_MEMORY:
            return "new"
        return "OTHER"

    def beneath(self, path):
        """Where the root is put together from layers, each is there by itself
        as well: what `path` is called in the whole."""
        for layer in sorted(self.layers(), key=len, reverse=True):
            if is_below(path, layer):
                return path.removeprefix(layer.rstrip("/")) or "/"
        return None

    def layers(self):
        """Where the layers of an overlay that is the root can be seen."""
        root = [mount for mount in self.mounts if mount["at"] == "/"][-1:]
        if not root or root[0]["kind"] != "overlay":
            return []
        places = [option.split("=", 1)[1] for option in root[0]["more"] if option.startswith(("upperdir=", "workdir="))]
        lower = [mount["at"] for mount in self.mounts if mount["at"] != "/" and self.number_of(mount) is not None]
        return [place for place in places + lower if place != "/"]

    def number_of(self, mount):
        """Which partition of the disk a mount shows."""
        # A btrfs has a device number of its own.
        return self.partitions.get(mount["device"]) or self.names.get(mount["source"])

    def add(self, what, same, differences):
        """`differences`: pairs of the kind and a sentence."""
        counts = {kind: 0 for kind in KINDS}
        for kind, _ in differences:
            counts[kind] += 1
        self.others += counts["OTHER"]
        self.table.append((what, same, counts, differences))

    # ---- The rules themselves, on the disk and on the running system.
    @staticmethod
    def found(rules, listed):
        """Of each rule all it found, and how many of them are not known: from
        the list, or from the report, which has the first ones only."""
        found = {name: {} for name in rules}
        if text(listed) is None:
            for name, rule in rules.items():
                found[name] = {(one.get("row") or "", one["what"]): one["why"] for one in rule["findings"]}
            return found, {name: rule["count"] - len(rule["findings"]) for name, rule in rules.items()}
        left = dict.fromkeys(rules, 0)
        for one in map(json.loads, lines(listed)):
            if "not_listed" in one:
                left[one["rule"]] = one["not_listed"]
            elif one["rule"] in found:
                found[one["rule"]][one.get("row") or "", one["what"]] = one["why"]
        return found, left

    def by_the_rules(self):
        try:
            inside = {rule["id"]: rule for rule in report_of(self.inside / "look.json")["rules"]}
        except Missing as why:
            return self.add("what the rules say", 0, [("OTHER", str(why))])
        outer, not_listed = self.found(self.rules, self.directory / "findings.jsonl")
        inner, not_listed_inside = self.found(inside, self.inside / "findings.jsonl")
        same, differences = 0, []
        for name, rule in self.rules.items():
            if name == ASKS_FOR_PARTITIONS:
                continue
            other = inside.get(name)
            if other is None:
                differences.append(("OTHER", f"{name}: no answer from inside"))
                continue
            answers = rule["outcome"], other["outcome"]
            if "no kernel among" in (other.get("note") or "") and any("a kernel and the files of a boot loader" in one for one in self.sentences):
                # It lies on a partition that the running system does not see.
                differences.append(("said", f"{name}: the kernel is on a partition that nothing mounts"))
                continue
            own, its, found = outer[name], inner[name], []
            for row, what in sorted(its.keys() - own.keys()):
                found.append((self.of_a_finding(row, what, own, its), f"{name}: only inside: {row} {what}: {its[row, what]}"))
            for row, what in sorted(own.keys() - its.keys()):
                found.append((self.of_a_finding(row, what, own, its), f"{name}: only outside: {row} {what}: {own[row, what]}"))
            for row, what in sorted(own.keys() & its.keys()):
                if own[row, what] != its[row, what]:
                    kind = "said" if announced(own[row, what]) == its[row, what] else self.why("files", what.split(" ")[0])
                    found.append((kind, f"{name}: {row} {what}: outside {own[row, what]!r}, inside {its[row, what]!r}"))
            for side, left in (("outside", not_listed[name]), ("inside", not_listed_inside[name])):
                if left:
                    found.append(("OTHER", f"{name}: {left} findings {side} are not listed, so nobody compared them"))
            if answers[0] != answers[1] and not found:
                # Without an answer the report says why itself.
                kind = "said" if answers[0] == "not_answered" and rule.get("note") else "OTHER"
                found.append((kind, f"{name}: {answers[0]} outside, {answers[1]} inside"))
            differences += found
            same += not found
        self.add("what the rules say", same, differences)

    def of_a_finding(self, row, what, own, its):
        """The kind of a finding that only one side has."""
        if announced(own.get((row, what), "")) is not None:
            return "said"
        path = what.split(" ")[0].rstrip("/") or "/"
        above = self.beneath(path)
        if above:
            # `/rom/` as a whole is the disk's own root.
            if above == "/" or any((row, one) in side for side in (own, its) for one in (above, above + "/")):
                return "twice"
            kind = self.why("files", above, what)
            # Where only the layer is named, the time is known by that name.
            named = self.changed.get(what.split(" ")[0], 0)
            if kind == "OTHER" and above not in self.changed and self.started > 0 and named >= self.started:
                return "new"
            return kind
        return self.why("files", path, what)

    # ---- What the kernel was told.
    def line(self):
        words = (text(self.inside / "kernel-line") or "").split()
        # The boot loader puts these in front by itself.
        words = [word for word in words if not word.startswith(("BOOT_IMAGE=", "initrd="))]
        told = [json.loads(line) for line in lines(self.outside / "kernel-lines")]
        told = [one for one in told if one["default"]]
        if words and words == (text(self.inside / "our-line") or "").split():
            return self.add("what the kernel is told", 0, [("ours", "it was started without its boot loader, with a line of ours")])
        known = "said" if any(re.search(ABOUT["the kernel's line"], one) for one in self.sentences) else "OTHER"
        if not told:
            return self.add("what the kernel is told", 0, [(known, "nothing is known of it from outside")])
        plain = lambda one: [part for word in one["words"] for part in word.split()
                             if not part.startswith(("BOOT_IMAGE=", "initrd="))]
        if any(plain(one) == words for one in told):
            return self.add("what the kernel is told", 1, [])
        self.add("what the kernel is told", 0, [(known, f"outside {plain(told[0])}, inside {words}")])

    def first(self):
        runs = (lines(self.inside / "first") or [""])[0].strip()
        starts = lines(self.outside / "starts")
        said = [line for line in starts if line.startswith("the kernel: ")]
        said = said[0].removeprefix("the kernel: ") if said else "nothing"
        same = said == runs or any(line.split(": ", 1)[1].split(" ")[0] == runs for line in starts if ": " in line and line.startswith(said + ":"))
        self.add("the first program", int(same), [] if same else [("OTHER", f"outside {said}, inside {runs}")])

    # ---- What was started without anybody asking for it.
    @staticmethod
    def called(runs, words, first):
        """The files that say what a process does: its program, by the name it
        was started with when that is true, or what the program reads."""
        words = words.split() or [runs]
        name = Path(words[0]).name.lstrip("-")
        true = first is None or first == runs or Path(runs).name in MANY_IN_ONE
        if READS_A_FILE.fullmatch(name if true else Path(runs).name):
            file = next((word for word in words[1:] if not word.startswith("-")), None)
            return [file] if file else [runs]
        if Path(runs).name in MANY_IN_ONE:
            return [words[0]]
        return [runs, words[0]] if true else [runs]

    @staticmethod
    def is_among(file, commands):
        """Whether a command names this file, or one by its last name alone that
        is found where commands are looked for."""
        if "/" in file and one_place(file) in {one_place(word) for word in commands["words"]}:
            return True
        usual = "/" not in file or one_place(str(Path(file).parent) + "/") in ("/bin/", "/local/bin/", "/local/sbin/")
        return usual and Path(file).name in commands["words"]

    def starts(self):
        """Everything that runs, or ran, is something that was seen to start."""
        said = [line for line in lines(self.outside / "starts") if not line.startswith("the kernel: ")]
        units = {self.template(Path(line.split(":", 1)[0]).name) for line in said}
        commands = {"words": {word.strip("'\";") for line in said for word in line.split(":", 1)[1].split()}}
        # What the first program runs of its own accord is a part of it.
        same, unseen, known = 0, {}, {"1"}
        below = {}
        for line in lines(self.inside / "processes"):
            process, above, _, runs, group, words, *first = line.split("\t")
            below[process] = (above, runs, group, words, first[0] if first else None)
        for process, (above, runs, group, words, first) in sorted(below.items(), key=lambda one: int(one[0])):
            unit = self.template(next((part for part in reversed(group.split("/")) if "." in part), ""))
            if process == "1" or OUR_UNIT in group or "inside.sh" in words or "/look" in words:
                known.add(process)
                continue
            files = self.called(runs, words, first)
            by = below.get(above, ("", "", "", "", None))
            # Who starts itself again for a part of the work is one with it.
            if any(self.is_among(file, commands) for file in files) or above in known - {"1"} and runs == by[1] and runs not in MANY_IN_ONE:
                known.add(process)
                same += 1
                continue
            kind, more = self.why("starts", files[0], unit), ""
            if kind == "OTHER" and (above in known - {"1"} or unit in units):
                # A program that was seen starts another one of its own accord:
                # whether the report should have named that one people say.
                known.add(process)
                kind, more = "new", f", started by {by[1] or 'its service'}, which the report names"
            unseen.setdefault((files[0], unit), []).append((kind, words[:80] + more))
        self.add("processes that run", same, [
            (each[0][0], f"{file} ({unit or 'no unit'}, {len(each)} of it): {each[0][1]}") for (file, unit), each in unseen.items()])

    @staticmethod
    def template(unit):
        """`getty@tty1.service` is made from `getty@.service`."""
        return re.sub(r"@.+(\.\w+)$", r"@\1", unit)

    def services(self):
        """Every service that systemd has started since it runs."""
        path = self.inside / "units-more"
        if text(path) is None:
            return
        said = {self.template(Path(line.split(":", 1)[0]).name) for line in lines(self.outside / "starts")}
        # Units that a program writes at the start lie here. The report names
        # such programs, and says that nobody knows what they start.
        writers = any("units at the start" in one and re.search(ABOUT["starts"], one) for one in self.sentences)
        same, differences = 0, []
        for block in (text(path) or "").split("\n\n"):
            unit = dict(line.partition("=")[::2] for line in block.splitlines())
            name, file = unit.get("Id", ""), unit.get("FragmentPath", "")
            if not name.endswith(".service") or not unit.get("ExecMainStartTimestamp") or OUR_UNIT in name:
                continue
            if self.template(name) in said or Path(file).name in said:
                same += 1
            else:
                kind = "said" if writers and file.startswith("/run/systemd/generator") else self.why("starts", file, name)
                differences.append((kind, f"{name} ({file})"))
        self.add("services that systemd started", same, differences)

    # ---- Files.
    def rows(self, name, key, path):
        """The same lines of `path` from both sides, by the place `key`."""
        def read(directory):
            return {line.split(key[0], key[1])[key[2]]: line for line in lines(directory / name)}
        outside, inside = read(self.outside), read(self.inside)
        same, differences = 0, []
        for one in sorted(outside.keys() | inside.keys()):
            if outside.get(one) == inside.get(one):
                same += 1
            else:
                differences.append((self.why("accounts", path, one), f"{one}: outside {outside.get(one)!r}, inside {inside.get(one)!r}"))
        return same, differences

    def accounts(self):
        for name, path in (("passwd", "/etc/passwd"), ("group", "/etc/group")):
            self.add(f"lines of {path}", *self.rows(name, (":", 1, 0), path))
        self.add("which accounts have a password", *self.rows("passwords", (" ", 1, 0), "/etc/shadow"))
        empty = {line.split()[0] for line in lines(self.inside / "passwords") if line.endswith(" empty")}
        rule = self.rules.get("no-empty-password", {"findings": []})
        found = {finding["what"] for finding in rule["findings"]}
        different = [("OTHER", f"{name}: empty {'inside' if name in empty else 'outside'} alone") for name in empty ^ found]
        self.add("accounts without a password", len(empty & found), different)

    def files(self):
        def modes(directory, plain):
            found = {}
            for line in lines(directory):
                parts = line.split()
                # `ls -ln` has more between the numbers and the path.
                found[parts[-1]] = (parts[0][:10], *(parts[1:3] if plain else parts[2:4]))
            return found
        for name, what in (("rights", "rights of directories and lists of accounts"), ("privileged", "programs with more rights")):
            outside, inside = modes(self.outside / name, True), modes(self.inside / name, False)
            same, differences = 0, []
            for path in sorted(outside.keys() | inside.keys()):
                if outside.get(path) == inside.get(path):
                    same += 1
                else:
                    whole = self.beneath(path)
                    kind = "twice" if whole and (inside.get(path) or outside.get(path)) in (inside.get(whole), outside.get(whole)) else self.why("rights", whole or path)
                    differences.append((kind, f"{path}: outside {outside.get(path)}, inside {inside.get(path)}"))
            self.add(what, same, differences)

    def places(self):
        """Which part of which partition of its own disk, or what else, the
        system shows at a place."""
        disk = self.report["disk"]
        root, own = disk.get("root"), (disk.get("root_subvolume") or "").strip("/")
        said = {one["mounted_at"]: one["number"] for one in disk["partitions"] if one.get("mounted_at")}
        # What is shown there, by what mounts it: a directory of another place,
        # or a part of a btrfs.
        told = {}
        for line in map(json.loads, lines(self.outside / "mounts")):
            shows = [option.split("=", 1)[1] for option in line["options"] if option.startswith("subvol=")]
            shows += [line["source"], f"/{own}{line['source']}"] if {"bind", "rbind"} & set(line["options"]) else []
            told.setdefault(line["at"], []).append({"/" + one.strip("/") for one in shows})
        # The lowest layer of a root that is put together lies on the disk.
        layers = [mount["at"] for mount in self.mounts if mount["at"] in self.layers() and self.number_of(mount) == root]
        same, differences, seen = 0, [], set()
        for mount in self.mounts:
            partition = self.number_of(mount)
            at = "/" if mount["at"] in layers else mount["at"]
            if any(is_below(at, one) for one in OF_THE_KERNEL) or at == "/" and mount["kind"] == "overlay" and layers:
                continue
            if mount["kind"] == "autofs" and at in said:
                # It waits for its first use: below.
                continue
            if partition is None:
                # Memory, or something that is not on this disk. What a root is
                # put together from is looked at in the whole.
                if at in told or any(is_below(layer, at) for layer in self.layers()):
                    same += 1
                else:
                    kind = "said" if self.says("mounts", at) else "OTHER"
                    differences.append((kind, f"{at}: {mount['kind']} of {mount['source']} inside, and nothing outside"))
                continue
            seen.add(at)
            shows = mount["shows"]
            whole = shows == "/" or partition == root and at == "/" and shows.strip("/") == own
            itself = partition == root and shows.strip("/") == (own + at).strip("/")
            if whole and said.get(at) == partition or any(shows in one for one in told.get(at, [])) or itself:
                same += 1
            else:
                kind = "said" if self.says("mounts", at) else "OTHER"
                differences.append((kind, f"{at}: {shows} of partition {partition} inside, outside {'partition %s' % said[at] if at in said else 'nothing'}"))
        for at in sorted(said.keys() - seen):
            waits = any(mount["at"] == at and mount["kind"] == "autofs" for mount in self.mounts)
            kind = "said" if waits or self.says("mounts", at) else "OTHER"
            differences.append((kind, f"{at}: partition {said[at]} outside, not mounted inside"))
        self.add("where things are mounted", same, differences)

    # ---- Settings: what the rows of a table say, against the values there are.
    @staticmethod
    def goes_by(values):
        """What the kernel goes by where one value alone does not tell."""
        def of(ip, which, what):
            return values.get(f"net/ipv{ip}/conf/{which}/{what}", "")
        found = {}
        # Whoever passes on packets is told no other way: IPv6 does not listen
        # then, and IPv4 wants both.
        listens = {4: "0" not in (of(4, "all", "accept_redirects"), of(4, "default", "accept_redirects")), 6: False}
        for ip in (4, 6):
            if number(of(ip, "all", "forwarding")) > 0 and not listens[ip]:
                found.update({f"net/ipv{ip}/conf/{which}/accept_redirects": "0" for which in ("all", "default")})
        # Of these two the larger one counts.
        both = [of(4, which, "rp_filter") for which in ("all", "default")]
        if all(both):
            found["net/ipv4/conf/default/rp_filter"] = max(both, key=number)
        # Nobody is told a way where IPv6 is switched off.
        if of(6, "all", "disable_ipv6") == "1":
            found.update({f"net/ipv6/conf/{which}/accept_redirects": "0" for which in ("all", "default")})
        # Since 4.15 the kernel shows other numbers in the place of its
        # addresses, but to those who may measure it. One that is built without
        # that, as OpenWrt's is, has no such setting.
        release = tuple(number(part) for part in values.get("kernel/osrelease", "").split(".")[:2])
        if release >= (4, 15) and number(values.get("kernel/perf_event_paranoid", "2")) >= 2:
            found["kernel/kptr_restrict"] = "1"
        # What translates nothing has nothing to harden.
        if values.get("net/core/bpf_jit_enable") == "0":
            found["net/core/bpf_jit_harden"] = "1"
        return found

    @staticmethod
    def of_the_server(says):
        """What a line of the SSH server's comes to with what the others say."""
        asks = says.get("passwordauthentication") != "no" or (
            says.get("usepam") == "yes" and says.get("kbdinteractiveauthentication") != "no")
        ways = says.get("authenticationmethods", "any").split()
        alone = any(all(one.split(":")[0] in ("any", "password", "keyboard-interactive") for one in way.split(","))
                    for way in ways)
        found = dict(says)
        if not (asks and alone):
            # No password helps: an empty one does not, and there is nothing to
            # try.
            found["permitemptypasswords"] = "no"
            found.pop("maxauthtries", None)
        if not alone:
            found["passwordauthentication"] = found["kbdinteractiveauthentication"] = "no"
        if says.get("hostbasedauthentication") == "no":
            found["ignorerhosts"] = "yes"
        # Whether there is an `xauth` to pass windows on with it does not say.
        if says.get("x11forwarding") == "yes":
            del found["x11forwarding"]
        return found

    def settings(self):
        values = {}
        for line in lines(self.inside / "settings"):
            name, _, value = line.partition("\t")
            values[name] = value.strip()
        values.update(self.goes_by(values))
        rule = self.rules.get("kernel-runtime-settings")
        if rule:
            self.table_of("settings of the running kernel", rule, {
                row: ([values[key] for key in keys if key in values], good) for row, (keys, good) in RUNTIME.items()})
        server = {}
        for line in lines(self.inside / "sshd"):
            name, _, value = line.partition(" ")
            server.setdefault(name.lower(), value.strip())
        server = self.of_the_server(server) if server else server
        rule = self.rules.get("ssh-server-settings")
        if rule and server:
            self.table_of("settings of the SSH server", rule, {
                row: ([server[name]] if name in server else [], good) for row, (name, good) in SSH.items()})

    def table_of(self, what, rule, rows):
        fails = {finding.get("row"): finding["why"] for finding in rule["findings"]}
        same, differences = 0, []
        for row, (values, good) in rows.items():
            says = "good" if row in (rule.get("held") or []) else "bad" if row in fails else None
            if says is None or not values:
                continue
            runs = "good" if all(good(value) for value in values) else "bad"
            if says == runs:
                same += 1
            else:
                kind = "said" if says == "bad" and announced(fails[row]) is not None else "OTHER"
                differences.append((kind, f"{row}: {says} outside, {runs} inside ({', '.join(values)[:120]})"))
        self.add(what, same, differences)

    def all(self):
        self.by_the_rules()
        self.line()
        self.first()
        self.starts()
        self.services()
        self.places()
        self.accounts()
        self.files()
        self.settings()


def main():
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    try:
        comparison = Comparison(Path(sys.argv[1]))
    except Missing as why:
        print(f"compare: {why}", file=sys.stderr)
        return 2
    comparison.all()
    print("| What | The same | Said | Shown twice | Ours | Made by the start | Other |")
    print("| --- | --- | --- | --- | --- | --- | --- |")
    for what, same, counts, _ in comparison.table:
        print(f"| {what} | {same} | " + " | ".join(str(counts[kind]) for kind in KINDS) + " |")
    print()
    new = [f"{what}: {sentence}" for what, _, _, differences in comparison.table for kind, sentence in differences if kind == "new"]
    (comparison.directory / "to-read.json").write_text(
        json.dumps([{"n": n, "what": one} for n, one in enumerate(new, 1)], ensure_ascii=False, indent=1) + "\n")
    for what, _, _, differences in comparison.table:
        for kind, sentence in differences:
            print(f"- {kind}: {what}: {sentence}")
    print(f"\nSUMMARY {sum(same for _, same, _, _ in comparison.table)} the same, {comparison.others} other")
    return 1 if comparison.others else 0


if __name__ == "__main__":
    sys.exit(main())
