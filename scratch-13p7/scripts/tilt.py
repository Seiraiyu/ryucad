import json,math,os,subprocess,sys,tempfile
X=os.path.realpath(sys.argv[1]);os.chdir(tempfile.mkdtemp(dir='/home/stonelyd/rel13p7/tmp'));E=dict(os.environ,RYUCAD_NO_DAEMON='1',RYUCAD_CACHE_DIR=os.getcwd()+'/c',RAYON_NUM_THREADS='2')
def r(*a):
    p=subprocess.run([X,*a],capture_output=True,text=True,env=E); return json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
r('init','--no-agents-md')
for um in(1,10,30):
    for deg in(3,4,5,5.5):
        p=f't{um}d{int(deg*10)}'; i=r('import',f'/tmp/s2344/tilt/box-{um}um.step','--part',p)
        if not i.get('ok'): print(p,'import',json.dumps(i)[:400]);continue
        s=json.dumps(r('rebuild',p)); a=math.radians(deg)
        cv=r('import','convert',f'{p}/body')
        if not cv.get('ok'): print(p,'convert',json.dumps(cv)[:300],flush=True);continue
        ids=[x['id'] for q in r('rebuild',p)['result']['parts'] for x in q['features']]
        before=r('mass',p)['result']['volume']['m3']
        f=r('feature','add',p,'cylinder','--id','drill','--param','radius=2mm','--param','height=30mm','--origin=-10mm,1mm,10mm',f'--z={math.cos(a)!r},{math.sin(a)!r},0','--x=0,0,1','--operation','cut','--target',ids[0])
        b=r('rebuild',p);m=r('mass',p)
        right={3:9.38652e-7,5:9.36967e-7}.get(deg);print(p,'before',before,'right',right,'after',m['result']['volume']['m3'] if m.get('ok') else m['error']['code'],'rebuild ok',b.get('ok'),json.dumps(f.get('warnings') or f.get('error') or b.get('warnings') or b.get('error'))[:260],flush=True)
