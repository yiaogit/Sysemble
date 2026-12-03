#!/usr/bin/env python3
import json, os, re, shutil, subprocess, sys, time, statistics
from pathlib import Path
ROOT=Path('/Users/yiao/Documents/linux软件设计框架/sysemble')
CLI=ROOT/'target/debug/sysemble'
HOME=Path('/tmp/s7/home'); OUT=Path('/tmp/s7'); RAW=OUT/'raw'; FRAMES=OUT/'frames'
RAW.mkdir(parents=True,exist_ok=True); FRAMES.mkdir(parents=True,exist_ok=True)
ENV={**os.environ,'SYSEMBLE_HOME':str(HOME),'SYSEMBLE_NO_AUTOSTART':'1','SYSEMBLE_SESSION':'s7'}
def sh(args, timeout=1200):
    return subprocess.run(args, capture_output=True, text=True, env=ENV, timeout=timeout)
def cli(args, timeout=1200, check=False):
    p=sh([str(CLI)]+args, timeout)
    if check and p.returncode!=0: raise RuntimeError(f'cli {args} rc={p.returncode} {p.stderr} {p.stdout}')
    return p
def repo_for(name):
    return {'s7-val':'/tmp/s7/repo-val4','s7-val2':'/tmp/s7/repo-val2','s7-ws':'/tmp/s7/repo-ws'}[name]
def up(name, repo, memory):
    path=Path(repo)/'env.yaml'
    path.write_text(f'''apiVersion: sysemble/env/v1
name: {name}
repo:
  path: .
resources:
  cpus: 2
  memory_mb: {memory}
''')
    p=cli(['env','up','--name',name,'--repo',repo,'--file',str(path),'--wait=300','--json'], timeout=400)
    (RAW/f'up-{name}-{memory}.json').write_text(p.stdout+p.stderr)
    if p.returncode!=0: raise RuntimeError(f'up {name}: {p.returncode} {p.stdout} {p.stderr}')
def down(name):
    cli(['env','down',name], timeout=120)
def exec_cmd(name, argv, timeout=400):
    p=cli(['env','exec',name,'--timeout',str(timeout),'--']+argv, timeout=timeout+60)
    (RAW/f'exec-{name}-{int(time.time())}.log').write_text(p.stdout+p.stderr)
    return p
def exec_json(name, argv, timeout=120):
    p=cli(['env','exec',name,'--timeout',str(timeout),'--json','--']+argv, timeout=timeout+60)
    try: return json.loads(p.stdout.strip().splitlines()[-1])
    except Exception: return {'raw':p.stdout,'stderr':p.stderr,'rc':p.returncode}
def record(name):
    p=HOME/f'workspaces/{name}/workspace.json'
    if p.exists(): return json.loads(p.read_text())
    return None
def host_metrics(names):
    free=subprocess.run(['memory_pressure'],capture_output=True,text=True).stdout
    m=re.search(r'free percentage:\s*(\d+)%',free)
    sysctl=subprocess.run(['sysctl','-n','kern.memorystatus_vm_pressure_level','vm.swapusage','hw.memsize'],capture_output=True,text=True).stdout
    out={'memory_pressure_free_pct':int(m.group(1)) if m else None,'sysctl':sysctl.strip(),'vms':{}}
    for n in names:
        r=record(n)
        if not r or not r.get('helper'): out['vms'][n]=None; continue
        pid=r['helper']['pid']
        jf=RAW/f'footprint-{n}-{pid}.json'
        fp=subprocess.run(['footprint','-p',str(pid),'-j',str(jf)],capture_output=True,text=True)
        try:
            data=json.loads(jf.read_text()); footprint=sum(int(p.get('footprint',0)) for p in data.get('processes',[]))
        except Exception: footprint=None
        out['vms'][n]={'pid':pid,'footprint_bytes':footprint,'record':r}
    return out
def install_qemu(name):
    cmd=['sh','-c','sudo apt-get update && sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends qemu-system-x86 qemu-utils cloud-image-utils curl ca-certificates']
    p=exec_cmd(name,cmd,timeout=1200)
    (RAW/f'install-{name}.log').write_text(p.stdout+p.stderr)
    if p.returncode!=0: raise RuntimeError(f'install qemu {name} rc={p.returncode}')
    p=exec_cmd(name,['sh','-c','cloud-localds /var/tmp/s7-seed.iso /work/qemu/user-data /work/qemu/meta-data && qemu-system-x86_64 --version | head -1'],timeout=120)
    (RAW/f'seed-{name}.log').write_text(p.stdout+p.stderr)
    if p.returncode!=0: raise RuntimeError(f'seed {name} rc={p.returncode}')
