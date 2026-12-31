import re
p='crates/ryukei/src/intersect/face.rs'; s=open(p).read()
s,n1=re.subn(r"let known = off > tube && m\.may_look_again\(\);","let known = off > tube && round && m.may_look_again();",s)
s,n2=re.subn(r"!\(is_cut\(s0\) && is_cut\(s1\) && m\.may_look_again\(\)\)","!(round && is_cut(s0) && is_cut(s1) && m.may_look_again())",s)
o='''    let mut cuts: Vec<(Point3, f64)> = Vec::new();
'''
n3=s.count(o)
s=s.replace(o,o+'''    // What a second look keeps past a curve's reach or as short as a touch
    // (#2504): not beside a cone, at whose tip a pocket within a touch
    // would then be left out where it had been refused.
    let round = ![sa, sb].iter().any(|s| matches!(s, Surface::Cone(_)));
''',1); print(n1,n2,n3); open(p,'w').write(s)
s=open('/tmp/s2344/zz_tiny.rs').read()
a=s.index("let p = t(dx,dy,0.0)"); b=s.index("let b = match primitive::block")
s=s[:a]+'''let kind = seed / 6 % 5; let (c, at, n) = match kind { 0 | 1 => { let n = Vector3::new(0.6, 0.0, 0.8); (primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0, Point3::ORIGIN + n * r, n) }, 2 => { let n = Vector3::new(0.8, 0.6, 0.0); (primitive::cylinder(OpKey(1), r, 4.0 * r, &t(0.0,0.0,-2.0*r)).unwrap().0, Point3::ORIGIN + n * r, n) }, k => { let e = Vector3::new(0.8, 0.6, 0.0); let n = if k == 3 { e * 0.6 + Vector3::new(0.0,0.0,0.8) } else { e * -0.8 + Vector3::new(0.0,0.0,0.6) }; (primitive::torus(OpKey(1), r, 0.3 * r, &Rigid::IDENTITY).unwrap().0, Point3::ORIGIN + e * r + n * (0.3 * r), n) } };
  let inside = |q: Point3| match kind { 0 | 1 => (q - Point3::ORIGIN).length() < r, 2 => q.x.hypot(q.y) < r, _ => (q.x.hypot(q.y) - r).hypot(q.z) < 0.3 * r };
  let tilt = if u() < 0.4 { 0.0 } else { 1.5 * u() }; let p = Rigid::from_frame(&ryukei::geom::Frame::new(at, n, n.cross(Vector3::new(0.36, -0.48, 0.8))).unwrap()).then_after(&Rigid::rotation(UnitVector3::X, tilt)).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&t(dx, dy, -under));
  '''+s[b:]
i=s.index("let q = p.apply_point"); j=s.index("let common ="); print(s[i:j]); open('/tmp/s2344/zz_rt.rs','w').write(s)
