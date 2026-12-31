s=open('/tmp/s2344/zz_aimp.rs').read(); s=s.replace('fn zz_aimp()','fn zz_aimw()')
# second opinion: solid angle of a fine mesh at every point point_in_body calls wrong, and at 300 it calls right
s=s.replace("let mut g = R(i + 5);",'''let chord = env("CHORD_NM", 1000) as f64 * 1e-9; let mesh = ryukei::mesh::tessellate(&c, &ryukei::mesh::MeshParams::new(chord, 0.3)).unwrap(); let (mut mb, mut mg) = (0, 0); let wind = |x: V| -> f64 { WIND };
            println!("  {name} volume {:.9e} mesh tris {} faults {} selfx {:?}", vol(&c), TRIS, mesh.faults.len(), check::check_intersections(&c));
            let mut g = R(i + 5);''',1)
s=s.replace("Some(y) if y == should => good += 1,",'''Some(y) if y == should => { good += 1; if good % 60 == 0 && (wind(x) > 0.5) != should { mb += 1; println!("  MESH-WRONG at a good point {x:?} wind {:.3}", wind(x)); } }''')
s=s.replace("wrong += 1; if std::env",'''wrong += 1; let v = wind(x); if (v > 0.5) == should { mg += 1; } else { mb += 1; } println!("  Q {name} {x:?} point_in_body {y} should {should} mesh winding {v:.4}"); if std::env''')
s=s.replace('println!("PT {i} {name}','println!("MESH {name}: agrees with the formulas at {mg}, against at {mb}"); println!("PT {i} {name}')
open('/tmp/s2344/zz_aimw.rs','w').write(s)
