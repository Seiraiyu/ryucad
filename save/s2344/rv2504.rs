use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};')
        if i>=0 and 'fn rv2504()' in o: src=o[i:]
    elif isinstance(o,dict): [walk(v) for v in o.values()]
    elif isinstance(o,list): [walk(v) for v in o]
for l in open(t,errors='replace'):
    if 'fn rv2504()' in l: walk(json.loads(l))
assert src
src=src[:src.rindex('}')+1]
open('/tmp/s2344/rv2504.rs','w').write(src)
a='''                Ok((c, _)) => { let v = vol(&c); last[m] = v;'''
assert src.count(a)==1
j='''                Ok((c, _)) => {
                    // Exact points: seeded over the box, a little past it, and over the round body.
                    let mut g = R(i + 77); let (mut good, mut wrong, mut unsure, mut ex) = (0, 0, 0, String::new());
                    for t in 0..4000 {
                        let p: V = if t % 2 == 0 { let c = [g.u(-0.2, 1.2), g.u(-0.2, 1.2), g.u(-0.2, 1.2)]; [0, 1, 2].map(|k| o[k] + (0..3).map(|j| e[j][k] * w[j] * c[j]).sum::<f64>()) } else { let (sp, nn, _) = s.at(g.u(0.0, 6.28), g.n()); let d = g.u(-0.9, 0.1) * match s { S::Tor(_, b) => b, _ => r }; [0, 1, 2].map(|k| sp[k] + nn[k] * d) };
                        let rel = [0, 1, 2].map(|k| p[k] - o[k]); let l: V = [0, 1, 2].map(|j| (0..3).map(|k| e[j][k] * rel[k]).sum::<f64>());
                        let db = (0..3).map(|j| (-l[j]).max(l[j] - w[j])).fold(f64::MIN, f64::max); let ds = s.d(p);
                        if db.abs() < 1e-6 || ds.abs() < 1e-6 { continue; }
                        let (ib, is) = (db < 0.0, ds < 0.0); let should = match k { BooleanOp::Intersect => ib && is, BooleanOp::Subtract => is && !ib, BooleanOp::Unite => is || ib };
                        let inside = if c.faces().next().is_none() { Some(false) } else { match ryukei::query::point_in_body(&c, Point3::new(p[0], p[1], p[2])) { Ok(x) => { let x = format!("{x:?}"); if x.starts_with("Inside") { Some(true) } else if x.starts_with("Outside") { Some(false) } else { None } } Err(_) => None } };
                        match inside { None => unsure += 1, Some(x) if x == should => good += 1, Some(x) => { wrong += 1; if ex.is_empty() { ex = format!("{p:?} body {x} should {should} box {db:.3e} round {ds:.3e}"); } } }
                    }
                    println!("PT {kind} {i} {name} good {good} wrong {wrong} unsure {unsure} first {ex}