//! What ryu-cfb's writer writes, its reader reads back.

use ryu_cfb::testing::Builder;
use ryu_cfb::{Cfb, EntryKind};

#[test]
fn what_the_writer_writes_reads_back() {
    let big: Vec<u8> = (0..20_000u32).map(|i| (i * 7) as u8).collect();
    let mut b = Builder::default();
    b.stream("FileHeader", b"head");
    b.stream("Comp/Data", &big);
    b.stream("Comp/PinFrac", &[1, 2, 3]);
    b.storage("Empty");
    let bytes = b.build();
    let c = Cfb::parse(&bytes).unwrap();
    assert_eq!(c.stream("FileHeader").unwrap(), b"head");
    assert_eq!(c.stream("comp/data").unwrap(), big);
    assert_eq!(c.stream("Comp/PinFrac").unwrap(), [1, 2, 3]);
    let walked: Vec<String> = c.walk().into_iter().map(|(p, _)| p).collect();
    // Shorter names first, then by uppercase (MS-CFB 2.6.4).
    assert_eq!(
        walked,
        ["Comp", "Comp/Data", "Comp/PinFrac", "Empty", "FileHeader"]
    );
    assert_eq!(c.entry(c.find("Empty").unwrap()).kind, EntryKind::Storage);
    assert_eq!(b.build(), bytes, "the same bytes every time");
}

#[test]
fn an_empty_stream_and_a_stream_of_exactly_the_cutoff() {
    let mut b = Builder::default();
    b.stream("Empty", b"");
    b.stream("Edge", &vec![9u8; 4096]);
    let c = Cfb::parse(&b.build()).unwrap();
    assert_eq!(c.stream("Empty").unwrap(), b"");
    assert_eq!(c.stream("Edge").unwrap(), vec![9u8; 4096]);
}

/// A real file, read when `RYU_CFB_FILE` names one: its entries printed.
#[test]
fn a_real_file() {
    let Some(path) = std::env::var_os("RYU_CFB_FILE") else {
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let c = Cfb::parse(&bytes).unwrap();
    for (p, i) in c.walk() {
        let size = c.read(i).map(|b| b.len());
        println!("{p} {size:?}");
    }
}
