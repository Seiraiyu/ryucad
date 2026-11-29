//! ECOs in a catalogue (design 1027): their findings and their commands.
//! Coverage is `coverage`'s; when ECOs arrived, `eco_history`'s.

use crate::eco::{Affected, Eco};
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::load::Catalogue;
use crate::session::Session;
use crate::write::{Writes, commit};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn at(id: &Id, pointer: String, e: Error) -> Fault {
    Fault::of(
        Severity::Error,
        e.with("eco", id)
            .with("path", crate::ids::eco_path(id))
            .with("pointer", pointer),
    )
}

/// The faults of every ECO's own file, in ECO ID order: entries naming
/// parts the catalogue hasn't, item entries without their dispositions or
/// effectivity, supporting documents it hasn't, and duplicate numbers.
/// All errors: a write that adds one is refused.
pub fn judge(src: &dyn crate::source::Source, cat: &Catalogue) -> Vec<Fault> {
    // A released part deleted in a change is still named by the ECO that
    // records its deletion: its release records stay, so a missing part
    // with records is a warning, not an error (Task 19).
    let recorded: std::collections::BTreeSet<Id> =
        ryupdm::record::Records::read_in(src, crate::catalogue::NAME)
            .map(|r| r.entries.iter().map(|e| e.part.clone()).collect())
            .unwrap_or_default();
    let mut out = Vec::new();
    for (id, e) in &cat.ecos {
        for (i, a) in e.affected.iter().enumerate() {
            let p = format!("/affected/{i}");
            match a {
                Affected::Item {
                    item,
                    disposition,
                    effectivity,
                    ..
                } => {
                    if !cat.items.contains_key(item) {
                        let mut f = at(
                            id,
                            p,
                            Error::new(
                                Code::EcoAffectedMissing,
                                format!("ECO {id} names item {item}, which this catalogue hasn't"),
                            )
                            .with("part", item),
                        );
                        if recorded.contains(item) {
                            f.severity = Severity::Warning;
                        }
                        out.push(f);
                        continue;
                    }
                    let mut missing = Vec::new();
                    if disposition.is_none() {
                        missing.extend(["stock", "wip", "field"]);
                    }
                    if effectivity.is_none() {
                        missing.push("effectivity");
                    }
                    if !missing.is_empty() {
                        out.push(at(
                            id,
                            p,
                            Error::new(
                                Code::EcoDispositionMissing,
                                format!(
                                    "ECO {id}: item {item}'s entry has no {}",
                                    missing.join(", ")
                                ),
                            )
                            .with("item", item)
                            .with("missing", &missing),
                        ));
                    }
                }
                Affected::Document { document, .. } => {
                    if !cat.documents.contains_key(document) {
                        let mut f = at(id, p, Error::new(
                            Code::EcoAffectedMissing,
                            format!("ECO {id} names document {document}, which this catalogue hasn't"),
                        ).with("part", document));
                        if recorded.contains(document) {
                            f.severity = Severity::Warning;
                        }
                        out.push(f);
                    }
                }
            }
        }
        for (i, d) in e.documents.iter().enumerate() {
            if !cat.documents.contains_key(d) {
                out.push(at(
                    id,
                    format!("/documents/{i}"),
                    Error::new(
                        Code::DocumentMissing,
                        format!("ECO {id} names document {d}, which this catalogue hasn't"),
                    )
                    .with("document", d),
                ));
            }
        }
    }
    for e in crate::numbers::eco_duplicates(cat) {
        out.push(Fault::of(Severity::Error, e));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::eco::{Dispose, Disposition, Eco, Effectivity};
    use std::collections::BTreeMap;

    pub(crate) fn iid(s: &str) -> Id {
        Id::parse(s, "item").unwrap()
    }

    /// A catalogue with items A-1 (0000000000001) and A-2 (0000000000002),
    /// and `eco` as ECO e000000000001.
    pub(crate) fn with(eco: &Eco) -> BTreeMap<String, Vec<u8>> {
        let mut f =
            crate::load::tests::files(&[("0000000000001", "A-1"), ("0000000000002", "A-2")]);
        f.insert(
            crate::ids::eco_path(&Id::parse("e000000000001", "eco").unwrap()),
            eco.to_text().into_bytes(),
        );
        f
    }

    #[test]
    fn an_ecos_file_faults_name_it() {
        let mut e = Eco::new("ECO-00001", "T");
        e.put_item(
            &iid("0000000000001"),
            Some(Disposition::all(Dispose::Scrap)),
            Some(Effectivity::Immediate),
        );
        e.put_item(&iid("0000000000002"), None, None);
        e.put_item(
            &iid("0000000000099"),
            Some(Disposition::all(Dispose::Scrap)),
            Some(Effectivity::Immediate),
        );
        e.documents
            .push(Id::parse("d000000000001", "document").unwrap());
        let f = with(&e);
        let cat = Catalogue::load(&f).unwrap();
        let found: Vec<(Code, String)> = judge(&f, &cat)
            .iter()
            .map(|x| {
                (
                    x.error.code,
                    x.error.details["pointer"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (Code::EcoDispositionMissing, "/affected/1".to_owned()),
                (Code::EcoAffectedMissing, "/affected/2".to_owned()),
                (Code::DocumentMissing, "/documents/0".to_owned()),
            ]
        );
        assert!(judge(&f, &cat).iter().all(|x| x.is_error()));
        let all = crate::judge::all(&f, &cat, &Default::default());
        assert!(all.iter().any(|x| x.error.code == Code::EcoAffectedMissing));
    }
}
