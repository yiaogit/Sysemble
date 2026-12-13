#!/usr/bin/env python3
"""What s33.swift measured: every result.json under a root -> a few readable lines.

  decode.py <out-root>            the summary
  decode.py --winner <out-root>   the first variant whose shifted line arrived
"""
import json, os, sys

ORDER = ["changed", "changedraw", "cg", "flags", "keydown"]


def load(root, name):
    try:
        with open(os.path.join(root, name, "result.json")) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def winner(root):
    for v in ORDER:
        r = load(root, "keys-" + v)
        if r and r.get("shift", {}).get("match") is True:
            return v
    return ORDER[0]


def num(r, key):
    v = r.get(key)
    return "%.1f s" % v if isinstance(v, (int, float)) and v >= 0 else "none"


def keys(root, v):
    r = load(root, "keys-" + v)
    if r is None:
        return ["keys %-10s no result.json (the program ended without one: see the step's exit code)" % v]
    out = ["keys %-10s exit %s; shell prompt %s; first picture %s; hidden all along: %s" % (
        v, r.get("exit"), num(r, "shell_prompt_s"), num(r, "first_picture_s"), r.get("hidden_all_along"))]
    for name in ("plain", "shift"):
        t = r.get(name)
        if not t:
            out.append("  %-7s not run" % name)
            continue
        line = "  %-7s %s" % (name, "arrived exactly" if t.get("match") else "DIFFERENT")
        if not t.get("match"):
            line += ": sent %r got %r" % (t.get("expected"), t.get("line"))
        if name == "shift":
            line += "; the guest saw the shift key itself: %s" % t.get("shift_key_seen")
        out.append(line)
    t = r.get("special")
    if t:
        out.append("  special %s%s" % (
            "all %d arrived in order" % len(t.get("expected", [])) if t.get("match")
            else "DIFFERENT: got %s" % t.get("got"),
            "" if not t.get("missing") else "; missing %s" % ", ".join(t["missing"])))
    t = r.get("combo")
    if t:
        out.append("  combo   ctrl+c, alt+f, cmd: %s" % (
            "arrived" if t.get("match") else "DIFFERENT: expected %s got %s" % (t.get("expected"), t.get("got"))))
    t = r.get("pause")
    if t:
        out.append("  pause   paused %s, picture readable meanwhile %s, resumed %s; line after: %r "
                   "(typed after the resume arrived: %s; typed while paused arrived: %s)" % (
                       r.get("paused"), r.get("frame_while_paused"), r.get("resumed"), t.get("line"),
                       t.get("after_arrived"), t.get("paused_keys_arrived")))
    for n in r.get("notes", []):
        out.append("  note    %s" % n)
    return out


def efi(root, f):
    r = load(root, "efi-" + f)
    if r is None:
        return ["efi  %-12s no result.json" % f]
    out = ["efi  %-12s exit %s; variant %s; first picture %s; login prompt read %s; "
           "serial bytes by then %s; hidden all along: %s" % (
               f, r.get("exit"), r.get("variant"), num(r, "first_picture_s"), num(r, "login_prompt_s"),
               r.get("serial_bytes_at_login"), r.get("hidden_all_along"))]
    if "typed_seen" in r:
        out.append("  typed %r: read back exactly %s (ignoring case %s)" % (
            r.get("typed_probe"), r.get("typed_seen"), r.get("typed_seen_ignoring_case")))
    if "typed_after_resume_seen" in r:
        out.append("  pause: paused %s, picture readable meanwhile %s, resumed %s; typed after the resume "
                   "read back %s; typed while paused read back %s" % (
                       r.get("paused"), r.get("frame_while_paused"), r.get("resumed"),
                       r.get("typed_after_resume_seen"), r.get("paused_keys_seen")))
    for key in ("screen_at_login", "screen_after_typing", "screen_after_resume"):
        if key in r:
            out.append("  %s: %s" % (key, " | ".join(r[key][-4:])))
    for n in r.get("notes", []):
        out.append("  note  %s" % n)
    f_txt = os.path.join(root, "fetch-" + f, "guest", f + ".fetch.txt")
    if os.path.exists(f_txt):
        with open(f_txt) as h:
            out.append("  image: " + "; ".join(l.strip() for l in h if l.strip()))
    return out


def main(argv):
    if len(argv) == 3 and argv[1] == "--winner":
        print(winner(argv[2]))
        return 0
    root = argv[1]
    lines = []
    for v in ORDER:
        lines += keys(root, v)
    lines.append("variant used for the foreign images: " + winner(root))
    for f in ("generic", "genericcloud"):
        lines += efi(root, f)
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
