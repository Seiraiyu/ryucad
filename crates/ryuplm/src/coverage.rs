//! Coverage (design 1027): which controlled changes ECOs cover.

use crate::error::{Code, Error, Result};
use crate::session::Session;
use serde_json::Value;

/// `eco check`'s answer (Task 17).
pub fn answer(_: &mut Session, _: Option<&str>, _: &[String]) -> Result<Value> {
    Err(Error::new(Code::Internal, "not yet"))
}
