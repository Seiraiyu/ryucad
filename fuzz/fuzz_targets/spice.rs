//! SPICE text from bytes (ryueda 12.A): the deck reader never panics,
//! reads the same bytes the same way twice, and every line it reports
//! is one of the input's.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let a = ryu_spice::deck::read(data);
    assert_eq!(a, ryu_spice::deck::read(data));
    let physical = data.split(|b| *b == b'\n').count();
    for l in ryu_spice::deck::lines(data) {
        assert!(l.number >= 1 && l.number <= physical);
    }
    for p in &a.problems {
        assert!(p.line >= 1 && p.line <= physical);
    }
    for s in &a.subckts {
        assert!(s.line >= 1 && s.line <= physical);
    }
    for m in &a.models {
        assert!(m.line >= 1 && m.line <= physical);
    }
    for i in &a.includes {
        assert!(i.line >= 1 && i.line <= physical);
    }
    if let Some(e) = a.encrypted {
        assert!(e >= 1 && e <= physical);
    }
});
