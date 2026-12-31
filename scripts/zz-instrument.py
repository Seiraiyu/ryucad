"""Scratch (#2492): in the tree given, log each body meshed (ZZ_MADE), and
let ZZ_DRAW=none leave the 3D scene undrawn (every frame still laid out and
shown), ZZ_DRAW=slow ask for a frame a second while the bar shows."""
import sys
top = sys.argv[1]
def ed(p, a, b):
    s = open(f'{top}/{p}').read()
    if b in s: return
    assert s.count(a) == 1, (p, s.count(a), a)
    open(f'{top}/{p}', 'w').write(s.replace(a, b))
ed('crates/ryucad/src/mesh.rs',
   'KERNEL_MESHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);\n    let mesh = ryukei::mesh::tessellate_with(&built.body, &params, &work).map_err(|e| {',
   '''KERNEL_MESHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let zz = std::time::Instant::now();
    let mesh = ryukei::mesh::tessellate_with(&built.body, &params, &work);
    if let Ok(f) = std::env::var("ZZ_MADE") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).create(true).open(f).unwrap();
        let _ = f.write_all(format!("{} {:?} {:.1}\\n", built.hash, params, zz.elapsed().as_secs_f64() * 1e3).replace(", ", ",").as_bytes());
    }
    let mesh = mesh.map_err(|e| {''')
ed('crates/ryucad-app/src/ui/app.rs', 'ctx.request_repaint_after(std::time::Duration::from_millis(100));',
   'ctx.request_repaint_after(std::time::Duration::from_millis(if std::env::var("ZZ_DRAW").is_ok_and(|d| d == "slow") { 1000 } else { 100 }));')

ed('crates/ryucad-app/src/ui/scene.rs', '        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));\n        self.target(device, size);\n',
   """        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        self.target(device, size);
        if std::env::var("ZZ_DRAW").is_ok_and(|d| d == "every") {
            // Scratch: the scene again only 3 s after the last ended.
            static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            let mut l = LAST.lock().unwrap();
            if l.is_some_and(|l| l.elapsed().as_secs_f64() < 3.0) {
                return &self.target.as_ref().expect("made above").shown;
            }
            *l = Some(std::time::Instant::now());
        }
""")
LOG = """        if let Ok(f) = std::env::var("ZZ_MADE") {
            use std::io::Write as _;
            let n = %s;
            let head: String = %s.chars().take(90).filter(|c| !c.is_ascii_digit() && !c.is_whitespace()).collect();
            let mut f = std::fs::OpenOptions::new().append(true).create(true).open(f + ".sent")?;
            let _ = f.write_all(format!("{n} {head}\\n").as_bytes());
        }
"""
ed('crates/ryu-session/src/daemon.rs', '        let _g = lock(&self.write);\n        let mut w = &self.stream;\n',
   LOG % ('line.len() + bytes.map_or(0, <[u8]>::len)', 'line') + '        let _g = lock(&self.write);\n        let mut w = &self.stream;\n')
ed('crates/ryu-session/src/daemon.rs', '        let _g = lock(&self.write);\n        let mut w = std::io::BufWriter::with_capacity(1 << 16, &self.stream);\n',
   LOG % ('match raw { Raw::Result(t) => t.len(), _ => 0 } + bytes.map_or(0, <[u8]>::len)', 'match raw { Raw::Result(t) => &t[..], _ => "error" }') + '        let _g = lock(&self.write);\n        let mut w = std::io::BufWriter::with_capacity(1 << 16, &self.stream);\n')
ed('crates/ryucad-app/src/ui/scene.rs', '        if cutting && self.target.as_ref().is_some_and(|t| t.depth_cut.is_none()) {',
   '        if std::env::var("ZZ_DRAW").is_ok_and(|d| d == "none") {\n            return &self.target.as_ref().expect("made above").shown;\n        }\n        if cutting && self.target.as_ref().is_some_and(|t| t.depth_cut.is_none()) {')
