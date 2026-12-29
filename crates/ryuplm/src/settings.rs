//! The catalogue's settings: classes (`ryuplm.json`), numbering schemes
//! and declared properties (`ryupdm.json`).

use crate::catalogue::{Class, MANIFEST};
use crate::error::{Code, Error, Result};
use crate::session::Session;
use crate::write::{Writes, commit};
use ryupdm::config::{Config, NumberScheme, Pattern, Template};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One change: set or remove a class, a scheme or a declared property.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// With `class`: the declared properties it allows (`None`: all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_properties: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_template: Option<String>,
    /// With `scheme`: `item` (the default) or `document` (design 937).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
    /// With `property`: its declaration, as `ryupdm.json` writes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<Value>,
    /// Turn the organization's ledger on or off (`part_number.ledger`,
    /// design 936).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger: Option<bool>,
    /// Whether a change to a released part needs an ECO (`eco.required`,
    /// design 1027), read at the base of each change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eco_required: Option<bool>,
    /// `approvals` whole, as ryupdm.json holds it, or `false` to remove
    /// them: release rules, ECO rules by `priority` and `self` (design
    /// 1027).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvals: Option<Value>,
    /// New documents' storage: `git` or `service` (design 937).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_storage: Option<String>,
    /// Set, edit or (with `remove`) remove a regulation (design 1028).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulation_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulation_classes: Option<Vec<String>>,
    /// `make`, `buy`, or `any` to clear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulation_make_buy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulation_required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulation_evidence: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulation_revising: Option<bool>,
    /// How early check warns of expiring evidence: 1 to 365 days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compliance_warn_days: Option<u32>,
    /// The catalogue's currency (design 1028): three capitals, or
    /// `none` to remove it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// The branch whose history makes records official (#1167).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_branch: Option<String>,
    /// Remove the named class, scheme or property instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove: bool,
}

pub fn show(session: &Session) -> Result<Value> {
    let config = Config::read_in(&session.snapshot(), crate::catalogue::NAME)?;
    Ok(
        json!({"catalogue": session.catalogue().manifest.to_json(), "ryupdm": config.to_json(), "revision": session.revision()}),
    )
}

fn bad(msg: &str) -> Error {
    Error::new(Code::InvalidParam, msg)
}

