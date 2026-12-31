import json,shutil,os
S='/tmp/rv-2241/crates/ryueda/tests/data/kicad/project/'; O='/tmp/rv2601/k/'
H="hole_to_hole"
def usb(c): return f'(version 1)\n(rule "r" (condition "A.NetClass == \'USB\'") (constraint {c}))\n'
def dfl(c): return f'(version 1)\n(rule "r" (condition "A.NetClass == \'Default\'") (constraint {c}))\n'
cases={
 'base':({},'', {}),
 'h3':({'min_hole_to_hole':3},'',{}),
 'h3-usb':({'min_hole_to_hole':3},usb('hole_to_hole (min 0.1mm)'),{}),
 'h3-usb3':({'min_hole_to_hole':3},usb('hole_to_hole (min 3mm)'),{}),
 'h3-all':({'min_hole_to_hole':3},'(version 1)\n(rule "r" (constraint hole_to_hole (min 0.1mm)))\n',{}),
 'c5':({'min_clearance':0.5},'',{'clearance':0.3}),
 'c5-dfl':({'min_clearance':0.5},dfl('clearance (min 0.05mm)'),{'clearance':0.3}),
 'c25':({'min_clearance':2.5},'',{'clearance':0.3}),
 'c25-dfl':({'min_clearance':2.5},dfl('clearance (min 0.05mm)'),{'clearance':0.3}),
 't5':({'min_track_width':0.5},'',{}),
 't5-dfl':({'min_track_width':0.5},dfl('track_width (min 0.05mm)'),{}),
}
shutil.rmtree(O,ignore_errors=True)
for n,(r,d,u) in cases.items():
    shutil.copytree(S,O+n); p=O+n+'/ryu_demo.kicad_pro'; j=json.load(open(p))
    j['board']['design_settings']['rules'].update(r); j['net_settings']['classes'][1].update(u)
    json.dump(j,open(p,'w'),indent=1); open(O+n+'/ryu_demo.kicad_dru','w').write(d or '(version 1)\n')
print(len(cases))
