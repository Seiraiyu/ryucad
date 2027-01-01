//! Other tools' designs imported (design 1145): readers turn a source
//! into the neutral model ([`model`]); the writer ([`write`]) alone turns
//! the model into ryueda's files, IDs and one logged change; the record
//! ([`record`]) says what an import wrote and from what bytes.

pub mod account;
pub mod areas;
pub mod board_only;
pub mod carried;
pub mod check;
pub mod floors;
pub mod ident;
pub mod model;
pub mod record;
pub mod request;
pub mod rounded;
pub mod seed;
pub mod update;
pub mod write;
