#!/usr/bin/env python3
import json, re, subprocess
from pathlib import Path
HERE=Path(__file__).resolve().parent; OCR=HERE.parent/'bin/ocr'
def coll(s): return re.sub(r'[ \t]+',' ',s)
def lev(a,b):
 prev=list(range(len(b)+1))
 for i,x in enumerate(a,1):
  cur=[i]
  for j,y in enumerate(b,1): cur.append(min(prev[j]+1,cur[j-1]+1,prev[j-1]+(x!=y)))
  prev=cur
 return prev[-1]
def decode(p):
 raw=p.read_bytes(); rows=[]
 for r in range(25):
  chars=[]
  for c in range(80):
   b=raw[(r*80+c)*2] if (r*80+c)*2<len(raw) else 0
   chars.append(chr(b) if 32<=b<127 else ' ')
  rows.append(''.join(chars).rstrip())
 first=0
 while first<len(rows) and rows[first]=='': first+=1
 last=len(rows)-1
 while last>=first and rows[last]=='': last-=1
 return rows, rows[first:last+1], first
def truth(p):
 ls=p.read_text().splitlines();
 if ls and ls[0].startswith('# '): ls=ls[1:]
 return [x.rstrip() for x in ls]
def ocr(png):
 p=subprocess.run([str(OCR),'--image',str(png),'--level','accurate','--scale','1'],capture_output=True,text=True)
 if p.returncode: raise RuntimeError(p.stderr)
 d=json.loads(p.stdout); return [l['text'] for l in d['lines']], d
out=[]
for tag in ('mixed','ls','dmesg'):
 d=HERE/'artifacts'/tag
 full,decoded,lead=decode(d/'text.bin')
 t=truth(HERE/f'{tag}-truth.txt')
 direct_mis=[{'line':i+1,'truth':t[i] if i<len(t) else None,'decoded':decoded[i] if i<len(decoded) else None} for i in range(max(len(t),len(decoded))) if (t[i] if i<len(t) else None)!=(decoded[i] if i<len(decoded) else None)]
 ocrlines,doc=ocr(d/'screen.png')
 # treat trailing spaces as padding; both sides rstrip
 t2=[x.rstrip() for x in t]; o2=[x.rstrip() for x in ocrlines]
 ocmis=[{'line':i+1,'truth':t2[i] if i<len(t2) else None,'ocr':o2[i] if i<len(o2) else None} for i in range(max(len(t2),len(o2))) if (t2[i] if i<len(t2) else None)!=(o2[i] if i<len(o2) else None)]
 tr='\n'.join(t2); rec='\n'.join(o2)
 trc=coll(tr); recc=coll(rec)
 out.append({'tag':tag,'leading_blank_rows':lead,'decoded_lines':decoded,'truth_lines':t2,'direct_mismatches':direct_mis,
             'ocr_lines':o2,'ocr_mismatches':ocmis,
             'direct_cer_spaces':lev(tr, '\n'.join(decoded))/len(tr) if tr else None,
             'direct_cer_collapsed':lev(trc, coll('\n'.join(decoded)))/len(trc) if trc else None,
             'ocr_cer_spaces':lev(tr,rec)/len(tr) if tr else None,
             'ocr_cer_collapsed':lev(trc,recc)/len(trc) if trc else None,
             'ocr_elapsed_ms':doc['elapsed_ms'],'screen_size':[doc['width'],doc['height']]})
(HERE/'direct-vs-ocr.json').write_text(json.dumps(out,indent=2,ensure_ascii=False))
md=['# S8b text-buffer vs OCR','', '| tag | screen | direct leading blank | direct mismatches | direct CER spaces | direct CER collapsed | OCR mismatches | OCR CER spaces | OCR CER collapsed | OCR ms |','|---|---|---|---|---|---|---|---|---|---|']
for x in out:
 md.append(f"| {x['tag']} | {x['screen_size'][0]}x{x['screen_size'][1]} | {x['leading_blank_rows']} | {len(x['direct_mismatches'])} | {x['direct_cer_spaces']:.3f} | {x['direct_cer_collapsed']:.3f} | {len(x['ocr_mismatches'])} | {x['ocr_cer_spaces']:.3f} | {x['ocr_cer_collapsed']:.3f} | {x['ocr_elapsed_ms']} |")
(HERE/'direct-vs-ocr.md').write_text('\n'.join(md)+'\n')
print('\n'.join(md))
