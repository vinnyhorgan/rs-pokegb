import sys
# movie frames 2735..2863 press R R U R R U U U U -- score the step deltas,
# which does not depend on guessing the starting tile.
WANT=[(0,1),(0,1),(-1,0),(0,1),(0,1),(-1,0),(-1,0),(-1,0),(-1,0)]
got=[]
for l in open(sys.argv[2]):
    p=l.split()
    if len(p)<10: continue
    d=dict(kv.split('=',1) for kv in p[2:] if '=' in kv)
    if d['map']!='38': continue
    yx=(int(d['y']),int(d['x']))
    if not got or got[-1]!=yx: got.append(yx)
deltas=[(b[0]-a[0],b[1]-a[1]) for a,b in zip(got,got[1:])]
n=0
for a,b in zip(WANT,deltas):
    if a!=b: break
    n+=1
print("%+5s match=%d steps=%d %s"%(sys.argv[1],n,len(deltas),deltas[:6]))
