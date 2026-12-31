# cmp.py <judged N> <judged M>: my turning verdicts, row for row, against theirs.tsv; writes mine.tsv
import sys,os,glob,collections
W=os.path.expanduser('~/s2344-keep/final/want/')
def mine(v,judged):
    own,whole,mark=collections.defaultdict(str),collections.defaultdict(str),{}
    edges=collections.defaultdict(list)
    for l in open(judged):
        if l.startswith('EDGE '):
            w=l.split(); edges[(w[1],w[2])].append((w[3],w[6],l.strip()))
    rows={}
    for f in glob.glob(W+f'rows-{v}/*'):
        last=None
        for l in open(f,errors='replace'):
            if l.startswith('WT '): w=l.split(); last=(w[1],w[2],w[3])
            elif l.startswith('H ') and last:
                w=l.split(); k=' '.join(w[1:-2] if w[-1]!='refused' else w[1:-1])
                k=k.split(' ',1)[1] if k.startswith('b') else k
                e=edges[last[:2]]; s={x[1] for x in e}
                rows[k]=('refused' if w[-1]=='refused' else 'FLAWED' if 'BACK' in s else 'END' if 'END' in s else 'right',last[1],e); last=None
    return rows
A,B=mine('N',sys.argv[1]),mine('M',sys.argv[2]); c=collections.Counter(); diff=[]; o=open(W+'mine.tsv','w'); o.write('# set\tlayout and op\t#2696\tpick\tinput hash\n'); n=0
for l in open(W+'theirs.tsv'):
    if l[0]=='#': continue
    f=l.rstrip('\n').split('\t'); k=f[1]; n+=1
    for v,R,t in (('N',A,f[3]),('M',B,f[5])):
        t=t.split(':')[1]; m=R.get(k,('missing','',[])); c[(v,t,m[0])]+=1
        if m[0]!=t: diff.append((v,k,t,m[0],[x[2] for x in m[2]]))
    a=A.get(k,('missing','')); b=B.get(k,('missing','')); o.write('\t'.join([f[0],k,a[0],b[0],a[1]])+'\n')
print(n,'rows; (kernel, theirs, mine): count'); [print('  ',k,x) for k,x in sorted(c.items())]
for d in diff[:40]: print(*d[:4]); [print('     ',x) for x in d[4][:4]]
