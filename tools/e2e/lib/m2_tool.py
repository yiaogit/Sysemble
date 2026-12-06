#!/usr/bin/env python3
"""Small helpers for the M2 segment of runtime_real.sh.

Everything here works on files only, so runtime_real_selftest.sh can test it
without a virtual machine.

  material MANIFEST NAME CACHE_DIR   print the cached path of a fixed material
  fill TEMPLATE OUT KEY=FILE...      copy TEMPLATE to OUT, each @KEY@ replaced
                                     by the content of FILE (kept off argv)
  pixels WHOLE PART X Y W H SCALE    PART is the region of WHOLE, enlarged
  overhead JOB_STATUS_JSON           fixed cost of a verdict, in seconds
  resize FILE BYTES                  cut FILE back to BYTES

Exit codes: 0 fine, 1 the thing checked is wrong, 2 usage or unreadable
input, 3 (material only) not in the cache and not fetched.
"""
import datetime
import hashlib
import json
import os
import struct
import sys
import urllib.request
import zlib


def die(code, message):
    print(message, file=sys.stderr)
    sys.exit(code)


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


# ---------------------------------------------------------------- material

def material(manifest_path, name, cache_dir):
    """The cache is keyed by digest. A file there under the right name with
    the wrong content is refused, never repaired in place. Fetching happens
    only when SYSEMBLE_E2E_FETCH=1; the result is checked before it gets its
    name in the cache."""
    try:
        with open(manifest_path, encoding="utf-8") as handle:
            entries = json.load(handle)["materials"]
    except (OSError, ValueError, KeyError) as error:
        die(2, f"cannot read the manifest {manifest_path}: {error}")
    entry = next((item for item in entries if item.get("name") == name), None)
    if entry is None:
        die(2, f"the manifest has no material named {name}")
    digest, size, url = entry.get("sha256"), entry.get("bytes"), entry.get("url")
    if not digest:
        die(3, f"{name}: the manifest gives no digest for it yet")
    cached = os.path.join(cache_dir, digest)
    if os.path.isfile(cached):
        if size is not None and os.path.getsize(cached) != size:
            die(1, f"{name}: {cached} has {os.path.getsize(cached)} bytes, the manifest says {size}")
        if sha256_of(cached) != digest:
            die(1, f"{name}: {cached} does not have the digest it is named after")
        print(cached)
        return
    if os.environ.get("SYSEMBLE_E2E_FETCH") != "1" or not url:
        die(3, f"{name}: not in {cache_dir} (set SYSEMBLE_E2E_FETCH=1 to fetch {url or 'it; the manifest gives no address'})")
    os.makedirs(cache_dir, exist_ok=True)
    partial = f"{cached}.partial.{os.getpid()}"
    try:
        with urllib.request.urlopen(url, timeout=60) as source, open(partial, "wb") as out:
            for block in iter(lambda: source.read(1 << 20), b""):
                out.write(block)
        if sha256_of(partial) != digest:
            die(1, f"{name}: what {url} returned does not have the digest in the manifest")
        os.replace(partial, cached)
    except OSError as error:
        die(3, f"{name}: cannot fetch {url}: {error}")
    finally:
        if os.path.exists(partial):
            os.unlink(partial)
    print(cached)


# -------------------------------------------------------------------- fill

def fill(template, out, pairs):
    with open(template, encoding="utf-8") as handle:
        text = handle.read()
    for pair in pairs:
        key, _, source = pair.partition("=")
        if not key or not source:
            die(2, f"expected KEY=FILE, got {pair}")
        with open(source, encoding="utf-8") as handle:
            value = handle.read().rstrip("\n")
        marker = f"@{key}@"
        # A marker alone on an indented line takes a block: every line of the
        # value gets that indentation (the login banner inside the seed).
        lines = []
        for line in text.split("\n"):
            if line.strip() == marker:
                indent = line[: len(line) - len(line.lstrip())]
                lines.extend(indent + part for part in value.split("\n"))
            else:
                lines.append(line.replace(marker, value))
        text = "\n".join(lines)
    with open(out, "w", encoding="utf-8") as handle:
        handle.write(text)
    os.chmod(out, 0o600)


# ------------------------------------------------------------------ pixels

