#!/usr/bin/env python3
"""What s31.swift measured: result.json -> a few readable lines."""
import json, re, sys


def lines(text):
    """Printed lines without the terminal's control sequences."""
    clean = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", str(text))
    return [l.strip() for l in re.split(r"[\r\n]+", clean)]


def numbers(text):
    """Lines that are one whole number (the counter, the hardware clock)."""
    return [int(l) for l in lines(text) if re.fullmatch(r"[0-9]+", l)]


def clock(entry):
    if not isinstance(entry, dict):
        return "missing"
    guest = [float(l) for l in lines(entry.get("raw")) if re.fullmatch(r"[0-9]{9,}\.[0-9]+", l)]
    rtc = [n for n in numbers(entry.get("raw")) if n > 10 ** 9]
    host = entry.get("host_epoch", 0)
    out = []
    out.append("guest-host %+.2f s" % (guest[0] - host) if guest else "guest clock not read")
    out.append("rtc-host %+.0f s" % (rtc[0] - host) if rtc else "rtc not read")
    return "; ".join(out)


def flags(text, names):
    return {n: (re.findall(n + r"=([0-9]+)", str(text)) or ["?"])[-1] for n in names}


def main(path):
    r = json.load(open(path))
    b, a = r.get("before", {}), r.get("after", {})
    print("mode", r.get("mode"), "exit", r.get("exit"), "memory_mib", r.get("memory_mib"),
          "display", r.get("display"), "shares", r.get("shares"), "net", r.get("net"),
          "hidden_all_along", r.get("hidden_all_along"))
    print("validate_save_restore:", r.get("validate_save_restore"), "| sandboxed:", r.get("sandboxed"),
          "| system:", r.get("system"))
    print("state_path:", r.get("state_path"))
    for k in ("shell_after_s", "pause_s", "save_s", "state_bytes", "state_allocated_bytes",
              "gap_s", "restore_s", "state_after_restore", "resume_s", "first_response_s",
              "same_process"):
        if k in r:
            print(k, r[k])
    if b:
        print("before: shares", flags(b.get("shares"), ["rc_a", "rc_b"]),
              "net", flags(b.get("net"), ["ping_rc", "tcp_rc"]),
              "counter", numbers(b.get("counter"))[:1],
              "pid", re.findall(r"CPID=([0-9]+)", str(b.get("counter_start")))[-1:],
              "uptime", re.findall(r"^([0-9]+\.[0-9]+) [0-9]+\.[0-9]+$", "\n".join(lines(b.get("counter"))), re.M),
              "clock", clock(b.get("clock")), "display", b.get("display"))
    if a:
        print("after: counter", numbers(a.get("counter")),
              "same pid", "SAMEPID" in lines(a.get("counter")),
              "uptime", re.findall(r"^([0-9]+\.[0-9]+) [0-9]+\.[0-9]+$", "\n".join(lines(a.get("counter"))), re.M))
        if "shares" in a:
            t = lines(a.get("shares"))
            print("after: shares", flags(a.get("shares"), ["w_rc", "r_rc"]),
                  "guest reads before.txt", "before" in t,
                  "guest reads host-after.txt", "host after restore" in t,
                  "host reads guest-after.txt", repr(a.get("host_sees_guest_after")))
        if "net" in a:
            print("after: net", flags(a.get("net"), ["ping_rc", "tcp_rc"]))
        print("after: clock at once:", clock(a.get("clock_0")))
        print("after: clock 30 s later:", clock(a.get("clock_30")))
        if "display" in a:
            print("after: display", a.get("display"))
    for n in r.get("notes", []):
        print("NOTE", n)


if __name__ == "__main__":
    main(sys.argv[1])
