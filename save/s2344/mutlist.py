import glob,re,collections
R={}
for f in glob.glob('/tmp/s2344/mut/*-*.txt'):
    m,t=re.match(r'.*/(panic|empty|uncut)-(.*)\.txt',f).groups()
    for l in open(f):
        x=re.match(r'test (\S+)(?: - should panic)? \.\.\. (\S+)',l)
        if x: R.setdefault((t,x[1]),{})[m]=x[2]
b=[k for k,v in R.items() if v.get('panic')=='FAILED']
print(len(R),'tests;',len(b),'get a body from the public boolean')
for m in ('empty','uncut'):
    p=sorted(k for k in b if R[k].get(m)=='ok'); print('\npass on',m,len(p))
    for t,n in p: print('  ',t,n)
print('incomplete',[ (k,sorted(v)) for k,v in R.items() if len(v)<3][:20])
