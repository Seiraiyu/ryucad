//! Capture designs imported through EDIF 2 0 0 (ryueda 11.E, design
//! 1145): written from the EDIF 2 0 0 grammar as publicly described and
//! the files Capture's cap2edif writes; no other reader was read.

pub mod design;
pub mod symbol;
pub mod tree;

use crate::error::{Code, Error, Result};
use crate::import::model::{Import, Note, SourceKind};
use crate::kicad::sexpr::{Dialect, parse_with};
use ryu_session::job::Job;
use std::path::{Path, PathBuf};

/// The most bytes an EDIF file may hold.
pub const MAX_BYTES: u64 = 512 << 20;

/// An EDIF design into the import model, and the files read (the one).
/// A part's `PCB Footprint` that the import doesn't hold is kept as its
/// parameter and said (`import_footprint_missing`).
pub fn read(path: &Path, job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    let source = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let meta = std::fs::metadata(path).map_err(|e| Error::io(path, &e))?;
    if meta.len() > MAX_BYTES {
        return Err(Error::new(
            Code::ImportUnreadable,
            format!("{source}: more than {MAX_BYTES} bytes"),
        )
        .with("stream", "")
        .with("reason", "too_large"));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, &e))?;
    let text = String::from_utf8_lossy(&bytes);
    let edif = parse_with(&text, Dialect::Edif).map_err(|e| {
        let message = format!("{source}: {}", e.message);
        Error { message, ..e }
    })?;
    job.check()?;
    let cells = symbol::cells(&edif)?;
    let mut notes: Vec<Note> = Vec::new();
    let built = design::build(&edif, &cells, &source, &mut notes)?;
    let mut d = built.design.expect("a design");
    for ((block, comp), name) in &built.footprints {
        let Some(c) = d
            .blocks
            .get_mut(block)
            .and_then(|b| b.components.get_mut(comp))
        else {
            continue;
        };
        c.parameters.insert("PCB Footprint".into(), name.clone());
        notes.push(
            Note::warning(
                Code::ImportFootprintMissing,
                &source,
                &c.refdes,
                &format!("its PCB Footprint {name:?} isn't in the import: give its board with --pcb, or place one"),
            )
            .with("footprint", name),
        );
    }
    let mut m = Import::new(SourceKind::Edif);
    m.library.symbols = built.symbols;
    m.library.components = built.components;
    m.design = Some(d);
    m.notes = notes;
    Ok((m, vec![path.to_path_buf()]))
}
