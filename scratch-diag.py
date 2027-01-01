import re
p='crates/ryucad-app/src/core/workspace/mod.rs'
s=open(p).read()
i=s.index('    /// What the window still waits for, for a test\'s failure to name')
s=s[:i]+'''    /// SCRATCH: fails the first FAIL_MESH answers that hold one chosen body.
    fn failed_on_purpose(&self, e: Event) -> Event {
        static LEFT: std::sync::OnceLock<std::sync::Mutex<(u32, Option<String>)>> = std::sync::OnceLock::new();
        let most = || std::env::var("FAIL_MESH").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut left = LEFT.get_or_init(|| std::sync::Mutex::new((most(), None))).lock().unwrap();
        let Event::Answer { ticket, answer } = e else { return e };
        let asked: Vec<(BodyKey, String)> = match self.pending.get(&ticket) {
            Some(Route::Model(model::Asked::Mesh(k, h))) => vec![(k.clone(), h.clone())],
            Some(Route::Model(model::Asked::Meshes(a))) => a.clone(),
            _ => return Event::Answer { ticket, answer },
        };
        if left.0 == 0 || asked.is_empty() {
            return Event::Answer { ticket, answer };
        }
        let name = format!("{:?}", asked[0].0);
        let key = left.1.get_or_insert(name).clone();
        if !asked.iter().any(|(k, _)| format!("{k:?}") == key) {
            return Event::Answer { ticket, answer };
        }
        left.0 -= 1;
        println!("failed {key} on purpose, asked with {} bodies", asked.len());
        Event::Answer { ticket, answer: Err(Error::new(Code::Io, "failed on purpose")) }
    }

    /// SCRATCH: what the window holds.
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
a='''    fn handle(&mut self, e: Event) {
'''
assert s.count(a)==1
s=s.replace(a,a+'''        let e = self.failed_on_purpose(e);
        if std::env::var_os("SAY").is_some() {
            static T: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let t = T.get_or_init(Instant::now).elapsed().as_secs_f64();
            match &e {
                Event::Answer { ticket, answer } => {
                    let why = format!("{:?}", self.pending.get(ticket)).chars().take(90).collect::<String>();
                    match answer {
                        Err(x) => println!("  {t:.2} #{ticket} {why} ERR {:?} {}", x.code, x.message),
                        Ok(_) if why.contains("Mesh") => {}
                        Ok(_) => println!("  {t:.2} #{ticket} {why} ok"),
                    }
                }
                Event::Note { method, params } => println!("  {t:.2} note {method} {}", params.to_string().chars().take(160).collect::<String>()),
                Event::Lost => println!("  {t:.2} LOST"),
                _ => {}
            }
        }
''')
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
        let most: u64 = std::env::var("MOST").map_or(60, |v| v.parse().unwrap());
        let mut ok = false;
        while !ok && t.elapsed().as_secs() < most {
            ok = ws.wait_until(Duration::from_secs(60), done);
            if !ok && t.elapsed().as_secs() >= 60 {
                println!("-- at {:.0} s: {}", t.elapsed().as_secs_f64(), ws.held_state());
            }
        }
        println!("{i}: {} {:.1} s", if ok { "ok" } else { "STUCK" }, t.elapsed().as_secs_f64());
        if !ok {
            stuck += 1;
            println!("{}", ws.held_state());
            // As a window does on every frame.
            let t = Instant::now();
            while !done(&ws) && t.elapsed().as_secs() < 60 {
                ws.pump();
                ws.tick(Instant::now());
                std::thread::sleep(Duration::from_millis(16));
            }
            println!("ticked as a window: {} after {:.1} s", if done(&ws) { "whole" } else { "STILL STUCK" }, t.elapsed().as_secs_f64());
            if stuck > 3 { break; }
        }
        drop(ws);
        ryucad::client::stop(&root).unwrap();
    }
    println!("TOTAL stuck {stuck}");
}
'''
open(p,'w').write(s)
