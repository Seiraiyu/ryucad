//! The reader: MS-CFB §2 (structures) and §3 (examples).

/// Every compound file's first eight bytes (MS-CFB §2.2).
pub const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Why a compound file was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Not a compound file at all (its signature).
    NotCompound,
    /// A version or sector size MS-CFB doesn't define.
    Unsupported,
    /// A field, chain or tree that breaks MS-CFB's rules.
    Corrupt,
    /// No entry at the path asked for.
    NotFound,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CfbError {
    pub reason: Reason,
    pub message: String,
    /// Where in the file, when one place is to blame.
    pub offset: Option<u64>,
}

impl std::fmt::Display for CfbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.offset {
            Some(o) => write!(f, "{} (at byte {o})", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for CfbError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Root,
    Storage,
    Stream,
}

/// A directory entry, its children resolved (storages' in MS-CFB's
/// order: shorter names first, then by uppercase code units).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// A stream's size; the root's is the mini stream's.
    pub size: u64,
    pub(crate) start: u32,
    pub children: Vec<usize>,
}

/// A compound file, its tables read and checked; streams are read on
/// demand, each chain checked then.
pub struct Cfb {
    pub(crate) bytes: Vec<u8>,
    pub(crate) sector: usize,
    pub(crate) fat: Vec<u32>,
    pub(crate) minifat: Vec<u32>,
    pub(crate) mini: Vec<u8>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) dir_start: u32,
}

pub(crate) const MAXREGSECT: u32 = 0xFFFF_FFFA;
pub(crate) const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
pub(crate) const FREESECT: u32 = 0xFFFF_FFFF;
pub(crate) const NOSTREAM: u32 = 0xFFFF_FFFF;
/// Streams smaller than this live in the mini stream (MS-CFB §2.2).
const CUTOFF: u64 = 4096;
/// A mini sector's size (MS-CFB §2.2: mini sector shift 6).
const MINI: usize = 64;

fn err(reason: Reason, message: impl Into<String>, offset: Option<u64>) -> CfbError {
    CfbError {
        reason,
        message: message.into(),
        offset,
    }
}

