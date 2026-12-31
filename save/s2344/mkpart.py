# which operand set makes 4553 wrong, and where: print the layout, and a dense judge near the wrong place, for subsets of tools
s=open('/tmp/s2344/zz_aim.rs').read()
s=s.replace('fn zz_aim()','fn zz_aimp()')
a="        let a = s.body(); let ts: Vec<Tool>"; assert s.count(a)==1
s=s.replace(a,'''        if let Ok(k) = std::env::var("KEEP") { let k: Vec<usize> = k.split(',').map(|x| x.parse().unwrap()).collect(); let mut j = 0; tools.retain(|_| { j += 1; k.contains(&(j - 1)) }); }
        println!("LAY {i} {s:?} contact {p:?} n {nn:?} off {off:.3e} box o {o:?} e {:?} w {w:?}", fr.0); for t in &tools { println!("  tool c {:?} r {:e} faces {} at contact {:.3e}", t.c, t.r, t.b.faces().count(), (t.d)(p)); }
'''+a)
s=s.replace('6000 {','(env("PTS", 6000)) {')
s=s.replace("wrong += 1; if near","wrong += 1; if std::env::var(\"SHOW\").is_ok() { println!(\"  W {name} {x:?} body {y} round {ds:.2e} tools {dt:.2?}\"); } if near")
open('/tmp/s2344/zz_aimp.rs','w').write(s)
