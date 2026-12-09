//! Every chain fault refused (design 1145): a valid file from ryu-cfb's
//! writer, broken in one place, is refused with `Corrupt`, never read
//! past or looped on.

use ryu_cfb::testing::Builder;
use ryu_cfb::{Cfb, Reason};

fn file() -> Vec<u8> {
    let mut b = Builder::default();
    b.stream("Big", &vec![7u8; 20_000]);
    b.stream("Small", b"0123456789");
    b.build()
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn put(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Where FAT entry `k` is: the FAT's first sector is the header's DIFAT[0].
fn fat_entry(b: &[u8], k: u32) -> usize {
    (u32_at(b, 0x4C) as usize + 1) * 512 + 4 * k as usize
}

/// Where directory entry `k` is.
fn dir_entry(c: &Cfb, k: usize) -> usize {
    (c.dir_start() as usize + 1) * 512 + 128 * k
}

fn big_start(c: &Cfb) -> u32 {
    c.start_of(c.find("Big").unwrap())
}

#[test]
fn a_cycle_in_a_streams_chain_is_corrupt() {
    let mut b = file();
    let s = big_start(&Cfb::parse(&b).unwrap());
    let at = fat_entry(&b, s + 1);
    put(&mut b, at, s);
    let c = Cfb::parse(&b).unwrap();
    assert_eq!(c.stream("Big").unwrap_err().reason, Reason::Corrupt);
}

#[test]
fn a_sector_past_the_file_is_corrupt() {
    let mut b = file();
    let s = big_start(&Cfb::parse(&b).unwrap());
    let at = fat_entry(&b, s);
    put(&mut b, at, 100_000);
    let c = Cfb::parse(&b).unwrap();
    assert_eq!(c.stream("Big").unwrap_err().reason, Reason::Corrupt);
}

#[test]
fn a_chain_ending_too_soon_is_corrupt() {
    let mut b = file();
    let s = big_start(&Cfb::parse(&b).unwrap());
    let at = fat_entry(&b, s + 3);
    put(&mut b, at, 0xFFFF_FFFE);
    let c = Cfb::parse(&b).unwrap();
    assert_eq!(c.stream("Big").unwrap_err().reason, Reason::Corrupt);
}

#[test]
fn a_truncated_file_is_corrupt() {
    let b = file();
    let cut = &b[..b.len() - 1024];
    let r = Cfb::parse(cut).and_then(|c| c.stream("Big"));
    assert_eq!(r.unwrap_err().reason, Reason::Corrupt);
}

#[test]
fn a_size_larger_than_the_file_is_refused_before_reading() {
    let mut b = file();
    let c = Cfb::parse(&b).unwrap();
    let at = dir_entry(&c, c.find("Big").unwrap()) + 0x78;
    put(&mut b, at, u32::MAX);
    let c = Cfb::parse(&b).unwrap();
    assert_eq!(c.stream("Big").unwrap_err().reason, Reason::Corrupt);
}

#[test]
fn a_tree_that_loops_is_corrupt() {
    let mut b = file();
    let c = Cfb::parse(&b).unwrap();
    let k = c.find("Small").unwrap();
    let at = dir_entry(&c, k) + 0x48;
    put(&mut b, at, k as u32);
    assert_eq!(Cfb::parse(&b).err().unwrap().reason, Reason::Corrupt);
}

#[test]
fn an_entry_named_past_the_directory_is_corrupt() {
    let mut b = file();
    let c = Cfb::parse(&b).unwrap();
    let at = dir_entry(&c, 0) + 0x4C;
    put(&mut b, at, 10_000);
    assert_eq!(Cfb::parse(&b).err().unwrap().reason, Reason::Corrupt);
}

#[test]
fn a_mini_chain_past_the_mini_stream_is_corrupt() {
    let mut b = file();
    let c = Cfb::parse(&b).unwrap();
    let at = dir_entry(&c, c.find("Small").unwrap()) + 0x74;
    put(&mut b, at, 5_000);
    let c = Cfb::parse(&b).unwrap();
    assert_eq!(c.stream("Small").unwrap_err().reason, Reason::Corrupt);
}

#[test]
fn a_fat_sector_count_past_the_file_is_corrupt() {
    let mut b = file();
    put(&mut b, 0x2C, 1_000);
    let e = Cfb::parse(&b).err().unwrap();
    assert_eq!((e.reason, e.offset), (Reason::Corrupt, Some(0x2C)));
}

#[test]
fn a_difat_chain_that_loops_is_corrupt() {
    // Two FAT sectors declared, one listed in the header; the DIFAT chain
    // points at a sector that names itself as next.
    let mut b = file();
    put(&mut b, 0x2C, 2);
    put(&mut b, 0x48, 5);
    put(&mut b, 0x44, 2);
    let d = (2 + 1) * 512;
    for k in 0..127 {
        put(&mut b, d + 4 * k, 0xFFFF_FFFF);
    }
    put(&mut b, d + 4 * 127, 2);
    let e = Cfb::parse(&b).err().unwrap();
    assert_eq!(e.reason, Reason::Corrupt);
}
