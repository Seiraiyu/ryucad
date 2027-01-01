//! Altium Designer's libraries (design 1145, ryueda 11.C): `.SchLib`
//! (symbols and library components), `.PcbLib` (footprints and their
//! embedded STEP models) and `.IntLib` (both, compressed), read over
//! `ryu-cfb` and mapped onto stage 0's library objects; and its projects
//! (ryueda 11.D): `.PrjPcb`, `.SchDoc` and `.PcbDoc` into the import
//! model (`project`).
//!
//! Written in a clean room (question 1574) from these and nothing else:
//!
//! - AltiumSharp, `github.com/issus/AltiumSharp` at
//!   `07fefead9e64185e5a805241526511b66b7448db`, **MIT**: its SchLib and
//!   PcbLib readers and writers, binary format reader, pin side streams
//!   and pad and model classes, cited per item below;
//! - python-altium, `github.com/vadmium/python-altium` at
//!   `9e3cf5a16150e74ba2b7e6d1f2895e0ce16b9a05`, **WTFPL**: `format.md`;
//! - the pinned public libraries of `tests/import/pinned.txt`, read by
//!   hand (what they showed is marked "observed").
//!
//! No GPL or LGPL importer (KiCad's included) was read.

pub mod board;
pub mod connect;
pub mod design;
pub mod gap;
pub mod harness_file;
pub mod import;
pub mod intlib;
pub mod kinds;
pub mod parts;
pub mod pcb;
pub mod pcblib;
pub mod prjpcb;
pub mod project;
pub mod records;
pub mod rules;
pub mod sch;
pub mod schlib;
pub mod template;
pub mod units;

/// Where a fault in an Altium file is: the compound file's stream and the
/// byte in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bad {
    pub stream: String,
    pub offset: usize,
    pub reason: &'static str,
    pub message: String,
}

impl Bad {
    pub fn new(
        stream: &str,
        offset: usize,
        reason: &'static str,
        message: impl Into<String>,
    ) -> Bad {
        Bad {
            stream: stream.to_owned(),
            offset,
            reason,
            message: message.into(),
        }
    }

    /// As `import_unreadable` for `path`.
    pub fn error(&self, path: &std::path::Path) -> crate::error::Error {
        let at = if self.stream.is_empty() {
            String::new()
        } else {
            format!("{}: ", self.stream)
        };
        crate::error::Error::new(
            crate::error::Code::ImportUnreadable,
            format!(
                "{}: {at}{} (byte {})",
                path.display(),
                self.message,
                self.offset
            ),
        )
        .with("path", path)
        .with("stream", &self.stream)
        .with("offset", self.offset)
        .with("reason", self.reason)
    }

    /// The same fault inside an embedded file's stream (`SchLib/0.schlib`).
    pub fn inside(mut self, outer: &str) -> Bad {
        self.stream = if self.stream.is_empty() {
            outer.to_owned()
        } else {
            format!("{outer}: {}", self.stream)
        };
        self
    }
}

/// A compound file's fault as `Bad`, at `stream` (empty for the file).
pub fn cfb_bad(e: &ryu_cfb::CfbError, stream: &str) -> Bad {
    let reason = match e.reason {
        ryu_cfb::Reason::NotCompound => "not_compound",
        _ => "corrupt",
    };
    Bad::new(
        stream,
        e.offset.unwrap_or(0) as usize,
        reason,
        e.message.clone(),
    )
}

/// The stream at `path` of `c`, its fault as `Bad`.
pub fn stream(c: &ryu_cfb::Cfb, path: &str) -> Result<Vec<u8>, Bad> {
    c.stream(path).map_err(|e| cfb_bad(&e, path))
}

/// `bytes` inflated from zlib, at most `limit` bytes.
pub fn inflate(stream: &str, bytes: &[u8], limit: usize) -> Result<Vec<u8>, Bad> {
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, limit).map_err(|e| {
        Bad::new(
            stream,
            0,
            "inflate",
            format!("its zlib data doesn't inflate: {:?}", e.status),
        )
    })
}
