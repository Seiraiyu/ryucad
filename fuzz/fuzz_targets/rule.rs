//! ryueda 18.D's rules from bytes: a rule file's JSON, or a rule drawn
//! from the bytes (a kind, two terms, a requirement, globs and regexes
//! good and bad), judged, and when it judges, judged on the RP2040's
//! block laid out once. The same bytes give the same faults or findings;
//! any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let a = ryueda::rulelang::fuzz::rule_bytes(data);
    assert_eq!(a, ryueda::rulelang::fuzz::rule_bytes(data));
});
