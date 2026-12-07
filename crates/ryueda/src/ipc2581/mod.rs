//! IPC-2581 boards imported (ryueda 11.E, design 1145): Allegro's, OrCAD
//! X's, Zuken's, or any writer's, read through `ryu_ipc2581::parse` into
//! the import model as a board-only design.

pub mod board;
pub mod copper;
pub mod footprint;

use crate::error::{Code, Error, Result};
use crate::import::model::Import;
use ryu_session::job::Job;
use std::path::{Path, PathBuf};

/// An IPC-2581 file into the import model, and the files read.
pub fn read(path: &Path, _job: &Job) -> Result<(Import, Vec<PathBuf>)> {
    Err(Error::new(
        Code::ImportUnsupported,
        format!("{}: IPC-2581 boards aren't imported yet", path.display()),
    )
    .with("format", "ipc2581"))
}
