//! Compliance declarations (design 1028): what an item, or one of its AML
//! entries, declares under each regulation its catalogue tracks. ryuplm
//! knows no regulation's meaning: the keys and titles are the catalogue's.

use crate::document::DocRef;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::load::Catalogue;
use ryu_doc::files::{Obj, invalid};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// A status, worst first: the derived order rollups use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    NotCompliant,
    /// Only a rollup gives it: never declared.
    Unknown,
    Contains,
    Exempt,
    Compliant,
    /// Neutral: counts for nothing in a rollup.
    NotApplicable,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::NotCompliant,
        Status::Unknown,
        Status::Contains,
        Status::Exempt,
        Status::Compliant,
        Status::NotApplicable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Status::NotCompliant => "not_compliant",
            Status::Unknown => "unknown",
            Status::Contains => "contains",
            Status::Exempt => "exempt",
            Status::Compliant => "compliant",
            Status::NotApplicable => "not_applicable",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        Status::ALL.into_iter().find(|x| x.as_str() == s)
    }

    /// A status a declaration may hold: any but `unknown`.
    pub fn declared(s: &str) -> Option<Status> {
        Status::parse(s).filter(|x| *x != Status::Unknown)
    }

    /// The worst of `xs`, `not_applicable` neutral; `compliant` for none.
    pub fn worst(xs: impl IntoIterator<Item = Status>) -> Status {
        xs.into_iter()
            .filter(|s| *s != Status::NotApplicable)
            .min()
            .unwrap_or(Status::Compliant)
    }

    /// Known to be worse than a claim of compliance.
    pub fn refutes_claim(self) -> bool {
        matches!(self, Status::NotCompliant | Status::Contains)
    }
}

/// A declarable substance: its name, CAS number, and mass fraction of the
/// article as decimal text, as the declaration wrote them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Substance {
    pub name: String,
    pub cas: Option<String>,
    pub fraction: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub status: Status,
    pub exemptions: Vec<String>,
    pub substances: Vec<Substance>,
    /// Sorted and without repeats, as an item's `documents`.
    pub evidence: Vec<DocRef>,
    pub as_of: Option<crate::day::Day>,
    pub source: Option<String>,
    pub notes: Option<String>,
}

/// Whether `s` is a CAS registry number: 2 to 7 digits, 2, 1, by hyphens,
/// the last digit the sum of the others times their place from the right,
/// modulo 10.
pub fn cas_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    let [a, b, c] = parts.as_slice() else {
        return false;
    };
    let digits = |p: &str, lo: usize, hi: usize| {
        (lo..=hi).contains(&p.len()) && p.bytes().all(|x| x.is_ascii_digit())
    };
    if !(digits(a, 2, 7) && digits(b, 2, 2) && digits(c, 1, 1)) {
        return false;
    }
    let body: Vec<u32> = format!("{a}{b}")
        .bytes()
        .map(|x| u32::from(x - b'0'))
        .collect();
    let sum: u32 = body
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| (i as u32 + 1) * d)
        .sum();
    sum % 10 == u32::from(c.as_bytes()[0] - b'0')
}

/// Whether `s` is a mass fraction as written: `0`, `1`, or a decimal with
/// one leading digit between 0 and 1 (`0.0012`, `1.000`).
pub fn fraction_ok(s: &str) -> bool {
    match s.split_once('.') {
        None => s == "0" || s == "1",
        Some((i, f)) => {
            !f.is_empty()
                && f.bytes().all(|x| x.is_ascii_digit())
                && (i == "0" || (i == "1" && f.bytes().all(|x| x == b'0')))
        }
    }
}

fn text(v: Value, at: &str, max: usize) -> Result<String> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= max)
        .map(str::to_owned)
        .ok_or_else(|| invalid(at, &format!("text, 1 to {max} characters")))
}

fn texts(v: Value, at: &str) -> Result<Vec<String>> {
    let list = v
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| invalid(at, "a non-empty list"))?;
    list.iter()
        .enumerate()
        .map(|(i, x)| text(x.clone(), &format!("{at}/{i}"), 200))
        .collect()
}

impl Declaration {
    pub fn new(status: Status) -> Declaration {
        Declaration {
            status,
            exemptions: Vec::new(),
            substances: Vec::new(),
            evidence: Vec::new(),
            as_of: None,
            source: None,
            notes: None,
        }
    }

