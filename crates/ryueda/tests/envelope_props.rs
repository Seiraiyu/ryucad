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

/// fuzz.yml run 47440412735's `ivVE`: once thousands of overlapping
/// holes, past libFuzzer's 2 GB; now a bounded set.
#[test]
fn the_out_of_memory_input_stays_bounded() {
    envelope_bytes::check(&[0x8a, 0xf5, 0x44]);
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

/// ryueda 20.A (#1380): the plate's thickness warns exactly when the
/// board's 1.6 mm `jlc-2l` stackup is more than a micrometre off it.
#[test]
fn a_thickness_warns_exactly_when_the_stackup_differs() {
    for t in [
        1_600_000, 1_599_000, 1_601_000, 1_601_001, 1_586_200, 400_000, 3_200_000,
    ] {
        let mut d = ryu_mcad::envelope::testing::plate();
        d.thickness_nm = Some(t);
        let mut data = vec![0u8];
        data.extend(ryu_mcad::envelope::to_text(&d).into_bytes());
        let v = envelope_bytes::answer(&data).unwrap_or_else(|e| panic!("{t}: {e:?}"));
        let warned = v["warnings"][0]["code"] == "envelope_thickness_differs";
        assert_eq!(warned, (1_600_000 - t).abs() > 1_000, "{t}: {v}");
    }
}
