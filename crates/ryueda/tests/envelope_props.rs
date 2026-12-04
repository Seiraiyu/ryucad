//! Seeded envelopes applied as dry runs (the fuzz target `envelope`'s
//! check, ryueda 9.C): never an internal error, never a panic.

mod envelope_bytes;

/// The harness applies what it should: the plate as written does.
#[test]
fn the_unmutated_plate_applies() {
    let v = envelope_bytes::answer(&[]).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        v["written"]["added"].as_array().map(Vec::len),
        Some(6),
        "{v}"
    );
}

#[test]
fn seeded_envelopes_apply_or_refuse() {
    let mut x: u64 = 0x9c;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let cases = if cfg!(debug_assertions) { 16 } else { 160 };
    for _ in 0..cases {
        let n = (next() % 24) as usize;
        let data: Vec<u8> = (0..n).map(|_| next() as u8).collect();
        envelope_bytes::check(&data);
    }
}