pub fn edit(session: &mut Session, change: Change, expected: Option<&str>) -> Result<Value> {
    if let Some(e) = expected
        && e != session.revision()
    {
        return Err(Error::new(
            Code::Conflict,
            "the catalogue changed; read it again and retry",
        )
        .with("expected", e)
        .with("actual", session.revision()));
    }
    let picked = [
        change.class.is_some(),
        change.scheme.is_some(),
        change.property.is_some(),
        change.ledger.is_some(),
        change.eco_required.is_some(),
        change.approvals.is_some(),
        change.document_storage.is_some(),
        change.regulation.is_some(),
        change.compliance_warn_days.is_some(),
        change.currency.is_some(),
        change.release_branch.is_some(),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if picked != 1 {
        return Err(Error::new(
            Code::Usage,
            "change one of --class, --scheme, --property, --ledger, --eco-required, --approvals, --document-storage, --regulation, --compliance-warn-days, --currency or --release-branch at a time",
        ));
    }
    let mut manifest = session.catalogue().manifest.clone();
    let mut config = Config::read_in(&session.snapshot(), crate::catalogue::NAME)?;
    if let Some(name) = &change.class {
        if change.remove {
            manifest
                .classes
                .remove(name)
                .ok_or_else(|| bad(&format!("no class {name:?}")))?;
        } else {
            if !ryupdm::config::scheme_name(name) {
                return Err(bad("a class's name is 1 to 63 of a-z, 0-9, _ and -"));
            }
            manifest.classes.insert(
                name.clone(),
                Class {
                    properties: change.class_properties.clone(),
                },
            );
        }
    }
    if let Some(name) = &change.scheme {
        config.schemes.retain(|s| &s.name != name || !change.remove);
        if !change.remove {
            if config.pattern.is_some() {
                return Err(bad(
                    "ryupdm.json has a single part_number pattern: remove it before adding schemes",
                ));
            }
            // #1315: a change keeps what it doesn't name, as a regulation's
            // edit does; only a new scheme needs --pattern.
            let old = config.schemes.iter().find(|x| &x.name == name).cloned();
            let pattern = match (change.pattern.as_deref(), &old) {
                (Some(p), _) => Pattern::new(p)?,
                (None, Some(o)) => o.pattern.clone(),
                (None, None) => return Err(bad("a new scheme needs --pattern")),
            };
            let next = match change.next_template.as_deref() {
                Some(t) => Some(Template::new(t).map_err(|w| bad(&w))?),
                None => old.as_ref().and_then(|o| o.next.clone()),
            };
            let s = NumberScheme {
                name: name.clone(),
                class: change
                    .scheme_class
                    .clone()
                    .or_else(|| old.as_ref().and_then(|o| o.class.clone())),
                kind: match change.scheme_kind.as_deref() {
                    None => old
                        .as_ref()
                        .map_or(ryupdm::config::SchemeKind::Item, |o| o.kind),
                    Some("item") => ryupdm::config::SchemeKind::Item,
                    Some("document") => ryupdm::config::SchemeKind::Document,
                    Some("eco") => ryupdm::config::SchemeKind::Eco,
                    Some(o) => {
                        return Err(bad(&format!(
                            "a scheme's kind is item, document or eco, not {o:?}"
                        )));
                    }
                },
                pattern,
                next,
            };
            match config.schemes.iter_mut().find(|x| &x.name == name) {
                Some(x) => *x = s,
                None => config.schemes.push(s),
            }
        }
    }
    if let Some(name) = &change.property {
        if change.remove {
            config
                .properties
                .remove(name)
                .ok_or_else(|| bad(&format!("no declared property {name:?}")))?;
            ryupdm::props::removable::<crate::Plm>(&session.snapshot(), name)?;
        } else {
            let at = format!("/properties/{name}");
            ryupdm::config::declare_name(&config, name, &at)?;
            let d = change
                .declaration
                .as_ref()
                .ok_or_else(|| bad("a property needs --declaration"))?;
            config
                .properties
                .insert(name.clone(), ryupdm::config::Decl::from_json(d, &at)?);
        }
    }
    if let Some(on) = change.ledger {
        config.ledger = on;
    }
    if let Some(on) = change.eco_required {
        config.eco_required = on;
    }
    if let Some(a) = &change.approvals {
        config.approvals = match a {
            Value::Bool(false) => None,
            v => {
                let a = ryupdm::approvals::Approvals::from_json_in(
                    v,
                    "/approvals",
                    crate::catalogue::NAME,
                )?;
                // Teams are the repository owner's: refused here where the
                // clone's origin says who that is, and by the service always.
                if let Some((owner, _)) = ryu_git::repo::Repo::<crate::Plm>::open(session.root())
                    .ok()
                    .flatten()
                    .and_then(|r| r.origin_url())
                    .as_deref()
                    .and_then(ryupdm::approvals::github_repo)
                {
                    a.check_owner(&owner, "/approvals")?;
                }
                Some(a)
            }
        };
    }
    if let Some(s) = &change.document_storage {
        manifest.document_storage = crate::document::Storage::parse(s)
            .ok_or_else(|| bad("--document-storage is git or service"))?;
    }
    if let Some(key) = &change.regulation {
        let regs = &mut manifest.compliance.regulations;
        if change.remove {
            let users: Vec<&crate::id::Id> = session
                .catalogue()
                .items
                .iter()
                .filter(|(_, i)| {
                    i.compliance.contains_key(key)
                        || i.aml
                            .iter()
                            .any(|a| a.get("compliance").and_then(|c| c.get(key)).is_some())
                })
                .map(|(id, _)| id)
                .collect();
            if !users.is_empty() {
                return Err(Error::new(
                    Code::ComplianceRegulationInUse,
                    format!(
                        "{} item(s) declare {key:?}; clear their declarations first",
                        users.len()
                    ),
                )
                .with("regulation", key)
                .with("count", users.len())
                .with("items", users.iter().take(100).collect::<Vec<_>>()));
            }
            regs.remove(key)
                .ok_or_else(|| bad(&format!("no regulation {key:?}")))?;
        } else {
            if !ryupdm::config::scheme_name(key) {
                return Err(bad("a regulation's key is 1 to 63 of a-z, 0-9, _ and -"));
            }
            let mut r = match regs.get(key) {
                Some(r) => r.clone(),
                None => crate::regulation::Regulation {
                    title: change
                        .regulation_title
                        .clone()
                        .ok_or_else(|| bad("a new regulation needs --title"))?,
                    ..Default::default()
                },
            };
            if let Some(t) = &change.regulation_title {
                if !crate::document::title_ok(t) {
                    return Err(bad("a title is 1 to 200 characters, no control characters"));
                }
                r.title = t.clone();
            }
            if let Some(c) = &change.regulation_classes {
                r.classes = (!c.is_empty()).then(|| c.clone());
            }
            if let Some(m) = &change.regulation_make_buy {
                r.make_buy = match m.as_str() {
                    "any" => None,
                    "make" | "buy" => Some(m.clone()),
                    _ => return Err(bad("--make-buy is make, buy or any")),
                };
            }
            if let Some(b) = change.regulation_required {
                r.required = b;
            }
            if let Some(b) = change.regulation_evidence {
                r.evidence = b;
            }
            if let Some(b) = change.regulation_revising {
                r.revising = b;
            }
            regs.insert(key.clone(), r);
        }
    }
    if let Some(w) = change.compliance_warn_days {
        if !(1..=365).contains(&w) {
            return Err(bad("--compliance-warn-days is 1 to 365"));
        }
        manifest.compliance.warn_days = Some(w);
    }
    if let Some(c) = &change.currency {
        if c == "none" {
            let users: Vec<&crate::id::Id> = session
                .catalogue()
                .items
                .iter()
                .filter(|(_, i)| i.cost.as_ref().is_some_and(|c| c.currency.is_none()))
                .map(|(id, _)| id)
                .collect();
            if !users.is_empty() {
                return Err(Error::new(
                          Code::CostCurrencyMissing,
                          format!(
                              "{} item(s) record a cost in the catalogue's currency; give each its own --currency first",
                              users.len()
                          ),
                      )
                      .with("count", users.len())
                      .with("items", users.iter().take(100).collect::<Vec<_>>()));
            }
            manifest.cost.currency = None;
        } else {
            if !crate::cost::currency_ok(c) {
                return Err(bad("--currency is three capital letters, as EUR, or none"));
            }
            manifest.cost.currency = Some(c.clone());
        }
    }
    if let Some(b) = &change.release_branch {
        if !ryupdm::config::branch_name(b) {
            return Err(bad(&format!("{b:?} isn't a branch name Git takes")));
        }
        config.release_branch = b.clone();
    }

    // The settings must read back as written.
    let config_text = crate::canonical::to_string(&config.to_json());
    Config::from_json_in(&config.to_json(), crate::catalogue::NAME)?;
    commit(
        session,
        "editing the settings",
        Writes(vec![
            (MANIFEST.to_owned(), Some(manifest.to_text())),
            ("ryupdm.json".to_owned(), Some(config_text)),
        ]),
    )?;
    show(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue};
    use serde_json::json;

    fn ask_edit(
        root: &std::path::Path,
        c: super::Change,
    ) -> crate::error::Result<serde_json::Value> {
        ask(
            root,
            Request::SettingsEdit {
                change: c,
                expected_revision: None,
            },
        )
    }

    /// #2261: a catalogue that declared `amount` or `role` before ryupdm had
    /// one keeps its own; ours asks nothing of its items.
    #[test]
    fn a_catalogues_own_amount_is_kept_and_isnt_undeclared_while_used() {
        let d = tempfile::tempdir().unwrap();
        crate::server::init(d.path(), None).unwrap();
        let mut s = Session::open(d.path()).unwrap();
        let mut config = Config::read_in(&s.snapshot(), crate::catalogue::NAME)
            .unwrap()
            .to_json();
        config["properties"] = json!({"amount": {"type": "string"}, "role": {"type": "string"}});
        std::fs::write(
            d.path().join("ryupdm.json"),
            crate::canonical::to_string(&config),
        )
        .unwrap();
        let id = ryu_doc::id::Id::parse("k3v9q2m8x4c1p", "item").unwrap();
        let item = json!({"format": 1, "kind": crate::item::KIND, "number": "1", "unit": "m",
                          "properties": {"amount": "a lot", "role": "reference"}});
        let at = d.path().join(crate::ids::item_path(&id));
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, crate::canonical::to_string(&item)).unwrap();
        s.reload().unwrap();
        let config = Config::read_in(&s.snapshot(), crate::catalogue::NAME).unwrap();
        let faults = |s: &Session| {
            let cat = s.catalogue();
            let i = &cat.items[&id];
            (
                crate::judge::item_faults(cat, Some(&config), &id, i).len(),
                crate::judge::item_properties(cat, &config, &id, i),
                crate::judge::missing(cat, &config, &id),
            )
        };
        assert_eq!(faults(&s), (0, Vec::new(), Vec::new()));
        // A fault points where the item keeps the value, ours or its own.
        let pointer = |config: &Config, name: &str| {
            let mut i = crate::item::Item::clone(&s.catalogue().items[&id]);
            i.properties = [(name.to_owned(), json!(5))].into_iter().collect();
            let faults = crate::judge::item_properties(s.catalogue(), config, &id, &i);
            faults[0].details["pointer"].clone()
        };
        for name in ["amount", "role"] {
            let at = json!(format!("/properties/{name}"));
            assert_eq!(pointer(&config, name), at);
            assert_eq!(pointer(&Config::default(), name), at);
        }
        let undeclare = |name: &str| Change {
            property: Some(name.into()),
            remove: true,
            ..Default::default()
        };
        for name in ["amount", "role"] {
            let e = edit(&mut s, undeclare(name), None).unwrap_err();
            assert_eq!(e.code, Code::PropertyInvalid, "{name}");
            assert_eq!(e.details["parts"], json!([id]), "{name}");
        }
        let change = Change {
            property: Some("role".into()),
            declaration: Some(json!({"type": "text"})),
            ..Default::default()
        };
        let v = edit(&mut s, change, None).unwrap();
        assert_eq!(v["ryupdm"]["properties"]["role"]["type"], "text");
    }

    #[test]
    fn approvals_are_set_and_removed() {
        let d = tempfile::tempdir().unwrap();
        crate::server::init(d.path(), None).unwrap();
        let mut s = Session::open(d.path()).unwrap();
        let rules = json!({"self": true, "rules": [
            {"count": 1, "from": ["alice"], "parts": ["*"], "priority": ["*"]}]});
        let v = edit(
            &mut s,
            Change {
                approvals: Some(rules.clone()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(v["ryupdm"]["approvals"], rules, "{v}");
        assert_eq!(v["ryupdm"]["format"], 8);
        let bad = json!({"rules": [{"count": 1, "from": ["alice"], "parts": ["*"], "priority": ["soon"]}]});
        let e = edit(
            &mut s,
            Change {
                approvals: Some(bad),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (
                Code::ApprovalRuleInvalid,
                Some("/approvals/rules/0/priority/0")
            )
        );
        let v = edit(
            &mut s,
            Change {
                approvals: Some(json!(false)),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert!(v["ryupdm"].get("approvals").is_none(), "{v}");
    }

    /// #1315: changing a scheme keeps what the change doesn't name, as a
    /// regulation's edit does; only a new scheme needs --pattern.
    #[test]
    fn a_scheme_edit_keeps_what_it_doesnt_name() {
        let d = tempfile::tempdir().unwrap();
        crate::server::init(d.path(), None).unwrap();
        let mut s = Session::open(d.path()).unwrap();
        let class = Change {
            class: Some("part".into()),
            ..Default::default()
        };
        edit(&mut s, class, None).unwrap();
        let new = Change {
            scheme: Some("p".into()),
            pattern: Some("P-\\d+".into()),
            next_template: Some("P-{seq:3}".into()),
            ..Default::default()
        };
        edit(&mut s, new, None).unwrap();
        let v = edit(
            &mut s,
            Change {
                scheme: Some("p".into()),
                scheme_class: Some("part".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(
            v["ryupdm"]["part_number"]["schemes"][0],
            json!({"name": "p", "class": "part", "pattern": "P-\\d+", "next": "P-{seq:3}"}),
            "{v}"
        );
        let v = edit(
            &mut s,
            Change {
                scheme: Some("p".into()),
                next_template: Some("P-{seq:5}".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(
            v["ryupdm"]["part_number"]["schemes"][0],
            json!({"name": "p", "class": "part", "pattern": "P-\\d+", "next": "P-{seq:5}"}),
            "{v}"
        );
        let e = edit(
            &mut s,
            Change {
                scheme: Some("q".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert!(
            e.message.contains("a new scheme needs --pattern"),
            "{}",
            e.message
        );
    }

    #[test]
    fn eco_required_and_eco_schemes_are_settings() {
        let d = tempfile::tempdir().unwrap();
        crate::server::init(d.path(), None).unwrap();
        let mut s = Session::open(d.path()).unwrap();
        let v = edit(
            &mut s,
            Change {
                eco_required: Some(true),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(v["ryupdm"]["eco"], json!({"required": true}));
        assert_eq!(v["ryupdm"]["format"], 8);
        let v = edit(
            &mut s,
            Change {
                scheme: Some("chg".into()),
                scheme_kind: Some("eco".into()),
                pattern: Some("CHG-\\d{4}".into()),
                next_template: Some("CHG-{seq:4}".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(v["ryupdm"]["part_number"]["schemes"][0]["kind"], "eco");
        let v = edit(
            &mut s,
            Change {
                eco_required: Some(false),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert!(v["ryupdm"].get("eco").is_none());
    }

    #[test]
    fn the_currency_is_set_and_removed_unless_costs_rely_on_it() {
        let (_d, root) = catalogue();
        let set = |c: &str| {
            ask_edit(
                &root,
                super::Change {
                    currency: Some(c.into()),
                    ..Default::default()
                },
            )
        };
        let v = set("EUR").unwrap();
        assert_eq!(v["catalogue"]["cost"], json!({"currency": "EUR"}));
        assert_eq!(v["catalogue"]["format"], 2);
        assert_eq!(set("euro").unwrap_err().code, Code::InvalidParam);
        crate::server::tests::create(&root, "A-1");
        ask(
            &root,
            Request::CostSet {
                items: vec!["A-1".into()],
                amount: "2".into(),
                currency: None,
                per: None,
                as_of: None,
                source: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let e = set("none").unwrap_err();
        assert_eq!(
            (e.code, e.details["count"].clone()),
            (Code::CostCurrencyMissing, json!(1))
        );
        ask(
            &root,
            Request::CostSet {
                items: vec!["A-1".into()],
                amount: "2".into(),
                currency: Some("USD".into()),
                per: None,
                as_of: None,
                source: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let v = set("none").unwrap();
        assert_eq!(v["catalogue"].get("cost"), None);
    }

    #[test]
    fn regulations_are_set_edited_and_removed() {
        let (_d, root) = catalogue();
        let mut c = super::Change {
            regulation: Some("rohs".into()),
            ..Default::default()
        };
        assert_eq!(
            ask_edit(&root, c.clone()).unwrap_err().code,
            crate::error::Code::InvalidParam,
            "a new one needs a title"
        );
        c.regulation_title = Some("EU RoHS".into());
        c.regulation_required = Some(true);
        let v = ask_edit(&root, c).unwrap();
        assert_eq!(
            v["catalogue"]["compliance"]["regulations"]["rohs"],
            json!({"title": "EU RoHS", "required": true})
        );
        assert_eq!(v["catalogue"]["format"], 2);
        // An edit keeps what it doesn't name.
        let v = ask_edit(
            &root,
            super::Change {
                regulation: Some("rohs".into()),
                regulation_classes: Some(vec!["fastener".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            v["catalogue"]["compliance"]["regulations"]["rohs"]["required"],
            true
        );
        let v = ask_edit(
            &root,
            super::Change {
                compliance_warn_days: Some(45),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(v["catalogue"]["compliance"]["warn_days"], 45);
        // In use: refused.
        crate::server::tests::create(&root, "A-1");
        ask(
            &root,
            Request::ComplianceDeclare {
                items: vec!["A-1".into()],
                regulation: "rohs".into(),
                declaration: crate::complying::Declare {
                    status: "compliant".into(),
                    ..Default::default()
                },
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let e = ask_edit(
            &root,
            super::Change {
                regulation: Some("rohs".into()),
                remove: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::ComplianceRegulationInUse);
        assert_eq!(e.details["count"], 1);
    }
}
