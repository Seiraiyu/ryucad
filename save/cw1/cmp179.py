import re,glob,collections
def L(v,d='/tmp/scr-2353/save/a13'):
    r={}
    for f in glob.glob(f'{d}/{v}-*'):
        for l in open(f,errors='replace'):
            m=re.match(r'H A(\d+ [SIU]) (refused|f\d+ [0-9a-f]{16})\n$',l)
            if m: r['A'+m[1]]=m[2]
    return r
C,D=L('C'),L('D'); K=C.keys()&D.keys(); mk=set(open('/tmp/scr-2353/save/j2/aim.keys').read().split('\n'))-{''}
w=[k for k in K if C[k]!=D[k]]
print(len(K),len(w),'refused on C',sum(C[k]=='refused' for k in K))
print('main changed among K',len(mk&K),'both',len(mk&set(w)),'only 0.13',len(set(w)-mk),'only main',len((mk&K)-set(w)))
print('of only-main: C refused already',sum(C[k]=='refused' for k in (mk&K)-set(w)))
print(sorted(set(w)-mk,key=lambda k:int(k[1:].split()[0])))
