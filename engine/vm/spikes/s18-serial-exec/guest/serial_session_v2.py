#!/usr/bin/env python3
"""S18b: collected output + POSIX cksum, with replay and probe.

The first-version driver (serial_session.py) and all of its raw data are left
untouched. This file uses the same login/quiet/transport steps and replaces only
step 4 with the second protocol.
"""
import hashlib
import json
import os
import random
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, '/work/guest')
import serial_session as v1

RAW = Path('/work/raw/v2')
BASE = v1.BASE
SEED = v1.SEED
HOSTNAME = v1.HOSTNAME
USER = v1.USER
PASSWORD = v1.PASSWORD
COMMAND_TIMEOUT = 60.0
REPLAY_LIMIT = 3


def posix_cksum(data):
    crc = 0
    for b in data:
        crc ^= b << 24
        for _ in range(8):
            crc = (((crc << 1) ^ 0x04C11DB7) & 0xffffffff) if crc & 0x80000000 else ((crc << 1) & 0xffffffff)
    n = len(data)
    for b in n.to_bytes(4, 'little').rstrip(b'\0'):
        crc ^= b << 24
        for _ in range(8):
            crc = (((crc << 1) ^ 0x04C11DB7) & 0xffffffff) if crc & 0x80000000 else ((crc << 1) & 0xffffffff)
    return (~crc) & 0xffffffff


def selftest():
    cases = [(b'abc', 1219131554, 3), (b'', 4294967295, 0)]
    out = []
    for data, want, want_len in cases:
        got = posix_cksum(data)
        out.append({'data_hex': data.hex(), 'got': got, 'want': want,
                    'len': len(data), 'want_len': want_len, 'ok': got == want and len(data) == want_len})
    (RAW / 'cksum-selftest.json').write_text(json.dumps(out, indent=2, ensure_ascii=False))
    if not all(x['ok'] for x in out):
        raise SystemExit('cksum selftest failed: %r' % out)
    print('CKSUM_SELFTEST', out, flush=True)


def login_ready(ss, quiet):
    ss.read_until(b'login: ', 300)
    ss.send((USER + '\n').encode())
    ss.read_until(b'Password: ', 30)
    ss.send((PASSWORD + '\n').encode())
    time.sleep(0.5)
    ss.send(b'exec sh\n')
    ss.read_quiet(1.0)
    r = '%016x' % random.getrandbits(64)
    ss.send(("stty -echo -onlcr; PS1=; PS2=; printf '\\n%s-%s\\n' %s READY\n" % ('%s', '%s', r)).encode())
    end = time.monotonic() + 30
    while time.monotonic() < end:
        line = ss.read_line(5)
        if line == (r + '-READY').encode():
            break
    else:
        raise TimeoutError('ready marker not seen')
    q = ss.read_quiet(5.0) if quiet else b''
    return r, q


def read_s(ss, marker, original, replay, timeout=30):
    """Return (checksum, bytes, outside). The S line precedes command output."""
    outside = bytearray()
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if b'\n' not in ss.buf:
            if not ss._recv():
                time.sleep(0.02)
            continue
        line, ss.buf = ss.buf.split(b'\n', 1)
        if line.endswith(b'\r'):
            line = line[:-1]
        if line.startswith((marker + '-S ').encode()):
            toks = line.decode('ascii', 'replace').split()
            if replay:
                # <U>-S <T> <checksum> <bytes>
                if len(toks) != 4 or toks[0] != marker + '-S' or toks[1] != original:
                    raise ValueError('bad replay S line: %r' % line)
                cs, n = int(toks[2]), int(toks[3])
            else:
                # <T>-S <checksum> <bytes>
                if len(toks) != 3 or toks[0] != marker + '-S':
                    raise ValueError('bad S line: %r' % line)
                cs, n = int(toks[1]), int(toks[2])
            return cs, n, bytes(outside)
        if line.startswith((marker + '-E ').encode()):
            raise ValueError('E before S: %r' % line)
        outside += line + b'\n'
    raise TimeoutError('S line not seen; tail=%r' % (ss.buf[-300:],))


