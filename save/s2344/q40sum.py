import glob,re,sys
from collections import Counter
W={'r0.01h0.05x0.3o':[-25,-30,-35],'r0.01h0.05x0.8o':[-25,-30,-35,-40,-45,-50],'r0.01h0.1x0.3o':list(range(-20,-56,-5)),'r0.01h0.1x0.8o':list(range(-20,-96,-5)),'r0.05h0.1x0.3o':[-20]}
R={}
for v in ('v0135','v0136'):
    d=f'/tmp/s2344/q40-{v}/'; st={}; k={}
    wins=glob.glob(d+'win-*.log'); assert len(wins)==5,wins
    ok=all('test result: ok' in open(f,errors='replace').read() for f in glob.glob(d+'*.log') if not f.endswith('b.log'))
    for f in wins:
        for l in open(f,errors='replace'):
            if l.startswith('LIST Unite'): p=l.split(); st[p[-1]]=' '.join(p[2:-1])
    for f in glob.glob(d+'corner-*.log'):
        for l in open(f,errors='replace'):
            if l.startswith('CASE Unite'): p=l.split(); k[p[2]]=p[4]
    n=0
    for c,es in W.items():
        for e in es:
            x=f'{c}e{e}'; assert x in k,x; n+=1; R.setdefault(x,{})[v]=(st.get(x,'right'),k[x])
    for f in sorted(glob.glob(d+'rv-*.log')):
        for l in open(f,errors='replace'):
            if l.startswith('RV') and ' uni ' in l: 
                if l.startswith('RVK'): R.setdefault(l.split()[1],{})[v+'k']=1
                elif l.startswith('RV '): R.setdefault(l.split()[1],{})[v]=(l.split('|')[1].strip()[:60],'')
    print(v,'logs ok',ok,'sweep cases',n); print([l.strip()[:330] for l in open(d+'pose.log',errors='replace') if ' 3457 ' in l])
for x,d in R.items(): print(x,d)
print(Counter((str(d.get('v0135')) if 'e-' not in x else d['v0135'],str(d.get('v0136')) if 'e-' not in x else d['v0136']) for x,d in R.items()))
