//! ryueda's part data (design 347): a fixed vocabulary of typed parameters
//! read from the text library components keep, categories, records of what
//! a source says of a part with the terms it may be kept under, the
//! interface every source of parts implements, and the cache records live
//! in on each machine, never in a project.
//!
//! It knows no project, session or file of ryueda's: ryueda builds a
//! library's records from its files and hands them to the `library`
//! source.

pub use ryu_doc::error;

pub mod cache;
pub mod catalogue;
pub mod category;
pub mod dec;
pub mod digikey;
pub mod distributor;
pub mod fetch;
pub mod jlc;
pub mod keys;
pub mod kicad;
pub mod library;
pub mod package;
pub mod param;
pub mod query;
pub mod rate;
pub mod record;
pub mod source;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod time;