def read_png(path):
    """Rows of (r, g, b) from an 8-bit PNG without interlacing: grey, RGB,
    with or without alpha. That is all the runtime writes."""
    with open(path, "rb") as handle:
        data = handle.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} is not a PNG")
    at, width, height, channels, packed = 8, None, None, None, b""
    while at + 8 <= len(data):
        length = struct.unpack(">I", data[at : at + 4])[0]
        kind = data[at + 4 : at + 8]
        body = data[at + 8 : at + 8 + length]
        at += 12 + length
        if kind == b"IHDR":
            width, height, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", body)
            if depth != 8 or interlace != 0 or colour not in (0, 2, 4, 6):
                raise ValueError(f"{path}: a PNG layout this reader does not know")
            channels = {0: 1, 2: 3, 4: 2, 6: 4}[colour]
        elif kind == b"IDAT":
            packed += body
        elif kind == b"IEND":
            break
    if width is None:
        raise ValueError(f"{path} has no header")
    raw = zlib.decompress(packed)
    stride = width * channels
    if len(raw) != height * (stride + 1):
        raise ValueError(f"{path}: the picture data has the wrong length")
    rows, previous = [], bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        method = raw[start]
        line = bytearray(raw[start + 1 : start + 1 + stride])
        for x in range(stride):
            left = line[x - channels] if x >= channels else 0
            up = previous[x]
            corner = previous[x - channels] if x >= channels else 0
            if method == 1:
                line[x] = (line[x] + left) & 255
            elif method == 2:
                line[x] = (line[x] + up) & 255
            elif method == 3:
                line[x] = (line[x] + ((left + up) >> 1)) & 255
            elif method == 4:
                estimate = left + up - corner
                near = min((abs(estimate - left), 0, left), (abs(estimate - up), 1, up), (abs(estimate - corner), 2, corner))
                line[x] = (line[x] + near[2]) & 255
            elif method != 0:
                raise ValueError(f"{path}: unknown row filter {method}")
        if channels >= 3:
            rows.append([tuple(line[x * channels : x * channels + 3]) for x in range(width)])
        else:
            rows.append([(line[x * channels],) * 3 for x in range(width)])
        previous = line
    return width, height, rows


def pixels(whole_path, part_path, x0, y0, width, height, scale):
    try:
        whole_w, whole_h, whole = read_png(whole_path)
        part_w, part_h, part = read_png(part_path)
    except (OSError, ValueError, zlib.error) as error:
        die(2, str(error))
    if x0 + width > whole_w or y0 + height > whole_h:
        die(1, f"the region does not fit the whole frame ({whole_w}x{whole_h})")
    if (part_w, part_h) != (width * scale, height * scale):
        die(1, f"the part is {part_w}x{part_h}, expected {width * scale}x{height * scale}")
    for y in range(part_h):
        source = whole[y0 + y // scale]
        row = part[y]
        for x in range(part_w):
            if row[x] != source[x0 + x // scale]:
                die(1, f"pixel ({x},{y}) of the part is {row[x]}, the frame has {source[x0 + x // scale]}")
    print(f"whole {whole_w}x{whole_h} part {part_w}x{part_h}: every pixel matches")


# ---------------------------------------------------------------- overhead

def moment(text):
    return datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))


def overhead(path):
    """What a verdict costs on top of the check itself: from the job's start
    to the first step's start, plus from the last step's end to the job's
    end. Prints `before after total` in seconds."""
    try:
        with open(path, encoding="utf-8") as handle:
            data = json.load(handle)
        data = data.get("data", data)
        steps = [step for run in data["result"]["runs"] for step in run["steps"] if step.get("started_at")]
        before = (moment(steps[0]["started_at"]) - moment(data["started_at"])).total_seconds()
        after = (moment(data["finished_at"]) - moment(steps[-1]["finished_at"])).total_seconds()
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        die(2, f"cannot work out the overhead from {path}: {error!r}")
    if before < 0 or after < 0:
        die(1, f"the times are out of order: before={before} after={after}")
    print(f"{before:.1f} {after:.1f} {before + after:.1f}")


def main(argv):
    if len(argv) < 2:
        die(2, __doc__)
    command, args = argv[1], argv[2:]
    if command == "material" and len(args) == 3:
        material(*args)
    elif command == "fill" and len(args) >= 2:
        fill(args[0], args[1], args[2:])
    elif command == "pixels" and len(args) == 7:
        pixels(args[0], args[1], *(int(value) for value in args[2:]))
    elif command == "overhead" and len(args) == 1:
        overhead(args[0])
    elif command == "resize" and len(args) == 2:
        os.truncate(args[0], int(args[1]))
    else:
        die(2, __doc__)


if __name__ == "__main__":
    main(sys.argv)
