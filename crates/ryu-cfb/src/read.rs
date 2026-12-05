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
