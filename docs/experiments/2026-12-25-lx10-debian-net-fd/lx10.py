#!/usr/bin/env python3
"""LX10: the whole helper with --net-fd on a real machine, and two machines at
the same time. Uses the driver of engine/vm/linux/tests/control_test.py; the
same variables, plus LX10_CABLE=<the built `cable`>."""
import contextlib, fcntl, hashlib, os, signal, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ.get("LX10_TESTS") or os.path.join(HERE, "../../../engine/vm/linux/tests"))
import control_test as ct
from control_test import info, now_ms

CABLE = os.path.abspath(os.environ["LX10_CABLE"])
MAC = "02:33:00:00:00:02"
CARD = "192.168.127.2"          # what the forwarder's DHCP gives
CARD_GATEWAY = "192.168.127.1"


def check(good, name, detail=""):
    return ct.check(good, name, str(detail).strip())


whole = ct.helper_arguments
prefix, memory = [], "2048"


def arguments(*a, **k):
    words = whole(*a, **k)
    words[words.index("--memory-mb") + 1] = memory
    return prefix + words


ct.helper_arguments = arguments


@contextlib.contextmanager
def on_the_cable(driver, name):
    """A closed machine whose only card is the runtime's datagram socket."""
    global prefix
    sockets = tempfile.mkdtemp(prefix="lx10-", dir="/tmp")
    path = os.path.join(sockets, "ssh.sock")
    state = driver.state_dir(name)
    with open(os.path.join(state, "control", "net"), "w", encoding="utf-8") as handle:
        handle.write("address=%s/24\ngateway=%s\ndns=%s\n" % (CARD, CARD_GATEWAY, CARD_GATEWAY))
    prefix = [CABLE, path]
    try:
        with driver.helper(name, ["--mode", "runner", "--no-repo", "--net-fd", "3", "--mac", MAC], repo=None,
                           ready=False, state=state) as helper:
            prefix = []
            event = helper.wait_event("ready", timeout=185)
            helper.ready_ms = now_ms() - helper.started_ms
            helper.family = driver.watch(helper.proc.pid)
            helper.ip, helper.ssh_socket, helper.ready_event = event["guest_ip"], path, event
            helper.guest = ct.Guest(CARD, path, state, driver.key)
            helper.guest.wait(timeout=30)
            yield helper
    finally:
        prefix = []
        with contextlib.suppress(OSError):
            os.unlink(path)
        os.rmdir(sockets)


def member(helper, name):
    return next(pid for (pid, _), found in helper.family.members.items() if name in found)


def net_fd(driver):
    print("\n== the whole helper with --net-fd", flush=True)
    with on_the_cable(driver, "net-fd") as machine:
        guest = machine.guest
        info("ready after %.1f s; programs: %s" % (machine.ready_ms / 1000, machine.family.names()))
        check(machine.ip == CARD, "ready reports the address from the cable", machine.ip)
        check("ssh_socket" not in machine.ready_event and "ssh_socket" not in machine.state(),
              "no ssh_socket: the way in belongs to whoever gave the card", ct.compact(machine.ready_event))
        check("passt" not in " ".join(machine.family.names()), "no passt beside it", machine.family.names())
        card = guest.ssh("ip -br link show dev $(ls /sys/class/net | grep ^en); ls /sys/class/net | grep -c ^en; "
                         "echo $SSH_CONNECTION", check_rc=True).stdout
        check(MAC in card and "\n1\n" in card and CARD_GATEWAY in card, "one card, with the given address", card)
        for own_rules in (True, False):
            if not own_rules:
                guest.ssh("sudo nft flush ruleset", check_rc=True)
            name = "closed" + ("" if own_rules else ", without its own firewall")
            with ct.host_service("127.0.0.1") as a, ct.host_service("0.0.0.0") as b:
                check(not ct.reaches(guest, CARD_GATEWAY, a) and not ct.reaches(guest, CARD_GATEWAY, b)
                      and not ct.reaches(guest, ct.lan_address(), b), name + ": this machine is out of reach")
            curl = guest.ssh("curl -sS -I --max-time 5 https://140.82.121.4; timeout 5 getent hosts deb.debian.org", timeout=30)
            check(curl.returncode != 0 and "HTTP/" not in curl.stdout, name + ": the internet and DNS are out of reach",
                  curl.stderr.strip()[-120:])
        times = []
        for number in range(5):
            answer, ms = machine.send("pause")
            silent = not ct.ssh_answers(machine.ssh_socket, timeout=0.4)
            again, back = machine.send("resume")
            times.append("%.1f/%.1f" % (ms, back))
            if not (answer["ok"] and again["ok"] and silent and ct.wait_ssh_answers(machine.ssh_socket, 5)):
                check(False, "pause and resume, round %d" % number, (answer, again, silent))
                break
        else:
            check(True, "five times paused (silent) and resumed (answers again)", "ms: " + ", ".join(times))
        sum_there = guest.ssh("head -c 200M /dev/zero | sha256sum", timeout=60, check_rc=True).stdout.split()[0]
        out = subprocess.run(guest.arguments() + ["head -c 200M /dev/zero"], capture_output=True, timeout=120,
                             env={**os.environ, "SHELL": "/bin/sh"})
        check(hashlib.sha256(out.stdout).hexdigest() == sum_there, "200 MB arrive whole")
        started = now_ms()
        machine.close_stdin()
        rc = machine.wait_exit(20)
        ct.check_graceful_stop("graceful stop", machine, rc, now_ms() - started, "stdin-eof")
        info(machine.stderr_text().strip().splitlines()[-1][:300])
    with on_the_cable(driver, "net-fd-qemu") as machine:
        os.kill(member(machine, "qemu"), signal.SIGKILL)
        rc = machine.wait_exit(20)
        gone = machine.family.wait_gone(5)
        check(rc != 0 and gone is not None, "QEMU killed: the helper says so and ends",
              "exit=%d state=%s error=%s" % (rc, machine.state().get("state"), str(machine.state().get("error"))[:160]))
    with on_the_cable(driver, "net-fd-kill") as machine:
        os.kill(member(machine, "sysemble-vm"), signal.SIGKILL)
        gone = machine.family.wait_gone(5)
        check(gone is not None, "helper killed: everything is gone", "%s ms" % gone)


