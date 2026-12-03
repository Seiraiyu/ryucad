//! The document.

use crate::{Board, Error, Software};

/// The board as IPC-2581 revision C.
pub fn write(_: &Board, _: &Software) -> Result<String, Error> {
    Err(Error::Unsupported("anything yet"))
}
