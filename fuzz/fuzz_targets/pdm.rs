//! ryupdm's files from bytes: settings, properties and release records as
//! a hand edit, a merge or a newer build might leave them. Settings and
//! records that read must write back to themselves; properties must read
//! back as written and be judged against the settings without panicking;
//! a record's labels must read the same in every scheme they belong to.
//! The text is also an `amount` against every unit of measure: one that
//! reads is a positive number and judges a part counted in that unit
//! sound, written at format 2 and read back as written. The bytes are
//! also read as `approvals` and as a release tag's message: an attestation
//! that parses writes back to its own canonical text, and a verdict is
//! always one of four, never a panic. And the bytes are read as a release
//! package (design 436): as a zip, a manifest and a package attestation,
//! each a typed verdict; a package that verifies, written again, reads
//! back the same. The bytes are also a catalogue's settings, with ECO
//! rules by priority and `approvals.self`, and an ECO's tag message
//! (attestation format 3). Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryucad::doc::canonical;
use ryucad::doc::id::Id;
use ryucad::units::Unit;
use ryupdm::config::{Config, Scheme, UOMS};
use ryupdm::label;
use ryupdm::props::{Properties, amount, check, coerce, fits, missing};
use ryupdm::record::{Kind, Record};

/// Settings with one property of every type, to judge properties against.
const SETTINGS: &str = r#"{"format": 1, "kind": "ryupdm.config",
  "part_number": {"pattern": "[A-Z]{2}-\\d+"},
  "properties": {
    "c": {"type": "integer"}, "e": {"type": "enum", "values": ["x", "y"]},
    "f": {"type": "number"}, "g": {"type": "quantity", "dim": "length^2"},
    "h": {"type": "boolean"}, "t": {"type": "text"}
  }}"#;

/// Settings declaring `amount` and `role` themselves, as a project could
/// before they were ryupdm's (#2261).
const OWN: &str = r#"{"format": 1, "kind": "ryupdm.config",
  "properties": {"amount": {"type": "text"}, "role": {"type": "string"}}}"#;

/// `p` in a project of [`OWN`]: written at format 1 with every value, and
/// meaning nothing of ryupdm's.
fn owned(p: &Properties) {
    let settings = Config::from_json(&canonical::parse(OWN).unwrap()).unwrap();
    let part = Id::parse("p", "part").unwrap();
    let own = Properties::of(p.values.clone(), &settings);
    let v = own.to_json();
    assert_eq!(v["format"], 1);
    assert_eq!(Properties::from_json(&v).unwrap().values, p.values);
    assert!(!own.reference());
    assert!(!missing(&settings, &own).contains(&"amount".to_owned()));
    for e in check(&settings, Unit::Mm, &part, &own) {
        let name = e.details["property"].as_str().unwrap();
        if name == "amount" || name == "role" {
            let decl = settings.decl(name).unwrap();
            assert!(fits(&decl, &own.values[name], Unit::Mm).is_some(), "{e:?}");
        }
    }
}

fuzz_target!(|data: &[u8]| {
    package_bytes(data);
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    amounts(text);
    attestation(data);
    package(data);
    let Ok(v) = canonical::parse(text) else {
        return;
    };
    if let Ok(c) = Config::from_json(&v) {
        let again = Config::from_json(&c.to_json()).expect("written settings read");
        assert_eq!(again, c);
        let out = canonical::to_string(&c.to_json());
        assert_eq!(canonical::to_string(&again.to_json()), out);
    }
    eco_settings(&v);
    if let Ok(a) = ryupdm::approvals::Approvals::from_json(&v, "/approvals") {
        let again = ryupdm::approvals::Approvals::from_json(&a.to_json(), "/approvals")
            .expect("written approvals read");
        assert_eq!(again, a);
        for r in &a.rules {
            assert!(r.count >= 1 && r.count as usize <= r.from.len());
        }
    }
    for kind in [Kind::Release, Kind::Obsolete] {
        let Ok(r) = Record::from_json(&v, kind) else {
            continue;
        };
        let again = Record::from_json(&r.to_json(), kind).expect("written records read");
        assert_eq!(again, r);
        assert_eq!(
            canonical::to_string(&again.to_json()),
            canonical::to_string(&r.to_json())
        );
        for scheme in Scheme::ALL {
            if let Some(n) = label::index(scheme, r.label()) {
                assert_eq!(label::label(scheme, n), r.label());
                let next = label::next(scheme, r.label()).unwrap();
                assert_eq!(label::index(scheme, &next), Some(n + 1));
            }
        }
    }
    if let Ok(p) = Properties::from_json(&v) {
        assert_eq!(Properties::from_json(&p.to_json()).unwrap(), p);
        let settings = Config::from_json(&canonical::parse(SETTINGS).unwrap()).unwrap();
        let part = Id::parse("p", "part").unwrap();
        let faults = check(&settings, Unit::Mm, &part, &p);
        assert!(faults.iter().all(|e| e.details["part"] == "p"));
        owned(&p);
        for (name, value) in &p.values {
            if let Some(d) = settings.decl(name) {
                let typed = coerce(&d, value.clone());
                // Coercing never turns a fitting value into one that
                // doesn't fit.
                if fits(&d, value, Unit::Mm).is_none() {
                    assert!(fits(&d, &typed, Unit::Mm).is_none(), "{name}: {value}");
                }
            }
        }
    }
});

