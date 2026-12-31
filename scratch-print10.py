# counting only, on the clean code: the work and time of each distance search, and what it told
p='crates/ryucad/src/mfg/gaps.rs'; s=open(p).read()
def r(a,b,n=1):
    global s
    assert s.count(a)==n,(a[:80],s.count(a)); s=s.replace(a,b)
r("        match distance_with(side(faces[0]), side(faces[1]), &opts, &work) {\n","""        let t0 = std::time::Instant::now();
        let got = distance_with(side(faces[0]), side(faces[1]), &opts, &work);
        let what = match &got { Ok(d) => { let c = Close::of(faces, d.distance, d.points); format!("[{:?}, {:?}]", c.lo * 1e3, c.hi * 1e3) } Err(e) => format!("\\"{e:?}\\"").replace("\\"\\"", "\\"") };
        eprintln!("WORK {{\\"faces\\": {:?}, \\"clear\\": {:?}, \\"within\\": {within:?}, \\"spent\\": {}, \\"us\\": {}, \\"got\\": {what}}}", faces.map(|f| self.faces_named([f])[0].clone()), if clear.is_finite() { clear * 1e3 } else { -1.0 }, work.spent(), t0.elapsed().as_micros());
        match got {
""")
r("            .map(|&(pair, _)| self.measured(pair, &sides, threshold))\n","""            .map(|&(pair, _)| {
                let t0 = std::time::Instant::now();
                let told = self.measured(pair, &sides, threshold);
                let what = match &told { Ok(Told::Clear) => "clear", Ok(Told::Gap(_)) => "gap", Ok(Told::Round) => "round", Ok(Told::Unsure) => "unsure", Err(_) => "error" };
                eprintln!("TOLD {{\\"faces\\": {:?}, \\"told\\": {what:?}, \\"us\\": {}}}", pair.map(|f| self.faces_named([f])[0].clone()), t0.elapsed().as_micros());
                told
            })
""")
r("            // What holds over the whole holds over its half.\n            h.bend = t\n                .bend\n                .or_else(|| Bend::of(self.of?.surface, &h.uv, past(&h.rim)?));\n","""            h.bend = t.bend.or_else(|| {
                let t0 = std::time::Instant::now();
                let got = Bend::of(self.of?.surface, &h.uv, past(&h.rim)?);
                TRIED.with(|c| { let [n, w, us] = c.get(); c.set([n + 1, w + u64::from(got.is_some()), us + t0.elapsed().as_nanos() as u64]); });
                got
            });
""")
r("    fn pinch(&self, o: &Side<'_>, same: bool, ask: Ask) -> Pinch {\n","""    fn pinch(&self, o: &Side<'_>, same: bool, ask: Ask) -> Pinch {
        TRIED.with(|c| c.set([0; 3]));
        let t0 = std::time::Instant::now();
        let (got, cuts) = self.pinch_(o, same, ask);
        let [n, w, ns] = TRIED.with(|c| c.get());
        if n > 0 || cuts > 1000 {
            let what = match got { Pinch::No => "no", Pinch::Here(_) => "here", Pinch::Maybe => "maybe" };
            let of = |s: &Side<'_>| s.of.map_or(String::new(), |x| format!("{:?}", x.face));
            eprintln!("CUTS {{\\"of\\": [{:?}, {:?}], \\"level\\": {}, \\"nearest\\": {}, \\"most\\": {}, \\"cuts\\": {cuts}, \\"tried\\": {n}, \\"won\\": {w}, \\"try_us\\": {}, \\"us\\": {}, \\"got\\": {what:?}}}", of(self), of(o), self.level.is_some(), ask.nearest, ask.cuts, ns / 1000, t0.elapsed().as_micros());
        }
        got
    }
    fn pinch_(&self, o: &Side<'_>, same: bool, ask: Ask) -> (Pinch, usize) {
        let mut left = ask.cuts;
        let got = self.pinch_in(o, same, ask, &mut left);
        (got, ask.cuts - left)
    }
    fn pinch_in(&self, o: &Side<'_>, same: bool, ask: Ask, left: &mut usize) -> Pinch {
""")
r("        let mut left = ask.cuts;\n        let mut maybe = false;\n","        let mut maybe = false;\n")
r("self.pinches(o, two, ask, &mut left)","self.pinches(o, two, ask, left)")
r("Pinch::Maybe if left > 0 => maybe = true","Pinch::Maybe if *left > 0 => maybe = true")
r("struct Side<'a> {\n","thread_local!(static TRIED: std::cell::Cell<[u64; 3]> = const { std::cell::Cell::new([0; 3]) });\nstruct Side<'a> {\n")
r("                Ok(self.tell(pair, &sides, threshold))\n","""                let t0 = std::time::Instant::now();
                let told = self.tell(pair, &sides, threshold);
                let what = match &told { Told::Clear => "clear", Told::Gap(_) => "gap", Told::Round => "round", Told::Unsure => "unsure" };
                eprintln!("FIRST {{\\"of\\": [\\"{:?}\\", \\"{:?}\\"], \\"told\\": {what:?}, \\"us\\": {}}}", pair[0], pair[1], t0.elapsed().as_micros());
                Ok(told)
""")
r("        let body = &self.b.body;\n        // At the limit is clear","        eprintln!(\"BODY {}\", self.prefix);\n        let body = &self.b.body;\n        // At the limit is clear")
open(p,'w').write(s)
