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

# Scratch (#2612): who each request waited for. `<µs> <event> <conn> <detail>`.
p = 'crates/ryu-doc/src/source.rs'
s = open(f'{top}/{p}').read()
if 'zz_trace' not in s:
    s += '''
/// Scratch (#2612): a line of the trace at `ZZ_TRACE`.
pub fn zz_trace(event: &str, conn: usize, detail: &str) {
    use std::io::Write as _;
    static F: std::sync::OnceLock<Option<std::fs::File>> = std::sync::OnceLock::new();
    let f = F.get_or_init(|| {
        let p = std::env::var_os("ZZ_TRACE")?;
        std::fs::OpenOptions::new().append(true).create(true).open(p).ok()
    });
    if let Some(mut f) = f.as_ref() {
        let us = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros();
        let _ = f.write_all(format!("{us} {event} {conn:x} {detail}\\n").as_bytes());
    }
}
'''
    a = '            f.sync_all()?;\n'
    assert s.count(a) == 1
    s = s.replace(a, '            zz_trace("sync", 0, "atomic");\n            f.sync_all()?;\n            zz_trace("synced", 0, "atomic");\n')
    a = '    f.sync_all()\n'
    assert s.count(a) == 1
    s = s.replace(a, '    zz_trace("sync", 1, "batch");\n    let r = f.sync_all();\n    zz_trace("synced", 1, "batch");\n    r\n')
    open(f'{top}/{p}', 'w').write(s)
D = 'crates/ryu-session/src/daemon.rs'
T = 'ryu_doc::source::zz_trace'
C = 'Arc::as_ptr(conn) as usize'
ed(D, '                        let asked = Instant::now();\n                        let gone = || {',
   f'                        {T}("arrive", {C}, &method);\n                        let asked = Instant::now();\n                        let gone = || {{')
ed(D, '                        let holding = Instant::now();\n', f'                        let holding = Instant::now();\n                        {T}("locked", {C}, &method);\n')
ed(D, '                        drop(writing);\n                        drop(core);\n', f'                        drop(writing);\n                        drop(core);\n                        {T}("free", {C}, &method);\n')
ed(D, '        if sent.is_err() {\n            if let Some(s) = subscribed {', f'        {T}("sent", {C}, "-");\n        if sent.is_err() {{\n            if let Some(s) = subscribed {{')
ed(D, '        let mut core = watcher.core.lock();\n        let before = core.live.snapshot();\n', f'        let mut core = watcher.core.lock();\n        {T}("locked", 1, "watcher");\n        let before = core.live.snapshot();\n')
ed(D, '        drop(core);\n        // Idle only with', f'        drop(core);\n        {T}("free", 1, "watcher");\n        // Idle only with')

# Scratch (#2612): the steps before a write has the lock.
ed(D, '    let asked = Instant::now();\n    let mut c = core.lock();\n    let mut waited = asked.elapsed();\n',
   f'    let asked = Instant::now();\n    let mut c = core.lock();\n    {T}("step", 9, "has the core");\n    let mut waited = asked.elapsed();\n')
ed(D, '    let Some(prepared) = prepared else {\n', f'    {T}("step", 9, "prepared");\n    let Some(prepared) = prepared else {{\n')
ed(D, '        r => return (core, r),\n    }\n    drop(core);\n', f'        r => return (core, r),\n    }}\n    {T}("step", 9, "another holds the write lock");\n    drop(core);\n')
L = 'crates/ryu-session/src/lock.rs'
ed(L, '    let Some(file) = open(&path) else {\n', f'    {T}("step", 9, "opening the lock file");\n    let Some(file) = open(&path) else {{\n')
ed(L, '    match file.try_lock() {\n', f'    {T}("step", 9, "locking it");\n    match file.try_lock() {{\n')
ed(L, '    let _ = std::fs::write(&writer, me.to_string());\n', f'    {T}("step", 9, "naming the writer");\n    let _ = std::fs::write(&writer, me.to_string());\n    {T}("step", 9, "named");\n')
