import subprocess,tempfile,os,json,sys,concurrent.futures as cf
def go(a):
    X,(name,r,at,size),o=a
    d=tempfile.mkdtemp(dir='/tmp/rv2500'); env=dict(os.environ,RYUCAD_CACHE_DIR=tempfile.mkdtemp(dir='/tmp/rv2500'),RYUCAD_NO_DAEMON='1',RAYON_NUM_THREADS='1')
    def R(*a):
        p=subprocess.run([X,*a],cwd=d,env=env,capture_output=True,text=True,timeout=100)
        try: return json.loads(p.stdout or p.stderr)
        except Exception: return {'raw':(p.stdout+p.stderr)[:200]}
    R('init'); R('part','create','p'); R('feature','add','p','sphere','--param',f'radius={r} mm')
    R('feature','add','p','box',*sum([['--param',f'{k}={v} mm'] for k,v in zip('xyz',size)],[]),'--origin',','.join(f'{c} mm' for c in at))
    x=R('feature','add','p','boolean','--op',o,'--target','sphere-1','--tool','box-1')
    c=R('check','p'); m=R('mass','p')
    s=json.dumps(m); import re; v=re.search(r'"volume[^"]*": ?(\{[^}]*\}|[-\d.e]+)',s)
    return name,o,'add '+('ok' if x.get('ok') else json.dumps(x)[:160]),'check '+('ok' if c.get('ok') else 'FAIL')+' '+json.dumps(c.get('result'))[:100],'mass '+(v[1][:90] if v else s[:150]),json.dumps(x.get('warnings'))[:100]
L=[('round',50,(11.5,0,-48.4123),(1,11,6)),('10 nm lower',50,(11.5,0,-48.412305),(1,11,6)),('exact 1/2',50,(29,0,-40.00001),(1,20,20)),('other side',50,(11.6,-11,-48.4123),(0.9,11,6))]
J=[(X,l,o) for X in sys.argv[1:] for l in L for o in ('intersect','subtract','unite')]
with cf.ThreadPoolExecutor(4) as e:
    for j,r in zip(J,e.map(go,J)): print(j[0][-60:-7][:28],*r,sep=' | ')
