import glob,collections,sys
R={}
for f in glob.glob((sys.argv[2] if len(sys.argv)>2 else 'c4')+'/*'):
    w=f.split('/')[1][0]
    for l in open(f):
        if l.startswith('RES '):
            t=l.split(); k=' '.join(t[1:-3]) if t[-1]!='-' else ' '.join(t[1:-2]); 
            rest=l.rstrip().split(' ')
            # RES name... op result faces hash
            i=next(j for j,x in enumerate(rest) if x in 'SIU' and len(x)==1 and rest[j-1].startswith('part'))
            R.setdefault(' '.join(rest[1:i+1]),{})[w]=(rest[i+1],' '.join(rest[i+2:]))
c=collections.Counter(); bad=[]
for k,v in R.items():
    if len(v)<2: continue
    m,p=v['M'],v['P']; same= 'same' if m[1]==p[1] else 'diff'
    c[(m[0],p[0],same)]+=1
    if m[0]=='ok' and (p[0]!='ok' or same=='diff') or p[0] in('WRONG','F'): bad.append((k,m,p))
for k,v in sorted(c.items()): print(v,k)
for b in bad[:25]: print(b)
if len(sys.argv)>1:
    out=set()
    for k,v in R.items():
        if len(v)==2 and v['M']!=v['P']:
            out.add(k); t=k.split(' ')
            i=next(j for j,x in enumerate(t) if x.startswith('d') and x[1:].lstrip('-').isdigit()); t[i]='d100'; out.add(' '.join(t))
    open(sys.argv[1],'w').write('\n'.join(sorted(out))+'\n'); print('listed',len(out))
