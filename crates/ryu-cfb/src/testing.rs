//! A writer of version 3 compound files (512-byte sectors), for tests
//! and fuzz targets: every node black, each storage's children a chain of
//! right siblings in MS-CFB's order (a valid, unbalanced tree; MS-CFB
//! §2.6.4 lets a writer colour every node black). Streams under 4,096
//! bytes go to the mini stream, larger ones to sectors of their own. The
//! FAT is kept to the header's 109 DIFAT slots (files up to about 7 MB).

use std::collections::BTreeMap;

const END: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;
const FATSECT: u32 = 0xFFFF_FFFD;
const NONE: u32 = 0xFFFF_FFFF;
const SS: usize = 512;

#[derive(Clone, Debug)]
enum Node {
    Storage(BTreeMap<String, Node>),
    Stream(Vec<u8>),
}

/// A tree of storages and streams, written by [`Builder::build`].
#[derive(Clone, Debug, Default)]
pub struct Builder {
    root: BTreeMap<String, Node>,
}

/// MS-CFB's order: shorter names first, then by uppercase.
fn order(a: &str, b: &str) -> std::cmp::Ordering {
    let len = |s: &str| s.encode_utf16().count();
    len(a)
        .cmp(&len(b))
        .then_with(|| a.to_uppercase().cmp(&b.to_uppercase()))
}

/// One directory entry as written.
struct Dir {
    name: String,
    kind: u8,
    child: u32,
    right: u32,
    start: u32,
    size: u64,
}

/// Everything laid out before sectors are numbered.
#[derive(Default)]
struct Layout {
    dir: Vec<Dir>,
    mini: Vec<u8>,
    minifat: Vec<u32>,
    /// Large streams: their entry and bytes.
    big: Vec<(usize, Vec<u8>)>,
}

impl Layout {
    fn add(&mut self, m: &BTreeMap<String, Node>, parent: usize) {
        let mut names: Vec<&String> = m.keys().collect();
        names.sort_by(|a, b| order(a, b));
        let mut prev: Option<usize> = None;
        for name in names {
            let i = self.dir.len();
            let mut d = Dir {
                name: name.clone(),
                kind: 1,
                child: NONE,
                right: NONE,
                start: END,
                size: 0,
            };
            match &m[name] {
                Node::Stream(b) if b.len() < 4096 => {
                    d.kind = 2;
                    d.size = b.len() as u64;
                    let n = b.len().div_ceil(64);
                    if n > 0 {
                        let start = (self.mini.len() / 64) as u32;
                        for k in 0..n {
                            self.minifat.push(if k + 1 == n {
                                END
                            } else {
                                start + k as u32 + 1
                            });
                        }
                        self.mini.extend_from_slice(b);
                        self.mini.resize(self.mini.len().div_ceil(64) * 64, 0);
                        d.start = start;
                    }
                }
                Node::Stream(b) => {
                    d.kind = 2;
                    d.size = b.len() as u64;
                    self.big.push((i, b.clone()));
                }
                Node::Storage(_) => {}
            }
            self.dir.push(d);
            match prev {
                None => self.dir[parent].child = i as u32,
                Some(p) => self.dir[p].right = i as u32,
            }
            prev = Some(i);
            if let Node::Storage(sub) = &m[name] {
                self.add(sub, i);
            }
        }
    }
}

