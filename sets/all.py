# every set at once: A -> B. Prints counts per set and op, and writes the changed results to diff-<A><B>.txt
import re,glob,collections,sys,os
A,B=sys.argv[1:3]; d=sys.argv[3] if len(sys.argv)>3 else 'out2'
def norm(s):
    if s.strip()=='refused': return ('refused','')
    s=re.sub(r' ms [\d.]+','',s).strip()
    r=re.search(r'refused|ERR|Uncertain|InvalidBoolean|NonManifold|Unsupported|^E|^err|^x|^NM\b|^U\b|^n$|^u$|^[A-Z][a-z]+ 0$',s)
    return ('refused','') if r else ('built',s)
def parse(st,l):
    l=l.replace('test ord ... ','')
    if l.startswith(('RND ','CASE ')):
        w=l.split(' ')
        if w[0]=='RND': yield 'RND '+w[1],' '.join(w[2:])
        else: yield ' '.join(w[:3]),' '.join(w[4:])
    elif l.startswith('MB '): w=l.split(' ',2); yield ' '.join(w[:2]),w[2]
    elif l.startswith('ORD ') and ' = ' in l: k,v=l.split(' = ',1); yield k,v
    elif re.match(r'T\d+(k\d)? ',l) or re.match(r'MT\d+ ',l):
        h=l.split(' | ')[0]; k=' '.join(re.match(r'\S+( n\d k\d)?',h)[0].split())
        for m in re.finditer(r' ([SIU]):(.*?)(?= [SIU]:|$)',h): yield k+' '+m[1],m[2]
    elif l.startswith('RV ') and ' | ' in l: k,v=l.split(' | ',1); yield k,v
    elif l.startswith('RVC '):
        w=l.split(' | ')
        for x in w[1:]:
            n=re.match(r'(alone|big|both|other way) (.*)',x)
            if n: yield w[0]+' / '+n[1],n[2]
    elif l.startswith('P ') and st=='zt8':
        h,g=l.split(' | ',1); w=h.split()
        for i,o in enumerate('SIU'): yield 'P '+w[1]+' '+g+' '+o,w[2+i]+' '+(w[5+i] if len(w)>5+i else '')
    elif l.startswith('L2 '): w=l.split(' '); m=re.search(r' (b\d+ d\S+nm)',l); yield ' '.join(w[:2])+(m[0] if m else ''),re.sub(r' b\d+ d\S+','',' '.join(w[2:]))
    elif l.startswith('RES '):
        w=l.split(' '); i=next((j for j,x in enumerate(w) if x in list('SIU') and w[j-1].startswith('part')),None)
        if i: yield ' '.join(w[1:i+1]),' '.join(w[i+1:i+2]+w[i+3:])
    elif re.match(r'H (b\d )?[AL]\d+ [SIU] ',l): m=re.match(r'H (.*? [SIU]) (.*)',l); yield m[1],m[2]
    elif 'panick' in l: yield 'PANIC '+l[:80],l
def read(v):
    R={}
    for f in glob.glob(d+'/out-*/**',recursive=True):
        if not os.path.isfile(f): continue
        if os.path.basename(os.path.dirname(f))=='tb': continue
        n=os.path.basename(f); par=os.path.basename(os.path.dirname(f))
        m=re.match(r'([BLOPQNM])(nr|nw|mt|cc)-',n)
        if m: st,w={'nr':'near','nw':'win','mt':'round','cc':'corner'}[m[2]],m[1]
        elif par in('ord','sph'): st,w=par,n[0]
        else:
            m=re.match(r'(hs-\w+|zt8|mt|sw|rvl|rt|ty|h2|aim|box)-([BLOPQNM])\b',n)
            if not m: R.setdefault('unread '+n[:4],{}); continue
            st,w=m[1],m[2]
        if w!=v: continue
        for l in open(f,errors='replace'):
            for k,r in parse(st,l.rstrip('\n')): R.setdefault(st,{})[k]=norm(r)
    return R
a,b=read(A),read(B); out=open(f'diff-{A}{B}.txt','w'); T=collections.OrderedDict()
print(f'{"set":10} {"compared":>9} {"same":>8} {"built->refused":>15} {"refused->built":>15} {"built, other":>13}  only {A} only {B}')
for s in sorted(set(a)|set(b)):
    x,y=a.get(s,{}),b.get(s,{}); c=collections.Counter(); ks=x.keys()&y.keys()
    for k in sorted(ks):
        t='same' if x[k]==y[k] else x[k][0]+'->'+y[k][0]; c[t]+=1
        if t!='same': out.write(f'{s}\t{t}\t{k}\t{x[k][1]}\t{y[k][1]}\n')
    print(f'{s:10} {len(ks):9} {c["same"]:8} {c["built->refused"]:15} {c["refused->built"]:15} {c["built->built"]:13}  {len(x)-len(ks)} {len(y)-len(ks)}')