def boot(name,memory,tag):
    p=exec_cmd(name,['python3','/work/qemu/driver.py','--memory',str(memory),'--tag',tag],timeout=320)
    txt=p.stdout.strip().splitlines()
    for line in reversed(txt):
        if line.startswith('{'):
            try: return json.loads(line)
            except Exception: pass
    raise RuntimeError(f'boot {tag} no json rc={p.returncode} stdout={p.stdout[-1000:]} stderr={p.stderr[-1000:]}')
def short_median(name,n=30):
    vals=[]; errors=0
    for _ in range(n):
        j=exec_json(name,['true'])
        d=j.get('data',{}).get('duration_ms')
        if isinstance(d,(int,float)): vals.append(float(d))
        else: errors+=1
    return {'n':n,'values':vals,'median_ms':statistics.median(vals) if vals else None,'errors':errors}
def start_load(name):
    script='end=$(( $(date +%s)+60 )); i=0; while [ $i -lt 4 ]; do ( while [ $(date +%s) -lt $end ]; do :; done ) & i=$((i+1)); done; wait'
    p=cli(['env','exec',name,'--detach','--','sh','-c',script],timeout=30)
    try: return json.loads(p.stdout)['result']['job']
    except Exception: return None
def copy_frames(name, tags, selected):
    key=HOME/f'workspaces/{name}/ssh/id_ed25519'; kh=HOME/f'workspaces/{name}/ssh/known_hosts'
    r=record(name); host=r.get('address') or r['ssh']['command'].rsplit('@',1)[1]
    for tag in selected:
        for kind in ['boot-menu','login','terminal-ls','terminal-dmesg','serial']:
            ext='log' if kind=='serial' else 'ppm'
            src=f'/var/tmp/s7-shots/{tag}-{kind}.{ext}'
            dst=FRAMES/f'{tag}-{kind}.{ext}'
            subprocess.run(['scp','-q','-i',str(key),'-o','BatchMode=yes','-o','StrictHostKeyChecking=yes','-o',f'UserKnownHostsFile={kh}',f'dev@{host}:{src}',str(dst)],timeout=120)
def group(letter, ws_mem, val_name, val_mem, test_mem):
    print(f'GROUP {letter} start',flush=True)
    active=[]
    if ws_mem:
        up('s7-ws',repo_for('s7-ws'),ws_mem); active.append('s7-ws')
    if val_name:
        up(val_name,repo_for(val_name),val_mem); active.append(val_name)
    time.sleep(2)
    metrics_start=host_metrics(active)
    target=val_name or 's7-ws'
    free_before=exec_json(target,['free','-m'])
    boots=[]
    for i in range(1,4):
        tag=f'{letter.lower()}-boot{i}'
        b=boot(target,test_mem,tag); boots.append(b); print(f'{letter} boot{i} {b["boot_seconds"]}s',flush=True)
    metrics_after=host_metrics(active)
    short=short_median('s7-ws') if ws_mem else {'median_ms':None,'n':0}
    load_short=None
    if ws_mem:
        job=start_load('s7-ws'); time.sleep(2)
        load_short=short_median('s7-ws')
        cli(['job','wait','--timeout','70',job or ''],timeout=90)
    g={'letter':letter,'ws_mem':ws_mem,'val':val_name,'val_mem':val_mem,'test_mem':test_mem,
       'host_before':metrics_start,'host_after':metrics_after,'free_before_qemu':free_before,
       'boots':boots,'short_idle':short,'short_load':load_short}
    (RAW/f'group-{letter}.json').write_text(json.dumps(g,indent=2,ensure_ascii=False))
    if letter=='A':
        copy_frames(target,None,['a-boot1','a-boot2'])
    for n in active: down(n)
    return g
def main():
    baseline=host_metrics([])
    (RAW/'baseline-host.json').write_text(json.dumps(baseline,indent=2,ensure_ascii=False))
    groups=[]
    for spec in [
        ('A',4096,'s7-val',4096,1024),
        ('B',4096,'s7-val',4096,2048),
        ('C',4096,'s7-val2',2048,1024),
        ('D',0,'s7-val',4096,2048),
        ('E',4096,None,0,2048),
    ]:
        letter,ws,val,valmem,test=spec
        # ensure target VM/workspace installed before first use
        if val and val not in ('s7-val',):
            # start it to install qemu, then stop; up() is idempotent if already stopped
            up(val,repo_for(val),valmem)
            install_qemu(val); down(val)
        if letter=='E':
            up('s7-ws',repo_for('s7-ws'),ws); install_qemu('s7-ws'); down('s7-ws')
        groups.append(group(*spec))
    (OUT/'results.json').write_text(json.dumps({'baseline':baseline,'groups':groups},indent=2,ensure_ascii=False))
if __name__=='__main__': main()
