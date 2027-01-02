import json,os,subprocess,tempfile,concurrent.futures as cf
TB='(title_block (title "Ttl") (date "2025-08-13") (rev "1.0.0") (company "Co") (comment 1 "C one"))'
FP='(footprint "x:R" (layer "F.Cu") (uuid "11111111-1111-1111-1111-111111111111") (at 30 30) (property "Reference" "R1" (at 0 0 0) (layer "F.Fab") (uuid "11111111-1111-1111-1111-111111111112") (effects (font (size 1 1) (thickness 0.15)))) (property "Value" "4k7" (at 0 2 0) (layer "F.Fab") (uuid "11111111-1111-1111-1111-111111111113") (effects (font (size 1 1) (thickness 0.15)))))'
def plot(text,tb=TB,pv=None,props='',layer='F.SilkS'):
    d=tempfile.mkdtemp(); f=d+'/t.kicad_pcb'
    q=json.dumps(text,ensure_ascii=False)
    open(f,'w').write(f'(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0") (general (thickness 1.6)) (paper "A4") {tb} (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user "F.Silkscreen") (35 "F.Fab" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)) {props} (net 0 "") {FP} (gr_text {q} (at 10 10 0) (layer "{layer}") (uuid "21111111-1111-1111-1111-111111111111") (effects (font (size 1 1) (thickness 0.15)) (justify left))))')
    if pv is not None: json.dump({"meta":{"filename":"t.kicad_pro","version":3},"text_variables":pv},open(d+'/t.kicad_pro','w'))
    o=d+'/out'; os.mkdir(o)
    r=subprocess.run(['kicad-cli','pcb','export','gerbers','-l',layer,'-o',o+'/',f],capture_output=True,text=True,env={**os.environ,'HOME':d})
    g=[x for x in os.listdir(o) if not x.endswith('gbrjob')]
    if not g: return 'NO OUTPUT '+r.stderr[-200:]
    return ''.join(l for l in open(o+'/'+g[0]) if not l.startswith(('G04','%TF')))
C=[
 ('rev','${REVISION}',{},['1.0.0']),
 ('mixed','Rev. ${REVISION}',{},['Rev. 1.0.0']),
 ('date','${ISSUE_DATE}',{},['2025-08-13']),
 ('company','${COMPANY}',{},['Co']),
 ('comment1','${COMMENT1}',{},['C one']),
 ('comment2 empty','x${COMMENT2}',{},['x']),
 ('title','${TITLE}',{},['Ttl']),
 ('no title block','x${REVISION}',dict(tb=''),['x']),
 ('project var','${A}',dict(pv={'A':'aa'}),['aa']),
 ('project var names REVISION','${REVISION}',dict(pv={'REVISION':'PV'}),['1.0.0','PV']),
 ('project REVISION, title rev empty','x${REVISION}',dict(pv={'REVISION':'PV'},tb='(title_block (title "T"))'),['x','xPV']),
 ('nested','${A}',dict(pv={'A':'x ${B}','B':'bb'}),['x bb','x ${B}','x B']),
 ('nested title','${TITLE}',dict(tb='(title_block (title "v${A}"))',pv={'A':'aa'}),['vaa','v${A}']),
 ('unknown','x${NOPE}',{},['x${NOPE}','xNOPE','x','x<Unresolved: NOPE>']),
 ('lower case','${revision}',{},['1.0.0','${revision}','revision']),
 ('lower project','${a}',dict(pv={'A':'aa'}),['aa','${a}','a']),
 ('spaces','${ REVISION }',{},['1.0.0','${ REVISION }']),
 ('layer','${LAYER}',{},['F.SilkS','F.Silkscreen']),
 ('filename','${FILENAME}',dict(pv={}),['t.kicad_pcb','t']),
 ('projectname','${PROJECTNAME}',dict(pv={}),['t','t.kicad_pro']),
 ('projectname no pro','x${PROJECTNAME}',{},['xt','x','x${PROJECTNAME}']),
 ('value in gr_text','x${VALUE}',{},['x${VALUE}','x','xVALUE']),
 ('reference in gr_text','x${REFERENCE}',{},['x${REFERENCE}','x']),
 ('of a part','${R1:VALUE}',{},['4k7','${R1:VALUE}']),
 ('of a part, reference','${R1:REFERENCE}',{},['R1']),
 ('of no part','x${R9:VALUE}',{},['x${R9:VALUE}','x','x<Unknown reference>']),
 ('paper','x${PAPER}',{},['x${PAPER}','xA4','x']),
 ('version','x${KICAD_VERSION}',{},['x${KICAD_VERSION}','x']),
 ('current date','x${CURRENT_DATE}',{},['x'+__import__('datetime').date.today().isoformat()]),
 ('drc error','${DRC_ERROR TODO}Len',{},['Len','${DRC_ERROR TODO}Len']),
 ('drc warning','${DRC_WARNING TODO}Len',{},['Len']),
 ('board property, no pro','${A}',dict(props='(property "A" "pp")'),['pp','${A}']),
 ('board property and project','${A}',dict(props='(property "A" "pp")',pv={'A':'aa'}),['aa','pp']),
 ('board property, project without it','${A}',dict(props='(property "A" "pp")',pv={}),['pp','${A}']),
]
jobs=[]
with cf.ThreadPoolExecutor(4) as ex:
    for n,t,k,c in C:
        jobs.append((n,t,c,ex.submit(plot,t,**k),[ex.submit(plot,x.replace('${','\0{') if 0 else x,k.get('tb',TB) if 0 else '') for x in c]))
    for n,t,c,r,w in jobs:
        g=r.result(); m=[x for x,y in zip(c,w) if y.result()==g]
        print(f'{n:36} {t:26} -> {m if m else "NO MATCH"} ({g.count(chr(10))} lines; {g[:60] if g.startswith("NO") else ""})',flush=True)