    pub fn from_json(v: &Value, at: &str) -> Result<Declaration> {
        let mut o = Obj::new(v, at)?;
        let s = o.take("status")?;
        let status = s.as_str().and_then(Status::declared).ok_or_else(|| {
            invalid(
                &format!("{at}/status"),
                "status is compliant, exempt, contains, not_compliant or not_applicable",
            )
        })?;
        let mut d = Declaration::new(status);
        match (o.take_opt("exemptions"), status) {
            (Some(x), Status::Exempt) => d.exemptions = texts(x, &format!("{at}/exemptions"))?,
            (None, Status::Exempt) => {
                return Err(invalid(
                    &format!("{at}/exemptions"),
                    "exempt needs the exemptions claimed",
                ));
            }
            (Some(_), _) => {
                return Err(invalid(
                    &format!("{at}/exemptions"),
                    "exemptions go with exempt only",
                ));
            }
            (None, _) => {}
        }
        match (o.take_opt("substances"), status) {
            (Some(x), Status::Contains) => {
                let sat = format!("{at}/substances");
                let list = x
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .ok_or_else(|| invalid(&sat, "a non-empty list"))?;
                for (i, s) in list.iter().enumerate() {
                    let at = format!("{sat}/{i}");
                    let mut so = Obj::new(s, &at)?;
                    let name = text(so.take("name")?, &format!("{at}/name"), 200)?;
                    let cas = match so.take_opt("cas") {
                        None => None,
                        Some(c) => Some(
                            c.as_str()
                                .filter(|c| cas_ok(c))
                                .map(str::to_owned)
                                .ok_or_else(|| {
                                    invalid(
                                        &format!("{at}/cas"),
                                        "a CAS number, its check digit right",
                                    )
                                })?,
                        ),
                    };
                    let fraction = match so.take_opt("fraction") {
                        None => None,
                        Some(f) => Some(
                            f.as_str()
                                .filter(|f| fraction_ok(f))
                                .map(str::to_owned)
                                .ok_or_else(|| {
                                    invalid(
                                        &format!("{at}/fraction"),
                                        "a mass fraction, decimal text from 0 to 1",
                                    )
                                })?,
                        ),
                    };
                    so.finish()?;
                    d.substances.push(Substance {
                        name,
                        cas,
                        fraction,
                    });
                }
            }
            (None, Status::Contains) => {
                return Err(invalid(
                    &format!("{at}/substances"),
                    "contains needs the substances",
                ));
            }
            (Some(_), _) => {
                return Err(invalid(
                    &format!("{at}/substances"),
                    "substances go with contains only",
                ));
            }
            (None, _) => {}
        }
        if let Some(e) = o.take_opt("evidence") {
            let eat = format!("{at}/evidence");
            let list = e
                .as_array()
                .ok_or_else(|| invalid(&eat, "a list of documents"))?;
            for (i, x) in list.iter().enumerate() {
                let r = x.as_str().and_then(DocRef::parse).ok_or_else(|| {
                    invalid(
                        &format!("{eat}/{i}"),
                        "a document ID, or <catalogue project ID>:<document ID>",
                    )
                })?;
                d.evidence.push(r);
            }
            d.evidence.sort();
            d.evidence.dedup();
        }
        if let Some(x) = o.take_opt("as_of") {
            d.as_of = Some(crate::day::at(x, &format!("{at}/as_of"))?);
        }
        if let Some(x) = o.take_opt("source") {
            d.source = Some(text(x, &format!("{at}/source"), 200)?);
        }
        if let Some(x) = o.take_opt("notes") {
            d.notes = Some(
                x.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid(&format!("{at}/notes"), "expected a string"))?,
            );
        }
        o.finish()?;
        Ok(d)
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"status": self.status.as_str()});
        if !self.exemptions.is_empty() {
            v["exemptions"] = json!(self.exemptions);
        }
        if !self.substances.is_empty() {
            v["substances"] = self
                .substances
                .iter()
                .map(|s| {
                    let mut x = json!({"name": s.name});
                    if let Some(c) = &s.cas {
                        x["cas"] = json!(c);
                    }
                    if let Some(f) = &s.fraction {
                        x["fraction"] = json!(f);
                    }
                    x
                })
                .collect();
        }
        if !self.evidence.is_empty() {
            v["evidence"] = self.evidence.iter().map(|r| json!(r.text())).collect();
        }
        if let Some(d) = &self.as_of {
            v["as_of"] = json!(d.as_str());
        }
        if let Some(s) = &self.source {
            v["source"] = json!(s);
        }
        if let Some(n) = &self.notes {
            v["notes"] = json!(n);
        }
        v
    }
}

