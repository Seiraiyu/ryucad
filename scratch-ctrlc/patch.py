"""patch.py <tree>: notes in the daemon's log, and the measuring test, the same in both versions."""
import sys, pathlib
t = pathlib.Path(sys.argv[1])
d = t / "crates/ryu-session/src/daemon.rs"
s = d.read_text()
def once(a, b):
    global s
    assert s.count(a) == 1, (s.count(a), a)
    s = s.replace(a, b)
NOW = 'std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())'
once('    let mut v = json!({"cancelled": hit.is_some(), "token": token});',
     '    eprintln!("SCRATCH cancel hit={} {}", hit.is_some(), %s);\n    let mut v = json!({"cancelled": hit.is_some(), "token": token});' % NOW)
once('    Ok((job, Some(key)))', '    eprintln!("SCRATCH registered {}", %s);\n    Ok((job, Some(key)))' % NOW)
once('        lock(&state.running).remove(&k);', '        lock(&state.running).remove(&k);\n        eprintln!("SCRATCH finished {}", %s);' % NOW)
d.write_text(s)
c = t / "crates/ryueda/tests/cli.rs"
c.write_text(c.read_text() + pathlib.Path(__file__).with_name("measure.rs").read_text())