fn corrupt(message: impl Into<String>, offset: u64) -> CfbError {
    err(Reason::Corrupt, message, Some(offset))
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The header's fields this reader uses (MS-CFB §2.2).
struct Header {
    major: u16,
    sector: usize,
    fat_sectors: u32,
    dir_start: u32,
    minifat_start: u32,
    minifat_sectors: u32,
    difat_start: u32,
    difat_sectors: u32,
}

fn header(b: &[u8]) -> Result<Header, CfbError> {
    if b.len() < 512 || b[..8] != SIGNATURE {
        return Err(err(
            Reason::NotCompound,
            "not a compound file: its signature",
            Some(0),
        ));
    }
    if u16_at(b, 0x1C) != 0xFFFE {
        return Err(corrupt("its byte order isn't little-endian", 0x1C));
    }
    let major = u16_at(b, 0x1A);
    let shift = u16_at(b, 0x1E);
    let sector = match (major, shift) {
        (3, 9) => 512,
        (4, 12) => 4096,
        _ => {
            return Err(err(
                Reason::Unsupported,
                format!(
                    "version {major} with sector shift {shift}: MS-CFB defines 3 with 9 and 4 with 12"
                ),
                Some(0x1A),
            ));
        }
    };
    if u16_at(b, 0x20) != 6 {
        return Err(corrupt("its mini sector shift isn't 6", 0x20));
    }
    if u32_at(b, 0x38) != 4096 {
        return Err(corrupt("its mini stream cutoff isn't 4096", 0x38));
    }
    if b.len() < sector {
        return Err(corrupt("shorter than its header sector", 0));
    }
    Ok(Header {
        major,
        sector,
        fat_sectors: u32_at(b, 0x2C),
        dir_start: u32_at(b, 0x30),
        minifat_start: u32_at(b, 0x3C),
        minifat_sectors: u32_at(b, 0x40),
        difat_start: u32_at(b, 0x44),
        difat_sectors: u32_at(b, 0x48),
    })
}

/// The sectors of the chain from `start`, through `table` (the FAT or the
/// mini FAT), every one below `limit` (the sectors the file or mini
/// stream holds) and seen once. With `need`, exactly that many: a chain
/// ending sooner is refused, one going on is cut (MS-CFB says it mustn't,
/// and nothing past the stream's size is read). `at` is where the chain
/// was named, for the error.
pub(crate) fn chain(
    table: &[u32],
    start: u32,
    need: Option<usize>,
    limit: usize,
    at: u64,
) -> Result<Vec<u32>, CfbError> {
    let mut out = Vec::new();
    let mut seen = vec![false; limit.min(table.len())];
    let mut s = start;
    loop {
        if need.is_some_and(|n| out.len() == n) {
            return Ok(out);
        }
        if s == ENDOFCHAIN {
            return match need {
                Some(n) => Err(corrupt(
                    format!("a chain of {} sectors where {n} are needed", out.len()),
                    at,
                )),
                None => Ok(out),
            };
        }
        let i = s as usize;
        if s > MAXREGSECT || i >= seen.len() {
            return Err(corrupt(
                format!("sector {s} in a chain is past the file"),
                at,
            ));
        }
        if seen[i] {
            return Err(corrupt(format!("a chain comes back to sector {s}"), at));
        }
        seen[i] = true;
        out.push(s);
        s = table[i];
    }
}

/// Sector `s`'s bytes, clipped to the file (a short last sector is
/// allowed; what a stream needs past the end is refused by its reader).
fn sector_of(b: &[u8], sector: usize, s: u32) -> &[u8] {
    let from = (s as usize + 1).saturating_mul(sector).min(b.len());
    let to = from.saturating_add(sector).min(b.len());
    &b[from..to]
}

/// The FAT: the header's 109 DIFAT slots, then the DIFAT chain's
/// (MS-CFB §2.5), exactly `fat_sectors` of them, each a sector of the
/// file; their entries in order (MS-CFB §2.3).
fn fat(b: &[u8], h: &Header, n: usize) -> Result<Vec<u32>, CfbError> {
    let want = h.fat_sectors as usize;
    if want > n {
        return Err(corrupt(
            format!("{want} FAT sectors in a file of {n} sectors"),
            0x2C,
        ));
    }
    let mut list: Vec<u32> = (0..109).map(|k| u32_at(b, 0x4C + 4 * k)).collect();
    let per = h.sector / 4;
    let mut seen = vec![false; n];
    let mut d = h.difat_start;
    let mut count = 0u32;
    while d != ENDOFCHAIN && list.iter().filter(|&&s| s != FREESECT).count() < want {
        let i = d as usize;
        if d > MAXREGSECT || i >= n || seen[i] || count >= h.difat_sectors {
            return Err(corrupt(
                format!("the DIFAT chain is broken at sector {d}"),
                0x44,
            ));
        }
        seen[i] = true;
        count += 1;
        let sec = sector_of(b, h.sector, d);
        if sec.len() < h.sector {
            return Err(corrupt(
                format!("DIFAT sector {d} runs past the file"),
                0x44,
            ));
        }
        list.extend((0..per - 1).map(|k| u32_at(sec, 4 * k)));
        d = u32_at(sec, 4 * (per - 1));
    }
    let fat_secs: Vec<u32> = list
        .into_iter()
        .filter(|&s| s != FREESECT)
        .take(want)
        .collect();
    if fat_secs.len() < want {
        return Err(corrupt(
            format!(
                "{} FAT sectors listed where {want} are declared",
                fat_secs.len()
            ),
            0x2C,
        ));
    }
    let mut out = Vec::with_capacity(want * per);
    for s in fat_secs {
        if s > MAXREGSECT || s as usize >= n {
            return Err(corrupt(format!("FAT sector {s} is past the file"), 0x4C));
        }
        let sec = sector_of(b, h.sector, s);
        if sec.len() < h.sector {
            return Err(corrupt(format!("FAT sector {s} runs past the file"), 0x4C));
        }
        out.extend((0..per).map(|k| u32_at(sec, 4 * k)));
    }
    Ok(out)
}

/// A directory entry as stored (MS-CFB §2.6.1), before its tree is walked.
struct Raw {
    name: String,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

/// Every directory entry, `count` of them read from `dir` (the directory
/// stream), names decoded and fields judged.
fn raw_entries(dir: &[u8], major: u16, at: u64) -> Result<Vec<Raw>, CfbError> {
    let count = dir.len() / 128;
    let mut out = Vec::with_capacity(count);
    for k in 0..count {
        let e = &dir[k * 128..k * 128 + 128];
        let here = at + (k * 128) as u64;
        let name_len = usize::from(u16_at(e, 0x40));
        let kind = e[0x42];
        if !matches!(kind, 0 | 1 | 2 | 5) {
            return Err(corrupt(
                format!("directory entry {k} has type {kind}"),
                here + 0x42,
            ));
        }
        if name_len > 64 || name_len % 2 != 0 || (kind != 0 && name_len < 2) {
            return Err(corrupt(
                format!("directory entry {k}'s name is {name_len} bytes"),
                here + 0x40,
            ));
        }
        let units: Vec<u16> = (0..(name_len / 2).saturating_sub(1))
            .map(|j| u16_at(e, 2 * j))
            .collect();
        let name = String::from_utf16(&units)
            .map_err(|_| corrupt(format!("directory entry {k}'s name isn't UTF-16"), here))?;
        let mut size = u64::from(u32_at(e, 0x78)) | (u64::from(u32_at(e, 0x7C)) << 32);
        if major == 3 {
            // A version 3 size's high half is garbage from old writers
            // (MS-CFB §2.6.3).
            size &= 0xFFFF_FFFF;
        }
        out.push(Raw {
            name,
            kind,
            left: u32_at(e, 0x44),
            right: u32_at(e, 0x48),
            child: u32_at(e, 0x4C),
            start: u32_at(e, 0x74),
            size,
        });
    }
    Ok(out)
}

/// Each entry's place in the tree: storages' children by an in-order walk
/// of their sibling trees (MS-CFB §2.6.4), every entry placed at most once.
fn tree(raw: &[Raw], at: u64) -> Result<Vec<Entry>, CfbError> {
    let n = raw.len();
    if n == 0 || raw[0].kind != 5 {
        return Err(corrupt("the first directory entry isn't the root", at));
    }
    let mut entries: Vec<Entry> = raw
        .iter()
        .map(|r| Entry {
            name: r.name.clone(),
            kind: match r.kind {
                5 => EntryKind::Root,
                1 => EntryKind::Storage,
                _ => EntryKind::Stream,
            },
            size: r.size,
            start: r.start,
            children: Vec::new(),
        })
        .collect();
    let mut placed = vec![false; n];
    placed[0] = true;
    let id = |v: u32, from: usize| -> Result<Option<usize>, CfbError> {
        if v == NOSTREAM {
            return Ok(None);
        }
        let i = v as usize;
        if i >= n {
            return Err(corrupt(
                format!("directory entry {from} names entry {v}, past the directory"),
                at + (from * 128) as u64,
            ));
        }
        Ok(Some(i))
    };
    let mut storages = vec![0usize];
    while let Some(st) = storages.pop() {
        let mut kids = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        let mut cur = id(raw[st].child, st)?;
        loop {
            while let Some(c) = cur {
                if placed[c] || !matches!(raw[c].kind, 1 | 2) {
                    return Err(corrupt(
                        format!(
                            "directory entry {c} is in a tree twice, or isn't a storage or stream"
                        ),
                        at + (c * 128) as u64,
                    ));
                }
                placed[c] = true;
                stack.push(c);
                cur = id(raw[c].left, c)?;
            }
            let Some(c) = stack.pop() else { break };
            kids.push(c);
            if raw[c].kind == 1 {
                storages.push(c);
            }
            cur = id(raw[c].right, c)?;
        }
        entries[st].children = kids;
    }
    Ok(entries)
}

/// MS-CFB §2.6.4's comparison: per character, simple uppercase where it
/// stays one character.
fn same_name(a: &str, b: &str) -> bool {
    fn up(c: char) -> char {
        let mut u = c.to_uppercase();
        match (u.next(), u.next()) {
            (Some(x), None) => x,
            _ => c,
        }
    }
    a.chars().map(up).eq(b.chars().map(up))
}

impl Cfb {
    /// The FAT, the directory, the mini FAT and the mini stream.
    fn tables(b: &[u8], h: &Header) -> Result<Cfb, CfbError> {
        let n = (b.len() - h.sector).div_ceil(h.sector);
        let fat = fat(b, h, n)?;
        let per = h.sector / 4;
        // The directory.
        let dir_secs = chain(&fat, h.dir_start, None, n, 0x30)?;
        let mut dir = Vec::with_capacity(dir_secs.len() * h.sector);
        for &s in &dir_secs {
            let sec = sector_of(b, h.sector, s);
            if sec.len() < h.sector {
                return Err(corrupt(
                    format!("directory sector {s} runs past the file"),
                    0x30,
                ));
            }
            dir.extend_from_slice(sec);
        }
        let dir_at = (h.dir_start as u64 + 1) * h.sector as u64;
        let raw = raw_entries(&dir, h.major, dir_at)?;
        let entries = tree(&raw, dir_at)?;
        // The mini FAT and the mini stream (the root's chain).
        let mf_secs = chain(&fat, h.minifat_start, None, n, 0x3C)?;
        if mf_secs.len() > h.minifat_sectors as usize {
            return Err(corrupt(
                format!(
                    "the mini FAT chain is {} sectors where {} are declared",
                    mf_secs.len(),
                    h.minifat_sectors
                ),
                0x40,
            ));
        }
        let mut minifat = Vec::with_capacity(mf_secs.len() * per);
        for &s in &mf_secs {
            let sec = sector_of(b, h.sector, s);
            if sec.len() < h.sector {
                return Err(corrupt(
                    format!("mini FAT sector {s} runs past the file"),
                    0x3C,
                ));
            }
            minifat.extend((0..per).map(|k| u32_at(sec, 4 * k)));
        }
        if entries[0].size > b.len() as u64 {
            return Err(corrupt(
                "the mini stream is larger than the file",
                dir_at + 0x78,
            ));
        }
        let mut c = Cfb {
            bytes: b.to_vec(),
            sector: h.sector,
            fat,
            minifat,
            mini: Vec::new(),
            entries,
            dir_start: h.dir_start,
        };
        if c.entries[0].size > 0 {
            let (start, size) = (c.entries[0].start, c.entries[0].size);
            c.mini = c.sectors(start, size, dir_at + 0x74)?;
        }
        Ok(c)
    }

    /// `size` bytes from the FAT chain at `start`, the chain exactly long
    /// enough and in the file.
    fn sectors(&self, start: u32, size: u64, at: u64) -> Result<Vec<u8>, CfbError> {
        if size > self.bytes.len() as u64 {
            return Err(corrupt(
                format!("a stream of {size} bytes in a file of {}", self.bytes.len()),
                at,
            ));
        }
        let size = size as usize;
        let n = (self.bytes.len() - self.sector).div_ceil(self.sector);
        let secs = chain(&self.fat, start, Some(size.div_ceil(self.sector)), n, at)?;
        let mut out = Vec::with_capacity(size);
        for s in secs {
            let sec = sector_of(&self.bytes, self.sector, s);
            let take = (size - out.len()).min(self.sector);
            if sec.len() < take {
                return Err(corrupt(format!("sector {s} runs past the file"), at));
            }
            out.extend_from_slice(&sec[..take]);
        }
        Ok(out)
    }

    /// `size` bytes from the mini FAT chain at `start`, in the mini stream.
    fn mini_sectors(&self, start: u32, size: u64, at: u64) -> Result<Vec<u8>, CfbError> {
        let size = size as usize;
        let limit = self.mini.len() / MINI;
        let secs = chain(&self.minifat, start, Some(size.div_ceil(MINI)), limit, at)?;
        let mut out = Vec::with_capacity(size);
        for s in secs {
            let from = s as usize * MINI;
            let take = (size - out.len()).min(MINI);
            out.extend_from_slice(&self.mini[from..from + take]);
        }
        Ok(out)
    }

    /// Reads `bytes`' header, FAT, mini FAT, mini stream and directory,
    /// every chain and tree checked; streams are read by [`Cfb::read`].
    pub fn parse(bytes: &[u8]) -> Result<Cfb, CfbError> {
        let h = header(bytes)?;
        Self::tables(bytes, &h)
    }

    /// Entry `i` (0 is the root).
    pub fn entry(&self, i: usize) -> &Entry {
        &self.entries[i]
    }

    /// How many directory entries the file has, unused ones included.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.len() <= 1
    }

    /// The entry at `path` (`Comp/Data`), names compared as MS-CFB says.
    pub fn find(&self, path: &str) -> Option<usize> {
        let mut at = 0usize;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            at = *self.entries[at]
                .children
                .iter()
                .find(|&&c| same_name(&self.entries[c].name, part))?;
        }
        Some(at)
    }

    /// Stream `i`'s bytes: from the mini stream when smaller than 4,096
    /// bytes, else from sectors; every chain checked first.
    pub fn read(&self, i: usize) -> Result<Vec<u8>, CfbError> {
        let e = self
            .entries
            .get(i)
            .ok_or_else(|| err(Reason::NotFound, format!("no entry {i}"), None))?;
        if e.kind != EntryKind::Stream {
            return Err(err(
                Reason::NotFound,
                format!("{} is a storage, not a stream", e.name),
                None,
            ));
        }
        let at = (self.dir_start as u64 + 1) * self.sector as u64 + (i * 128) as u64 + 0x74;
        if e.size == 0 {
            Ok(Vec::new())
        } else if e.size < CUTOFF {
            self.mini_sectors(e.start, e.size, at)
        } else {
            self.sectors(e.start, e.size, at)
        }
    }

    /// The stream at `path`.
    pub fn stream(&self, path: &str) -> Result<Vec<u8>, CfbError> {
        match self.find(path) {
            Some(i) => self.read(i),
            None => Err(err(Reason::NotFound, format!("no stream {path}"), None)),
        }
    }

    /// Every entry below the root, by path (`A/B/Data`), depth first in
    /// MS-CFB's order.
    pub fn walk(&self) -> Vec<(String, usize)> {
        let mut out = Vec::new();
        let mut stack: Vec<(String, usize)> = self.entries[0]
            .children
            .iter()
            .rev()
            .map(|&c| (self.entries[c].name.clone(), c))
            .collect();
        while let Some((p, i)) = stack.pop() {
            for &c in self.entries[i].children.iter().rev() {
                stack.push((format!("{p}/{}", self.entries[c].name), c));
            }
            out.push((p, i));
        }
        out
    }

    /// Entry `i`'s starting sector, for tests that break a file.
    #[cfg(feature = "testing")]
    pub fn start_of(&self, i: usize) -> u32 {
        self.entries[i].start
    }

    /// The directory's first sector, for tests that break a file.
    #[cfg(feature = "testing")]
    pub fn dir_start(&self) -> u32 {
        self.dir_start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header_bytes(major: u16, shift: u16) -> Vec<u8> {
        let ss = 1usize << shift.min(12);
        let mut b = vec![0u8; ss * 3];
        b[..8].copy_from_slice(&SIGNATURE);
        b[0x18..0x1A].copy_from_slice(&0x3Eu16.to_le_bytes());
        b[0x1A..0x1C].copy_from_slice(&major.to_le_bytes());
        b[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
        b[0x1E..0x20].copy_from_slice(&shift.to_le_bytes());
        b[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
        b[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes());
        b
    }

    fn one_stream() -> Vec<u8> {
        let mut b = crate::testing::Builder::default();
        b.stream("A", b"abc");
        b.build()
    }

    #[test]
    fn the_directory_gives_each_storage_its_children_in_order() {
        let c = Cfb::parse(&one_stream()).unwrap();
        let root = c.entry(0);
        assert_eq!(
            (root.name.as_str(), root.kind),
            ("Root Entry", EntryKind::Root)
        );
        let kids: Vec<&str> = root
            .children
            .iter()
            .map(|&i| c.entry(i).name.as_str())
            .collect();
        assert_eq!(kids, ["A"]);
    }

    #[test]
    fn streams_are_read_by_path_from_the_mini_stream_or_sectors() {
        let c = Cfb::parse(&one_stream()).unwrap();
        assert_eq!(c.stream("A").unwrap(), b"abc");
        assert_eq!(c.stream("a").unwrap(), b"abc", "names compare without case");
        assert_eq!(c.stream("B").unwrap_err().reason, Reason::NotFound);
        assert_eq!(c.read(0).unwrap_err().reason, Reason::NotFound, "the root");
    }

    #[test]
    fn names_compare_by_simple_uppercase() {
        assert!(same_name("Data", "DATA"));
        assert!(
            same_name("straße", "STRAßE"),
            "ß has no one-character uppercase"
        );
        assert!(!same_name("Data", "Dat"));
    }

    #[test]
    fn chains_stop_at_their_end_and_refuse_cycles_and_strays() {
        let fat = vec![1, 2, ENDOFCHAIN, 3, FREESECT];
        assert_eq!(chain(&fat, 0, None, 5, 0).unwrap(), [0, 1, 2]);
        assert_eq!(chain(&fat, 0, Some(2), 5, 0).unwrap(), [0, 1]);
        let r = |start, need| chain(&fat, start, need, 5, 0).unwrap_err().reason;
        assert_eq!(r(3, None), Reason::Corrupt, "3 points at itself");
        assert_eq!(r(4, None), Reason::Corrupt, "a free sector");
        assert_eq!(r(0, Some(4)), Reason::Corrupt, "too short");
        assert_eq!(r(7, None), Reason::Corrupt, "past the file");
    }

    #[test]
    fn a_header_is_judged_before_anything_else() {
        let e = |b: &[u8]| Cfb::parse(b).err().unwrap();
        assert_eq!(e(b"PK\x03\x04").reason, Reason::NotCompound);
        let mut h = header_bytes(3, 9);
        h[0x1A] = 5;
        assert_eq!(e(&h).reason, Reason::Unsupported);
        assert_eq!(e(&header_bytes(3, 12)).reason, Reason::Unsupported);
        let mut h = header_bytes(3, 9);
        h[0x39] = 0;
        let x = e(&h);
        assert_eq!((x.reason, x.offset), (Reason::Corrupt, Some(0x38)));
        let mut h = header_bytes(3, 9);
        h[0x1C] = 0;
        assert_eq!(e(&h).offset, Some(0x1C));
    }
}
