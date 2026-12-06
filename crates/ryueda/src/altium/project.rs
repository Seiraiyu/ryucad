//! An Altium project, schematic or board read into the import model
//! (design 1145 phase 6, ryueda 11.D).

use crate::error::{Code, Error, Result};
use crate::import::model::Import;
use ryu_session::job::Job;
use std::path::{Path, PathBuf};

/// An Altium project, schematic or board into the import model, and
/// every file read (for the record's hashes).
pub fn read(path: &Path, job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    job.check()?;
    Err(Error::new(
        Code::ImportUnsupported,
        format!("{} is an Altium design: not read yet", path.display()),
    )
    .with("reason", "not_yet"))
}
