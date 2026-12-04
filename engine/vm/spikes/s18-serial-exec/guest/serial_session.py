#!/usr/bin/env python3
"""Minimal serial-console driver for the S18 protocol.

It starts QEMU inside the workspace, logs in over the serial console, installs
an echo-free shell, and runs the frozen S18 command set. It makes no decisions
about whether the protocol is good; it records exactly what happened.
"""
import hashlib
import json
import os
import random
import re
import signal
import socket
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path('/work')
RAW = ROOT / 'raw'
BASE = Path('/var/tmp/s18-base.qcow2')
SEED = Path('/var/tmp/s18-seed.iso')
QEMU = 'qemu-system-x86_64'
USER = 's18test'
PASSWORD = 's18pass'
HOSTNAME = 's18-test'
BASE_SHA = '7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008'
BASE_URL = 'https://cloud.debian.org/images/cloud/bookworm/20261130-2678/debian-12-genericcloud-amd64-20261130-2678.qcow2'
SEND_CHUNK = 32
SEND_GAP = 0.005
QUIET_SECONDS = 5.0
COMMAND_TIMEOUT = 60.0


class Serial:
    def __init__(self, path, qemu_log):
        self.path = path
        self.qemu_log = qemu_log
        self.sock = None
        self.buf = b''
        self.raw = bytearray()
        self.outside = []

    def connect(self, timeout=60):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            try:
                s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                s.settimeout(0.2)
                s.connect(self.path)
                self.sock = s
                return
            except OSError:
                time.sleep(0.05)
        raise RuntimeError('cannot connect serial socket')

    def _recv(self):
        try:
            chunk = self.sock.recv(65536)
        except socket.timeout:
            return b''
        if chunk:
            self.buf += chunk
            self.raw += chunk
        return chunk

    def read_until(self, needle, timeout):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if needle in self.buf:
                i = self.buf.index(needle) + len(needle)
                data, self.buf = self.buf[:i], self.buf[i:]
                return data
            if not self._recv():
                time.sleep(0.02)
        raise TimeoutError('timeout waiting for %r; tail=%r' % (needle, self.buf[-500:]))

    def read_line(self, timeout):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if b'\n' in self.buf:
                line, self.buf = self.buf.split(b'\n', 1)
                if line.endswith(b'\r'):
                    line = line[:-1]
                return line
            if not self._recv():
                time.sleep(0.02)
        raise TimeoutError('timeout waiting for line; tail=%r' % (self.buf[-500:],))

    def read_quiet(self, seconds):
        end = time.monotonic() + seconds
        data = bytearray()
        while time.monotonic() < end:
            got = self._recv()
            if got:
                data += got
                end = time.monotonic() + seconds
            else:
                time.sleep(0.05)
        return bytes(data)

    def send(self, data, slow=True):
        if slow:
            for i in range(0, len(data), SEND_CHUNK):
                self.sock.sendall(data[i:i + SEND_CHUNK])
                time.sleep(SEND_GAP)
        else:
            self.sock.sendall(data)

    def close(self):
        if self.sock:
            try:
                self.sock.close()
            except OSError:
                pass
            self.sock = None


def run(cmd, **kw):
    return subprocess.run(cmd, check=True, **kw)


def setup_image():
    if not BASE.exists():
        print('DOWNLOAD', BASE_URL, flush=True)
        run(['curl', '-fL', '--retry', '3', '-o', str(BASE), BASE_URL])
    h = hashlib.sha256(BASE.read_bytes()).hexdigest()
    print('BASE_SHA256', h, flush=True)
    if h != BASE_SHA:
        raise SystemExit('base image sha256 mismatch: %s' % h)
    run(['cloud-localds', str(SEED), str(ROOT / 'seed' / 'user-data'), str(ROOT / 'seed' / 'meta-data')])
    print('SEED', SEED, flush=True)