/// Declarations by regulation key, as an item or entry holds them at
/// `at`: keys are 1 to 63 of `a-z0-9_-`.
pub fn read_map(v: &Value, at: &str) -> Result<BTreeMap<String, Declaration>> {
    let m = v
        .as_object()
        .ok_or_else(|| invalid(at, "compliance is an object keyed by regulation"))?;
    let mut out = BTreeMap::new();
    for (k, x) in m {
        let kat = format!("{at}/{k}");
        if !ryupdm::config::scheme_name(k) {
            return Err(invalid(
                &kat,
                "a regulation's key is 1 to 63 of a-z, 0-9, _ and -",
            ));
        }
        out.insert(k.clone(), Declaration::from_json(x, &kat)?);
    }
    Ok(out)
}

pub fn map_json(m: &BTreeMap<String, Declaration>) -> Value {
    Value::Object(
        m.iter()
            .map(|(k, d)| (k.clone(), d.to_json()))
            .collect::<Map<_, _>>(),
    )
}

/// What item `id`'s own file gets wrong about compliance, which only its
/// catalogue can tell: a regulation `ryuplm.json` doesn't declare
/// (`compliance_regulation_unknown`), and evidence naming a document this
/// catalogue lacks (`document_missing`), on the item and then on each AML
/// entry that reads. Errors: writes refuse them.
pub fn judge_item(cat: &Catalogue, id: &Id) -> Vec<Error> {
    let item = &cat.items[id];
    let own = &cat.manifest.project;
    let mut out = Vec::new();
    let one = |decls: &BTreeMap<String, Declaration>, at: &str, out: &mut Vec<Error>| {
        for (k, d) in decls {
            if !cat.manifest.compliance.regulations.contains_key(k) {
                out.push(
                    Error::new(
                        Code::ComplianceRegulationUnknown,
                        format!("item {id}: regulation {k:?} isn't declared in ryuplm.json"),
                    )
                    .with("item", id)
                    .with("regulation", k)
                    .with("pointer", format!("{at}/{k}")),
                );
            }
            for (i, r) in d.evidence.iter().enumerate() {
                if r.is_in(own) && !cat.documents.contains_key(&r.document) {
                    out.push(
                        Error::new(
                            Code::DocumentMissing,
                            format!("item {id}: no document {}", r.document),
                        )
                        .with("item", id)
                        .with("path", crate::ids::item_path(id))
                        .with("pointer", format!("{at}/{k}/evidence/{i}"))
                        .with("document", r.document.as_str()),
                    );
                }
            }
        }
    };
    one(&item.compliance, "/compliance", &mut out);
    for (i, v) in item.aml.iter().enumerate() {
        if let Ok(e) = crate::aml::Entry::from_json(v, &format!("/aml/{i}")) {
            one(&e.compliance, &format!("/aml/{i}/compliance"), &mut out);
        }
    }
    out
}

/// Every declaration in `cat` naming document `doc` of catalogue `of` as
/// evidence: `{item, number, regulation, aml?}` in item, then regulation
/// order, the item's own before its entries'.
pub fn naming(cat: &Catalogue, of: &crate::id::ProjectId, doc: &Id) -> Vec<Value> {
    let mut out = Vec::new();
    let names = |d: &Declaration| {
        d.evidence.iter().any(|r| {
            r.catalogue.as_ref().unwrap_or(&cat.manifest.project) == of && r.document == *doc
        })
    };
    for (id, item) in &cat.items {
        for (k, d) in &item.compliance {
            if names(d) {
                out.push(json!({"item": id, "number": item.number, "regulation": k}));
            }
        }
        for (i, v) in item.aml.iter().enumerate() {
            if let Ok(e) = crate::aml::Entry::from_json(v, &format!("/aml/{i}")) {
                for (k, d) in &e.compliance {
                    if names(d) {
                        out.push(json!({"item": id, "number": item.number, "regulation": k,
                                        "aml": {"manufacturer": e.manufacturer, "mpn": e.mpn}}));
                    }
                }
            }
        }
    }
    out
}

use crate::fault::{Fault, Severity};

