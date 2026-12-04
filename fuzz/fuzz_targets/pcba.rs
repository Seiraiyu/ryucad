//! A PCBA document from bytes imported as a dry run (ryueda 9.B): see
//! `crates/ryucad/tests/pcba_bytes/mod.rs`. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/ryucad/tests/pcba_bytes/mod.rs"]
#[allow(dead_code)]
mod pcba_bytes;

fuzz_target!(|data: &[u8]| pcba_bytes::check(data));
