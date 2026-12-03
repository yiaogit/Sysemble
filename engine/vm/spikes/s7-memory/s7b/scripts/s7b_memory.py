#!/usr/bin/env python3
import json, os, re, subprocess, time, statistics, datetime
from pathlib import Path
ROOT=Path('/Users/yiao/Documents/linux软件设计框架/sysemble'); CLI=ROOT/'target/debug/sysemble'
HOME=Path('/tmp/s7/home'); OUT=Path('/tmp/s7/s7b'); OUT.mkdir(parents=True,exist_ok=True); RAW=OUT/'raw'; RAW.mkdir(exist_ok=True)
ENV={**os.environ,'SYSEMBLE_HOME':str(HOME),'SYSEMBLE_NO_AUTOSTART':'1','SYSEMBLE_SESSION':'s7'}
def utc(): return datetime.datetime.now(datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')
def run(args,timeout=1200):
    return subprocess.run(args,capture_output=True,text=True,env=ENV,timeout=timeout)
def cli(args,timeout=1200):
    return run([str(CLI)]+args,timeout)
def vpids():
    p=run(['pgrep','-f','com.apple.Virtualization.VirtualMachine'],timeout=20)
    return [int(x) for x in p.stdout.split() if x.strip().isdigit()]
def up(name,memory):
    repo={'s7-ws':'/tmp/s7/repo-ws','s7-val':'/tmp/s7/repo-val4','s7-val2':'/tmp/s7/repo-val2','s7-val3':'/tmp/s7/repo-val3'}[name]
    path=Path(repo)/'env.yaml'; path.write_text(f'apiVersion: sysemble/env/v1\nname: {name}\nrepo:\n  path: .\nresources:\n  cpus: 2\n  memory_mb: {memory}\n')
    before=vpids(); p=cli(['env','up','--name',name,'--repo',repo,'--file',str(path),'--wait=300','--json'],400)
    (RAW/f'up-{name}-{memory}.json').write_text(p.stdout+p.stderr)
    after=vpids(); new=[x for x in after if x not in before]
    if p.returncode!=0: raise RuntimeError(f'up {name}: {p.returncode} {p.stdout} {p.stderr}')
    return new,before,after
def down(name):
    cli(['env','down',name],120)
def record(name):
    p=HOME/f'workspaces/{name}/workspace.json'
    return json.loads(p.read_text()) if p.exists() else None
def metric():
    u=utc()
    swap=run(['sysctl','vm.swapusage'],10).stdout.strip()
    level=run(['sysctl','-n','kern.memorystatus_vm_pressure_level'],10).stdout.strip()
    mp=run(['memory_pressure'],10).stdout
    m=re.search(r'free percentage:\s*(\d+)%',mp)
    vm=run(['vm_stat'],10).stdout
    def num(key):
        m=re.search(r'^'+re.escape(key)+r':\s+(\d+)\.',vm,re.M); return int(m.group(1)) if m else None
    vals={'time_utc':u,'swap':swap,'level':level,'free_pct':int(m.group(1)) if m else None,
          'vm_stat':vm,'vm_stat_values':{'Pageouts':num('Pageouts'),'Swapins':num('Swapins'),'Swapouts':num('Swapouts'),'compressor':num('Pages occupied by compressor')}}
    return vals
def footprint(pid):
    jf=RAW/f'footprint-{pid}.json'; fp=run(['footprint','-p',str(pid),'-j',str(jf)],30)
    val=None
    try:
        data=json.loads(jf.read_text()); val=sum(int(p.get('footprint',0)) for p in data.get('processes',[]))
    except Exception: pass
    try:
        ps=run(['ps','-o','rss=','-p',str(pid)],10)
        psout={'ps_stdout':ps.stdout.strip(),'ps_stderr':ps.stderr.strip(),'ps_rc':ps.returncode}
    except Exception as e:
        psout={'ps_stdout':'','ps_stderr':f'{type(e).__name__}: {e}','ps_rc':None}
    return {'pid':pid,'footprint_bytes':val,'footprint_stdout':fp.stdout[-500:],'footprint_stderr':fp.stderr[-500:],
            **psout}
def driver(name,memory,tag):
    p=cli(['env','exec',name,'--timeout','330','--','python3','/work/qemu/driver.py','--memory',str(memory),'--timing-only','--tag',tag],400)
    (RAW/f'boot-{tag}.log').write_text(p.stdout+p.stderr)
    for line in reversed(p.stdout.splitlines()):
        if line.startswith('{'):
            try: return json.loads(line)
            except Exception: pass
    return {'error':f'driver failed rc={p.returncode}','stdout':p.stdout[-2000:],'stderr':p.stderr[-2000:]}
def short(name,n=30):
    vals=[]
    for _ in range(n):
        p=cli(['env','exec',name,'--timeout','20','--json','--','true'],60)
        try: d=json.loads(p.stdout.strip().splitlines()[-1]).get('data',{}).get('duration_ms')
        except Exception: d=None
        if isinstance(d,(int,float)): vals.append(d)
    return {'values':vals,'median':statistics.median(vals) if vals else None,'n':len(vals)}
def start_load(name):
    script='end=$(( $(date +%s)+900 )); i=0; while [ $i -lt 4 ]; do ( while [ $(date +%s) -lt $end ]; do :; done ) & i=$((i+1)); done; wait'
    p=cli(['env','exec',name,'--detach','--','sh','-c',script],30)
    try: return json.loads(p.stdout.strip().splitlines()[-1])['result']['job']
    except Exception: return None
def cancel(job):
    if job: cli(['job','cancel',job],30)
def main():
    specs=[('C1',4096,'s7-val2',2048,1024),('F',4096,'s7-val2',2048,2048),('G',4096,'s7-val3',3072,2048),('B-load',4096,'s7-val',4096,2048),('C2',4096,'s7-val2',2048,1024)]
    result=[]
    for letter,ws,val,valmem,test in specs:
        print('GROUP',letter,flush=True); g={'letter':letter,'ws_mem':ws,'val':val,'val_mem':valmem,'test_mem':test,'start_utc':utc()}
        new_ws,bws,aws=up('s7-ws',ws) if ws else ([],[],[])
        new_val,bval,aval=up(val,valmem)
        time.sleep(2)
        g['up_footprint']={'ws':{'new_pids':new_ws,'before':bws,'after':aws,'measures':[footprint(x) for x in new_ws]},
                           'val':{'new_pids':new_val,'before':bval,'after':aval,'measures':[footprint(x) for x in new_val]}}
        g['before']=metric()
        g['guest_free_before']=cli(['env','exec',val,'--timeout','30','--','free','-m'],60).stdout
        job=start_load('s7-ws') if letter=='B-load' else None
        boots=[]
        for i in (1,2,3):
            b=driver(val,test,f'{letter.lower()}-{i}'); boots.append(b); print(letter,i,b.get('boot_seconds',b.get('error')),flush=True)
        g['boots']=boots
        g['after_boot_footprint']=[footprint(x) for x in new_ws+new_val]
        g['after']=metric()
        g['guest_free_after']=cli(['env','exec',val,'--timeout','30','--','free','-m'],60).stdout
        dmesg=cli(['env','exec',val,'--timeout','60','--','sh','-c','sudo dmesg | grep -iE "out of memory|oom|killed process|invoked oom" | tail -20 || true'],90).stdout
        g['oom_dmesg']=dmesg
        g['short']=short('s7-ws')
        if job: cancel(job)
        g['end_utc']=utc()
        down('s7-ws'); down(val)
        result.append(g); (OUT/'s7b.json').write_text(json.dumps(result,indent=2,ensure_ascii=False))
        if letter!='C2': time.sleep(60)
    print('DONE')
if __name__=='__main__': main()