def read_body(ss, marker, timeout):
    body = bytearray()
    outside = bytearray()
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if b'\n' not in ss.buf:
            if not ss._recv():
                time.sleep(0.02)
            continue
        line, ss.buf = ss.buf.split(b'\n', 1)
        if line.endswith(b'\r'):
            line = line[:-1]
        if line.startswith((marker + '-E ').encode()):
            toks = line.decode('ascii', 'replace').split()
            if len(toks) != 2 or toks[0] != marker + '-E':
                raise ValueError('bad E line: %r' % line)
            if body.endswith(b'\n'):
                body = body[:-1]
            return bytes(body), int(toks[1]), bytes(outside)
        body += line + b'\n'
    raise TimeoutError('E line not seen; tail=%r' % (ss.buf[-300:]))


def send_initial(ss, t, cmd):
    payload = ("_st=; printf '\\n%s-%s\\n' " + t + " B; _so=$( (\n" + cmd + "\n) 2>&1 </dev/null; _sr=$?; printf x; exit \"$_sr\" ); _sr=$?; _so=${_so%x}; _sc=$(printf '%s' \"$_so\" | cksum); _st=" + t + "; printf '\\n%s-%s %s\\n' " + t + " S \"$_sc\"; printf '%s' \"$_so\"; printf '\\n%s-%s %s\\n' " + t + " E \"$_sr\"\n")
    ss.send(payload.encode(), slow=True)


def send_replay(ss, u, original):
    payload = ("printf '\\n%s-%s %s %s\\n' " + u + " S \"$_st\" \"$_sc\"; printf '%s' \"$_so\"; printf '\\n%s-%s %s\\n' " + u + " E \"$_sr\"\n")
    ss.send(payload.encode(), slow=True)


def send_probe(ss, u, original):
    payload = ("printf '\\n%s-%s %s %s\\n' " + u + " P \"$_st\" \"$_sr\"\n")
    ss.send(payload.encode(), slow=True)


def probe_result(ss, marker, original):
    end = time.monotonic() + 5
    while time.monotonic() < end:
        try:
            line = ss.read_line(5)
        except TimeoutError:
            return None
        if line.startswith((marker + '-P ').encode()):
            toks = line.decode('ascii', 'replace').split()
            if len(toks) == 3 and toks[1] == original:
                return int(toks[2])
    return None


def run_one(ss, cmd, expected_rc, expected, idx, round_no):
    t = '%016x' % random.getrandbits(64)
    started = time.monotonic()
    retries = 0
    probes = 0
    outside = bytearray()
    error = None
    body = None
    rc = None
    checksum = None
    expected_bytes = expected
    # Initial run
    send_initial(ss, t, cmd)
    try:
        # B line
        while True:
            line = ss.read_line(COMMAND_TIMEOUT)
            if line == (t + '-B').encode():
                break
            outside += line + b'\n'
        cs, n, out = read_s(ss, t, t, False, COMMAND_TIMEOUT)
        outside += out
        print('V2 S', idx, cs, n, flush=True)
        body, rc, out = read_body(ss, t, COMMAND_TIMEOUT)
        outside += out
        print('V2 E', idx, rc, len(body), flush=True)
        checksum = cs
    except Exception as e:
        error = type(e).__name__ + ': ' + str(e)
        # Probe only if we may have a stored result; then replay with the
        # shell's _sc (we do not need its value client-side).
        u = '%016x' % random.getrandbits(64)
        send_probe(ss, u, t)
        probes += 1
        prc = probe_result(ss, u, t)
        if prc is None:
            error = 'probe failed after ' + error
        else:
            rc = prc
            expected_rc_here = expected_rc
            # Replay; S carries the original T and shell's _sc.
            for attempt in range(1, REPLAY_LIMIT + 1):
                retries += 1
                ss.read_quiet(1.0)
                u = '%016x' % random.getrandbits(64)
                send_replay(ss, u, t)
                try:
                    cs, n, out = read_s(ss, u, t, True, 20)
                    outside += out
                    body, rc, out = read_body(ss, u, 20)
                    outside += out
                    if posix_cksum(body) == cs and len(body) == n:
                        error = None
                        break
                except Exception as e2:
                    error = type(e2).__name__ + ': ' + str(e2)
            else:
                body = None
    if body is not None and error is None:
        got_cs = posix_cksum(body)
        if checksum is not None and (got_cs != checksum or len(body) != n):
            error = 'checksum/size mismatch after initial read'
            body = None
        elif checksum is None:
            # Replay's checksum is in cs; already validated above.
            pass
    # Retry on checksum mismatch using the initial result if still available.
    if error is None and body is not None and checksum is not None and (posix_cksum(body) != checksum or len(body) != n):
        body = None
        error = 'checksum mismatch'
    while error is not None and body is None and retries < REPLAY_LIMIT and 'probe failed' not in error:
        retries += 1
        ss.read_quiet(1.0)
        u = '%016x' % random.getrandbits(64)
        send_replay(ss, u, t)
        try:
            cs, n, out = read_s(ss, u, t, True, 20)
            outside += out
            body, rc, out = read_body(ss, u, 20)
            outside += out
            if posix_cksum(body) == cs and len(body) == n:
                checksum = cs
                error = None
        except Exception as e:
            error = type(e).__name__ + ': ' + str(e)
    handed = body is not None and error is None
    correct = bool(handed and rc == expected_rc and body == expected_bytes)
    print('V2 REC', idx, 'handed', handed, 'correct', correct, 'err', error, flush=True)
    rec = {
        'round': round_no, 'idx': idx, 'cmd': cmd,
        'expected_rc': expected_rc, 'actual_rc': rc,
        'expected_len': len(expected_bytes), 'actual_len': len(body) if body is not None else None,
        'expected_sha256': hashlib.sha256(expected_bytes).hexdigest(),
        'actual_sha256': hashlib.sha256(body).hexdigest() if body is not None else None,
        'expected': expected_bytes.decode('utf-8', 'backslashreplace'),
        'actual': body.decode('utf-8', 'backslashreplace') if body is not None else None,
        'actual_hex': body.hex() if body is not None and body != expected_bytes else None,
        'handed': handed, 'correct': correct, 'ok': correct,
        'retries': retries, 'probes': probes, 'error': error,
        'elapsed_s': round(time.monotonic() - started, 6),
        'checksum': checksum, 'checksum_actual': posix_cksum(body) if body is not None else None,
        'outside_hex': bytes(outside).hex(), 'token': t,
    }
    if outside:
        ss.outside.append({'at': time.time(), 'round': round_no, 'idx': idx, 'hex': bytes(outside).hex()})
    return rec


