#!/usr/bin/env python3
"""Switch a write fault on or off in a running emulator, over QMP.

The disk must be set up as a stack whose top is a `raw` node the device is
attached to, over the image's format node:

  -blockdev driver=file,node-name=f0,filename=overlay.qcow2
  -blockdev driver=qcow2,node-name=ov,file=f0
  -blockdev driver=raw,node-name=sel,file=ov
  -device virtio-blk-pci,drive=sel,...

`on` adds a `blkdebug` node over the format node that fails every write
with the given errno, and points the raw node at it; `off` points the raw
node back at the format node and removes the blkdebug node. Reads are not
affected. Every QMP exchange is printed as it went.

The rule names `iotype: write`. Without it, once a write has triggered the
rule, blkdebug fails reads and flushes too, and `off` then fails: switching
the raw node back flushes it first ("Error flushing drive: No space left on
device", seen in the workspace with QEMU 10.0).

  write-fault.py SOCKET on  [ERRNO]   (28 = ENOSPC, the default; 5 = EIO)
  write-fault.py SOCKET off
  write-fault.py SOCKET status        (query-status and query-block)
"""
import json
import socket
import sys

FORMAT_NODE, TOP_NODE, FAULT_NODE = "ov", "sel", "wfault"


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    sock = socket.socket(socket.AF_UNIX)
    sock.connect(sys.argv[1])
    stream = sock.makefile("rw")

    def read():
        while True:
            message = json.loads(stream.readline())
            if "event" in message:
                print("event", json.dumps(message))
                continue
            return message

    def call(command, **arguments):
        message = {"execute": command}
        if arguments:
            message["arguments"] = arguments
        stream.write(json.dumps(message) + "\n")
        stream.flush()
        answer = read()
        print(">>", json.dumps(message))
        print("<<", json.dumps(answer))
        if "error" in answer:
            sys.exit(1)
        return answer

    read()
    call("qmp_capabilities")
    action = sys.argv[2]
    if action == "on":
        errno = int(sys.argv[3]) if len(sys.argv) > 3 else 28
        call("blockdev-add", **{"driver": "blkdebug", "node-name": FAULT_NODE, "image": FORMAT_NODE,
                                "inject-error": [{"event": "pwritev", "iotype": "write", "errno": errno}]})
        call("blockdev-reopen", options=[{"driver": "raw", "node-name": TOP_NODE, "file": FAULT_NODE}])
    elif action == "off":
        call("blockdev-reopen", options=[{"driver": "raw", "node-name": TOP_NODE, "file": FORMAT_NODE}])
        call("blockdev-del", **{"node-name": FAULT_NODE})
    elif action == "status":
        call("query-status")
        call("query-block")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
