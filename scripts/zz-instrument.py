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
ed('crates/ryucad-app/src/ui/scene.rs', '        self.target(device, size);\n        if cutting',
   '        self.target(device, size);\n        if std::env::var("ZZ_DRAW").is_ok_and(|d| d == "none") {\n            return &self.target.as_ref().expect("made above").shown;\n        }\n        if cutting')
ed('crates/ryucad-app/src/ui/app.rs', 'ctx.request_repaint_after(std::time::Duration::from_millis(100));',
   'ctx.request_repaint_after(std::time::Duration::from_millis(if std::env::var("ZZ_DRAW").is_ok_and(|d| d == "slow") { 1000 } else { 100 }));')