def run_round(ss, n):
    out = []
    for idx, (cmd, erc, exp) in enumerate(v1.expected_commands(), 1):
        out.append(run_one(ss, cmd, erc, exp, idx, n))
    return out


def start_noise(ss):
    cmd = "sudo sh -c 'i=0; while :; do i=$((i+1)); printf \"<4>S18 NOISE %s\\n\" \"$i\" > /dev/kmsg; sleep 0.5; done' >/dev/null 2>&1 & echo NOISEPID=$!\n"
    ss.send(cmd.encode(), slow=True)
    end = time.monotonic() + 10
    pid = None
    while time.monotonic() < end:
        try:
            line = ss.read_line(5)
        except TimeoutError:
            continue
        if b'NOISEPID=' in line:
            m = re.search(rb'NOISEPID=([0-9]+)', line)
            if m:
                pid = int(m.group(1))
                break
    if pid is None:
        raise RuntimeError('noise pid not seen')
    time.sleep(2)
    seen = ss.read_quiet(1.0)
    ss.outside.append({'at': time.time(), 'phase': 'noise-start', 'hex': seen.hex()})
    return pid, seen


def stop_noise(ss, pid):
    ss.send(('sudo kill %d\n' % pid).encode(), slow=True)
    time.sleep(1)
    tail = ss.read_quiet(2.0)
    return tail


def boot_once(tag, overlay, logpath, round_start, rounds, quiet, noise=False):
    qp, sock, qlog = v1.start_qemu(tag, overlay, logpath)
    ss = v1.Serial(sock, qlog)
    meta = {'tag': tag, 'overlay': str(overlay), 'serial_log': str(logpath), 'qemu_pid': qp.pid,
            'started_at': time.time(), 'noise': noise}
    try:
        ss.connect(90)
        started = time.monotonic()
        r, q = login_ready(ss, quiet)
        meta['boot_seconds'] = round(time.monotonic() - started, 3)
        meta['ready_token'] = r
        meta['quiet_hex'] = q.hex()
        if noise:
            pid, seen = start_noise(ss)
            meta['noise_pid'] = pid
            meta['noise_seen_hex'] = seen.hex()
            meta['noise_seen_text'] = seen.decode('utf-8', 'replace')
            if b'S18 NOISE' not in seen:
                raise RuntimeError('S18 NOISE not seen in console after start')
        recs = []
        for i in range(rounds):
            n = round_start + i
            rr = run_round(ss, n)
            recs.extend(rr)
            (RAW / ('%s-%02d.json' % (tag, i + 1))).write_text(json.dumps(rr, indent=2, ensure_ascii=False))
            print('ROUND', n, 'ok', sum(1 for x in rr if x['correct']), '/', len(rr),
                  'errors', sum(1 for x in rr if not x['handed']), flush=True)
        meta['rounds'] = recs
        meta['outside'] = ss.outside
        meta['ok'] = True
        if noise:
            tail = stop_noise(ss, meta['noise_pid'])
            meta['noise_stop_hex'] = tail.hex()
            time.sleep(1)
            meta['noise_quiet_hex'] = ss.read_quiet(2.0).hex()
    except Exception as e:
        meta['ok'] = False
        meta['error'] = type(e).__name__ + ': ' + str(e)
        meta['raw_tail'] = bytes(ss.raw[-4000:]).decode('utf-8', 'replace')
        meta['rounds'] = []
        meta['outside'] = ss.outside
        print('BOOT_ERROR', tag, meta['error'], flush=True)
    finally:
        ss.close()
        v1.stop_qemu(qp)
        meta['finished_at'] = time.time()
        try:
            meta['qemu_log_bytes'] = Path(qlog).stat().st_size
        except OSError:
            meta['qemu_log_bytes'] = None
        (RAW / ('boot-%s.json' % tag)).write_text(json.dumps(meta, indent=2, ensure_ascii=False))
    return meta


