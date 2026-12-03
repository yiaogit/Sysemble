import json, orchestrate as o
A=json.load(open('/tmp/s7/raw/group-A.json'))
rest=[]
# B
rest.append(o.group('B',4096,'s7-val',4096,2048))
# prepare val2
o.up('s7-val2',o.repo_for('s7-val2'),2048); o.install_qemu('s7-val2'); o.down('s7-val2')
# C
rest.append(o.group('C',4096,'s7-val2',2048,1024))
# D
rest.append(o.group('D',0,'s7-val',4096,2048))
# prepare workspace qemu for E
o.up('s7-ws',o.repo_for('s7-ws'),4096); o.install_qemu('s7-ws'); o.down('s7-ws')
# E
rest.append(o.group('E',4096,None,0,2048))
json.dump({'baseline':json.load(open('/tmp/s7/raw/baseline-host.json')),'groups':[A]+rest},open('/tmp/s7/results.json','w'),indent=2,ensure_ascii=False)
print('DONE')
