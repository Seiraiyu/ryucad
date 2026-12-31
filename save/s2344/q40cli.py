import os,sys,math
os.environ.setdefault('OLD',sys.argv[1]); os.environ.setdefault('NEW',sys.argv[1]); os.environ['OUT']='/tmp/s2344/v0135'
sys.path.insert(0,'/tmp/s2344'); import gridlib as g
C=[]
def add(name,r,h,size,at,e): C.append((name,dict(r=r,h=h,w=size[0],wy=size[1],hz=size[2],d=at[0],y=at[1],z0=round(at[2]+e*1e-6,9),turn=0,op='union'))); C[-1][1]['I']=g.inter(C[-1][1])
def rng(a,b): return range(a,b-1,-5)
for e in rng(-25,-35): add(f'A{e}',10,50,(3,1,14),(3,-.35,21),e)
for e in rng(-25,-50): add(f'B{e}',10,50,(2.8,.8,4),(8,-.16,6),e)
for e in rng(-20,-55): add(f'C{e}',10,100,(3,1,28),(3,-.35,42),e)
for e in rng(-20,-95): add(f'D{e}',10,100,(2.8,.8,8),(8,-.16,12),e)
add('E-20',50,100,(3,1,28),(15,-.35,42),-20)
add('near101',10,20,(2.1,4.4,2),(5,-.88,8),-20)
add('steep1',10,100,(3,1,28),(3,-.35,42),-20)
add('steep2',10,100,(2.8,.8,8),(8,-.16,12),-50)
add('steep10',50,1000,(22.65616766782546,11.198780107916521,280),(15,-2.2397560215833045,420),-98.08)
add('steep71',50,500,(8.521442957028582,6.6660069441378455,85),(-1.0214429570285823,-2.3331024304482457,340),-54.75)
add('steep101',10,100,(1.839462264911077,.3229440448382838,45),(5,-.11303041569339932,5),-20.7)
if __name__=='__main__':
    print(len(C),'cases'); seen=set()
    import json,subprocess
    raw=[]
    def judge(c,rb,ms):
        s=g_j(c,rb,ms); v=None
        if 'result' in ms:
            m=json.dumps(ms['result']); v=m[:160]
        return s,v
    g_j=g.judge; g.judge=judge
    i,k=int(sys.argv[2]),int(sys.argv[3]); C=C[i::k]
    for n,c in C: print(n,*g.run(sys.argv[1],[c])[0],flush=True)
