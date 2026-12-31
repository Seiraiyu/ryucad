import sys
p='crates/ryueda-app/tests/frames.rs'; s=open(p).read()
a='''    let (median, worst) = steady(&turned(&mut h, rect));
'''
assert s.count(a)==2
s=s.replace(a,a+'''    {
        h.state_mut().opened_mut().unwrap().view3d.controls.substrate = 0.5;
        let (m, w) = steady(&turned(&mut h, rect));
        println!("ZZ translucent 0.5: median {m:.2} ms, worst {w:.1} ms");
        h.state_mut().opened_mut().unwrap().view3d.controls.substrate = 1.0;
        let (m, w) = steady(&turned(&mut h, rect));
        println!("ZZ solid again: median {m:.2} ms, worst {w:.1} ms");
    }
''')
open(p,'w').write(s)
