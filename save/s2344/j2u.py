# first pass, with the second pass's verdict where a row was asked again
import re,glob,collections,sys
O='/tmp/s2344/j2/'; R={}
for d in ('out','two','three'):
    for f in glob.glob(O+d+'/[BN]J-*'):
        v,k=re.match(r'(.)J-(\w+)\.k',f.split('/')[-1]).groups()
        for l in open(f,errors='replace'):
            if 'panick' in l: print('PANIC',f,l[:200]); continue
            m=re.match(r'J2 (.*?) \| (.*)',l) if k!='sw' else re.match(r'J2 (RVC .*? / (?:alone|both|other way)) \| (.*)',l)
            if m: R[v,k,m[1]]=m[2]
S={'refused':'refused'}
look=[]
for k in ['aim','rt','mt','sph','sw']:
    c=collections.Counter()
    for key in open(O+k+'.keys').read().split('\n'):
        if key:
            t=tuple(R[v,k,key].split()[0] for v in 'BN'); c[t]+=1
            if any(x not in('refused','RIGHT','WRONG') for x in t) or t[1]=='WRONG' or (t[0]=='RIGHT' and t[1]=='refused'): look.append((k,key,t))
    print('==',k); [print('  ',n,'main',a,'-> new',b) for (a,b),n in sorted(c.items(),key=lambda z:-z[1])]
print(len(look)); s=collections.Counter()
for k,key,t in look:
    s[k,t]+=1
    if s[k,t]<=int(sys.argv[1]): print(k,key,t,'\n    B',R['B',k,key][:290],'\n    N',R['N',k,key][:290])
for q in ('A4553 I','A4553 S','A14218 U','A14597 U'): print(q,R['N','aim',q][:250]) if ('N','aim',q) in R else 0