def start_qemu(tag, overlay, logpath):
    for p in (Path('/var/tmp') / (tag + '.sock'),):
        try:
            p.unlink()
        except FileNotFoundError:
            pass
    sock = '/var/tmp/%s.sock' % tag
    qlog = str(logpath)
    args = [
        QEMU, '-machine', 'pc', '-accel', 'tcg,thread=multi',
        '-m', '1024', '-smp', '2', '-no-reboot',
        '-drive', 'file=%s,if=virtio,format=qcow2' % overlay,
        '-drive', 'file=%s,if=virtio,format=raw,readonly=on' % SEED,
        '-display', 'none', '-vga', 'std',
        '-chardev', 'socket,id=ser,path=%s,server=on,wait=off,logfile=%s' % (sock, qlog),
        '-serial', 'chardev:ser',
        '-monitor', 'none',
    ]
    print('QEMU', ' '.join(args), flush=True)
    return subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE), sock, qlog


def stop_qemu(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(timeout=10)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait(timeout=5)
    if p.stderr:
        err = p.stderr.read().decode('utf-8', 'replace')
        if err:
            print('QEMU_STDERR', err[-2000:], flush=True)


def login_and_ready(ss, quiet):
    ss.read_until(b'login: ', 300)
    ss.send((USER + '\n').encode())
    ss.read_until(b'Password: ', 30)
    ss.send((PASSWORD + '\n').encode())
    time.sleep(0.5)
    ss.send(b'exec sh\n')
    # Revised protocol step 2: wait for one second of silence after `exec sh`.
    ss.read_quiet(1.0)
    r = '%016x' % random.getrandbits(64)
    ss.send(("stty -echo -onlcr; PS1=; PS2=; printf '\\n%s-%s\\n' %s READY\n" % ('%s', '%s', r)).encode())
    # Wait for the exact ready line, tolerating echoed input before stty took effect.
    end = time.monotonic() + 30
    ready = b'-READY'
    while time.monotonic() < end:
        line = ss.read_line(5)
        if line.endswith(ready) and line[:-len(ready)].decode('ascii', 'replace').endswith(r):
            # The line is exactly "<R>-READY".
            if line == (r + '-READY').encode():
                break
    else:
        raise TimeoutError('ready marker not seen')
    quiet_bytes = b''
    if quiet:
        quiet_bytes = ss.read_quiet(QUIET_SECONDS)
        ss.outside.append({'at': time.time(), 'phase': 'quiet', 'hex': quiet_bytes.hex()})
    return r, quiet_bytes


def run_command(ss, cmd, expected_rc, expected, idx, round_no):
    t = '%016x' % random.getrandbits(64)
    payload = "printf '\\n%s-%s\\n' %s B; (\n%s\n) 2>&1 </dev/null; printf '\\n%s-%s %s\\n' %s E \"$?\"\n" % ('%s', '%s', t, cmd, '%s', '%s', '%s', t)
    # The substitutions above intentionally split the two markers into separate
    # printf arguments, as required by the protocol.
    started = time.monotonic()
    ss.send(payload.encode(), slow=True)
    outside = bytearray()
    try:
        line = ss.read_line(COMMAND_TIMEOUT)
        while line != (t + '-B').encode():
            outside += line + b'\n'
            line = ss.read_line(COMMAND_TIMEOUT)
        body = bytearray()
        e_line = None
        while True:
            line = ss.read_line(COMMAND_TIMEOUT)
            if line.startswith((t + '-E ').encode()):
                e_line = line
                break
            body += line + b'\n'
        # Drop exactly the final newline added by the wrapper.
        if body.endswith(b'\n'):
            body = body[:-1]
        m = re.fullmatch(re.escape((t + '-E ').encode()) + rb'([0-9]+)', e_line or b'')
        if not m:
            raise ValueError('bad end marker %r' % e_line)
        rc = int(m.group(1))
        elapsed = time.monotonic() - started
        actual = bytes(body)
        ok = (rc == expected_rc and actual == expected)
        rec = {
            'round': round_no, 'idx': idx, 'cmd': cmd,
            'expected_rc': expected_rc, 'actual_rc': rc,
            'expected_sha256': hashlib.sha256(expected).hexdigest(),
            'actual_sha256': hashlib.sha256(actual).hexdigest(),
            'expected_len': len(expected), 'actual_len': len(actual),
            'expected': expected.decode('utf-8', 'backslashreplace'),
            'actual': actual.decode('utf-8', 'backslashreplace'),
            'actual_hex': actual.hex() if actual != expected else None,
            'ok': ok, 'elapsed_s': round(elapsed, 6),
            'outside_hex': bytes(outside).hex(),
            'token': t,
        }
        if outside:
            ss.outside.append({'at': time.time(), 'phase': 'command', 'round': round_no,
                               'idx': idx, 'hex': bytes(outside).hex()})
        return rec
    except Exception as e:
        rec = {'round': round_no, 'idx': idx, 'cmd': cmd,
               'expected_rc': expected_rc, 'actual_rc': None,
               'ok': False, 'error': type(e).__name__ + ': ' + str(e),
               'elapsed_s': round(time.monotonic() - started, 6), 'token': t,
               'outside_hex': bytes(outside).hex()}
        ss.outside.append({'at': time.time(), 'phase': 'error', 'round': round_no,
                           'idx': idx, 'hex': bytes(outside).hex(), 'error': str(e)})
        return rec


def expected_commands():
    long_x = 'x' * 3000
    big = 'a' * 100
    return [
        ('true', 0, b''),
        ('false', 1, b''),
        ("sh -c 'exit 37'", 37, b''),
        ('printf abc', 0, b'abc'),
        ('echo out; echo err >&2', 0, b'out\nerr\n'),
        ('seq 1 200', 0, ('\n'.join(str(i) for i in range(1, 201)) + '\n').encode()),
        ('cat /etc/hostname', 0, (HOSTNAME + '\n').encode()),
        ("printf '%s\\n' 'a\tb\\c \"q\" $x %'", 0, b'a\tb\\c "q" $x %\n'),
        ('printf %s ' + long_x + ' | wc -c', 0, b'3000\n'),
        ('for i in 1 2 3\ndo echo $i\ndone', 0, b'1\n2\n3\n'),
        ('sleep 3; echo done', 0, b'done\n'),
        ("printf '%s\\n' 'AAAAAAAAAAAAAAAA-E 0'", 0, b'AAAAAAAAAAAAAAAA-E 0\n'),
        ('cat', 0, b''),
        ("head -c 100000 /dev/zero | tr '\\0' a | fold -w 100", 0, ('\n'.join([big] * 1000)).encode()),
    ]


def policy_reject(cmd):
    b = cmd.encode('utf-8')
    if len(b) > 4000:
        return 'line_too_long:%d' % len(b)
    for ch in b:
        if ch < 32 and ch not in (9, 10):
            return 'control_char:0x%02x' % ch
    return None


def run_round(ss, n):
    recs = []
    for idx, (cmd, erc, exp) in enumerate(expected_commands(), 1):
        recs.append(run_command(ss, cmd, erc, exp, idx, n))
    return recs


def boot_once(tag, overlay, logpath, round_start, rounds, quiet, base_started=None):
    qp, sock, qlog = start_qemu(tag, overlay, logpath)
    ss = Serial(sock, qlog)
    meta = {'tag': tag, 'overlay': str(overlay), 'serial_log': str(logpath),
            'qemu_pid': qp.pid, 'started_at': time.time()}
    try:
        ss.connect(90)
        started = time.monotonic()
        r, quiet_bytes = login_and_ready(ss, quiet)
        meta['boot_seconds'] = round(time.monotonic() - started, 3)
        meta['ready_token'] = r
        meta['quiet_hex'] = quiet_bytes.hex()
        recs = []
        for i in range(rounds):
            n = round_start + i
            rr = run_round(ss, n)
            recs.extend(rr)
            print('ROUND', n, 'ok', sum(1 for x in rr if x.get('ok')), '/', len(rr), flush=True)
            (RAW / ('round-%02d.json' % n)).write_text(json.dumps(rr, indent=2, ensure_ascii=False))
        meta['rounds'] = recs
        meta['outside'] = ss.outside
        meta['ok'] = True
    except Exception as e:
        meta['ok'] = False
        meta['error'] = type(e).__name__ + ': ' + str(e)
        meta['raw_tail'] = bytes(ss.raw[-4000:]).decode('utf-8', 'replace')
        meta['rounds'] = []
        meta['outside'] = ss.outside
        print('BOOT_ERROR', tag, meta['error'], flush=True)
    finally:
        ss.close()
        stop_qemu(qp)
        meta['finished_at'] = time.time()
        try:
            meta['qemu_log_bytes'] = Path(qlog).stat().st_size
        except OSError:
            meta['qemu_log_bytes'] = None
        (RAW / ('boot-%s.json' % tag)).write_text(json.dumps(meta, indent=2, ensure_ascii=False))
    return meta


def main():
    RAW.mkdir(parents=True, exist_ok=True)
    print('START', time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()), flush=True)
    # One-time tools/image prep. This is setup, not part of the protocol.
    subprocess.run(['sudo', '-n', 'true'], check=True)
    qemu_version = subprocess.check_output([QEMU, '--version'], text=True).splitlines()[0]
    print('QEMU_VERSION', qemu_version, flush=True)
    if not Path('/usr/bin/qemu-img').exists() or not Path('/usr/bin/cloud-localds').exists():
        subprocess.run(['sudo', 'apt-get', 'update'], check=True)
        subprocess.run(['sudo', 'env', 'DEBIAN_FRONTEND=noninteractive', 'apt-get', 'install', '-y',
                        '--no-install-recommends', 'qemu-system-x86', 'qemu-utils',
                        'cloud-image-utils', 'curl', 'ca-certificates'], check=True)
    setup_image()
    image_version = subprocess.check_output(['qemu-img', '--version'], text=True).splitlines()[0]
    print('QEMU_IMG', image_version, flush=True)

    results = {'hostname': HOSTNAME, 'user': USER, 'password': PASSWORD,
               'base_url': BASE_URL, 'base_sha256': BASE_SHA,
               'qemu_version': qemu_version, 'qemu_img': image_version,
               'started_at': time.time(), 'main_boots': [], 'extra': [],
               'rejections': [], 'errors': []}
    base = '/var/tmp/s18-base.qcow2'
    seed = '/var/tmp/s18-seed.iso'

    # Two overlays, each booted twice: 5 rounds per boot, 20 total.
    for ov in ('a', 'b'):
        overlay = '/var/tmp/s18-overlay-%s.qcow2' % ov
        try:
            os.unlink(overlay)
        except FileNotFoundError:
            pass
        subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-b', base, '-F', 'qcow2', overlay],
                       check=True, stdout=subprocess.DEVNULL)
        for boot_i in (1, 2):
            n = (0 if ov == 'a' else 10) + (1 if boot_i == 1 else 6)
            tag = '%s%d' % (ov, boot_i)
            logpath = RAW / ('serial-%s.log' % tag)
            m = boot_once(tag, overlay, logpath, n, 5, True)
            results['main_boots'].append(m)

    # Five extra rounds on a brand-new first-boot overlay, without the 5s quiet wait.
    overlay = '/var/tmp/s18-overlay-c.qcow2'
    try:
        os.unlink(overlay)
    except FileNotFoundError:
        pass
    subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-b', base, '-F', 'qcow2', overlay],
                   check=True, stdout=subprocess.DEVNULL)
    m = boot_once('c1', overlay, RAW / 'serial-c1.log', 1, 5, False)
    results['extra'] = m.get('rounds', [])
    results['extra_boot'] = m

    # Two commands that must be rejected by the driver, never sent.
    rej = [
        ('5000-byte line', 'echo ' + 'y' * 5000),
        ('0x03 control character', "printf 'a\x03b'"),
    ]
    for name, cmd in rej:
        why = policy_reject(cmd)
        results['rejections'].append({'name': name, 'reason': why, 'sent': False,
                                      'bytes': len(cmd.encode('utf-8'))})

    results['finished_at'] = time.time()
    (RAW / 'results.json').write_text(json.dumps(results, indent=2, ensure_ascii=False))
    (RAW / 'driver.log').write_text('driver completed\n')
    print('DONE', json.dumps({'main_rounds': len([x for m in results['main_boots'] for x in m.get('rounds', [])]),
                              'extra_rounds': len(results['extra']),
                              'rejections': results['rejections']}, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    main()
