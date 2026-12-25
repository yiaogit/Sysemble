"""How the pretend passt and the pretend QEMU carry TCP connections over the
one stream socket between them: length, kind, connection number, data. (The real
ones carry Ethernet frames there.)"""

import struct
import threading

HELLO, OPEN, DATA, END, CLOSE = b"H", b"O", b"D", b"E", b"C"
HEADER = struct.Struct("!IcI")


class Link:
    def __init__(self, stream):
        self.stream = stream
        self.lock = threading.Lock()

    def send(self, kind, number, data=b""):
        try:
            with self.lock:
                self.stream.sendall(HEADER.pack(len(data), kind, number) + data)
        except OSError:
            pass  # the other side has gone, which receive() reports

    def receive(self):
        """(kind, number, data), or None once the other side has gone."""
        header = self._exactly(HEADER.size)
        if header is None:
            return None
        size, kind, number = HEADER.unpack(header)
        data = self._exactly(size) if size else b""
        return None if data is None else (kind, number, data)

    def _exactly(self, size):
        data = b""
        while len(data) < size:
            try:
                more = self.stream.recv(size - len(data))
            except OSError:
                return None
            if not more:
                return None
            data += more
        return data
