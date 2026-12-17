//! Capture's EDIF (ryueda 11.E): the bytes as a whole file, and as one
//! form replacing a list of a fixture (the first byte picks the list),
//! each parsed in the EDIF dialect and imported by `ryueda::edif::read`
//! over a file of this process's. Each gives a value or a typed fault; any
//! panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_session::job::Job;
use ryueda::kicad::sexpr::{Dialect, parse_with};
use std::path::PathBuf;
use std::sync::OnceLock;

const FIXTURES: [&str; 2] = [
    include_str!("../../crates/ryueda/tests/data/edif/capture-small.edf"),
    include_str!("../../crates/ryueda/tests/data/edif/capture-hier.edf"),
];

fn file() -> &'static PathBuf {
    static F: OnceLock<PathBuf> = OnceLock::new();
    F.get_or_init(|| {
        std::env::temp_dir().join(format!("ryueda-fuzz-edif-{}.edf", std::process::id()))
    })
}

fn read(text: &str) {
    let _ = parse_with(text, Dialect::Edif);
    std::fs::write(file(), text).unwrap();
    let _ = ryueda::edif::read(file(), &Job::default());
}

/// The end of the list opening at `at` (its closing parenthesis), if any.
fn list_end(text: &str, at: usize) -> Option<usize> {
    let mut depth = 0i64;
    let mut quoted = false;
    for (i, c) in text[at..].char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return Some(at + i);
                }
            }
            _ => {}
        }
    }
    None
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    read(&String::from_utf8_lossy(data));
    let fixture = FIXTURES[usize::from(pick) % FIXTURES.len()];
    let opens: Vec<usize> = fixture.match_indices('(').map(|(i, _)| i).collect();
    let at = opens[usize::from(pick / 2) * 13 % opens.len()];
    let Some(end) = list_end(fixture, at) else {
        return;
    };
    let form = String::from_utf8_lossy(rest);
    read(&format!(
        "{}{}{}",
        &fixture[..at],
        form,
        &fixture[end + 1..]
    ));
});
