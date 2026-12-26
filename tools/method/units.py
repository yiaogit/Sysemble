#!/usr/bin/env python3
"""Does the program follow units as systemd does?

    sudo python3 tools/method/units.py [<look>] [<how many>] [<seed>]

Makes small systems by lot: units with names, places, links, templates, files
dropped in and units switched off, as they can come together, and more oddly
than anybody would write them. For each one systemd itself is asked what it
would start (`systemd --test`, which starts nothing), and the program is asked
the same (`look --starts`). It may never name fewer commands than systemd
starts. Where every unit that another one requires is there, it has to name the
same: a service that requires something that is not on the disk is named on
purpose, for a generator may make that at the start.
Prints the first differences with the files that lead to them, and ends with 1
when there is one.

<look> is the example of crates/sysemble-audit, target/debug/examples/look when
it is left out. Needs Linux with systemd installed, and root, only to ask
systemd as nobody. Tried with systemd 255.
"""
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile

ETC, LIB = "etc/systemd/system", "usr/lib/systemd/system"
# Names with parts, for files that are dropped in for all of one beginning, and
# templates with instances of them.
PLAIN = ["a", "a-b", "a-b-c", "c", "d"]
SERVICES = [f"{name}.service" for name in PLAIN] + ["t@.service"]
ASKED = [f"{name}.service" for name in PLAIN] + ["t@1.service", "t@x-y.service", "u.target", "none.service"]


def a_system(lot):
    """Files by their path: a text, or a link."""
    files = {
        f"{LIB}/default.target": "[Unit]\nRequires=basic.target\n",
        f"{LIB}/basic.target": "[Unit]\nRequires=sysinit.target\n",
        f"{LIB}/sysinit.target": "[Unit]\nDescription=x\n",
    }

    def asks():
        lines = []
        for _ in range(lot.choice([0, 0, 1, 2])):
            key = lot.choice(["Wants", "Requires", "BindsTo", "Upholds"])
            lines.append(f"{key}={' '.join(lot.sample(ASKED, lot.randint(1, 2)))}\n")
        return "[Unit]\n" + "".join(lines) + lot.choice(["", "DefaultDependencies=no\n"])

    def commands(mark):
        lines = [f"ExecStart=/bin/true {mark} %i\n"]
        if lot.random() < 0.3:
            lines.append(f"ExecStartPre=/bin/true pre-{mark}\n")
        return "[Service]\nType=oneshot\n" + "".join(lines)

    for service in SERVICES:
        for place in (ETC, LIB):
            if lot.random() < 0.55:
                files[f"{place}/{service}"] = asks() + commands(f"{place[:3]}-{service}")
    files[f"{lot.choice([ETC, LIB])}/u.target"] = asks()
    # Another name for a unit, or a unit that is switched off.
    for _ in range(lot.randint(0, 2)):
        one, other = lot.sample(SERVICES[:-1], 2)
        files[f"{ETC}/{one}"] = ("link", lot.choice([other, "/dev/null"]))
    # Files dropped in, for one, for a beginning, for all.
    beside = [f"{name}.d" for name in SERVICES + ["t@1.service", "a-.service", "a-b-.service", "service", "t@x-y.service"]]
    for _ in range(lot.randint(0, 5)):
        place, directory, called = lot.choice([ETC, LIB]), lot.choice(beside), lot.choice(["x", "y"])
        what = lot.choice([
            f"[Service]\nExecStartPre=/bin/true drop-{called}-{directory}\n",
            f"[Service]\nExecStart=\nExecStart=/bin/true instead-{called}-{directory}\n",
            f"[Unit]\nWants={lot.choice(ASKED)}\n",
            ("link", "/dev/null"),
        ])
        files[f"{place}/{directory}/{called}.conf"] = what
    # Directories that ask for units: links do, a file of its own does not.
    for _ in range(lot.randint(2, 8)):
        whose = lot.choice(["default.target"] * 6 + ["sysinit.target", "u.target", "service"] + SERVICES)
        end, one = lot.choice(["wants", "wants", "requires", "upholds"]), lot.choice(ASKED + ["t@.service"])
        path = f"{lot.choice([ETC, LIB])}/{whose}.{end}/{one}"
        files[path] = lot.choice([("link", f"../{one}")] * 8 + ["[Unit]\n", ("link", "/dev/null")])
    return files


