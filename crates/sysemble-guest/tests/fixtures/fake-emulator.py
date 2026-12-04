#!/usr/bin/env python3
"""A small stand-in for the emulator used by the target-driver tests.

It implements only the management commands and serial behaviour the driver
uses. Modes are selected with FAKE_TARGET_MODE and are intentionally limited.
"""
import json
import os
import select
import socket
import struct
import sys
import threading
import time
import zlib


def record_argv():
    target = os.environ.get("FAKE_TARGET_ARGS")
    if not target:
        return
    with open(target, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(sys.argv[1:], ensure_ascii=False) + "\n")


def value_after(name):
    for index, value in enumerate(sys.argv):
        if value == name and index + 1 < len(sys.argv):
            return sys.argv[index + 1]
    return None


def chardev_value():
    value = value_after("-chardev")
    if not value:
        return {}
    result = {}
    # As the emulator reads it: a single comma ends a value, a doubled one is
    # a comma inside it.
    marker = "\x00"
    for part in value.replace(",,", marker).split(","):
        if "=" in part:
            key, item = part.split("=", 1)
            result[key] = item.replace(marker, ",")
    return result


def make_png(width=2, height=2):
    def chunk(kind, payload):
        out = struct.pack(">I", len(payload)) + kind + payload
        return out + struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF)

    rows = b""
    for y in range(height):
        row = bytearray([0])
        for x in range(width):
            row.extend(((x * 80 + 20) & 255, (y * 80 + 20) & 255, 200, 255))
        rows += bytes(row)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows, 0))
        + chunk(b"IEND", b"")
    )


class QmpServer:
    def __init__(self, path, mode):
        self.path = path
        self.mode = mode
        self.keys = []
        self.server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            os.unlink(path)
        except FileNotFoundError:
            pass
        self.server.bind(path)
        self.server.listen(4)
        threading.Thread(target=self.run, daemon=True).start()

    def send(self, conn, value):
        conn.sendall(json.dumps(value, ensure_ascii=False).encode("utf-8") + b"\n")

    def run(self):
        while True:
            try:
                conn, _ = self.server.accept()
            except OSError:
                return
            with conn:
                self.serve(conn)

    def serve(self, conn):
        reader = conn.makefile("r", encoding="utf-8")
        self.send(conn, {"QMP": {"version": {"qemu": {"major": 10, "minor": 0, "micro": 13},
                                             "package": "fake"}, "capabilities": []}})
        for line in reader:
            try:
                request = json.loads(line)
            except json.JSONDecodeError:
                continue
            execute = request.get("execute")
            if execute == "qmp_capabilities":
                self.send(conn, {"return": {}})
            elif execute == "query-status":
                self.send(conn, {"return": {"running": False, "status": "prelaunch"}})
            elif execute == "cont":
                if self.mode == "reject-cont":
                    self.send(conn, {"error": {"class": "GenericError",
                                               "desc": "cont rejected by fake"}})
                else:
                    self.send(conn, {"return": {}})
                    if self.mode == "self-exit":
                        delay = int(os.environ.get("FAKE_TARGET_SELF_EXIT_MS", "200")) / 1000.0
                        code = int(os.environ.get("FAKE_TARGET_SELF_EXIT_CODE", "0"))
                        threading.Timer(delay, lambda: os._exit(code)).start()
            elif execute == "screendump":
                if self.mode == "screendump-error":
                    self.send(conn, {"error": {"class": "GenericError",
                                               "desc": "screendump failed by fake"}})
                    continue
                if self.mode == "screendump-hang":
                    time.sleep(30)
                    continue
                arguments = request.get("arguments") or {}
                with open(arguments.get("filename"), "wb") as handle:
                    handle.write(make_png())
                self.send(conn, {"return": {}})
            elif execute == "pmemsave":
                arguments = request.get("arguments") or {}
                with open(arguments.get("filename"), "wb") as handle:
                    handle.write(bytes((index % 251 for index in range(4000))))
                self.send(conn, {"return": {}})
            elif execute == "send-key":
                arguments = request.get("arguments") or {}
                names = [item.get("data") for item in arguments.get("keys", [])
                         if isinstance(item, dict)]
                self.keys.append(names)
                target = os.environ.get("FAKE_TARGET_KEYS")
                if target:
                    with open(target, "a", encoding="utf-8") as handle:
                        handle.write(json.dumps({"keys": names,
                                                 "ms": time.time() * 1000.0}) + "\n")
                if self.mode == "keys-reject" and len(self.keys) == 2:
                    self.send(conn, {"error": {"class": "GenericError",
                                               "desc": "unknown key"}})
                else:
                    self.send(conn, {"return": {}})
            elif execute == "quit":
                self.send(conn, {"return": {}})
                os._exit(0)
            else:
                self.send(conn, {"error": {"class": "CommandNotFound",
                                           "desc": "unknown command"}})


def serial_thread(path, logfile, writes):
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        os.unlink(path)
    except FileNotFoundError:
        pass
    server.bind(path)
    server.listen(4)

    def run():
        while True:
            try:
                conn, _ = server.accept()
            except OSError:
                return
            with conn:
                # Like the emulator: bytes are taken only when the serial
                # port has room, and what was not yet taken when the writer
                # hangs up is dropped, not delivered.
                slow = int(os.environ.get("FAKE_TARGET_SERIAL_SLOW_MS", "0")) / 1000.0
                if slow:
                    time.sleep(slow)
                watcher = select.poll()
                watcher.register(conn, select.POLLIN | select.POLLRDHUP)
                while True:
                    events = watcher.poll(1000)
                    if not events:
                        continue
                    if events[0][1] & (select.POLLRDHUP | select.POLLHUP | select.POLLERR):
                        break
                    data = conn.recv(65536)
                    if not data:
                        break
                    if logfile:
                        with open(logfile, "ab") as handle:
                            handle.write(data)
                    if writes:
                        with open(writes, "ab") as handle:
                            handle.write(data)

    threading.Thread(target=run, daemon=True).start()


def main():
    record_argv()
    if "--version" in sys.argv:
        print("QEMU emulator version 10.0.13 (fake)")
        return 0
    mode = os.environ.get("FAKE_TARGET_MODE", "stay")
    if mode == "exit-immediately":
        for index in range(25):
            sys.stderr.write("fake startup failure line %02d %s\n" % (index, "x" * 450))
        sys.stderr.flush()
        return 7
    if mode == "no-qmp":
        time.sleep(60)
        return 0
    chardev = chardev_value()
    logfile = chardev.get("logfile")
    serial_path = chardev.get("path")
    if logfile:
        text = os.environ.get("FAKE_TARGET_SERIAL_TEXT", "fake serial output\n")
        with open(logfile, "ab") as handle:
            handle.write(text.encode("utf-8"))
    if serial_path:
        serial_thread(serial_path, logfile, os.environ.get("FAKE_TARGET_SERIAL_WRITES"))
    qmp_value = value_after("-qmp")
    qmp_path = None
    if qmp_value:
        marker = "\x00"
        qmp_path = qmp_value.replace(",,", marker).split(",", 1)[0].replace(marker, ",")
        if qmp_path.startswith("unix:"):
            qmp_path = qmp_path[5:]
    if qmp_path:
        QmpServer(qmp_path, mode)
    try:
        while True:
            time.sleep(0.2)
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    sys.exit(main())
