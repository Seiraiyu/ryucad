//! Signal integrity in ryueda (design 1144, ryueda 12.D): library
//! components' Touchstone bindings, channels on boards, and their runs:
//! S-parameters, TDR and TDT, and the findings judged from them.

pub mod binding;
pub mod build;
pub mod cache;
pub mod channel;
pub mod path;
pub mod run;
