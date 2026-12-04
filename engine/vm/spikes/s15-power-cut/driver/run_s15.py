#!/usr/bin/env python3
"""S15 power-cut experiment driver. Runs inside the workspace guest.

The complete serial logs and large raw files are written directly under
/work/raw (mounted from target/reports/s15-power-cut-raw on the host).
"""
import argparse, hashlib, json, os, random, re, shlex, signal, socket, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path('/work')
RAW = ROOT / 'raw'
SEED = Path('/var/tmp/s15-seed.iso')
BASE = Path('/var/tmp/s15-base.qcow2')
PREP = Path('/var/tmp/s15-prepared.qcow2')
KEY = Path('/var/tmp/s15-key')
BASE_SHA = '7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008'
BASE_URL = 'https://cloud.debian.org/images/cloud/bookworm/20261130-2678/debian-12-genericcloud-amd64-20261130-2678.qcow2'
QEMU = 'qemu-system-x86_64'
SSH_PORT = 2222
BOOT_TIMEOUT = 300


def run(cmd, timeout=120, check=True, capture=True, input=None):
    return subprocess.run(cmd, check=check, timeout=timeout, capture_output=capture, text=True, input=input)


def ssh(args, timeout=30, check=False):
    base = ['ssh', '-i', str(KEY), '-p', str(SSH_PORT),
            '-o', 'StrictHostKeyChecking=no', '-o', 'UserKnownHostsFile=/dev/null',
            '-o', 'ConnectTimeout=3', 'root@127.0.0.1']
    remote = args[0] if len(args) == 1 else ' '.join(shlex.quote(a) for a in args)
    return run(base + [remote], timeout=timeout, check=check)


def wait_ssh(timeout=60):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        p = ssh(['true'], timeout=5)
        if p.returncode == 0:
            return True
        time.sleep(0.5)
    return False


class Serial:
    def __init__(self, path, out):
        self.path = path
        self.out = out
        self.proc = None
        self.buf = bytearray()
        self.sock = None
        self.stop = threading.Event()
        self.thread = None
        self.lock = threading.Lock()

    def connect(self, timeout=60):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            try:
                s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                s.settimeout(0.2)
                s.connect(self.path)
                self.sock = s
                self.thread = threading.Thread(target=self._reader, daemon=True)
                self.thread.start()
                return
            except OSError:
                time.sleep(0.05)
        raise RuntimeError('serial socket connect failed')

    def _reader(self):
        with open(self.out, 'wb', buffering=0) as f:
            while not self.stop.is_set():
                try:
                    chunk = self.sock.recv(65536)
                except socket.timeout:
                    continue
                except OSError:
                    break
                if not chunk:
                    break
                with self.lock:
                    self.buf += chunk
                    f.write(chunk)
        self.stop.set()

    def read(self):
        with self.lock:
            b = bytes(self.buf)
            self.buf.clear()
            return b

    def wait_for(self, needle, timeout):
        end = time.monotonic() + timeout
        data = bytearray()
        while time.monotonic() < end:
            data += self.read()
            if needle in data:
                return bytes(data)
            time.sleep(0.05)
        return bytes(data)

    def close(self):
        self.stop.set()
        try:
            self.sock.close()
        except Exception:
            pass
        if self.thread:
            self.thread.join(timeout=2)


def key_setup():
    if not KEY.exists():
        run(['ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', str(KEY)])
    pub = (KEY.with_suffix('.pub')).read_text().strip()
    tpl = (ROOT / 'seed' / 'user-data.template').read_text()
    (ROOT / 'seed' / 'user-data').write_text(tpl.replace('__PUBKEY__', pub))
    run(['cloud-localds', str(SEED), str(ROOT / 'seed' / 'user-data'), str(ROOT / 'seed' / 'meta-data')])


def setup_image():
    if not BASE.exists():
        print('DOWNLOAD', BASE_URL, flush=True)
        run(['curl', '-fL', '--retry', '3', '-o', str(BASE), BASE_URL], timeout=600)
    h = hashlib.sha256(BASE.read_bytes()).hexdigest()
    print('BASE_SHA256', h, flush=True)
    if h != BASE_SHA:
        raise SystemExit('base image sha mismatch ' + h)
    key_setup()


