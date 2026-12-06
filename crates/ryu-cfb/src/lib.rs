//! Microsoft's Compound File Binary format ([MS-CFB], an open
//! specification, protocol revision 13.0), read: the header, the FAT
//! through the DIFAT, the mini FAT and mini stream, the directory and its
//! sibling trees, and streams by path. Written from the specification
//! alone. Every sector number is checked against the file, every chain for
//! cycles and length, and every stated size against the file's, before a
//! byte is copied. Read only; `testing` adds a writer of version 3 files.
//!
//! Product-neutral (design 1145): Altium's libraries and projects are
//! compound files, as are OrCAD's native files and older Office ones.

mod read;
#[cfg(feature = "testing")]
pub mod testing;

pub use read::{Cfb, CfbError, Entry, EntryKind, Reason, SIGNATURE};
