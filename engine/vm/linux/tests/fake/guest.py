"""The guest inside the pretend QEMU: what the image's bootstrap
(`engine/vm/guest/sysemble-bootstrap`), its sshd and its shutdown look like
from the host. Its clock stops while the machine is paused."""

import json
import os
import queue
import socket
import struct
import threading
import time

import mux
from fakelib import Bad

HOST_KEY = ("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHByZXRlbmQtaG9zdC1rZXktb2YtdGhlLXRlc3Rz"
            " root@sysemble\n")
BANNER = b"SSH-2.0-PretendGuest_1.0\r\n"
MARKERS = ("ready", "failed", "ip.txt", "host_ed25519.pub", "bootstrap.log")
# Where the guest counts its boots on its own disk.
BOOTS_OFFSET = 4096


class Off(Exception):
    """The guest was switched off or reset while it was doing something."""


class Guest:
    def __init__(self, machine):
        self.machine = machine
        self.play = machine.play
        self.record = machine.record
        self.words = (machine.options.get("append") or "").split()
        self.generation = 0          # goes up with every reset
        self.listening = False       # sshd
        self.booted = False          # there is somebody to see the power button
        self.console = None
        self.keyboard = None
        for device in machine.devices:
            if device["driver"] == "virtconsole" and "chardev" in device:
                self.console = machine.chardevs[device["chardev"]].get("out")
                self.keyboard = machine.chardevs[device["chardev"]].get("in")
        control = machine.shares.get("sysemble-control")
        self.control = control and control["directory"]
        self.address = None
        self.links = {}
        self.shows = False           # it has set up its display
        self.keys_seen = 0

    def start(self):
        for netdev in self.machine.netdevs.values():
            if netdev["type"] == "stream":
                link = mux.Link(netdev["socket"])
                hello = link.receive()
                netdev["lease"] = json.loads(hello[2]) if hello else {}
                threading.Thread(target=self.serve_link, args=(link,), daemon=True).start()
            elif netdev["type"] == "dgram":
                threading.Thread(target=self.answer_arp, args=(netdev["socket"],), daemon=True).start()
        for listener, rule in self.machine.forwards.items():
            self.forward(listener, *rule)
        if self.keyboard is not None:
            threading.Thread(target=self.read_keyboard, daemon=True).start()
        self.boot()

    def boot(self):
        self.generation += 1
        self.listening = self.booted = self.shows = False
        threading.Thread(target=self.life, args=(self.generation,), daemon=True).start()

    def reset(self):
        self.boot()

    # --- time and output -------------------------------------------------

    def sleep(self, milliseconds, generation):
        """Guest time: it only passes while the machine runs."""
        left = milliseconds / 1000
        changed = self.machine.changed
        with changed:
            while left > 0 or not self.machine.running:
                if generation != self.generation:
                    raise Off
                running = self.machine.running
                before = time.monotonic()
                changed.wait(min(left, 0.5) if running else 0.5)
                if running:
                    left -= time.monotonic() - before
            if generation != self.generation:
                raise Off

    def say(self, line):
        if self.console is not None:
            os.write(self.console, line.encode() + b"\r\n")

    # --- the bootstrap ---------------------------------------------------

    def lease(self):
        """The address DHCP would give: the first one of the network's."""
        for netdev in self.machine.netdevs.values():
            if netdev["type"] == "user":
                network = netdev.get("net", "10.0.2.0/24").split("/")[0].rsplit(".", 1)[0]
                return netdev.get("dhcpstart", network + ".15")
            if netdev["type"] == "stream":
                return (netdev.get("lease", {}).get("address") or "").split("/")[0]
        return None

    def life(self, generation):
        try:
            self.bootstrap(generation)
        except Off:
            pass

    def under_test(self, generation):
        """Not one of Sysemble's images: a disk that boots by itself."""
        display_ms = self.play.get("display_ms", 30)
        self.sleep(3600 * 1000 if display_ms is None else display_ms, generation)
        self.shows = True
        self.say("pretend login:")
        self.record.event("shows")
        self.come_to_an_end(generation)

    def input(self, events):
        """One call of `input-send-event`, as the record keeps it."""
        shown = []
        for event in events:
            kind, data = event["type"], event["data"]
            if kind == "key":
                if data["key"]["type"] != "qcode":
                    raise Bad("Parameter 'type' does not accept value '%s'" % data["key"]["type"])
                self.keys_seen += data["down"]
                shown.append("%s %s" % (data["key"]["data"], "down" if data["down"] else "up"))
            elif kind == "btn":
                shown.append("%s %s" % (data["button"], "down" if data["down"] else "up"))
            elif kind == "abs" and 0 <= data["value"] <= 0x7fff:
                shown.append("%s=%d" % (data["axis"], data["value"]))
            else:
                raise Bad("the pretend QEMU does not play %s" % json.dumps(event))
        self.record.event("input", events=shown)

    def bootstrap(self, generation):
        self.sleep(0, generation)
        if not self.machine.options.get("kernel"):
            return self.under_test(generation)
        self.say("[    0.000000] Linux version 6.12.0-pretend")
        self.say("[    0.000000] Command line: " + " ".join(self.words))
        if self.control:
            stale = [name for name in MARKERS if os.path.lexists(os.path.join(self.control, name))]
            self.record.save(stale=stale, control_files=sorted(os.listdir(self.control)))
        self.count_boots()
        if "init=/bin/sh" in self.words:
            self.say("/bin/sh: 0: can't access tty; job control turned off")
            self.say("# ")
            return
        display_ms = self.play.get("display_ms", 30)
        if self.machine.screen() and display_ms is not None:
            # The kernel's console is on it long before the system is up.
            self.sleep(display_ms, generation)
            self.shows = True
            self.record.event("shows")
        ready_ms = self.play.get("ready_ms", 60)
        if ready_ms is None or "sysemble.mode=env" not in self.words:
            self.sleep(3600 * 1000, generation)
        self.sleep(ready_ms, generation)
        if not self.control:
            self.say("sysemble-bootstrap: error: no virtiofs tag 'sysemble-control'")
            return
        optional = "sysemble.runner=1" in self.words or "sysemble.norepo=1" in self.words
        if not optional and "sysemble-repo" not in self.machine.shares:
            return self.fail("timed out after 120s mounting virtiofs tag 'sysemble-repo' on /work")
        for name in ("uid_gid", "authorized_keys"):
            if not self.read(name):
                return self.fail("control file not found: /run/sysemble/" + name)
        self.address = self.lease()
        network = self.read("net")
        if network:
            settings = dict(line.split("=", 1) for line in network.split())
            self.address = settings["address"].split("/")[0]
        elif any(netdev.get("restrict") == "on" for netdev in self.machine.netdevs.values()):
            # QEMU's DHCP server names no router on a restricted network.
            for word, label in (("sysemble.runner=1", "runner"), ("sysemble.egress=off", "egress=off")):
                if word in self.words:
                    return self.fail(label + ": cannot determine the host gateway from the static net file "
                                     "or the IPv4 default route; loaded strict loopback-only rules")
        if self.play.get("failed"):
            return self.fail(self.play["failed"])
        self.write("host_ed25519.pub", HOST_KEY)
        self.write("ip.txt", self.play.get("ip", self.address or "192.168.64.77") + "\n")
        self.booted = self.listening = True
        with self.machine.changed:
            self.machine.changed.notify_all()
        self.record.event("ready", address=self.address)
        self.write("ready", time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()) + " ready\n")
        self.say("sysemble-bootstrap: bootstrap complete")
        self.announce()
        self.come_to_an_end(generation)

    def come_to_an_end(self, generation):
        for name, act in (("crash_ms", self.crash), ("poweroff_ms", self.power_off), ("reboot_ms", self.reboot)):
            if self.play.get(name) is not None:
                self.sleep(self.play[name], generation)
                act()

    def fail(self, reason):
        self.say("sysemble-bootstrap: error: " + reason)
        self.write("bootstrap.log", "sysemble-bootstrap: error: %s\n" % reason)
        self.booted = True
        self.write("failed", reason + "\n")

    def read(self, name):
        try:
            with open(os.path.join(self.control, name), encoding="utf-8") as handle:
                return handle.read()
        except OSError:
            return ""

    def write(self, name, text):
        temporary = os.path.join(self.control, ".%s.tmp" % name)
        with open(temporary, "w", encoding="utf-8") as handle:
            handle.write(text)
        os.replace(temporary, os.path.join(self.control, name))

    def count_boots(self):
        """On /dev/vda, so that a test sees which disk was used, and how often."""
        disks = self.record.values["disks"]
        if not disks or disks[0]["read_only"]:
            return
        with open(disks[0]["file"], "r+b") as disk:
            disk.seek(BOOTS_OFFSET)
            text = disk.read(8)
            boots = int(text) + 1 if text.isdigit() else 1
            disk.seek(BOOTS_OFFSET)
            disk.write(b"%08d" % boots)
        self.record.save(boots=boots)

    # --- the ends of a guest ---------------------------------------------

    def power_button(self):
        """Seen once the system is up, or once the machine runs again."""
        early = self.play.get("button_before_ready", "lost") == "lost" and not self.booted
        if self.play.get("power") == "ignore" or early:
            return
        generation = self.generation

        def answer():
            try:
                self.sleep(self.play.get("power_ms", 30), generation)
                self.power_off()
            except Off:
                pass
        threading.Thread(target=answer, daemon=True).start()

    def power_off(self):
        self.listening = False
        self.say("[  OK  ] Reached target poweroff.target - System Power Off.")
        self.say("[    9.000000] systemd-shutdown[1]: Powering off.")
        self.say("[    9.000001] reboot: Power down")
        self.machine.shut_down(True, "guest-shutdown")

    def reboot(self):
        self.play.pop("reboot_ms")
        self.say("[    9.000001] reboot: Restarting system")
        options = self.machine.options
        if "no-reboot" in self.machine.flags or options.get("action", {}).get("reboot") == "shutdown":
            return self.machine.shut_down(True, "guest-reset")
        self.machine.emit("RESET", {"guest": True, "reason": "guest-reset"})
        self.boot()

    def crash(self):
        import signal
        import sys
        self.record.event("crash")
        if self.play.get("crash", "signal") == "signal":
            os.kill(os.getpid(), signal.SIGKILL)
        sys.stderr.write("qemu-system-x86_64: KVM internal error. Suberror: 1\n")
        sys.stderr.flush()
        os._exit(1)

    # --- the console's input ---------------------------------------------

    def read_keyboard(self):
        """Enough of a shell for a test that types into the console."""
        pending = b""
        while True:
            data = os.read(self.keyboard, 4096)
            if not data:
                return  # QEMU stops listening at the first end of file
            pending += data
            while b"\n" in pending:
                line, _, pending = pending.partition(b"\n")
                self.say(line.decode(errors="replace"))
                if line == b"cat /proc/cmdline":
                    self.say(" ".join(self.words))

    # --- the network -----------------------------------------------------

    def forward(self, listener, _host, _port, guest_address, guest_port):
        """One hostfwd rule of the user network."""
        def accept():
            while True:
                connection, _ = listener.accept()
                threading.Thread(target=self.plain, args=(connection, guest_address, guest_port),
                                 daemon=True).start()
        threading.Thread(target=accept, daemon=True).start()

    def plain(self, connection, guest_address, guest_port):
        incoming = queue.Queue()

        def receive():
            while True:
                try:
                    data = connection.recv(65536)
                except OSError:
                    data = b""
                incoming.put(data)
                if not data:
                    return
        threading.Thread(target=receive, daemon=True).start()

        def send(data):
            try:
                if data is None:
                    connection.close()
                else:
                    connection.sendall(data)
            except OSError:
                pass
        # Without an address QEMU forwards to the first one DHCP gives out.
        self.login_service(incoming, send, lambda: guest_port == 22 and (
            guest_address or self.lease()) == self.address)

    def serve_link(self, link):
        """The connections the pretend passt hands on."""
        connections = {}
        while True:
            frame = link.receive()
            if frame is None:
                return
            kind, number, data = frame
            if kind == mux.OPEN:
                connections[number] = queue.Queue()

                def send(data, number=number):
                    if data is None:
                        link.send(mux.CLOSE, number)
                    for start in range(0, len(data or b""), 32768):
                        link.send(mux.DATA, number, data[start:start + 32768])
                threading.Thread(target=self.login_service, daemon=True,
                                 args=(connections[number], send,
                                       lambda right=int(data) == 22: right)).start()
            elif number in connections:
                connections[number].put(data if kind == mux.DATA else b"")

    def login_service(self, incoming, send, reachable):
        """Not sshd: its banner, then everything comes back as it was sent, and
        `goodbye` once the other side has nothing more to say."""
        def wait_for(condition):
            with self.machine.changed:
                while not (self.machine.running and condition()):
                    self.machine.changed.wait(0.5)
        wait_for(lambda: self.listening)
        if not reachable():
            return  # packets to nobody: silence
        send(BANNER)
        while True:
            data = incoming.get()
            wait_for(lambda: True)
            if not data:
                break
            send(data)
        send(b"goodbye\n")
        send(None)

    def nic(self):
        text = next((nic["mac"] for nic in self.record.values["nics"] if nic["mac"]), "52:54:00:12:34:56")
        return bytes(int(part, 16) for part in text.split(":"))

    def arp(self, operation, target_mac, target_address):
        own = self.nic()
        return (target_mac + own + struct.pack("!HHHBBH", 0x0806, 1, 0x0800, 6, 4, operation)
                + own + socket.inet_aton(self.address or "0.0.0.0")
                + target_mac + socket.inet_aton(target_address))

    def announce(self):
        """As the bootstrap does: one gratuitous ARP."""
        for netdev in self.machine.netdevs.values():
            if netdev["type"] == "dgram" and self.address:
                try:
                    netdev["socket"].send(self.arp(1, b"\xff" * 6, self.address))
                except OSError:
                    pass

    def answer_arp(self, card):
        while True:
            try:
                frame = card.recv(65536)
            except OSError:
                return
            question = len(frame) >= 42 and frame[12:14] == b"\x08\x06" and frame[20:22] == b"\x00\x01"
            if question and self.booted and self.address and frame[38:42] == socket.inet_aton(self.address):
                try:
                    card.send(self.arp(2, frame[22:28], socket.inet_ntoa(frame[28:32])))
                except OSError:
                    return