def start_qemu(tag, overlay, cache=''):
    serial = '/var/tmp/s15-ser-%s.sock' % tag
    mon = '/var/tmp/s15-mon-%s.sock' % tag
    for p in (serial, mon):
        try:
            os.unlink(p)
        except FileNotFoundError:
            pass
    args = [QEMU, '-machine', 'pc', '-accel', 'tcg,thread=multi', '-m', '1024', '-smp', '2', '-no-reboot',
            '-drive', 'file=%s,if=virtio,format=qcow2%s' % (overlay, (',' + cache) if cache else ''),
            '-drive', 'file=%s,if=virtio,format=raw,readonly=on' % SEED,
            '-netdev', 'user,id=net0,hostfwd=tcp:127.0.0.1:%d-:22' % SSH_PORT,
            '-device', 'virtio-net-pci,netdev=net0',
            '-display', 'none', '-vga', 'std',
            '-chardev', 'socket,id=ser,path=%s,server=on,wait=off' % serial,
            '-serial', 'chardev:ser',
            '-monitor', 'unix:%s,server=on,wait=off' % mon]
    q = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    out = RAW / ('serial-%s.log' % tag)
    ss = Serial(serial, out)
    ss.connect(90)
    # HMP block query
    block = ''
    end = time.monotonic() + 10
    while time.monotonic() < end:
        try:
            m = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            m.settimeout(1)
            m.connect(mon)
            m.sendall(b'info block\n')
            time.sleep(0.3)
            chunks = []
            while True:
                try:
                    d = m.recv(65536)
                except socket.timeout:
                    break
                if not d:
                    break
                chunks.append(d)
            block = b''.join(chunks).decode('utf-8', 'replace')
            m.close()
            break
        except OSError:
            time.sleep(0.1)
    (RAW / ('block-%s.txt' % tag)).write_text('command: ' + ' '.join(args) + '\n\n' + block)
    print('QEMU', ' '.join(args), flush=True)
    return q, ss, block


def wait_login(ss, timeout=BOOT_TIMEOUT):
    start = time.monotonic()
    ss.wait_for(b'login: ', timeout)
    return time.monotonic() - start


def stop_qemu(q):
    if q.poll() is None:
        q.terminate()
        try:
            q.wait(timeout=10)
        except subprocess.TimeoutExpired:
            q.kill(); q.wait(timeout=5)
    if q.stderr:
        err = q.stderr.read().decode('utf-8', 'replace')
        if err:
            print('QEMU_STDERR', err[-2000:], flush=True)


def serial_lines(path):
    try:
        return path.read_text(errors='replace').splitlines()
    except OSError:
        return []


def last_synced(path, prefix='SEQ-SYNCED'):
    r = 0
    for line in serial_lines(path):
        m = re.match(r'^%s ([0-9]+)\r?$' % prefix, line)
        if m:
            r = int(m.group(1))
    return r


def last_complete_int(path, prefix):
    b = path.read_bytes() if path.exists() else b''
    lines = b.split(b'\n')
    # discard a partial last chunk after the final newline
    complete = lines[:-1]
    val = 0
    for line in complete:
        line = line.rstrip(b'\r')
        if line.isdigit():
            val = int(line)
    return val


def file_last_via_ssh():
    cmd = 'if [ -s /root/seq.txt ]; then tail -c 256 /root/seq.txt | od -An -tx1; else echo MISSING; fi'
    p = ssh(['sh', '-c', cmd], timeout=10)
    if 'MISSING' in p.stdout:
        return 0, ''
    hx = ''.join(p.stdout.split())
    try:
        b = bytes.fromhex(hx)
    except ValueError:
        return 0, p.stdout
    parts = b.split(b'\n')
    complete = parts[:-1]
    val = 0
    for line in complete:
        line = line.rstrip(b'\r')
        if line.isdigit():
            val = int(line)
    return val, b.decode('utf-8', 'replace')


def file_tail_ssh():
    p = ssh(['sh', '-c', 'if [ -s /root/seq.txt ]; then tail -n 5 /root/seq.txt; else echo MISSING; fi'], timeout=10)
    return p.stdout


def recovery_lines(logpath):
    pat = re.compile(r'recovery|recovering|orphan', re.I)
    out = [l for l in serial_lines(logpath) if pat.search(l)]
    return out[-5:]


def qemu_check(overlay):
    p = run(['qemu-img', 'check', str(overlay)], timeout=120, check=False)
    return p.stdout + p.stderr