SERVICE = "python3 -m http.server 7777 --bind 0.0.0.0 >/dev/null 2>&1 </dev/null & sleep 1; " \
          "curl -sS -o /dev/null -w %{http_code} http://127.0.0.1:7777/"


def pair(title, first, second):
    """`first` and `second`: (name, the block that is the machine, its address)."""
    print("\n== at the same time, 1 GiB each: " + title, flush=True)
    global memory
    memory = "1024"
    try:
        with first[1] as one, second[1] as two:
            both = ((first[0], one, first[2]), (second[0], two, second[2]))
            for name, machine, _ in both:
                # Without the guest's own firewall, so that only the network itself is tried.
                machine.guest.ssh("sudo nft flush ruleset", check_rc=True)
                own = machine.guest.ssh(SERVICE, timeout=15)
                check(own.stdout.strip() == "200", "%s: its service answers at home" % name, own.stdout + own.stderr)
            for (name, machine, _), (other, _, address) in (both, both[::-1]):
                for port in (22, 7777):
                    tried = machine.guest.ssh(
                        "timeout 4 bash -c 'exec 3<>/dev/tcp/%s/%d' 2>/dev/null; echo rc=$?" % (address, port), timeout=15)
                    check("rc=" in tried.stdout and "rc=0" not in tried.stdout,
                          "%s does not reach %s, port %d" % (name, other, port), tried.stdout.strip())
            for name, machine, _ in both:
                machine.close_stdin()
                check(machine.wait_exit(20) == 0, "%s ends well beside the other" % name)
    finally:
        memory = "2048"


def pairs(driver):
    other = "192.168.64.201"

    def runner(name):
        return driver.helper(name, ["--mode", "runner", "--no-repo"], repo=None, net=ct.STATIC_ADDRESS)

    def station(name):
        return driver.helper(name, ["--no-repo"], repo=None, net=other)

    pair("a closed runner and a station", ("runner", runner("p1-runner"), ct.STATIC_ADDRESS),
         ("station", station("p1-station"), other))
    pair("a runner on the cable and a station", ("cable", on_the_cable(driver, "p2-cable"), CARD),
         ("station", station("p2-station"), other))


def main():
    lock = open(os.environ.get("SYSEMBLE_VM_LOCK") or "/run/user/%d/sysemble-vm.lock" % os.getuid(), "a")
    fcntl.flock(lock, fcntl.LOCK_EX)
    driver = ct.Driver()
    try:
        for name in sys.argv[1:] or ("net_fd", "pairs"):
            globals()[name](driver)
    finally:
        left = driver.close()
        check(not left, "no processes left behind", str(left or "none"))
    print("\nSUMMARY: %d passed, %d failed" % (ct.PASS, ct.FAIL), flush=True)
    return 1 if ct.FAIL else 0


if __name__ == "__main__":
    sys.exit(main())
