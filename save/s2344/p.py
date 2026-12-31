p='crates/ryukei/tests/zz_msh.rs'
s=open(p).read()
i=s.index('            println!("FACE'); j=s.index('        }\n    }\n}')
s=s[:i]+'''            let fc = x.face(f).unwrap();
            println!("FACE {f:?} {:?}", x.surface(fc.surface).unwrap());
            for l in x.face_loops(f) { println!("  loop"); for fin in x.loop_fins(l) {
                let fi = x.fin(fin).unwrap(); let ed = x.edge(fi.edge).unwrap();
                let (a, b) = (x.vertex(ed.start).unwrap(), x.vertex(ed.end).unwrap());
                let k = format!("{:?}", x.curve(ed.curve).unwrap()).chars().take(7).collect::<String>();
                let mm = |p: ryukei::geom::Point3| format!("({:.6} {:.6} {:.6})", p.x*1e3, p.y*1e3, p.z*1e3);
                println!("   {:?} {:?} {} tol {:e} -> {} tol {:e} etol {:e} {k}", fi.edge, fi.sense, mm(a.point), a.tolerance.get(), mm(b.point), b.tolerance.get(), ed.tolerance.get());
            } }
'''+s[j:]
open(p,'w').write(s)
