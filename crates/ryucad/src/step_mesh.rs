//! `ryucad mesh --step FILE` (ryueda 19.F, design 1361): a STEP file's
//! display meshes and colours with no project, for ryueda's 3D board.
//! The file is imported, flattened, into a project of its own in a
//! temporary folder, in this process, so its bodies are placed, healed
//! and coloured exactly as `ryucad import --flatten` would make them;
//! the part is meshed as `ryucad mesh --out` meshes one, and its colours
//! read as `appearance.get` answers them. The folder is removed after.

use crate::error::{Code, Error, Result};
use crate::proto::{Request, Transfer};
use crate::server;
use ryu_session::job::Job;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The part the file is imported as.
const PART: &str = "model";

/// A temporary folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("ryucad-mesh-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The meshes of the STEP file `file`, encoded as `ryucad.mesh.2` when
/// `compact` (else `.1`), at `quality` (the user's display quality when
/// `None`), and the answer: `{file, bodies, encoding, looks}`, `looks`
/// being `appearance.get`'s `solids` for the part. A file that can't be
/// imported is refused with the import's own error, as `ryucad import
/// --flatten` gives it.
pub fn mesh(file: &Path, quality: Option<&str>, compact: bool) -> Result<(Value, Vec<u8>)> {
    if !file.is_file() {
        return Err(Error::new(Code::Io, format!("no file {}", file.display()))
            .with("path", file.display().to_string()));
    }
    let file = std::path::absolute(file).map_err(|e| Error::io(file, &e))?;
    let scratch = Scratch::new()?;
    let root = scratch.0.as_path();
    server::init(root, None)?;
    let mut slot = None;
    let job = Job::default();
    let mut ask = |req: Request| server::handle_job(&mut slot, None, None, root, req, &job);
    ask(Request::Import {
        path: file.to_string_lossy().into_owned(),
        part: Some(PART.to_owned()),
        into: None,
        product: None,
        dry_run: false,
        expected_revision: None,
        update: None,
        solid: false,
        flatten: true,
        search: Vec::new(),
    })?;
    let meshed = ask(Request::MeshGet {
        part: PART.to_owned(),
        feature: None,
        features: Vec::new(),
        quality: quality.map(str::to_owned),
        transfer: Some(if compact {
            Transfer::Compact
        } else {
            Transfer::Binary
        }),
        rev: None,
        flat: None,
        before: None,
    })?;
    let bytes = meshed
        .binary
        .ok_or_else(|| Error::new(Code::Internal, "a mesh answered without its bytes"))?;
    let looks = ask(Request::AppearanceGet {
        part: Some(PART.to_owned()),
        participant: None,
        rev: None,
    })?;
    let bodies = crate::mesh::decode(&bytes)?.len();
    Ok((
        json!({
            "file": file,
            "bodies": bodies,
            "encoding": if compact { crate::mesh::COMPACT } else { crate::mesh::ENCODING },
            "looks": looks.result["solids"].clone(),
        }),
        bytes,
    ))
}
