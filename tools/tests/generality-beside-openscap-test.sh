#!/usr/bin/env bash
# Test of tools/generality/beside-openscap.py on made-up results. What oscap
# itself says is not in it: that takes the program and its content.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
exec python3 - "$here/../generality/beside-openscap.py" <<'PY'
import importlib.util, json, os, subprocess, sys, tempfile
import xml.etree.ElementTree as ET

program = sys.argv[1]
spec = importlib.util.spec_from_file_location("beside", program)
beside = importlib.util.module_from_spec(spec)
sys.dont_write_bytecode = True
spec.loader.exec_module(beside)
place = tempfile.mkdtemp(prefix="sysemble-beside-")
passed = failed = 0


def expect(what, ok, more=""):
    global passed, failed
    passed, failed = passed + bool(ok), failed + (not ok)
    print("%s %s%s" % ("PASS" if ok else "FAIL", what, "" if ok else ": %s" % (more,)))


def run(*arguments):
    ended = subprocess.run([sys.executable, "-I", program, *arguments], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    return ended.returncode, ended.stdout


def write(value, *parts):
    os.makedirs(os.path.join(place, *parts[:-1]), exist_ok=True)
    with open(os.path.join(place, *parts), "w", encoding="utf-8") as file:
        file.write(value if isinstance(value, str) else json.dumps(value))
    return os.path.join(place, *parts)


# What holds a rule to one system is taken out, and nothing else.
content = write("""<ds:data-stream-collection xmlns:ds="d"><Benchmark xmlns="x"><platform idref="cpe:/o:one:two:3"/>
<Group id="g"><platform idref="#machine"/><xccdf-1.2:platform idref="#package_audit"></xccdf-1.2:platform><title>platform idref="stays"</title>
<Rule id="r"><platform   idref="cpe:/a:x"/><check><check-content-ref name="oval:x:def:1" href="a.xml"/></check></Rule></Group>
<cpe-lang:platform id="machine"><cpe-lang:logical-test/></cpe-lang:platform></Benchmark></ds:data-stream-collection>""", "in.xml")
code, said = run("free", content, os.path.join(place, "out.xml"))
text = open(os.path.join(place, "out.xml"), encoding="utf-8").read()
expect("the conditions are taken out", code == 0 and "4 conditions" in said and "<platform" not in text and "xccdf-1.2:platform" not in text, said + text)
expect("the rest is as it was", 'platform idref="stays"' in text and "oval:x:def:1" in text and '<cpe-lang:platform id="machine">' in text, text)

# What a test found fault with.
oval = """<oval_results xmlns="http://oval.mitre.org/XMLSchema/oval-results-5"><results><system>
<definitions>
 <definition definition_id="d:shadow" result="false"><criteria><criterion test_ref="t:mode"/></criteria></definition>
 <definition definition_id="d:open" result="false"><criteria><criteria><criterion test_ref="t:none"/></criteria></criteria></definition>
 <definition definition_id="d:both" result="false"><criteria><extend_definition definition_ref="d:shadow"/><extend_definition definition_ref="d:open"/><extend_definition definition_ref="d:both"/></criteria></definition>
 <definition definition_id="d:fine" result="true"><criteria><criterion test_ref="t:fine"/></criteria></definition>
 <definition definition_id="d:missing" result="false"><criteria><criterion test_ref="t:missing"/></criteria></definition>
</definitions>
<tests>
 <test test_id="t:mode" result="false"><tested_item item_id="1" result="false"/><tested_item item_id="2" result="true"/></test>
 <test test_id="t:none" result="false"><tested_item item_id="3" result="not evaluated"/></test>
 <test test_id="t:fine" result="true"><tested_item item_id="2" result="true"/></test>
 <test test_id="t:missing" result="false"/>
</tests>
<oval_system_characteristics xmlns="http://oval.mitre.org/XMLSchema/oval-system-characteristics-5"><system_data>
 <u:file_item xmlns:u="u" id="1"><u:filepath>/etc/shadow</u:filepath><u:path>/etc</u:path><u:filename>shadow</u:filename></u:file_item>
 <u:file_item xmlns:u="u" id="2"><u:path>/etc</u:path><u:filename>passwd</u:filename></u:file_item>
 <i:textfilecontent54_item xmlns:i="i" id="3"><i:path>/etc</i:path><i:filename>group</i:filename><i:text>x::0:</i:text></i:textfilecontent54_item>
</system_data></oval_system_characteristics>
</system></results></oval_results>"""
faults = beside.found_fault(ET.fromstring(oval))
expect("what a test did not like is named, what it liked is not", faults["d:shadow"] == {"/etc/shadow"}, faults)
expect("a test that wants nothing there names all it found", faults["d:open"] == {"/etc/group: x::0:"}, faults)
expect("a definition that goes by others has what they have, and ends", faults["d:both"] == {"/etc/shadow", "/etc/group: x::0:"}, faults)
expect("what passes names nothing, and so does what is not there", faults["d:fine"] == set() and faults["d:missing"] == set(), faults)

# An item with many values has them in any order, and each is a thing of its own.
many = lambda *values: beside.what_is(ET.fromstring('<i:variable_item xmlns:i="i" id="4"><i:var_ref>v:all</i:var_ref>%s</i:variable_item>' % "".join("<i:value>%s</i:value>" % one for one in values)))
expect("many values are the same in any order", many("/a", "/b", "/c") == many("/c", "/a", "/b"), many("/a", "/b"))
expect("and one more of them is one thing more", many("/a", "/b", "/c") - many("/b", "/a") == {"v:all: /c"}, many("/a", "/b", "/c"))

# What the list of mounts is given from the fstab of the system.
write("""# <what> <where> <kind> <options>
UUID=1 / ext4 defaults,ro 0 1
tmpfs /tmp tmpfs nosuid,nodev,size=10%,mode=1777 0 0
/dev/sdb1 /media/usb vfat noauto,user 0 0
UUID=2 none swap sw 0 0
  UUID=3 /data ext4 rw,noexec,data=journal
""", "root", "etc", "fstab")
expect("of an fstab: where, the kind, and the options a list of mounts has",
       list(beside.fstab_of(os.path.join(place, "root"))) == [("/", "ext4", ["ro"]), ("/tmp", "tmpfs", ["nosuid", "nodev"]), ("/data", "ext4", ["noexec"])],
       list(beside.fstab_of(os.path.join(place, "root"))))
expect("a system without one has none", list(beside.fstab_of(place)) == [])

# What is new.
fail = lambda *what: {"result": "fail", "with": list(what)}
passes = {"result": "pass", "with": []}
before = {"a": passes, "b": fail("/one"), "c": fail("/one"), "d": {"result": "notapplicable", "with": []}, "e": fail("/one"), "f": passes}
after = {"a": fail("/new"), "b": fail("/one"), "c": fail("/one", "/two"), "d": fail(), "e": fail(), "f": passes, "g": fail("/x")}
found = beside.new_in(before, after)
new = {rule: says for rule, says, _ in found}
expect("a rule that fails now and did not before says something new", "a" in new and "said `pass` before" in new["a"], new)
expect("one that failed before and says the same does not", "b" not in new and "e" not in new and "f" not in new, new)
expect("one that names one thing more does", "/two" in new["c"], new)
expect("and what it named before is not among the new things", {rule: things for rule, _, things in found}["c"] == ["/two"], found)
expect("one that did not apply before, and one that was not there, do", "notapplicable" in new["d"] and "nothing" in new["g"], new)

# Put together for a system.
write([{"n": 1, "rule": "no-empty-password"}, {"n": 2, "rule": "programs-can-start"}, {"n": 3, "rule": None}], "sys", "mistakes.json")
for name, said in (("before.one", before), ("before.two", {"a": passes}), ("1.one", before), ("1.two", {"a": fail("/new")}),
                   ("2.one", before), ("2.two", {"a": passes}), ("3.one", after), ("3.two", {"a": passes})):
    write(said, "sys", "openscap", name + ".json")
code, said = run("join", place, "sys")
joined = {one["n"]: one for one in json.load(open(os.path.join(place, "sys", "openscap.json")))}
expect("noticed when any rule of any content says something new", code == 0 and [joined[n]["seen"] for n in (1, 2, 3)] == [True, False, True], said)
expect("and who says it is written down", joined[1]["by"][0].startswith("two: a "), joined)
expect("with what it found fault with, for somebody to read", joined[1]["said"] == [{"title": "a", "with": "/new"}], joined)
expect("those about no rule of ours are counted by themselves", "noticed 1 of 2\n" in said and "1 of 1 about no rule of ours" in said, said)
os.remove(os.path.join(place, "sys", "openscap", "2.two.json"))
code, said = run("join", place, "sys")
expect("a mistake that nobody looked at stops it", code == 1 and "nobody looked at mistake 2 with two" in said, said)
print("beside-openscap: %d passed, %d failed" % (passed, failed))
sys.exit(1 if failed else 0)
PY
