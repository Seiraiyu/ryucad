//! IPC-2581 from any writer (ryueda 11.E): the bytes as a whole file, and
//! as one element's attributes swapped into a fixture (the first byte
//! picks the element), each parsed by `ryu_ipc2581::parse` and imported by
//! `ryueda::ipc2581::read` over a file of this process's. Each gives a
//! value or a typed fault; any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_session::job::Job;
use std::path::PathBuf;
use std::sync::OnceLock;

const FIXTURES: [&str; 2] = [
    include_str!("../../crates/ryueda/tests/data/ipc2581/allegro-small.xml"),
    include_str!("../../crates/ryueda/tests/data/ipc2581/capture-small.xml"),
];

fn file() -> &'static PathBuf {
    static F: OnceLock<PathBuf> = OnceLock::new();
    F.get_or_init(|| {
        std::env::temp_dir().join(format!("ryueda-fuzz-ipc2581-{}.xml", std::process::id()))
    })
}

fn read(text: &str) {
    let _ = ryu_ipc2581::parse::parse(text);
    std::fs::write(file(), text).unwrap();
    let _ = ryueda::ipc2581::read(file(), &Job::default());
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    read(&String::from_utf8_lossy(data));
    // One element's attributes replaced by the rest.
    let fixture = FIXTURES[usize::from(pick) % FIXTURES.len()];
    let opens: Vec<usize> = fixture.match_indices('<').map(|(i, _)| i).collect();
    let Some(&at) = opens.get(usize::from(pick / 2) * 7 % opens.len().max(1)) else {
        return;
    };
    let after = &fixture[at..];
    let Some(name_end) = after.find(|c: char| c.is_whitespace() || c == '>' || c == '/') else {
        return;
    };
    let Some(close) = after.find('>') else { return };
    if close <= name_end {
        return;
    }
    let attrs = String::from_utf8_lossy(rest);
    let swapped = format!(
        "{}{} {}{}",
        &fixture[..at],
        &after[..name_end],
        attrs.replace('>', ""),
        &after[close..]
    );
    read(&swapped);
});