def is_whole(files):
    """Whether everything that is required has a file and is not switched off."""
    if any(what == ("link", "/dev/null") and ".d/" in path for path, what in files.items()):
        return False

    def has_a_file(unit):
        for _ in range(len(files)):
            what = files.get(f"{ETC}/{unit}", files.get(f"{LIB}/{unit}"))
            if not isinstance(what, tuple):
                return what is not None
            unit = what[1]
        return False

    wanted = set()
    for path, what in files.items():
        if ".requires/" in path and isinstance(what, tuple):
            wanted.add(path.rsplit("/", 1)[1])
        if isinstance(what, str):
            for line in re.findall(r"^(?:Requires|BindsTo)=(.*)$", what, re.M):
                wanted.update(line.split())
    return all(has_a_file(re.sub(r"@.*\.", "@.", unit)) for unit in wanted)


def written(files, root):
    for path, what in files.items():
        path = os.path.join(root, path)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if isinstance(what, tuple):
            os.symlink(what[1], path)
        else:
            with open(path, "w", encoding="ascii") as file:
                file.write(what)
    for at, _, _ in os.walk(root):
        os.chmod(at, 0o755)


def by_systemd(root):
    path = f"{root}/{ETC}:{root}/{LIB}"
    said = subprocess.run(
        ["runuser", "-u", "nobody", "--", "env", f"SYSTEMD_UNIT_PATH={path}", "SYSTEMD_GENERATOR_PATH=/nonexistent",
         "/usr/lib/systemd/systemd", "--test", "--system", "--unit=default.target"],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, check=False).stdout
    started = set(re.findall(r"Action: (\S+\.service) -> start", said))
    commands = set()
    for unit, about in re.findall(r"-> Unit (\S+\.service):\n(.*?)(?=\n\t?-> Unit |\n-> By jobs|\Z)", said, re.S):
        if unit in started:
            commands.update(re.findall(r"Command Line: (.*)", about))
    # An empty instance is an empty word.
    return {" ".join(line.replace('""', "").split()) for line in commands}, said


def by_the_program(look, root):
    said = subprocess.run([look, "--starts", root], stdout=subprocess.PIPE, text=True, check=True).stdout
    # What only starts later has its reason in brackets at the end.
    lines = [line for line in said.splitlines() if not line.endswith("]")]
    return {" ".join(line.split(": ", 1)[1].split()) for line in lines if ": /bin/true" in line}


def main():
    here = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    look = sys.argv[1] if len(sys.argv) > 1 else os.path.join(here, "target/debug/examples/look")
    many = int(sys.argv[2]) if len(sys.argv) > 2 else 300
    lot = random.Random(sys.argv[3] if len(sys.argv) > 3 else "units")
    wrong = some = whole = 0
    for number in range(many):
        root = tempfile.mkdtemp(prefix="units-")
        try:
            files = a_system(lot)
            written(files, root)
            os.makedirs(f"{root}/sbin")
            os.makedirs(f"{root}/bin")
            shutil.copy("/bin/true", f"{root}/usr/lib/systemd/systemd")
            shutil.copy("/bin/true", f"{root}/bin/true")
            os.symlink("/usr/lib/systemd/systemd", f"{root}/sbin/init")
            ours = by_the_program(look, root)
            # Which of two files with one name counts, dropped in for two names
            # of a unit, systemd leaves to chance: it is asked again.
            for _ in range(8):
                theirs, said = by_systemd(root)
                if ours == theirs or (not theirs - ours and not is_whole(files)):
                    break
        finally:
            shutil.rmtree(root)
        some += bool(theirs)
        # Units that wait for each other in a circle: systemd leaves one out.
        same = is_whole(files) and "ordering cycle" not in said
        whole += same
        if theirs - ours or (same and ours != theirs):
            wrong += 1
            if wrong <= 3:
                print(f"system {number}: only systemd: {sorted(theirs - ours)}, only the program: {sorted(ours - theirs)}")
                for path, what in sorted(files.items()):
                    print(f"  {path}: {what!r}")
    print(f"{many} systems: {some} start a service, {whole} have all they require; {wrong} are wrong")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
