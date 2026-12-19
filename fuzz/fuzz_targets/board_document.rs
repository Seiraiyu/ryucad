//! Board document files and edit batches over a seeded board (ryueda
//! 20.E): each a typed refusal, or a document that judges clean, builds
//! twice to the same PDF and reads back from its canonical text as
//! itself. Any panic, or an `internal` refusal, is a bug.

#![no_main]

#[path = "../../crates/ryueda/tests/support/board_gen.rs"]
#[allow(dead_code)]
mod board_gen;

use libfuzzer_sys::fuzz_target;
use ryueda::board::document::{DOCUMENT_KIND, Document, FORMAT, build, cmd, judge, output};
use ryueda::error::Code;
use std::sync::OnceLock;

struct Fixture {
    inputs: build::Inputs,
    doc: Document,
}

/// The seeded board's assembly document and its inputs, made once.
fn fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "ryueda-fuzz-board-document-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut spec = board_gen::seeded_multilayer(3);
        spec.designators = true;
        board_gen::write(&dir, &spec);
        let mut s = ryueda::session::Session::open(&dir).unwrap();
        cmd::create(
            &mut s,
            "main",
            &cmd::CreateAsk {
                kind: "assembly",
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let (_, _, doc, inputs, _) = cmd::built(&mut s, "main", "asm").unwrap();
        Fixture { inputs, doc }
    })
}

fn refused(e: &ryueda::error::Error) {
    ryueda::error::details::check(e);
    assert_ne!(e.code, Code::Internal, "{e}");
}

fn holds(doc: &Document, inp: &build::Inputs) {
    let a = build::build(doc, inp);
    let b = build::build(doc, inp);
    assert_eq!(output::pdf(&a, &doc.name), output::pdf(&b, &doc.name));
    let text = ryueda::doc::to_string(doc, DOCUMENT_KIND, FORMAT);
    let back: Document = ryueda::doc::read(text.as_bytes(), "x.json", DOCUMENT_KIND, FORMAT)
        .expect("a document's canonical text reads");
    assert_eq!(&back, doc, "canonical round trip");
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let f = fixture();
    if mode % 2 == 0 {
        // A document file.
        match ryueda::doc::read::<Document>(rest, "x.json", DOCUMENT_KIND, FORMAT) {
            Ok(d) => {
                if judge(&d).iter().all(|f| !f.is_error()) {
                    holds(&d, &f.inputs);
                }
            }
            Err(e) => refused(&e),
        }
    } else {
        // An edit batch on the seeded board's assembly document.
        let Ok(serde_json::Value::Array(ops)) = serde_json::from_slice(rest) else {
            return;
        };
        match cmd::edited(&f.doc, &ops, ryueda::units::Unit::Mm) {
            Ok(d) => holds(&d, &f.inputs),
            Err(e) => refused(&e),
        }
    }
});
