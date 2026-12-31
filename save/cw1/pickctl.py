import os,random,collections
K=os.path.expanduser('~/s2344-keep/'); exec(open(K+'cmp179.py').read().split("print(len(K)")[0]) if False else None
src=open(K+'cmp179.py').read().split("print(len(K)")[0]; g={}; exec(src,g); C,D,w=g['C'],g['D'],g['w']
same=sorted(k for k in C.keys()&D.keys() if C[k]==D[k]!='refused')
bad={k.split()[0] for k in w}; rnd=random.Random(2544).sample(same,100)
sib=sorted(k for k in same if k.split()[0] in bad)   # rows the pick leaves alone in the 90 layouts it changes
open(K+'ctl.random','w').write('\n'.join(rnd)+'\n'); open(K+'ctl.sibling','w').write('\n'.join(sib)+'\n')
al=sorted(set(rnd)|set(sib)); random.Random(1).shuffle(al); open(K+'ctl','w').write('\n'.join(al)+'\n')
s=sorted({int(k[1:].split()[0]) for k in al}); random.Random(2).shuffle(s)
for i in range(4): open(K+f'ctl-{i}','w').write('\n'.join(map(str,s[i::4]))+'\n')
print(len(same),'same built;',len(rnd),'random',dict(collections.Counter(k[-1] for k in rnd)),len(sib),'siblings',dict(collections.Counter(k[-1] for k in sib)),len(al),'rows')
