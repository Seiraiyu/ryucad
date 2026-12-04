//! Seeded PCBA documents imported as dry runs (the fuzz target `pcba`'s
//! check, ryueda 9.B): never an internal error, never a panic.

mod pcba_bytes;

#[test]
fn seeded_pcba_documents_import_or_refuse() {
    let mut g = ryukei_testkit::Lcg::new(0x9b);
    let cases = if cfg!(debug_assertions) { 12 } else { 120 };
    for _ in 0..cases {
        let n = (g.next_u64() % 24) as usize;
        let data: Vec<u8> = (0..n).map(|_| g.next_u64() as u8).collect();
        pcba_bytes::check(&data);
    }
}
