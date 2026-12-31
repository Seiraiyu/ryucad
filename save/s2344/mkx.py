s=open('/tmp/s2344/rv44.rs').read().split('\n')
i=[k for k,l in enumerate(s) if l.startswith('fn selfx')][0]; j=next(k for k in range(i,len(s)) if s[k].strip()=='worst }')
fx='\n'.join(s[i:j+1]).replace('fn selfx(b: &Body)','fn selfx(b: &Body, tag: &str, tip: Point3)')
a=fx.index('if near > 2e-8 && deep'); 
import re
k=fx.index('if std::env::var("DEEP").is_ok() { println!(')
fx=fx[:k]+'''{ let q = c.point(t); println!("X {tag} f{f:?} line {li:?} other {oi:?} {} near {near:.2e} deep {deep:.2e} tols {:.1e}+{:.1e} tip {:.3e} shared {}", if deep > oe.tolerance.get() + le.tolerance.get() && near > 0.0 { "PAST" } else { "within" }, le.tolerance.get(), oe.tolerance.get(), q.distance(tip), [oe.start, oe.end].iter().any(|v| [le.start, le.end].contains(v))); } '''+fx[fx.index('} } } }',k)+2:]
z=open('crates/ryukei/tests/zz_st.rs').read()
m='println!("FT {i}{op}{}", feat(x));'
assert z.count(m)==1
z=z.replace(m,m+''' let tip = whole.apply_point(Point3::ORIGIN); println!("W {i}{op} self {:?} check {} ints {} masses {:?}", selfx(x, &format!("{i}{op}"), tip), check::check(x).len(), check::check_intersections(x).len(), [1e-4, 1e-5, 1e-6].map(|c| mass(x, 1.0, &MassOptions { chord: Some(c), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value())));
  for f in x.faces() { let near = x.face_loops(f).flat_map(|l| x.loop_fins(l).collect::<Vec<_>>()).map(|n| x.fin(n).unwrap().edge).collect::<Vec<_>>(); if !matches!(x.surface(x.face(f).unwrap().surface).unwrap(), ryukei::geom::Surface::Plane(_)) { continue } for e in near { let e0 = e; let e = x.edge(e).unwrap(); let (a, b) = (x.vertex(e.start).unwrap(), x.vertex(e.end).unwrap()); if a.point.distance(tip).min(b.point.distance(tip)) < 2e-5 { let c = x.curve(e.curve).unwrap(); println!("E {i}{op} f{f:?} {e0:?} {} tol {:.1e} from {:?} tip {:.3e} tol {:.1e} to {:?} tip {:.3e} tol {:.1e}", format!("{c:?}").split(|c: char| !c.is_alphanumeric()).next().unwrap().to_string(), e.tolerance.get(), e.start, a.point.distance(tip), a.tolerance.get(), e.end, b.point.distance(tip), b.tolerance.get()); } } }''')
open('crates/ryukei/tests/zz_x.rs','w').write('#![allow(warnings)]\nuse ryukei::geom::{Curve,Surface};\n'.replace('use ryukei::geom::{Curve,Surface};\n','')+z+'\n'+fx+'\n')
