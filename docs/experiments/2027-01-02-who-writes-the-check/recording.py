"""recording.py <count file> <program> <typed,...> <boot-1.raw>...: what comes after `program` was started, as recording.h"""
import sys
count, program, typed, raws = sys.argv[1], sys.argv[2], sys.argv[3].split(",") if sys.argv[3] else [], sys.argv[4:]
skip = ("udhcpc:", "vega: red:")
print('#define COUNT "%s"' % count)
names = []
for at, raw in enumerate(raws):
    lines = [l.strip("\r") for l in open(raw, encoding="utf-8", newline="").read().split("\n")]
    first = next(i for i, l in enumerate(lines) if "starting pid" in l and program in l)
    out = []
    for l in lines[first + 1:]:
        l = l.strip("\r")
        if not l or l.startswith(skip) or (l.startswith("starting pid") and not any("process '" in o for o in out)):
            continue
        out.append("\\x01" if l in typed else l.replace("\\", "\\\\").replace('"', '\\"'))
    print("static const char *const S%d[] = {%s, 0};" % (at, ", ".join('"%s"' % l for l in out)))
    names.append("S%d" % at)
print("static const char *const *const STARTS[] = {%s};" % ", ".join(names))
print("#define START_COUNT %d" % len(names))
