//! The lint's rules (ryueda 20.E): ryucad's four shared ones over the
//! built sheets' boxes and lines, and the board's six over the document
//! and its inputs.

use super::build::{Built, Inputs};
use super::Document;
use super::lint::Raw;

/// ryucad's shared rules.
pub(crate) fn shared(_doc: &Document, _inp: &Inputs, _built: &Built, _out: &mut Vec<Raw>) {}

/// The board's rules, by document type.
pub(crate) fn board(_doc: &Document, _inp: &Inputs, _out: &mut Vec<Raw>) {}
