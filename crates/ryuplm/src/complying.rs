//! The compliance commands (design 1028): declare and clear here, and
//! show, list and diff over the rollup.

use crate::compliance::Declaration;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::ids::item_path;
use crate::items::current;
use crate::session::Session;
use crate::write::{Writes, commit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A declaration as `compliance declare` asks for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declare {
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exemptions: Vec<String>,
    /// Each `NAME[,CAS[,FRACTION]]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub substances: Vec<String>,
    /// Documents by ID or number, or `<project>:<id>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

fn bad_at(pointer: &str, e: Error) -> Error {
    Error::new(Code::InvalidParam, e.message).with("pointer", pointer)
}

impl Declare {
    /// The declaration, its faults `invalid_param` at the field's pointer
    /// (`/exemptions`, `/substances/0/cas`), read by the file's own rules.
    fn declaration(&self, session: &Session) -> Result<Declaration> {
        let mut v = json!({"status": self.status});
        if !self.exemptions.is_empty() {
            v["exemptions"] = json!(self.exemptions);
        }
        if !self.substances.is_empty() {
            v["substances"] = self
                .substances
                .iter()
                .map(|s| {
                    let mut parts = s.splitn(3, ',').map(str::trim);
                    let mut x = json!({"name": parts.next().unwrap_or("")});
                    if let Some(c) = parts.next().filter(|c| !c.is_empty()) {
                        x["cas"] = json!(c);
                    }
                    if let Some(f) = parts.next().filter(|f| !f.is_empty()) {
                        x["fraction"] = json!(f);
                    }
                    x
                })
                .collect();
        }
        if !self.evidence.is_empty() {
            let refs: Vec<String> = self
                .evidence
                .iter()
                .map(|s| match s.contains(':') {
                    true => Ok(s.clone()),
                    false => session
                        .catalogue()
                        .find_document(s)
                        .map(|id| id.to_string()),
                })
                .collect::<Result<_>>()?;
            v["evidence"] = json!(refs);
        }
        for (k, x) in [
            ("as_of", &self.as_of),
            ("source", &self.source),
            ("notes", &self.notes),
        ] {
            if let Some(x) = x {
                v[k] = json!(x);
            }
        }
        Declaration::from_json(&v, "").map_err(|e| {
            let at = e.details["pointer"].as_str().unwrap_or("").to_owned();
            bad_at(&at, e)
        })
    }
}

/// The AML entry `aml` (`MANUFACTURER:MPN`) names on `item`: its index.
fn entry_of(id: &Id, item: &crate::item::Item, aml: &str) -> Result<usize> {
    let (mf, mpn) = aml.split_once(':').ok_or_else(|| {
        Error::new(Code::InvalidParam, "--aml is MANUFACTURER:MPN").with("param", "aml")
    })?;
    item.aml
        .iter()
        .position(|a| a["manufacturer"] == mf && a["mpn"] == mpn)
        .ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!("item {id} has no AML entry {mf} {mpn}"),
            )
            .with("param", "aml")
            .with("item", id)
        })
}

fn regulation_known(session: &Session, key: &str) -> Result<()> {
    if session
        .catalogue()
        .manifest
        .compliance
        .regulations
        .contains_key(key)
    {
        return Ok(());
    }
    Err(Error::new(
        Code::ComplianceRegulationUnknown,
        format!("regulation {key:?} isn't declared in ryuplm.json; `ryuplm settings edit --regulation {key} --title …`"),
    )
    .with("regulation", key))
}

/// Sets (`Some`) or clears (`None`) `regulation`'s declaration on each
/// item, or on its AML entry `aml`: one change, every item or none.
fn put(
    session: &mut Session,
    items: &[String],
    regulation: &str,
    decl: Option<Declaration>,
    aml: Option<&str>,
    expected: Option<&str>,
    what: &str,
) -> Result<Value> {
    regulation_known(session, regulation)?;
    if items.is_empty() {
        return Err(Error::new(Code::Usage, "name at least one item"));
    }
    let mut ids = Vec::new();
    let mut writes = Vec::new();
    for s in items {
        let (id, mut it) = current(session, s, if items.len() == 1 { expected } else { None })?;
        match aml {
            None => match &decl {
                Some(d) => {
                    it.compliance.insert(regulation.to_owned(), d.clone());
                }
                None => {
                    it.compliance.remove(regulation);
                }
            },
            Some(a) => {
                let i = entry_of(&id, &it, a)?;
                let e = &mut it.aml[i];
                let o = e.as_object_mut().expect("an AML entry is an object");
                let mut c = o
                    .remove("compliance")
                    .and_then(|c| c.as_object().cloned())
                    .unwrap_or_default();
                match &decl {
                    Some(d) => {
                        c.insert(regulation.to_owned(), d.to_json());
                    }
                    None => {
                        c.remove(regulation);
                    }
                }
                if !c.is_empty() {
                    o.insert("compliance".into(), Value::Object(c));
                }
            }
        }
        writes.push((item_path(&id), Some(crate::items::text_of(&id, &it)?)));
        ids.push(id);
    }
    if items.len() > 1 {
        crate::items::check_expected("the catalogue", &session.revision(), expected)?;
    }
    commit(
        session,
        &format!("{what} {regulation} on {} item(s)", ids.len()),
        Writes(writes),
    )?;
    let shown: Vec<Value> = ids
        .iter()
        .map(|id| crate::items::shown(session, id)["item"].take())
        .collect();
    Ok(json!({"schema": crate::OUTPUT_SCHEMA, "regulation": regulation, "items": shown}))
}

