//! The query language from bytes (ryueda 19.C): any text parses to a
//! query or refuses with query_invalid; a query parsed prints back with
//! `to_text` and reads to itself; its JSON form reads back to it; and it
//! is judged against a few subjects (a pad, a net, a part with facts)
//! without panicking. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryueda::error::Code;
use ryueda::query::{Kind, Query, Side, Subject};
use std::collections::{BTreeMap, BTreeSet};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let q = match ryueda::querytext::parse(text) {
        Ok(q) => q,
        Err(e) => {
            assert_eq!(e.code, Code::QueryInvalid, "{text:?}: {e:?}");
            return;
        }
    };
    let back = ryueda::querytext::to_text(&q);
    let again = ryueda::querytext::parse(&back).unwrap_or_else(|e| panic!("{back:?}: {e:?}"));
    assert_eq!(again, q, "{text:?} -> {back:?}");
    let v = serde_json::to_value(&q).unwrap();
    let read: Query = serde_json::from_value(v).unwrap();
    assert_eq!(read, q);
    let _ = q.scope_fault();
    let tags: BTreeSet<String> = ["dnp".to_owned()].into();
    let params: BTreeMap<String, String> = [("capacitance".to_owned(), "100nF".to_owned())].into();
    let found: BTreeSet<String> = ["drc_clearance".to_owned()].into();
    let layers = vec!["top".to_owned(), "in1".to_owned()];
    for s in [
        Subject {
            reference: Some("b:U1/1"),
            kind: Some(Kind::SmdPad),
            net: Some("GND"),
            class: Some("power"),
            layer: Some("top"),
            part: Some("U1"),
            footprint: Some("lib/jlc/footprint/qfn"),
            ..Subject::default()
        },
        Subject {
            kind: Some(Kind::Net),
            net: Some("USB_DP"),
            diff_pair: Some("USB_DN"),
            ..Subject::default()
        },
        Subject {
            reference: Some("b:C1"),
            kind: Some(Kind::Part),
            part: Some("C1"),
            side: Some(Side::Bottom),
            value: Some("100nF"),
            tags: Some(&tags),
            params: Some(&params),
            findings: Some(&found),
            category: Some("capacitor"),
            layers: Some(&layers),
            ..Subject::default()
        },
    ] {
        let a = q.eval(&s);
        assert_eq!(a, again.eval(&s), "{text:?}");
    }
});