/// `data` as a release tag's message: parsed, written back, and judged.
fn attestation(data: &[u8]) {
    use ryupdm::attest::{Expect, RecordKind, Verdict, message, parse_message, verify_message};
    if let Ok((a, sig, text)) = parse_message(data) {
        assert_eq!(a.canonical(), text);
        let again = message(&a, &sig);
        assert_eq!(parse_message(again.as_bytes()).unwrap().0, a);
    }
    let project = ryucad::doc::id::ProjectId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let part = Id::parse("p", "part").unwrap();
    let keys = std::collections::BTreeMap::new();
    let v = verify_message(
        data,
        &Expect {
            project: &project,
            part: &part,
            label: "A",
            kind: RecordKind::Release,
            commit: &"0".repeat(40),
            record: &"0".repeat(64),
            rules: &[],
            rules_at: &"0".repeat(40),
            keys: &keys,
            revoked: &Default::default(),
            allow_self: false,
        },
    );
    // No key is trusted, so nothing verifies.
    assert!(matches!(v, Verdict::Invalid(_)));
    // Nor as an ECO's attestation (format 3, ryuplm 4.B).
    let v = verify_message(
        data,
        &Expect {
            project: &project,
            part: &part,
            label: "ECO-1",
            kind: RecordKind::Eco,
            commit: &"0".repeat(40),
            record: &"0".repeat(64),
            rules: &[],
            rules_at: &"0".repeat(40),
            keys: &keys,
            revoked: &Default::default(),
            allow_self: true,
        },
    );
    assert!(matches!(v, Verdict::Invalid(_)));
}

/// The value as a catalogue's settings (ryuplm 4.B): ECO rules by
/// priority and `approvals.self` read back as written, every rule an ECO
/// takes is an ECO rule, no release takes one, and no other product keeps
/// them.
fn eco_settings(v: &serde_json::Value) {
    let Ok(c) = Config::from_json_in(v, "ryuplm") else {
        return;
    };
    let again = Config::from_json_in(&c.to_json(), "ryuplm").expect("written settings read");
    assert_eq!(again, c);
    let Some(a) = &c.approvals else {
        return;
    };
    let part = Id::parse("p", "part").unwrap();
    for p in ryupdm::approvals::PRIORITIES {
        for r in a.for_eco(p, std::slice::from_ref(&part)) {
            assert!(r.is_eco() && r.takes(p));
        }
    }
    assert!(a.applicable(&part).iter().all(|r| !r.is_eco()));
    if a.eco_at("/approvals").is_some() {
        assert!(Config::from_json(&c.to_json()).is_err());
    }
}

/// The bytes as a package's zip: a typed verdict, and a package that
/// verifies, written again, reads back the same.
fn package_bytes(data: &[u8]) {
    use ryupdm::package::{archive, verify::files, zip};
    let _ = zip::read(data, 1 << 20, &[]);
    if let Ok((m, entries)) = files(data) {
        let again = archive(&m, &entries).expect("a verified package writes");
        assert_eq!(files(&again).expect("and reads back"), (m, entries));
    }
}

/// The text as a manifest and as a package tag's message.
fn package(data: &[u8]) {
    use ryupdm::package::attest::{Expect, Verdict, verify_message};
    use ryupdm::package::{Manifest, archive, verify::files};
    if let Some(v) = std::str::from_utf8(data).ok().and_then(|t| canonical::parse(t).ok())
        && let Ok(m) = Manifest::from_json(&v)
    {
        let again = Manifest::from_json(&m.to_json()).expect("a written manifest reads");
        assert_eq!(again, m);
        assert_eq!(again.hash(), m.hash());
        // The manifest alone: its files are missing, never a panic.
        let _ = files(&archive(&m, &[]).expect("a manifest writes"));
    }
    let project = ryucad::doc::id::ProjectId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let part = Id::parse("p", "part").unwrap();
    let keys = std::collections::BTreeMap::new();
    let v = verify_message(
        data,
        &Expect {
            project: &project,
            part: &part,
            label: "A",
            commit: &"0".repeat(40),
            record: &"0".repeat(64),
            hash: None,
            keys: &keys,
            revoked: &Default::default(),
        },
    );
    assert!(matches!(v, Verdict::Invalid(_)));
}

/// `text` as the `amount` of a part counted in each unit of measure.
fn amounts(text: &str) {
    let settings = Config::from_json(&canonical::parse(SETTINGS).unwrap()).unwrap();
    let part = Id::parse("p", "part").unwrap();
    for uom in UOMS {
        let read = amount(text, uom);
        if let Ok(x) = read {
            assert!(x.is_finite() && x > 0.0, "{text:?} in {uom}: {x}");
        }
        let mut values = std::collections::BTreeMap::new();
        values.insert("uom".to_owned(), serde_json::json!(uom));
        values.insert("amount".to_owned(), serde_json::json!(text));
        let p = Properties {
            values,
            ..Properties::default()
        };
        let v = p.to_json();
        assert_eq!(v["format"], 2);
        assert_eq!(Properties::from_json(&v).unwrap(), p);
        owned(&p);
        let faults = check(&settings, Unit::Mm, &part, &p);
        let judged = faults.iter().any(|e| e.details["property"] == "amount");
        // Judged unsound when it isn't one line of text, or not an amount.
        let decl = settings.decl("amount").unwrap();
        let bad = fits(&decl, &serde_json::json!(text), Unit::Mm).is_some() || read.is_err();
        assert_eq!(judged, bad, "{text:?} in {uom}: {faults:?}");
        // With an amount, only the number is missing to release.
        assert_eq!(missing(&settings, &p), ["number"]);
    }
}