def prepare():
    if PREP.exists():
        print('PREP_EXISTS', PREP, flush=True)
        return
    run(['qemu-img', 'create', '-f', 'qcow2', '-b', str(BASE), '-F', 'qcow2', str(PREP)], check=True)
    q, ss, block = start_qemu('prepare', PREP)
    try:
        wait_login(ss, BOOT_TIMEOUT)
        print('PREP_LOGIN', wait_ssh(90), flush=True)
        run(['scp', '-q', '-P', str(SSH_PORT), '-i', str(KEY), '-o', 'StrictHostKeyChecking=no',
             '-o', 'UserKnownHostsFile=/dev/null', str(ROOT/'fixtures'/'seq-writer.sh'),
             'root@127.0.0.1:/root/seq-writer.sh'], timeout=30, check=True)
        run(['scp', '-q', '-P', str(SSH_PORT), '-i', str(KEY), '-o', 'StrictHostKeyChecking=no',
             '-o', 'UserKnownHostsFile=/dev/null', str(ROOT/'fixtures'/'nosync-writer.sh'),
             'root@127.0.0.1:/root/nosync-writer.sh'], timeout=30, check=True)
        ssh(['chmod', '+x', '/root/seq-writer.sh', '/root/nosync-writer.sh'], timeout=10, check=True)
        ssh(['sync'], timeout=30, check=True)
        ssh(['sh', '-c', 'poweroff'], timeout=10, check=False)
        for _ in range(100):
            if q.poll() is not None: break
            time.sleep(1)
    finally:
        ss.close(); stop_qemu(q)
    print('PREPARED', PREP, flush=True)


def run_one(n, wait_s, cache=''):
    overlay = Path('/var/tmp/s15-run-%02d.qcow2' % n)
    if overlay.exists(): overlay.unlink()
    run(['qemu-img', 'create', '-f', 'qcow2', '-b', str(PREP), '-F', 'qcow2', str(overlay)], check=True)
    tag = 'run-%02d' % n
    q, ss, block = start_qemu(tag, overlay, cache)
    boot1 = None; cut_to_login = None; r = 0; nval = 0; err = None
    try:
        boot1 = wait_login(ss, BOOT_TIMEOUT)
        if not wait_ssh(90):
            raise RuntimeError('ssh not ready before run')
        # launch the frozen writer in the background, as root, with console on ttyS0
        cmd = 'nohup /root/seq-writer.sh /root/seq.txt /dev/ttyS0 >/root/seq-writer.log 2>&1 & echo $!'
        p = ssh(['sh', '-c', cmd], timeout=15)
        if p.returncode != 0:
            raise RuntimeError('writer launch failed: rc=%s stdout=%r stderr=%r' % (p.returncode, p.stdout, p.stderr))
        seen = ss.wait_for(b'SEQ-START', 30)
        if b'SEQ-START' not in seen:
            diag = ssh(['sh', '-c', 'ls -l /root/seq-writer.sh /root/seq.txt /dev/ttyS0 2>&1; echo ---; cat /root/seq-writer.log 2>&1; echo ---; ps -ef | grep -E "seq-writer|sleep" | grep -v grep; echo ---; dmesg | tail -5'], timeout=10)
            raise RuntimeError('SEQ-START not seen; ssh_out=%r ssh_err=%r diag=%r' % (p.stdout, p.stderr, diag.stdout + diag.stderr))
        start = time.time()
        time.sleep(wait_s)
        # KILL: only the QEMU process, no graceful path
        before = time.time()
        os.kill(q.pid, signal.SIGKILL)
        try:
            q.wait(timeout=10)
        except subprocess.TimeoutExpired:
            q.kill(); q.wait(timeout=5)
        after = time.time()
        time.sleep(0.5)
        r = last_synced(RAW / ('serial-%s.log' % tag))
        ss.close()
        # restart the SAME overlay, no qemu-img check before this
        q2, ss2, block2 = start_qemu(tag + '-restart', overlay, cache)
        try:
            cut_to_login = wait_login(ss2, BOOT_TIMEOUT)
            if not wait_ssh(90):
                raise RuntimeError('ssh not ready after restart')
            nval, _ = file_last_via_ssh()
            nval = max(0, nval)
            file_tail = file_tail_ssh()
        finally:
            ss2.close(); stop_qemu(q2)
        check = qemu_check(overlay)
        rec = {
            'run': n, 'wait_s': wait_s, 'cache': cache or 'default',
            'r': r, 'n': nval, 'delta': nval - r,
            'ok': r <= nval <= r + 10,
            'boot_to_login_s': round(boot1, 3) if boot1 is not None else None,
            'cut_to_login_s': round(cut_to_login, 3) if cut_to_login is not None else None,
            'kill_utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(before)),
            'kill_ms': int((after - before) * 1000),
            'serial_tail5': serial_lines(RAW / ('serial-%s.log' % tag))[-5:],
            'file_tail5': file_tail.splitlines()[-5:],
            'recovery': recovery_lines(RAW / ('serial-%s-restart.log' % tag)),
            'qemu_img_check': check.splitlines()[-8:],
            'block_info': block.splitlines()[-12:] if block else [],
            'error': None,
        }
    except Exception as e:
        ss.close()
        if 'q2' in locals():
            try: ss2.close()
            except Exception: pass
        stop_qemu(q)
        rec = {'run': n, 'wait_s': wait_s, 'cache': cache or 'default', 'r': r, 'n': None,
               'delta': None, 'ok': False, 'boot_to_login_s': boot1,
               'cut_to_login_s': cut_to_login, 'error': type(e).__name__ + ': ' + str(e)}
    with open(RAW / 'results.jsonl', 'a') as f:
        f.write(json.dumps(rec, ensure_ascii=False) + '\n')
    print('RESULT', json.dumps(rec, ensure_ascii=False), flush=True)
    return rec


