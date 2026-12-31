import json,subprocess,sys,os,tempfile
X=sys.argv[1]; os.environ['RYUCAD_NO_DAEMON']='1'
os.chdir(tempfile.mkdtemp(prefix='cone.',dir='/home/stonelyd/rel13p7/tmp')); os.environ['RYUCAD_CACHE_DIR']=os.getcwd()+'/c'
def r(*a):
    p=subprocess.run([X,*a],capture_output=True,text=True); return json.loads(p.stdout)
print(r('--version')['result']['commit']); r('init','--no-agents-md')
L=[('1',100,100,(46.4,60.7,45),(-36.4,-60.7,z)) for z in ('45.00005','45','45.0002','45.00105','44.99905')]
L+=[('2',100,50,(9.7,94.4,3),(60.3,0,z)) for z in ('12.000015','12.001015','11.999015')]
for i,(n,R,H,S,O) in enumerate(L):
    print(f'layout {n} z={O[2]} box={S[0]*S[1]*S[2]/1000:.3f} cm3')
    v={}
    for op in ('cut','join','intersect'):
        p=f'{op}{i}'; r('part','create',p)
        for a in (['cone','--id','c',f'--param=radius={R}mm',f'--param=height={H}mm'],
                  ['box','--id','b',*[f'--param={k}={x}mm' for k,x in zip('xyz',S)],'--origin='+','.join(f'{o}mm' for o in O),'--operation',op,'--target','c']):
            q=r('feature','add',p,*a); assert q['ok'],q
        b=r('rebuild',p); w=[str(k)[:110] for k in b.get('warnings',[])]
        if not b['ok']:
            codes=[f['error']['code'] for pp in b['error']['details']['parts'] for f in pp['features'] if 'error' in f]; print('  ',op,'REFUSED',codes); continue
        m=r('mass',p); v[op]=m['result']['volume']['m3']*1e6 if m['ok'] else None
        print('  ',op,v[op] if m['ok'] else m['error']['code'],w, 'no_effect' if 'feature_no_effect' in json.dumps(b) else '')
    if len(v)==3 and None not in v.values():
        C=3.141592653589793*R*R*H/3000; B=S[0]*S[1]*S[2]/1000
        print('   residuals', round(v['cut']+v['intersect']-C,4), round(v['join']+v['intersect']-C-B,4))