/// Evidence findings at `day`, source `compliance`, all warnings, per
/// item in ID order, its own declarations then each AML entry's, by
/// regulation:
/// - `compliance_evidence_missing`: the regulation asks for evidence and a
///   declaration other than `not_applicable` names none;
/// - `compliance_evidence_expired`: it names dated documents of this
///   catalogue, none is valid at `day`, and one had expired by then;
/// - `compliance_evidence_expiring`: some is valid at `day`, none is still
///   valid `warn_days` later.
///
/// Another catalogue's documents aren't judged.
pub fn evidence(cat: &Catalogue, day: &crate::day::Day) -> Vec<Fault> {
    let regs = &cat.manifest.compliance;
    let later = day.plus(i64::from(regs.warn_days()));
    let own = &cat.manifest.project;
    let mut out = Vec::new();
    let one =
        |id: &Id, k: &str, d: &Declaration, at: String, out: &mut Vec<Fault>| {
            let Some(reg) = regs.regulations.get(k) else {
                return;
            };
            let base = |code: Code, msg: String| {
                Error::new(code, msg)
                    .with("item", id)
                    .with("regulation", k)
                    .with("source", "compliance")
            };
            if d.evidence.is_empty() {
                if reg.evidence && d.status != Status::NotApplicable {
                    out.push(Fault::of(Severity::Warning, base(
                    Code::ComplianceEvidenceMissing,
                    format!("item {id}: its {k} declaration names no evidence, which {k} asks for"),
                ).with("pointer", at)));
                }
                return;
            }
            let docs: Vec<(&Id, &crate::document::Document)> = d
                .evidence
                .iter()
                .filter(|r| r.is_in(own))
                .filter_map(|r| cat.documents.get(&r.document).map(|x| (&r.document, x)))
                .collect();
            if docs.is_empty()
                || docs
                    .iter()
                    .any(|(_, x)| x.valid_until.is_none() && x.valid_from.is_none())
            {
                return;
            }
            let listed: Vec<Value> = docs
                .iter()
                .map(|(i, x)| {
                    json!({"document": i, "number": x.number,
                                 "valid_from": x.valid_from.as_ref().map(|v| v.as_str()),
                                 "valid_until": x.valid_until.as_ref().map(|v| v.as_str())})
                })
                .collect();
            let valid_now = docs.iter().any(|(_, x)| x.valid_at(day));
            let pointer = format!("{at}/evidence");
            if !valid_now {
                if docs
                    .iter()
                    .any(|(_, x)| x.valid_until.as_ref().is_some_and(|u| u < day))
                {
                    out.push(Fault::of(
                        Severity::Warning,
                        base(
                            Code::ComplianceEvidenceExpired,
                            format!(
                                "item {id}: the evidence of its {k} declaration had expired by {}",
                                day.as_str()
                            ),
                        )
                        .with("pointer", pointer)
                        .with("documents", listed)
                        .with("as_of", day.as_str()),
                    ));
                }
            } else if !docs.iter().any(|(_, x)| x.valid_at(&later)) {
                let until = docs
                    .iter()
                    .filter_map(|(_, x)| x.valid_until.as_ref())
                    .max()
                    .map(|u| u.as_str().to_owned());
                out.push(Fault::of(
                    Severity::Warning,
                    base(
                        Code::ComplianceEvidenceExpiring,
                        format!(
                            "item {id}: the evidence of its {k} declaration expires {}",
                            until.as_deref().unwrap_or("")
                        ),
                    )
                    .with("pointer", pointer)
                    .with("documents", listed)
                    .with("as_of", day.as_str())
                    .with("until", until),
                ));
            }
        };
    for (id, item) in &cat.items {
        for (k, d) in &item.compliance {
            one(id, k, d, format!("/compliance/{k}"), &mut out);
        }
        for (i, v) in item.aml.iter().enumerate() {
            if let Ok(e) = crate::aml::Entry::from_json(v, &format!("/aml/{i}")) {
                for (k, d) in &e.compliance {
                    one(id, k, d, format!("/aml/{i}/compliance/{k}"), &mut out);
                }
            }
        }
    }
    out
}

