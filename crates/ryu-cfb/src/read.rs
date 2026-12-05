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

impl Cfb {
    /// The FAT, mini FAT, mini stream and directory (Tasks 3 to 5).
    fn tables(_bytes: &[u8], _h: &Header) -> Result<Cfb, CfbError> {
        Err(corrupt("the tables aren't read yet", 0))
    }

    /// Reads `bytes`' header, FAT, mini FAT, mini stream and directory,
    /// every chain and tree checked; streams are read by [`Cfb::read`].
    pub fn parse(bytes: &[u8]) -> Result<Cfb, CfbError> {
        let h = header(bytes)?;
        Self::tables(bytes, &h)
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