pub fn declare(
    session: &mut Session,
    items: &[String],
    regulation: &str,
    ask: &Declare,
    aml: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let d = ask.declaration(session)?;
    put(
        session,
        items,
        regulation,
        Some(d),
        aml,
        expected,
        "declaring",
    )
}

pub fn clear(
    session: &mut Session,
    items: &[String],
    regulation: &str,
    aml: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    put(session, items, regulation, None, aml, expected, "clearing")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue};
    use serde_json::json;

    /// A catalogue with `rohs` (required, evidence) and `reach` declared,
    /// and items A-1 and A-2.
    pub(crate) fn declared() -> (tempfile::TempDir, std::path::PathBuf) {
        let (d, root) = catalogue();
        for (k, t) in [("rohs", "EU RoHS"), ("reach", "EU REACH")] {
            ask(
                &root,
                Request::SettingsEdit {
                    change: crate::settings::Change {
                        regulation: Some(k.into()),
                        regulation_title: Some(t.into()),
                        regulation_required: Some(k == "rohs"),
                        ..Default::default()
                    },
                    expected_revision: None,
                },
            )
            .unwrap();
        }
        for n in ["A-1", "A-2"] {
            crate::server::tests::create(&root, n);
        }
        (d, root)
    }

    /// A document valid until `until` added, and `rohs` declared
    /// compliant on `item` with it as evidence.
    pub(crate) fn declare_with_cert(root: &std::path::Path, item: &str, until: &str) {
        let file = root.join(format!("cert-{until}.pdf"));
        std::fs::write(&file, format!("%PDF cert {until}")).unwrap();
        let added = ask(
            root,
            Request::DocumentAdd {
                file: Some(file.display().to_string()),
                number: Some(format!("CERT-{until}")),
                next: None,
                fields: crate::documents::New {
                    title: Some("RoHS certificate".into()),
                    doc_type: Some("certificate".into()),
                    valid_until: Some(until.into()),
                    ..Default::default()
                },
                storage: None,
                drive: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let doc = added["document"]["id"].as_str().unwrap().to_owned();
        ask(
            root,
            Request::ComplianceDeclare {
                items: vec![item.into()],
                regulation: "rohs".into(),
                declaration: Declare {
                    status: "compliant".into(),
                    evidence: vec![doc],
                    ..Default::default()
                },
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn declarations_are_set_replaced_and_cleared() {
        let (_d, root) = declared();
        let declare = |items: &[&str], decl: Declare, aml: Option<&str>| {
            ask(
                &root,
                Request::ComplianceDeclare {
                    items: items.iter().map(|s| s.to_string()).collect(),
                    regulation: "rohs".into(),
                    declaration: decl,
                    aml: aml.map(str::to_owned),
                    expected_revision: None,
                },
            )
        };
        let v = declare(
            &["A-1", "A-2"],
            Declare {
                status: "exempt".into(),
                exemptions: vec!["7(a)".into()],
                as_of: Some("2026-09-14".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), 2);
        assert_eq!(
            v["items"][0]["compliance"]["rohs"]["exemptions"],
            json!(["7(a)"])
        );
        // Replaced whole.
        let v = declare(
            &["A-1"],
            Declare {
                status: "compliant".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(
            v["items"][0]["compliance"]["rohs"],
            json!({"status": "compliant"})
        );
        // Refused: an unknown regulation, a bad shape.
        let e = ask(
            &root,
            Request::ComplianceDeclare {
                items: vec!["A-1".into()],
                regulation: "prop65".into(),
                declaration: Declare {
                    status: "compliant".into(),
                    ..Default::default()
                },
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::ComplianceRegulationUnknown);
        let e = declare(
            &["A-1"],
            Declare {
                status: "exempt".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].clone()),
            (crate::error::Code::InvalidParam, json!("/exemptions"))
        );
        // On an AML entry: it must be one the item has.
        let e = declare(
            &["A-1"],
            Declare {
                status: "compliant".into(),
                ..Default::default()
            },
            Some("Acme:1"),
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidParam);
        // Cleared (undo needs a daemon: tests/cli.rs undoes it there).
        ask(
            &root,
            Request::ComplianceClear {
                items: vec!["A-1".into()],
                regulation: "rohs".into(),
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let v = ask(&root, Request::ItemShow { item: "A-1".into() }).unwrap();
        assert!(v["item"].get("compliance").is_none(), "{v}");
        assert_eq!(v["item"]["format"], json!(null), "shown without its header");
    }
}
