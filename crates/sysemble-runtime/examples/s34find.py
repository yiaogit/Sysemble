import ctypes, hashlib, mmap, os, time

PAGE = os.sysconf('SC_PAGE_SIZE')
entries = []
for line in open('/root/s34-h0'):
    digest, _, path = line.rstrip('\n').partition('  ')
    entries.append((digest, path))


def uptime():
    return open('/proc/uptime').read().split()[0]


def digest_of(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        while True:
            b = f.read(1 << 20)
            if not b:
                break
            h.update(b)
    return h.hexdigest()


def bad_now():
    bad = []
    for digest, path in entries:
        try:
            if digest_of(path) != digest:
                bad.append(path)
        except OSError:
            bad.append(path)
    return bad


out = []
seen = set()
pm = open('/proc/self/pagemap', 'rb')
while not os.path.exists('/root/s34-go'):
    bad = bad_now()
    new = [p for p in bad if p not in seen]
    if new:
        seen.update(new)
        out.append('S34-TIME %s bad=%d new=%s' % (uptime(), len(bad), ','.join(new[:6])))
    for _ in range(15):
        if os.path.exists('/root/s34-go'):
            break
        time.sleep(1)
bad = bad_now()
out.append('S34-TIME %s bad=%d final' % (uptime(), len(bad)))
out.append('S34-HASH-CACHED %d' % len(bad))
pages = {}
for path in bad[:20]:
    try:
        fd = os.open(path, os.O_RDONLY)
        size = os.fstat(fd).st_size
        if size == 0 or size > (16 << 20):
            os.close(fd)
            continue
        m = mmap.mmap(fd, size, access=mmap.ACCESS_COPY)
        buf = (ctypes.c_char * size).from_buffer(m)
        base = ctypes.addressof(buf)
        for i in range(0, (size + PAGE - 1) // PAGE):
            chunk = bytes(m[i * PAGE:min(size, (i + 1) * PAGE)])
            pm.seek(((base + i * PAGE) // PAGE) * 8)
            entry = int.from_bytes(pm.read(8), 'little')
            pfn = entry & ((1 << 55) - 1) if entry >> 63 else -1
            pages[(path, i)] = (pfn, chunk)
        del buf
        m.close()
        os.close(fd)
    except Exception as error:
        out.append('S34-ERROR %s %r' % (path, error))
try:
    with open('/proc/sys/vm/drop_caches', 'w') as f:
        f.write('3\n')
except OSError as error:
    out.append('S34-ERROR drop_caches %r' % error)
want = {p: d for d, p in entries}
still = 0
for path in bad[:20]:
    try:
        disk = open(path, 'rb').read()
    except OSError as error:
        out.append('S34-ERROR %s %r' % (path, error))
        continue
    if hashlib.sha256(disk).hexdigest() != want[path]:
        still += 1
    for i in range(0, (len(disk) + PAGE - 1) // PAGE):
        if (path, i) not in pages:
            continue
        pfn, cached = pages[(path, i)]
        fresh = disk[i * PAGE:(i + 1) * PAGE]
        if cached == fresh:
            continue
        diff = [j for j in range(min(len(cached), len(fresh))) if cached[j] != fresh[j]]
        if not diff:
            continue
        first, last = diff[0], diff[-1]
        lo = first & ~15
        out.append('S34-PAGE %s page=%d pfn=0x%x diff=%d first=%d last=%d zeros=%d cached=%s disk=%s' % (
            path, i, pfn, len(diff), first, last,
            sum(1 for j in diff if cached[j] == 0),
            cached[lo:lo + 64].hex(), fresh[lo:lo + 64].hex()))
out.append('S34-HASH-DISK %d' % still)
with open('/root/s34-out', 'w') as f:
    f.write('\n'.join(out) + '\n')
open('/root/s34-done', 'w').close()