def main():
    RAW.mkdir(parents=True, exist_ok=True)
    selftest()
    print('START', time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()), flush=True)
    subprocess.run(['sudo', '-n', 'true'], check=True)
    qemu_version = subprocess.check_output([v1.QEMU, '--version'], text=True).splitlines()[0]
    if not Path('/usr/bin/qemu-img').exists() or not Path('/usr/bin/cloud-localds').exists():
        subprocess.run(['sudo', 'apt-get', 'update'], check=True)
        subprocess.run(['sudo', 'env', 'DEBIAN_FRONTEND=noninteractive', 'apt-get', 'install', '-y',
                        '--no-install-recommends', 'qemu-system-x86', 'qemu-utils', 'cloud-image-utils',
                        'curl', 'ca-certificates'], check=True)
    v1.setup_image()
    qemu_img = subprocess.check_output(['qemu-img', '--version'], text=True).splitlines()[0]
    results = {'hostname': HOSTNAME, 'user': USER, 'password': PASSWORD,
               'base_url': v1.BASE_URL, 'base_sha256': v1.BASE_SHA,
               'qemu_version': qemu_version, 'qemu_img': qemu_img,
               'started_at': time.time(), 'main_boots': [], 'noise_boot': None, 'rejections': [],
               'selftest': json.loads((RAW / 'cksum-selftest.json').read_text())}
    base = str(v1.BASE)
    for ov in ('a', 'b'):
        overlay = '/var/tmp/s18b-overlay-%s.qcow2' % ov
        try:
            os.unlink(overlay)
        except FileNotFoundError:
            pass
        subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-b', base, '-F', 'qcow2', overlay],
                       check=True, stdout=subprocess.DEVNULL)
        for bi in (1, 2):
            n = (0 if ov == 'a' else 10) + (1 if bi == 1 else 6)
            tag = '%s%d' % (ov, bi)
            m = boot_once(tag, overlay, RAW / ('serial-%s.log' % tag), n, 5, True)
            results['main_boots'].append(m)
    # Noise extra: one fresh overlay, first boot.
    overlay = '/var/tmp/s18b-overlay-noise.qcow2'
    try:
        os.unlink(overlay)
    except FileNotFoundError:
        pass
    subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-b', base, '-F', 'qcow2', overlay],
                   check=True, stdout=subprocess.DEVNULL)
    m = boot_once('noise', overlay, RAW / 'serial-noise.log', 1, 5, True, noise=True)
    results['noise_boot'] = m
    rej = [('5000-byte line', 'echo ' + 'y' * 5000), ('0x03 control character', "printf 'a\x03b'")]
    for name, cmd in rej:
        results['rejections'].append({'name': name, 'reason': v1.policy_reject(cmd), 'sent': False,
                                      'bytes': len(cmd.encode())})
    results['finished_at'] = time.time()
    (RAW / 'results.json').write_text(json.dumps(results, indent=2, ensure_ascii=False))
    print('DONE', json.dumps({'main_rounds': sum(len(b.get('rounds', [])) for b in results['main_boots']),
                              'noise_rounds': len(m.get('rounds', [])),
                              'rejections': results['rejections']}), flush=True)


if __name__ == '__main__':
    main()
