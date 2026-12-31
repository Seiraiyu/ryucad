# pose B's box moved a little: outward along the sphere's radius through the box's middle, and inward; volumes against the integral of fix-2344's method are not here, so only: intersect less than the box, cut+intersect=sphere, join+intersect=sphere+box
import json,subprocess,sys,os,math,tempfile
X=sys.argv[1]; os.environ['RYUCAD_NO_DAEMON']='1'
R=.03584746616503467; S=(.002895433158304283,.0032331036508861373,.0016910196653428706)
O=(-.021823376556176874,.011841557357686208,.02215688856096608);x=(-.5739145031527818,.8168800619000149,.05769841887888535);z=(-.5945731504613199,-.4641041959572131,.6565744923810317)
os.chdir(tempfile.mkdtemp(prefix='b.',dir='/home/stonelyd/rel13p7/tmp'));os.environ['RYUCAD_CACHE_DIR']=os.getcwd()+'/c'
def r(*a):
    o=subprocess.run([X,*a],capture_output=True,text=True).stdout
    return json.loads(o)
r('init','--no-agents-md')
n=math.sqrt(sum(c*c for c in O));u=[c/n for c in O]
V=4/3*math.pi*R**3;B=S[0]*S[1]*S[2]
i=0
for mm in (0,.001,-.001,.01,-.01):
    o=[c+mm/1000*k for c,k in zip(O,u)];res={}
    for op in('cut','join','intersect'):
        p=f'{op}{i}';r('part','create',p);r('feature','add',p,'sphere','--id','ball','--param',f'radius={R!r}m')
        r('feature','add',p,'box','--id','box',*[f'--param={a}={v!r}m' for a,v in zip('xyz',S)],'--origin='+','.join(f'{c!r}m' for c in o),'--x='+','.join(map(repr,x)),'--z='+','.join(map(repr,z)),'--operation',op,'--target','ball')
        b=r('rebuild',p); m=r('mass',p)
        res[op]=(m['result']['volume']['m3'],m['result']['volume'].get('bound_m3')) if m.get('ok') and b.get('ok') and 'feature_no_effect' not in json.dumps(b) else ('fail' if not b.get('ok') else 'no_effect',)
    i+=1
    c,j,t=res['cut'],res['join'],res['intersect']; ok=len(c)==len(j)==len(t)==2
    print(mm,'mm',res,'consistent' if ok and abs(c[0]+t[0]-V)<=c[1]+t[1]+1e-16 and abs(j[0]+t[0]-V-B)<=j[1]+t[1]+1e-16 and t[0]<B*.9999 else 'NOT')
