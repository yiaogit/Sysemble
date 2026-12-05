#!/usr/bin/env python3
"""A small qemu-img stand-in for the target-driver tests."""
import json
import os
import sys


def sidecar(path):
    return path + ".info.json"


def launch_main(path):
    """Find the launch description above a copied save-point file."""
    directory = os.path.dirname(os.path.abspath(path))
    for _ in range(5):
        candidate = os.path.join(directory, "launch.json")
        if os.path.exists(candidate):
            try:
                with open(candidate, encoding="utf-8") as handle:
                    value = json.load(handle)
                main = value.get("main", {})
                if isinstance(main, dict) and isinstance(main.get("path"), str):
                    return main["path"]
            except (OSError, ValueError):
                return None
        parent = os.path.dirname(directory)
        if parent == directory:
            return None
        directory = parent
    return None


def info(path):
    if not os.path.exists(path):
        sys.stderr.write("qemu-img: Could not open '%s': No such file or directory\n" % path)
        return 1
    if os.path.exists(sidecar(path)):
        with open(sidecar(path), encoding="utf-8") as handle:
            print(handle.read().strip())
        return 0
    try:
        with open(path, "rb") as handle:
            prefix = handle.read(16)
    except OSError:
        prefix = b""
    name = os.path.basename(path).lower()
    if prefix.startswith(b"fake-bad-backing"):
        print(json.dumps({
            "virtual-size": os.path.getsize(path),
            "filename": path,
            "format": "qcow2",
            "backing-filename": "/tmp/some-other-file",
            "full-backing-filename": "/tmp/some-other-file",
            "backing-filename-format": "raw",
        }))
        return 0
    result = {"virtual-size": os.path.getsize(path), "filename": path}
    if "unknown" in name:
        result["format"] = "vmdk"
    elif "encrypted" in name:
        result["format"] = "qcow2"
        result["encrypted"] = True
    elif "external" in name:
        result["format"] = "qcow2"
        result["format-specific"] = {"type": "qcow2", "data": {"data-file": path + ".data"}}
    elif "backing" in name:
        result["format"] = "qcow2"
        result["backing-filename"] = "/tmp/fake-backing.qcow2"
        result["full-backing-filename"] = "/tmp/fake-backing.qcow2"
        result["backing-filename-format"] = "raw"
    elif "qcow2" in name or "overlay" in name or "disk-" in name:
        result["format"] = "qcow2"
        if name == "overlay.qcow2":
            main = launch_main(path)
            if main:
                result["backing-filename"] = main
                result["full-backing-filename"] = main
                result["backing-filename-format"] = "raw"
    else:
        result["format"] = "raw"
    print(json.dumps(result))
    return 0


def create(args):
    fmt = "raw"
    backing = None
    backing_format = None
    index = 0
    path = None
    size = None
    while index < len(args):
        arg = args[index]
        if arg == "-f" and index + 1 < len(args):
            fmt = args[index + 1]
            index += 2
            continue
        if arg == "-b" and index + 1 < len(args):
            backing = args[index + 1]
            index += 2
            continue
        if arg == "-F" and index + 1 < len(args):
            backing_format = args[index + 1]
            index += 2
            continue
        if arg.startswith("-"):
            index += 1
            continue
        if path is None:
            path = arg
        else:
            size = arg
        index += 1
    if not path:
        sys.stderr.write("qemu-img: create: missing file name\n")
        return 2
    with open(path, "wb") as handle:
        handle.write(b"fake-qcow2\n")
    meta = {"virtual-size": 1024, "filename": path, "format": fmt}
    if backing:
        meta["backing-filename"] = backing
        meta["full-backing-filename"] = backing
        meta["backing-filename-format"] = backing_format or "raw"
    if size:
        meta["virtual-size"] = size
    with open(sidecar(path), "w", encoding="utf-8") as handle:
        json.dump(meta, handle)
    return 0


def main():
    if "--version" in sys.argv:
        print("qemu-img 10.0.13 (fake)")
        return 0
    if len(sys.argv) < 2:
        return 2
    command = sys.argv[1]
    if command == "info":
        args = [value for value in sys.argv[2:] if not value.startswith("--")]
        if not args:
            return 2
        return info(args[-1])
    if command == "create":
        return create(sys.argv[2:])
    sys.stderr.write("fake qemu-img: unsupported command %s\n" % command)
    return 2


if __name__ == "__main__":
    sys.exit(main())
