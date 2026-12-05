//! An envelope from bytes applied to a board as a dry run (ryueda 9.C):
//! see `crates/ryueda/tests/envelope_bytes/mod.rs`. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/ryueda/tests/envelope_bytes/mod.rs"]
#[allow(dead_code)]
mod envelope_bytes;

fuzz_target!(|data: &[u8]| envelope_bytes::check(data));
