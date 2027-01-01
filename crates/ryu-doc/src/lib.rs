//! The vocabulary every ryu product's files are written in: canonical
//! JSON, IDs and project IDs, sources (a folder, or a revision's files),
//! quantities with units, expressions, file headers and merge conflicts,
//! the one error type with its stable codes, and the agent skills a
//! product's binary ships (`skills`). Product neutral: ryucad's file kinds are in `ryucad-doc`,
//! which re-exports these under the paths ryucad has always used.

pub mod address;
pub mod arg;
pub mod canonical;
pub mod error;
pub mod expr;
pub mod files;
pub mod id;
pub mod lock;
pub mod skills;
pub mod source;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod units;