fn put32(out: &mut [u8], at: usize, v: u32) {
    out[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put16(out: &mut [u8], at: usize, v: u16) {
    out[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

impl Builder {
    fn dir(&mut self, parts: &[&str]) -> &mut BTreeMap<String, Node> {
        let mut at = &mut self.root;
        for p in parts {
            let n = at
                .entry((*p).to_owned())
                .or_insert_with(|| Node::Storage(BTreeMap::new()));
            at = match n {
                Node::Storage(m) => m,
                Node::Stream(_) => panic!("{p} is a stream"),
            };
        }
        at
    }

    /// An empty storage at `path` (`A/B`), and any above it.
    pub fn storage(&mut self, path: &str) {
        let parts: Vec<&str> = path.split('/').collect();
        self.dir(&parts);
    }

    /// A stream at `path` (`A/B/Data`), its storages made as needed.
    pub fn stream(&mut self, path: &str, bytes: &[u8]) {
        let parts: Vec<&str> = path.split('/').collect();
        let (name, dirs) = parts.split_last().expect("a name");
        self.dir(dirs)
            .insert((*name).to_owned(), Node::Stream(bytes.to_vec()));
    }

    /// The file: header, FAT, directory, mini FAT, mini stream, then each
    /// large stream, every run of sectors chained.
    pub fn build(&self) -> Vec<u8> {
        let mut l = Layout::default();
        l.dir.push(Dir {
            name: "Root Entry".into(),
            kind: 5,
            child: NONE,
            right: NONE,
            start: END,
            size: 0,
        });
        l.add(&self.root, 0);
        let secs = |n: usize| n.div_ceil(SS);
        let dir_n = secs(l.dir.len() * 128);
        let minifat_n = secs(l.minifat.len() * 4);
        let mini_n = secs(l.mini.len());
        let big_n: Vec<usize> = l.big.iter().map(|(_, b)| secs(b.len())).collect();
        let data = dir_n + minifat_n + mini_n + big_n.iter().sum::<usize>();
        let mut fat_n = 1;
        while fat_n * (SS / 4) < fat_n + data {
            fat_n += 1;
        }
        assert!(
            fat_n <= 109,
            "the test writer keeps the FAT in the header's DIFAT"
        );
        let mut fat = vec![FREE; fat_n * (SS / 4)];
        for slot in fat.iter_mut().take(fat_n) {
            *slot = FATSECT;
        }
        let mut next = fat_n;
        let mut run = |n: usize| -> u32 {
            let start = next;
            for k in 0..n {
                fat[start + k] = if k + 1 == n {
                    END
                } else {
                    (start + k + 1) as u32
                };
            }
            next += n;
            if n == 0 { END } else { start as u32 }
        };
        let dir_start = run(dir_n);
        let minifat_start = run(minifat_n);
        let mini_start = run(mini_n);
        let big_starts: Vec<u32> = big_n.iter().map(|&n| run(n)).collect();
        l.dir[0].start = mini_start;
        l.dir[0].size = l.mini.len() as u64;
        for (k, (e, _)) in l.big.iter().enumerate() {
            l.dir[*e].start = big_starts[k];
        }

        let mut out = vec![0u8; SS * (1 + fat_n + data)];
        out[..8].copy_from_slice(&crate::read::SIGNATURE);
        put16(&mut out, 0x18, 0x3E);
        put16(&mut out, 0x1A, 3);
        put16(&mut out, 0x1C, 0xFFFE);
        put16(&mut out, 0x1E, 9);
        put16(&mut out, 0x20, 6);
        put32(&mut out, 0x2C, fat_n as u32);
        put32(&mut out, 0x30, dir_start);
        put32(&mut out, 0x38, 4096);
        put32(&mut out, 0x3C, minifat_start);
        put32(&mut out, 0x40, minifat_n as u32);
        put32(&mut out, 0x44, END);
        for k in 0..109 {
            put32(
                &mut out,
                0x4C + 4 * k,
                if k < fat_n { k as u32 } else { FREE },
            );
        }
        let at = |s: u32| (s as usize + 1) * SS;
        for (k, v) in fat.iter().enumerate() {
            put32(&mut out, SS + 4 * k, *v);
        }
        if dir_n > 0 {
            let d0 = at(dir_start);
            for (k, d) in l.dir.iter().enumerate() {
                let e = d0 + k * 128;
                let units: Vec<u16> = d.name.encode_utf16().collect();
                for (j, u) in units.iter().enumerate() {
                    put16(&mut out, e + 2 * j, *u);
                }
                put16(&mut out, e + 0x40, ((units.len() + 1) * 2) as u16);
                out[e + 0x42] = d.kind;
                out[e + 0x43] = 1;
                put32(&mut out, e + 0x44, NONE);
                put32(&mut out, e + 0x48, d.right);
                put32(&mut out, e + 0x4C, d.child);
                put32(&mut out, e + 0x74, d.start);
                out[e + 0x78..e + 0x80].copy_from_slice(&d.size.to_le_bytes());
            }
            for k in l.dir.len()..dir_n * (SS / 128) {
                let e = d0 + k * 128;
                for f in [0x44, 0x48, 0x4C] {
                    put32(&mut out, e + f, NONE);
                }
            }
        }
        if minifat_n > 0 {
            let m0 = at(minifat_start);
            for k in 0..minifat_n * (SS / 4) {
                put32(
                    &mut out,
                    m0 + 4 * k,
                    l.minifat.get(k).copied().unwrap_or(FREE),
                );
            }
        }
        if mini_n > 0 {
            let s0 = at(mini_start);
            out[s0..s0 + l.mini.len()].copy_from_slice(&l.mini);
        }
        for (k, (_, b)) in l.big.iter().enumerate() {
            let s0 = at(big_starts[k]);
            out[s0..s0 + b.len()].copy_from_slice(b);
        }
        out
    }
}
