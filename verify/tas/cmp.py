import sys, re
def load_gb(p):
    d={}
    for L in open(p):
        f=L.split()
        d[int(f[0])]=(f[3],f[4],f[5])   # map= y= x=
    return d
def load_sb(p):
    d={}
    for L in open(p):
        f=L.split()
        hw=int(f[1].split('=')[1])
        d[hw]=(f[2],f[3],f[4])
    return d
g=load_gb(sys.argv[1]); s=load_sb(sys.argv[2])
best=None
for off in range(-40,41):
    n=0
    for hw in sorted(s):
        k=hw+off
        if k in g and g[k]==s[hw]: n+=1
        elif k in g: break
    if best is None or n>best[1]: best=(off,n)
off,n=best
print("best offset", off, "agreeing frames until first mismatch:", n)
for hw in sorted(s):
    k=hw+off
    if k in g and g[k]!=s[hw]:
        print("first mismatch at sb hw=%d (gb frame %d): gb=%s sb=%s"%(hw,k,g[k],s[hw])); break
