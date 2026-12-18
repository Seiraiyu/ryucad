//! The design import's writer from bytes (ryueda 11.B): 11.A's KiCad
//! demo project read once into the import model, then mutated as the
//! bytes say (nets, ports and blocks removed, pins and instance ports
//! pointed at keys that may not exist, designators, values and footprints
//! changed, library items dropped, tracks' pads renamed) and planned into a
//! new project, the plan's project then loaded. Each is a plan or a typed
//! refusal: a key the model names and no block declares is `internal`,
//! never a panic. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_session::job::Job;
use ryueda::import::model::{Import, Key, NetRef, To};
use std::sync::Mutex;

const FILES: [(&str, &str); 6] = [
    (
        "ryu_demo.kicad_pro",
        include_str!("../../crates/ryueda/tests/data/kicad/project/ryu_demo.kicad_pro"),
    ),
    (
        "ryu_demo.kicad_sch",
        include_str!("../../crates/ryueda/tests/data/kicad/project/ryu_demo.kicad_sch"),
    ),
    (
        "chan.kicad_sch",
        include_str!("../../crates/ryueda/tests/data/kicad/project/chan.kicad_sch"),
    ),
    (
        "power.kicad_sch",
        include_str!("../../crates/ryueda/tests/data/kicad/project/power.kicad_sch"),
    ),
    (
        "ryu_demo.kicad_pcb",
        include_str!("../../crates/ryueda/tests/data/kicad/project/ryu_demo.kicad_pcb"),
    ),
    (
        "ryu_demo.kicad_dru",
        include_str!("../../crates/ryueda/tests/data/kicad/project/ryu_demo.kicad_dru"),
    ),
];

/// The demo's model, read once. Not a `OnceLock`: the reader runs rayon
/// work, which must never run inside `get_or_init`.
static MODEL: Mutex<Option<Import>> = Mutex::new(None);

fn model() -> Import {
    let mut held = MODEL.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(m) = held.as_ref() {
        return m.clone();
    }
    let dir = std::env::temp_dir().join(format!(
        "ryueda-fuzz-import-write-src-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in FILES {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let (m, _) =
        ryueda::kicad::project::read_project(&dir.join("ryu_demo.kicad_pro"), &Job::default())
            .expect("the demo reads");
    *held = Some(m.clone());
    m
}

/// A key from a small alphabet: some the model holds, some not.
fn key(kind: &'static str, b: u8, have: &[Key]) -> Key {
    if b & 1 == 0 && !have.is_empty() {
        have[usize::from(b >> 1) % have.len()].clone()
    } else {
        Key::new(kind, format!("fuzz:{}", b % 7))
    }
}

fn mutate(m: &mut Import, bytes: &[u8]) {
    let Some(d) = m.design.as_mut() else {
        return;
    };
    let blocks: Vec<Key> = d.blocks.keys().cloned().collect();
    let nets: Vec<Key> = d
        .blocks
        .values()
        .flat_map(|b| b.nets.keys().cloned())
        .collect();
    let ports: Vec<Key> = d
        .blocks
        .values()
        .flat_map(|b| b.ports.keys().cloned())
        .collect();
    for pair in bytes.chunks(2) {
        let (op, b) = (pair[0], pair.get(1).copied().unwrap_or(0));
        let bk = &blocks[usize::from(b) % blocks.len()];
        let Some(block) = d.blocks.get_mut(bk) else {
            continue;
        };
        match op % 10 {
            0 => {
                let k = nets.get(usize::from(b) % nets.len().max(1)).cloned();
                if let Some(k) = k {
                    block.nets.remove(&k);
                }
            }
            1 => {
                if let Some(c) = block.components.values_mut().nth(usize::from(b) % 4) {
                    if let Some(t) = c.pins.values_mut().next() {
                        *t = To::Net(key("net", b, &nets));
                    }
                }
            }
            2 => {
                if let Some(c) = block.components.values_mut().nth(usize::from(b) % 4) {
                    if let Some(t) = c.pins.values_mut().last() {
                        *t = To::Port(key("port", b, &ports));
                    }
                }
            }
            3 => {
                if let Some(i) = block.instances.values_mut().next() {
                    i.of = key("block", b, &blocks);
                }
            }
            4 => {
                let k = ports.get(usize::from(b) % ports.len().max(1)).cloned();
                if let Some(k) = k {
                    block.ports.remove(&k);
                }
            }
            5 => {
                if let Some(c) = block.components.values_mut().nth(usize::from(b) % 4) {
                    c.refdes = ["", "R?", "R1", "U1", "!"][usize::from(b) % 5].into();
                    c.value = (b & 1 == 0).then(|| "22k".into());
                }
            }
            6 => {
                if let Some(c) = block.components.values_mut().nth(usize::from(b) % 4) {
                    c.footprint = (b & 1 == 0).then(|| format!("fuzz {b}"));
                }
            }
            7 => {
                let k = m.library.symbols.keys().nth(usize::from(b) % 3).cloned();
                if let Some(k) = k {
                    m.library.symbols.remove(&k);
                }
                return;
            }
            8 => {
                if let Some(board) = m.boards.values_mut().next()
                    && let Some((r, _)) = board.tracks.values_mut().nth(usize::from(b) % 8)
                {
                    *r = NetRef::Pad(vec![key("component", b, &[])], format!("{b}"));
                }
                return;
            }
            _ => {
                if blocks.len() > 1 && *bk != d.root {
                    d.blocks.remove(bk);
                }
                return;
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let mut m = model();
    mutate(&mut m, data);
    let root =
        std::env::temp_dir().join(format!("ryueda-fuzz-import-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    if ryueda::server::init(&root, None, false).is_err() {
        return;
    }
    let Ok(session) = ryueda::session::Session::open(&root) else {
        return;
    };
    let name = ryueda::id::Id::parse("demo", "import").unwrap();
    if let Ok(planned) = ryueda::import::write::plan(&session, &name, &m, &Default::default()) {
        let _ = ryueda::write::proposed_with(&session, &planned.writes, &planned.blobs)
            .map(|p| p.faults());
    }
});