def supplement(n, timeout=3.0):
    overlay = Path('/var/tmp/s15-supp-%d.qcow2' % n)
    if overlay.exists(): overlay.unlink()
    run(['qemu-img', 'create', '-f', 'qcow2', '-b', str(PREP), '-F', 'qcow2', str(overlay)], check=True)
    tag = 'supp-%d' % n
    q, ss, block = start_qemu(tag, overlay)
    last_serial = 0; last_file = 0
    try:
        wait_login(ss, BOOT_TIMEOUT)
        if not wait_ssh(90): raise RuntimeError('ssh not ready')
        ssh(['sh', '-c', 'nohup /root/nosync-writer.sh /root/nosync.txt /dev/ttyS0 >/dev/null 2>&1 & echo $!'], timeout=15)
        ss.wait_for(b'NOSYNC ', 30)
        time.sleep(timeout)
        before = time.time(); os.kill(q.pid, signal.SIGKILL)
        try: q.wait(timeout=10)
        except subprocess.TimeoutExpired: q.kill(); q.wait(timeout=5)
        after = time.time()
        last_serial = last_synced(RAW / ('serial-%s.log' % tag), 'NOSYNC')
        ss.close()
        q2, ss2, block2 = start_qemu(tag + '-restart', overlay)
        try:
            wait_login(ss2, BOOT_TIMEOUT); wait_ssh(90)
            p = ssh(['sh', '-c', 'if [ -s /root/nosync.txt ]; then tail -n 3 /root/nosync.txt; else echo MISSING; fi'], timeout=10)
            lines = [x for x in p.stdout.splitlines() if x.isdigit()]
            last_file = int(lines[-1]) if lines else 0
        finally:
            ss2.close(); stop_qemu(q2)
        rec={'supp':n,'last_serial':last_serial,'last_file':last_file,'lost':last_serial-last_file,
             'kill_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime(before)),
             'kill_ms':int((after-before)*1000)}
    except Exception as e:
        ss.close(); stop_qemu(q)
        rec={'supp':n,'error':type(e).__name__+': '+str(e)}
    with open(RAW/'supplement.jsonl','a') as f: f.write(json.dumps(rec,ensure_ascii=False)+'\n')
    print('SUPP',json.dumps(rec,ensure_ascii=False),flush=True)
    return rec


def setup_tools():
    subprocess.run(['sudo','-n','true'],check=True)
    if not Path('/usr/bin/qemu-img').exists() or not Path('/usr/bin/cloud-localds').exists() or not Path('/usr/bin/ssh').exists():
        subprocess.run(['sudo','apt-get','update'],check=True)
        subprocess.run(['sudo','env','DEBIAN_FRONTEND=noninteractive','apt-get','install','-y','--no-install-recommends',
                        'qemu-system-x86','qemu-utils','cloud-image-utils','curl','ca-certificates','openssh-client'],check=True)
    setup_image()


def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('--runs', default='')
    ap.add_argument('--supp', type=int, default=0)
    args=ap.parse_args()
    RAW.mkdir(parents=True, exist_ok=True)
    waits_path=RAW/'waits.json'
    if waits_path.exists():
        waits=json.loads(waits_path.read_text())
    else:
        rnd=random.SystemRandom(); waits=[rnd.choice(range(5,21)) for _ in range(20)]
        waits_path.write_text(json.dumps(waits,indent=2))
    print('WAITS',waits,flush=True)
    setup_tools(); prepare()
    existing={}
    rp=RAW/'results.jsonl'
    if rp.exists():
        for line in rp.read_text().splitlines():
            try:
                d=json.loads(line); existing[d.get('run')]=d
            except Exception: pass
    if args.supp:
        for i in range(1,args.supp+1):
            supplement(i)
        return
    selected=[]
    if args.runs:
        selected=[int(x) for x in args.runs.split(',') if x]
    else:
        selected=list(range(1,21))
    for n in selected:
        if n in existing and existing[n].get('ok'):
            print('SKIP',n,flush=True); continue
        run_one(n, waits[n-1])


if __name__=='__main__':
    main()
