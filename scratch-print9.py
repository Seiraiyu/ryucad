# printing only, on the clean code: one line for each slot, for the 328-part counts
D='crates/ryucad/src/mfg/'
p=D+'gaps.rs'; s=open(p).read()
a="            let told = slot.iter().filter(|t| !t.aside || t.hi < least.hi);\n"
assert s.count(a)==1
s=s.replace(a,a+'''            {
                let mut all: Vec<&Close> = slot.iter().collect();
                all.sort_by(|a, b| a.hi.total_cmp(&b.hi));
                let one = |t: &Close| {
                    let two = [0, 1].map(|k| sides.get(&t.faces[k]).and_then(|s| s.into(t.points[k])));
                    let [Some((p, m)), Some((q, n))] = two else { return "null".to_string() };
                    let d = q - p;
                    let l = d.length();
                    // How far the two overlap seen along their sides' mean normal: the least over 16 directions, metres and as a share of the lesser extent.
                    let mut least = (f64::INFINITY, f64::INFINITY);
                    if let (Some(w), [Some(a), Some(b)]) = ((m - n).normalize(), t.faces.map(|f| sides.get(&f))) {
                        let w = w.get();
                        let e = [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)].into_iter().min_by(|x, y| x.dot(w).abs().total_cmp(&y.dot(w).abs())).unwrap();
                        let e1 = w.cross(e).normalize().unwrap().get();
                        let e2 = w.cross(e1);
                        for k in 0..16 {
                            let (sin, cos) = ryukei::math::sin_cos(f64::from(k) * std::f64::consts::PI / 16.0);
                            let h = e1 * cos + e2 * sin;
                            let span = |s: &Side<'_>| s.pieces.iter().flat_map(|x| x.points).map(|x| (x - p).dot(h)).fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], x| [a.min(x), b.max(x)]);
                            let (x, y) = (span(a), span(b));
                            let over = x[1].min(y[1]) - x[0].max(y[0]);
                            let share = over / (x[1] - x[0]).min(y[1] - y[0]).max(1e-12);
                            if share < least.1 { least = (over, share); }
                        }
                    }
                    let kind = t.faces.map(|f| self.b.body.face(f).and_then(|x| self.b.body.surface(x.surface)).map_or(String::new(), |c| format!("{c:?}").chars().take_while(|c| c.is_alphanumeric()).collect()));
                    format!("{{\\"faces\\": {:?}, \\"kind\\": {kind:?}, \\"p\\": {:?}, \\"q\\": {:?}, \\"m\\": {:?}, \\"n\\": {:?}, \\"mn\\": {:.4}, \\"pd\\": {:.4}, \\"qd\\": {:.4}, \\"lo\\": {:?}, \\"hi\\": {:?}, \\"touch\\": {}, \\"over\\": {:.4}, \\"share\\": {:.4}}}",
                        self.faces_named(t.faces.iter().copied().take(1)).into_iter().chain(self.faces_named([t.faces[1]])).collect::<Vec<_>>(),
                        array(p), array(q), [m.x, m.y, m.z], [n.x, n.y, n.z], m.dot(n), m.dot(d) / l, -n.dot(d) / l, t.lo * 1e3, t.hi * 1e3, touch(t.faces[0], t.faces[1]), least.0.min(1.0) * 1e3, least.1.min(9.0))
                };
                let pairs: Vec<String> = std::iter::once(least).chain(all.into_iter().take(40)).map(one).collect();
                eprintln!("SLOT {{\\"n\\": {}, \\"faces\\": {}, \\"pairs\\": [{}]}}", slot.len(), faces.len(), pairs.join(", "));
            }
''')
open(p,'w').write(s)
