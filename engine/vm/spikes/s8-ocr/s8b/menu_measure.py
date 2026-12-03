#!/usr/bin/env python3
import json, subprocess, statistics, re
from pathlib import Path
HERE=Path(__file__).resolve().parent
ROOT=HERE.parent
OCR=ROOT/'bin/ocr'
if not OCR.exists():
    subprocess.run(['swiftc','-O','-module-cache-path',str(ROOT/'.module-cache'),str(ROOT/'ocr.swift'),'-o',str(OCR)],check=True)
OUT=HERE/'menu-ocr'; OUT.mkdir(exist_ok=True)
IMAGES=[('menu-bios',HERE/'artifacts/menu-bios/screen.png',HERE/'menu-bios-truth.txt'),
        ('menu-uefi',HERE/'artifacts/menu-uefi/screen.png',HERE/'menu-uefi-truth.txt')]
CONDS=[]
for level in ('accurate','fast'):
 for scale,smooth in ((1,0),(2,0),(2,1)):
  for invert in (0,1):
   for lang in (0,1):
    name=f'{level}-s{scale}' + ('s' if smooth else ('n' if scale==2 else '')) + f'-{"invert" if invert else "orig"}-lang{lang}'
    CONDS.append({'name':name,'level':level,'scale':scale,'smooth':smooth,'invert':invert,'lang':lang})
def coll(s): return re.sub(r'[ \t]+',' ',s)
def hitlevel(lines, needle):
 n=coll(needle)
 return any(n in coll(x) for x in lines)
def run(img,cond):
 a=[str(OCR),'--image',str(img),'--level',cond['level'],'--scale',str(cond['scale'])]
 if cond['smooth']: a.append('--smooth')
 if cond['invert']: a.append('--invert')
 if cond['lang']: a.append('--language-correction')
 p=subprocess.run(a,capture_output=True,text=True)
 if p.returncode!=0: raise RuntimeError(p.stderr)
 return json.loads(p.stdout)
def truth(path):
 ls=Path(path).read_text().splitlines()
 return ls[1:] if ls and ls[0].startswith('# ') else ls
phr=[]
for line in (HERE/'menu-phrases.tsv').read_text().splitlines():
 if not line.strip() or line.startswith('#'): continue
 cls,kind,p=line.split('|')[:3]; phr.append((kind,p))
summary={'conditions':CONDS,'images':{}}
md=['# S8b BIOS/UEFI menu OCR','', 'Condition names as in first-round table. Each condition: one discarded warm-up + 5 timed runs; `cold` is the warm-up.','']
for tag,img,tpath in IMAGES:
 t=truth(tpath); summary['images'][tag]={'truth':t,'conditions':{}}
 md.append(f'## {tag}'); md.append('| condition | title lines complete | phrases | false positives | CER collapsed | median ms | cold ms | stable |')
 md.append('|---|---|---|---|---|---|---|---|')
 for c in CONDS:
  docs=[]; times=[]; warm=None
  for n in range(6):
   d=run(img,c); docs.append(d)
   if n==0: warm=d['elapsed_ms']
   else: times.append(d['elapsed_ms'])
  if len(docs)<6: raise RuntimeError('runs')
  lines0=[x['text'] for x in docs[1]['lines']]
  title_hits=sum(1 for x in t if hitlevel(lines0,x))
  pos=[p for k,p in phr if k=='pos' and hitlevel(t,p)]
  hits=sum(1 for p in pos if hitlevel(lines0,p))
  neg=[p for k,p in phr if k=='neg']
  fp=sum(1 for p in neg if hitlevel(lines0,p))
  # CER collapsed (join lines)
  tr=coll('\n'.join(t)); rec=coll('\n'.join(lines0))
  def lev(a,b):
   prev=list(range(len(b)+1))
   for i,x in enumerate(a,1):
    cur=[i]
    for j,y in enumerate(b,1): cur.append(min(prev[j]+1,cur[j-1]+1,prev[j-1]+(x!=y)))
    prev=cur
   return prev[-1]
  cer=lev(tr,rec)/len(tr) if tr else None
  stable=len({json.dumps(x['lines'],sort_keys=True) for x in docs[1:]})==1
  (OUT/f'{tag}__{c["name"]}.json').write_text(json.dumps(docs[1],indent=2))
  med=statistics.median(times)
  summary['images'][tag]['conditions'][c['name']]={'title_hits':title_hits,'title_total':len(t),'phrase_hits':hits,'phrase_applicable':len(pos),'false_positive':fp,'cer_collapsed':cer,'median_ms':med,'cold_ms':warm,'stable':stable}
  md.append(f'| {c["name"]} | {title_hits}/{len(t)} | {hits}/{len(pos)} | {fp} | {cer:.3f} | {med:.0f} | {warm} | {stable} |')
 md.append('')
Path(HERE/'menu-summary.json').write_text(json.dumps(summary,indent=2))
(HERE/'menu-results.md').write_text('\n'.join(md)+'\n')
print('wrote menu-summary.json/menu-results.md')