/// Items by their own declared status, `unknown` for none, per
/// regulation: `check`'s block until rollups count it (plan 7.A, Task 16).
pub fn own_counts(cat: &Catalogue) -> Value {
    let mut out = Map::new();
    for (k, reg) in &cat.manifest.compliance.regulations {
        let mut c: BTreeMap<&str, u64> = BTreeMap::new();
        for item in cat.items.values() {
            let s = if !reg.applies(item) {
                Status::NotApplicable
            } else {
                item.compliance
                    .get(k)
                    .map(|d| d.status)
                    .unwrap_or(Status::Unknown)
            };
            *c.entry(s.as_str()).or_default() += 1;
        }
        out.insert(k.clone(), json!(c));
    }
    Value::Object(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn exempt() -> Value {
        json!({"status": "exempt", "exemptions": ["7(a)"], "evidence": ["p4c1k3v9q2m8x"],
               "as_of": "2026-09-14", "source": "Supplier CoC", "notes": "Lead in solder"})
    }

    #[test]
    fn declarations_read_and_write() {
        let d = Declaration::from_json(&exempt(), "/compliance/rohs").unwrap();
        assert_eq!(d.status, Status::Exempt);
        assert_eq!(d.to_json(), exempt());
        let c = json!({"status": "contains", "substances": [{"name": "Lead", "cas": "7439-92-1", "fraction": "0.0012"}]});
        assert_eq!(Declaration::from_json(&c, "/x").unwrap().to_json(), c);
        let bare = json!({"status": "not_applicable"});
        assert_eq!(Declaration::from_json(&bare, "/x").unwrap().to_json(), bare);
    }

    #[test]
    fn bad_declarations_say_where() {
        for (v, at) in [
            (json!({"status": "unknown"}), "/c/status"),
            (json!({"status": "exempt"}), "/c/exemptions"),
            (
                json!({"status": "compliant", "exemptions": ["7(a)"]}),
                "/c/exemptions",
            ),
            (json!({"status": "contains"}), "/c/substances"),
            (
                json!({"status": "contains", "substances": [{"name": "Lead", "cas": "7439-92-2"}]}),
                "/c/substances/0/cas",
            ),
            (
                json!({"status": "contains", "substances": [{"name": "Lead", "fraction": "1.5"}]}),
                "/c/substances/0/fraction",
            ),
            (
                json!({"status": "compliant", "as_of": "2026-02-30"}),
                "/c/as_of",
            ),
            (
                json!({"status": "compliant", "evidence": ["x:y"]}),
                "/c/evidence/0",
            ),
            (json!({"status": "compliant", "source": ""}), "/c/source"),
            (json!({"status": "compliant", "why": "x"}), "/c/why"),
        ] {
            let e = Declaration::from_json(&v, "/c").unwrap_err();
            assert_eq!(e.details["pointer"], at, "{v}");
        }
    }

    #[test]
    fn statuses_order_worst_first() {
        use Status::*;
        assert_eq!(Status::worst([Compliant, Exempt, Contains]), Contains);
        assert_eq!(Status::worst([Compliant, Unknown, Contains]), Unknown);
        assert_eq!(Status::worst([Unknown, NotCompliant]), NotCompliant);
        assert_eq!(Status::worst([NotApplicable]), Compliant);
        assert_eq!(Status::worst([]), Compliant);
        assert!(Status::declared("unknown").is_none());
        assert_eq!(Status::parse("unknown"), Some(Unknown));
    }

    #[test]
    fn cas_numbers_have_a_check_digit() {
        for ok in ["7439-92-1", "7440-43-9", "50-00-0", "1333-82-0"] {
            assert!(cas_ok(ok), "{ok}");
        }
        for bad in ["7439-92-2", "7439921", "1-00-0", "12345678-00-1", "ab-cd-e"] {
            assert!(!cas_ok(bad), "{bad}");
        }
    }

    #[test]
    fn evidence_expires_at_a_day() {
        use crate::day::Day;
        let (f, doc_old, doc_new) = crate::testing::evidence_files();
        let cat = crate::load::Catalogue::load(&f).unwrap();
        let at = |d: &str| -> Vec<(String, String)> {
            evidence(&cat, &Day::parse(d).unwrap())
                .iter()
                .map(|x| {
                    (
                        json!(x.error.code).as_str().unwrap().to_owned(),
                        x.error.details["pointer"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        };
        // Item 1's rohs names doc_old (until 2026-06-30) only; item 2's names
        // doc_old and doc_new (until 2027-06-30); item 3 declares rohs with no
        // evidence, and rohs asks for it; warn_days is 30.
        assert_eq!(
            at("2026-05-15"),
            [(
                "compliance_evidence_missing".into(),
                "/compliance/rohs".into()
            )]
        );
        assert_eq!(
            at("2026-06-15"),
            [
                (
                    "compliance_evidence_expiring".into(),
                    "/compliance/rohs/evidence".into()
                ),
                (
                    "compliance_evidence_missing".into(),
                    "/compliance/rohs".into()
                ),
            ]
        );
        assert_eq!(
            at("2026-07-01"),
            [
                (
                    "compliance_evidence_expired".into(),
                    "/compliance/rohs/evidence".into()
                ),
                (
                    "compliance_evidence_missing".into(),
                    "/compliance/rohs".into()
                ),
            ]
        );
        let _ = (doc_old, doc_new);
    }
}
