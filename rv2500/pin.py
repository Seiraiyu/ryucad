import subprocess,tempfile,os,json,sys
X=sys.argv[1]
def go(z,h,op):
    d=tempfile.mkdtemp(dir='/tmp/rv2500'); env=dict(os.environ,RYUCAD_CACHE_DIR=tempfile.mkdtemp(dir='/tmp/rv2500'),RYUCAD_NO_DAEMON='1')
    def R(*a):
        p=subprocess.run([X,*a],cwd=d,env=env,capture_output=True,text=True,timeout=60)
        try: return json.loads(p.stdout or p.stderr)
        except Exception: return {'raw':(p.stdout+p.stderr)[:200]}
    R('init'); R('part','create','p'); R('feature','add','p','box','--param','x=20 mm','--param','y=20 mm','--param','z=4 mm','--origin','-10 mm,-10 mm,0 mm')
    R('feature','add','p','cylinder','--id','hole','--param','radius=3 mm','--param','height=12 mm','--origin','0 mm,0 mm,-4 mm')
    a=R('feature','add','p','boolean','--id','cut','--op','subtract','--target','box-1','--tool','hole')
    R('feature','add','p','cylinder','--id','pin','--param','radius=1 mm','--param',f'height={h} mm','--origin',f'4 mm,0 mm,{z} mm')
    b=R('feature','add','p','boolean','--id','join','--op',op,'--target','box-1','--tool','pin'); c=R('check','p')
    print(z,h,op,a.get('ok'),b.get('ok'),json.dumps(b)[:300] if not b.get('ok') else '','| CHECK',json.dumps(c.get('error') or c.get('result'))[:700])
go(2,4,'unite'); go(0,4,'subtract')
