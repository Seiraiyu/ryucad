import re
p='crates/ryucad-app/src/core/workspace/mod.rs'
s=open(p).read()
i=s.index('    /// What the window still waits for, for a test\'s failure to name')
s=s[:i]+'''    /// SCRATCH: what the window holds.
    pub fn held_state(&self) -> String {
        let m = &self.model;
        let parts: Vec<String> = m.parts.values().map(|p| format!("{} rev {} solids {} error {:?}", p.id, p.revision, p.solids.len(), p.error)).collect();
        format!(
            "lost {} listed {} model_parts {:?} focus {:?} drawn {:?} loading {:?} again {:?} asked_at {:?}\\n parts {parts:?}\\n meshes {} asked {} retry {:?} left_out {} sides {} errors {:?} received {}\\n stale parts {:?} part_list {}\\n {}",
            self.lost, m.listed.len(), m.model_parts, m.focus, m.drawn, m.loading, m.again, m.asked_at,
            m.meshes.len(), m.asked.len(), m.mesh_retry_at(), m.left_out.len(), self.link.sides(), self.errors, m.received,
            self.stale.parts, self.stale.part_list, self.waiting_on()
        )
    }

'''+s[i:]
open(p,'w').write(s)
p='crates/ryucad-app/tests/first_frame.rs'
s=open(p).read()
s+='''
/// SCRATCH: opens the kept project over and over, and says what the window
/// holds when it stands still.
#[test]
#[ignore = "scratch"]
fn opened_again_and_again() {
    let k = std::path::PathBuf::from(std::env::var_os("RYUCAD_SCALE_KEEP").unwrap());
    ryucad();
    std::fs::create_dir_all(&k).unwrap();
    unsafe { std::env::set_var("RYUCAD_CACHE_DIR", k.join("cache")) };
    let root = k.join("p");
    if !root.join("ryucad.json").exists() {
        let spec = spec();
        write(&root, &spec, &race(spec.imports()));
        let (ws, ..) = open(&root);
        drop(ws);
        ryucad::client::stop(&root).unwrap();
        println!("made");
    }
    let n: usize = std::env::var("AGAIN").unwrap().parse().unwrap();
    let mut stuck = 0;
    for i in 0..n {
        let t = Instant::now();
        let mut ws = common::open_editing(&root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
        let done = |ws: &Workspace| {
            ws.idle() && ws.part("root").is_some_and(|r| {
                !r.solids.is_empty()
                    && r.solids.iter().all(|s| {
                        ws.model.meshes.contains_key(&("root".to_owned(), s.id.clone()))
                    })
            })
        };
        let ok = ws.wait_until(Duration::from_secs(60), done);
        println!("{i}: {} {:.1} s", if ok { "ok" } else { "STUCK" }, t.elapsed().as_secs_f64());
        if !ok {
            stuck += 1;
            println!("{}", ws.held_state());
            if stuck > 3 { break; }
        }
        drop(ws);
        ryucad::client::stop(&root).unwrap();
    }
    println!("TOTAL stuck {stuck}");
}
'''
open(p,'w').write(s)
