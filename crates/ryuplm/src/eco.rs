//! An ECO, `changes/<id>.json` (kind `ryuplm.eco`, design 1027): the
//! record of a change, committed in the pull request that makes it. It
//! names the items and documents it affects by ID, each item with a
//! disposition of the old revision's stock, work in progress and units in
//! the field and an effectivity, and BOM rows by their diff key. States
//! (open, implemented) are worked out, never written; only a resolution
//! (rejected, cancelled) is.

use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::item::number_ok;
use ryu_doc::files::{Obj, header_in, invalid};
use serde_json::{Value, json};

pub const KIND: &str = "ryuplm.eco";
pub const FORMAT: u64 = 1;

/// The longest notes, description or reason text, in characters.
pub const MAX_TEXT: usize = 10_000;

macro_rules! words {
    ($name:ident { $($v:ident = $s:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name { $($v),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => $s),+ }
            }
            pub fn parse(s: &str) -> Option<$name> {
                Self::ALL.iter().copied().find(|k| k.as_str() == s)
            }
            /// Every word, joined for a message.
            pub fn list() -> String {
                Self::ALL.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")
            }
        }
    };
}

words!(Priority { Low = "low", Medium = "medium", High = "high", Critical = "critical" });
words!(ChangeType {
    Corrective = "corrective",
    Preventive = "preventive",
    Enhancement = "enhancement",
    CostReduction = "cost_reduction",
    Obsolescence = "obsolescence",
    Regulatory = "regulatory",
});
words!(Category {
    Defect = "defect",
    Customer = "customer",
    Supplier = "supplier",
    Regulation = "regulation",
    Cost = "cost",
    Improvement = "improvement",
    Other = "other",
});
words!(Dispose { UseAsIs = "use_as_is", Rework = "rework", Scrap = "scrap" });
words!(Resolved { Rejected = "rejected", Cancelled = "cancelled" });

/// What to do with the old revision: stock in hand, work in progress and
/// units in the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disposition {
    pub stock: Dispose,
    pub wip: Dispose,
    pub field: Dispose,
}

impl Disposition {
    pub fn all(d: Dispose) -> Disposition {
        Disposition {
            stock: d,
            wip: d,
            field: d,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"stock": self.stock.as_str(), "wip": self.wip.as_str(), "field": self.field.as_str()})
    }

    pub fn from_json(v: &Value, at: &str) -> Result<Disposition> {
        let mut o = Obj::new(v, at)?;
        let mut one = |k: &str| -> Result<Dispose> {
            let p = format!("{at}/{k}");
            o.take(k)?
                .as_str()
                .and_then(Dispose::parse)
                .ok_or_else(|| invalid(&p, &format!("{k} is one of {}", Dispose::list())))
        };
        let (stock, wip, field) = (one("stock")?, one("wip")?, one("field")?);
        o.finish()?;
        Ok(Disposition { stock, wip, field })
    }
}

/// When the change takes effect. Recorded and shown, never scheduled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effectivity {
    Immediate,
    Date(String),
    Serial(String),
    Lot(String),
}

/// Whether `t` is a serial or lot boundary: 1 to 200 characters, no
/// control characters, no space at either end.
fn mark_ok(t: &str) -> bool {
    !t.is_empty() && t.chars().count() <= 200 && !t.chars().any(char::is_control) && t.trim() == t
}

impl Effectivity {
    pub fn to_json(&self) -> Value {
        match self {
            Effectivity::Immediate => json!({"immediate": true}),
            Effectivity::Date(d) => json!({"date": d}),
            Effectivity::Serial(s) => json!({"serial": s}),
            Effectivity::Lot(l) => json!({"lot": l}),
        }
    }

    pub fn from_json(v: &Value, at: &str) -> Result<Effectivity> {
        let bad = || {
            invalid(
                at,
                "effectivity is {immediate: true}, {date: YYYY-MM-DD}, {serial: …} or {lot: …}",
            )
        };
        let o = v.as_object().filter(|o| o.len() == 1).ok_or_else(bad)?;
        let (k, x) = o.iter().next().expect("one key");
        let text = || x.as_str().map(str::to_owned).ok_or_else(bad);
        Ok(match k.as_str() {
            "immediate" if *x == json!(true) => Effectivity::Immediate,
            "date" => {
                let d = text()?;
                if !ryupdm::approvals::is_date(&d) {
                    return Err(bad());
                }
                Effectivity::Date(d)
            }
            "serial" => Effectivity::Serial(text().ok().filter(|t| mark_ok(t)).ok_or_else(bad)?),
            "lot" => Effectivity::Lot(text().ok().filter(|t| mark_ok(t)).ok_or_else(bad)?),
            _ => return Err(bad()),
        })
    }

    /// The CLI's form: `immediate`, `date:YYYY-MM-DD`, `serial:<text>` or
    /// `lot:<text>`.
    pub fn parse_arg(s: &str) -> Result<Effectivity> {
        let v = match s.split_once(':') {
            None if s == "immediate" => json!({"immediate": true}),
            Some((k @ ("date" | "serial" | "lot"), t)) => json!({k: t}),
            _ => json!(null),
        };
        Effectivity::from_json(&v, "/effectivity").map_err(|_| {
            Error::new(
                Code::InvalidParam,
                format!("{s:?} isn't an effectivity: immediate, date:YYYY-MM-DD, serial:<text> or lot:<text>"),
            )
            .with("effectivity", s)
        })
    }
}

/// One BOM row's own disposition, overriding its item's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The row's key in the item's BOM diff (`bom::Joined::key`).
    pub row: String,
    pub disposition: Disposition,
    pub effectivity: Option<Effectivity>,
}

/// One part an ECO affects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Affected {
    Item {
        item: Id,
        disposition: Option<Disposition>,
        effectivity: Option<Effectivity>,
        rows: Vec<Row>,
        notes: Option<String>,
    },
    Document {
        document: Id,
        notes: Option<String>,
    },
}

impl Affected {
    pub fn part(&self) -> &Id {
        match self {
            Affected::Item { item, .. } => item,
            Affected::Document { document, .. } => document,
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Affected::Item {
                item,
                disposition,
                effectivity,
                rows,
                notes,
            } => {
                let mut v = json!({"item": item});
                if let Some(d) = disposition {
                    v["disposition"] = d.to_json();
                }
                if let Some(e) = effectivity {
                    v["effectivity"] = e.to_json();
                }
                if !rows.is_empty() {
                    v["rows"] = rows
                        .iter()
                        .map(|r| {
                            let mut x =
                                json!({"row": r.row, "disposition": r.disposition.to_json()});
                            if let Some(e) = &r.effectivity {
                                x["effectivity"] = e.to_json();
                            }
                            x
                        })
                        .collect();
                }
                if let Some(n) = notes {
                    v["notes"] = json!(n);
                }
                v
            }
            Affected::Document { document, notes } => {
                let mut v = json!({"document": document});
                if let Some(n) = notes {
                    v["notes"] = json!(n);
                }
                v
            }
        }
    }

    fn from_json(v: &Value, at: &str) -> Result<Affected> {
        let mut o = Obj::new(v, at)?;
        if o.has("item") && o.has("document") {
            return Err(invalid(
                at,
                "an entry names an item or a document, not both",
            ));
        }
        let notes = o
            .take_opt("notes")
            .map(|n| text_at(n, &format!("{at}/notes"), MAX_TEXT))
            .transpose()?;
        let id = |x: Value, p: &str, kind: &str| -> Result<Id> {
            x.as_str()
                .and_then(|s| Id::parse(s, kind).ok())
                .ok_or_else(|| invalid(p, &format!("an {kind} ID")))
        };
        let out = if let Some(d) = o.take_opt("document") {
            Affected::Document {
                document: id(d, &format!("{at}/document"), "document")?,
                notes,
            }
        } else {
            let item = id(o.take("item")?, &format!("{at}/item"), "item")?;
            let disposition = o
                .take_opt("disposition")
                .map(|d| Disposition::from_json(&d, &format!("{at}/disposition")))
                .transpose()?;
            let effectivity = o
                .take_opt("effectivity")
                .map(|e| Effectivity::from_json(&e, &format!("{at}/effectivity")))
                .transpose()?;
            let mut rows: Vec<Row> = Vec::new();
            if let Some(list) = o.take_opt("rows") {
                let list = list
                    .as_array()
                    .ok_or_else(|| invalid(&format!("{at}/rows"), "a list of rows"))?
                    .clone();
                for (i, r) in list.iter().enumerate() {
                    let p = format!("{at}/rows/{i}");
                    let mut ro = Obj::new(r, &p)?;
                    let row = ro
                        .take("row")?
                        .as_str()
                        .filter(|s| {
                            !s.is_empty() && s.len() <= 400 && !s.chars().any(char::is_control)
                        })
                        .ok_or_else(|| invalid(&format!("{p}/row"), "a BOM row's key"))?
                        .to_owned();
                    let disposition = Disposition::from_json(
                        &ro.take("disposition")?,
                        &format!("{p}/disposition"),
                    )?;
                    let effectivity = ro
                        .take_opt("effectivity")
                        .map(|e| Effectivity::from_json(&e, &format!("{p}/effectivity")))
                        .transpose()?;
                    ro.finish()?;
                    if rows.last().is_some_and(|l| l.row >= row) {
                        return Err(invalid(&p, "rows are sorted by key, each once"));
                    }
                    rows.push(Row {
                        row,
                        disposition,
                        effectivity,
                    });
                }
            }
            Affected::Item {
                item,
                disposition,
                effectivity,
                rows,
                notes,
            }
        };
        o.finish()?;
        Ok(out)
    }
}

/// Why an ECO was not implemented.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    pub status: Resolved,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    pub category: Category,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Eco {
    pub number: String,
    pub title: String,
    pub description: Option<String>,
    pub priority: Priority,
    pub change_type: Option<ChangeType>,
    pub reason: Option<Reason>,
    /// Sorted by part ID, each part once.
    pub affected: Vec<Affected>,
    /// Supporting documents, sorted, each once.
    pub documents: Vec<Id>,
    /// Change requests it closes (`#12`, `owner/repo#12`), sorted, each once.
    pub closes: Vec<String>,
    pub resolution: Option<Resolution>,
}

/// Whether `s` is an issue reference: `#<n>` or `<owner>/<repo>#<n>`,
/// `n` from 1, owner and repo of GitHub's characters.
pub fn issue_ok(s: &str) -> bool {
    let Some((repo, n)) = s.rsplit_once('#') else {
        return false;
    };
    let n_ok = !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
        && !n.starts_with('0')
        && n.len() <= 12;
    let name = |p: &str| {
        !p.is_empty()
            && p.len() <= 100
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    n_ok && (repo.is_empty() || matches!(repo.split_once('/'), Some((o, r)) if name(o) && name(r)))
}

fn text_at(v: Value, at: &str, max: usize) -> Result<String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= max)
        .map(str::to_owned)
        .ok_or_else(|| invalid(at, &format!("a text of 1 to {max} characters")))
}

impl Eco {
    pub fn new(number: &str, title: &str) -> Eco {
        Eco {
            number: number.to_owned(),
            title: title.to_owned(),
            description: None,
            priority: Priority::Medium,
            change_type: None,
            reason: None,
            affected: Vec::new(),
            documents: Vec::new(),
            closes: Vec::new(),
            resolution: None,
        }
    }

    /// The entry naming `part`, if any.
    pub fn entry(&self, part: &Id) -> Option<&Affected> {
        self.affected.iter().find(|a| a.part() == part)
    }

    /// Whether it lists `part`.
    pub fn lists(&self, part: &Id) -> bool {
        self.entry(part).is_some()
    }

    /// Puts `entry` in its place, replacing one for the same part.
    pub fn put(&mut self, entry: Affected) {
        match self
            .affected
            .binary_search_by(|a| a.part().cmp(entry.part()))
        {
            Ok(i) => self.affected[i] = entry,
            Err(i) => self.affected.insert(i, entry),
        }
    }

    /// Adds or updates item `id`'s entry: given dispositions and
    /// effectivity replace the entry's, absent ones keep it; rows and
    /// notes are kept.
    pub fn put_item(&mut self, id: &Id, d: Option<Disposition>, e: Option<Effectivity>) {
        let (rows, notes, d0, e0) = match self.entry(id) {
            Some(Affected::Item {
                rows,
                notes,
                disposition,
                effectivity,
                ..
            }) => (
                rows.clone(),
                notes.clone(),
                *disposition,
                effectivity.clone(),
            ),
            _ => (Vec::new(), None, None, None),
        };
        self.put(Affected::Item {
            item: id.clone(),
            disposition: d.or(d0),
            effectivity: e.or(e0),
            rows,
            notes,
        });
    }

    /// Removes `part`'s entry; whether there was one.
    pub fn remove(&mut self, part: &Id) -> bool {
        let n = self.affected.len();
        self.affected.retain(|a| a.part() != part);
        self.affected.len() != n
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "format": FORMAT,
            "kind": KIND,
            "number": self.number,
            "title": self.title,
            "priority": self.priority.as_str(),
        });
        if let Some(d) = &self.description {
            v["description"] = json!(d);
        }
        if let Some(t) = self.change_type {
            v["change_type"] = json!(t.as_str());
        }
        if let Some(r) = &self.reason {
            let mut x = json!({"category": r.category.as_str()});
            if let Some(t) = &r.text {
                x["text"] = json!(t);
            }
            v["reason"] = x;
        }
        if !self.affected.is_empty() {
            v["affected"] = self.affected.iter().map(Affected::to_json).collect();
        }
        if !self.documents.is_empty() {
            v["documents"] = json!(self.documents);
        }
        if !self.closes.is_empty() {
            v["closes"] = json!(self.closes);
        }
        if let Some(r) = &self.resolution {
            v["resolution"] = json!({"status": r.status.as_str(), "text": r.text});
        }
        v
    }

    pub fn to_text(&self) -> String {
        crate::canonical::to_string(&self.to_json())
    }

    pub fn from_json(v: &Value) -> Result<Eco> {
        let mut o = header_in(v, KIND, FORMAT, crate::catalogue::NAME)?;
        let number = o.take("number")?;
        let number = number
            .as_str()
            .filter(|n| number_ok(n))
            .ok_or_else(|| {
                invalid("/number", "a number is 1 to 200 characters, no control characters, no space at either end")
            })?
            .to_owned();
        let title = o.take("title")?;
        let title = title
            .as_str()
            .filter(|t| crate::document::title_ok(t))
            .ok_or_else(|| {
                invalid(
                    "/title",
                    "a title is 1 to 200 characters, no control characters",
                )
            })?
            .to_owned();
        let description = o
            .take_opt("description")
            .map(|d| text_at(d, "/description", MAX_TEXT))
            .transpose()?;
        let priority = o
            .take("priority")?
            .as_str()
            .and_then(Priority::parse)
            .ok_or_else(|| {
                invalid(
                    "/priority",
                    &format!("priority is one of {}", Priority::list()),
                )
            })?;
        let change_type = o
            .take_opt("change_type")
            .map(|t| {
                t.as_str().and_then(ChangeType::parse).ok_or_else(|| {
                    invalid(
                        "/change_type",
                        &format!("change_type is one of {}", ChangeType::list()),
                    )
                })
            })
            .transpose()?;
        let reason = match o.take_opt("reason") {
            None => None,
            Some(r) => {
                let mut ro = Obj::new(&r, "/reason")?;
                let category = ro
                    .take("category")?
                    .as_str()
                    .and_then(Category::parse)
                    .ok_or_else(|| {
                        invalid(
                            "/reason/category",
                            &format!("category is one of {}", Category::list()),
                        )
                    })?;
                let text = ro
                    .take_opt("text")
                    .map(|t| text_at(t, "/reason/text", MAX_TEXT))
                    .transpose()?;
                ro.finish()?;
                Some(Reason { category, text })
            }
        };
        let mut affected: Vec<Affected> = Vec::new();
        if let Some(list) = o.take_opt("affected") {
            let list = list
                .as_array()
                .ok_or_else(|| invalid("/affected", "a list of entries"))?
                .clone();
            for (i, a) in list.iter().enumerate() {
                let at = format!("/affected/{i}");
                let a = Affected::from_json(a, &at)?;
                if affected.last().is_some_and(|l| l.part() >= a.part()) {
                    return Err(invalid(
                        &at,
                        "entries are sorted by part ID, each part once",
                    ));
                }
                affected.push(a);
            }
        }
        let mut documents: Vec<Id> = Vec::new();
        if let Some(list) = o.take_opt("documents") {
            let list = list
                .as_array()
                .ok_or_else(|| invalid("/documents", "a list of document IDs"))?
                .clone();
            for (i, d) in list.iter().enumerate() {
                let at = format!("/documents/{i}");
                let d = d
                    .as_str()
                    .and_then(|s| Id::parse(s, "document").ok())
                    .ok_or_else(|| invalid(&at, "a document ID"))?;
                if documents.last().is_some_and(|l| *l >= d) {
                    return Err(invalid(&at, "documents are sorted, each once"));
                }
                documents.push(d);
            }
        }
        let mut closes: Vec<String> = Vec::new();
        if let Some(list) = o.take_opt("closes") {
            let list = list
                .as_array()
                .ok_or_else(|| invalid("/closes", "a list of issues"))?
                .clone();
            for (i, c) in list.iter().enumerate() {
                let at = format!("/closes/{i}");
                let c = c
                    .as_str()
                    .filter(|s| issue_ok(s))
                    .ok_or_else(|| invalid(&at, "an issue: #<number> or <owner>/<repo>#<number>"))?
                    .to_owned();
                if closes.last().is_some_and(|l| *l >= c) {
                    return Err(invalid(&at, "issues are sorted, each once"));
                }
                closes.push(c);
            }
        }
        let resolution = match o.take_opt("resolution") {
            None => None,
            Some(r) => {
                let mut ro = Obj::new(&r, "/resolution")?;
                let status = ro
                    .take("status")?
                    .as_str()
                    .and_then(Resolved::parse)
                    .ok_or_else(|| {
                        invalid("/resolution/status", "status is rejected or cancelled")
                    })?;
                let text = text_at(ro.take("text")?, "/resolution/text", MAX_TEXT)?;
                ro.finish()?;
                Some(Resolution { status, text })
            }
        };
        o.finish()?;
        Ok(Eco {
            number,
            title,
            description,
            priority,
            change_type,
            reason,
            affected,
            documents,
            closes,
            resolution,
        })
    }

    /// The file `bytes` for ECO `id`: errors name the ECO and its path.
    pub fn read(id: &Id, bytes: &[u8]) -> Result<Eco> {
        let path = crate::ids::eco_path(id);
        let at = |e: Error| e.with("eco", id).with("path", &path);
        let text = std::str::from_utf8(bytes).map_err(|_| {
            at(Error::new(
                Code::InvalidJson,
                format!("{path} is not UTF-8"),
            ))
        })?;
        let v = crate::canonical::parse(text).map_err(at)?;
        if let Some(e) = ryu_doc::files::conflicted_in(&v, &path, crate::catalogue::NAME) {
            return Err(at(e));
        }
        Eco::from_json(&v).map_err(at)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn full() -> Value {
        json!({
            "format": 1, "kind": "ryuplm.eco",
            "number": "ECO-00042", "title": "Thicker bracket",
            "description": "The bracket cracked in vibration tests",
            "priority": "high", "change_type": "corrective",
            "reason": {"category": "defect", "text": "Cracks at 40 g"},
            "affected": [
                {"document": "0000000000009"},
                {"item": "k3v9q2m8x4c1p",
                 "disposition": {"stock": "use_as_is", "wip": "rework", "field": "use_as_is"},
                 "effectivity": {"date": "2026-12-01"},
                 "rows": [{"row": "own:8x2m4c1pk3v9q",
                           "disposition": {"stock": "scrap", "wip": "scrap", "field": "use_as_is"}}],
                 "notes": "Old bracket stock scrapped"}
            ],
            "documents": ["p4c1k3v9q2m8x"],
            "closes": ["#12", "acme/widgets#4"]
        })
    }

    fn eid() -> Id {
        Id::parse("m8x4c1pk3v9q2", "eco").unwrap()
    }

    #[test]
    fn an_eco_reads_and_writes_canonically() {
        let e = Eco::from_json(&full()).unwrap();
        assert_eq!(e.priority, Priority::High);
        assert_eq!(e.affected.len(), 2);
        assert_eq!(e.to_json(), full());
        let text = e.to_text();
        assert!(crate::canonical::is_canonical(&text));
        assert_eq!(Eco::read(&eid(), text.as_bytes()).unwrap(), e);
        let bare = Eco::new("ECO-1", "Title");
        assert_eq!(bare.priority, Priority::Medium);
        assert_eq!(
            bare.to_json(),
            json!({"format": 1, "kind": "ryuplm.eco", "number": "ECO-1",
                   "title": "Title", "priority": "medium"})
        );
    }

    #[test]
    fn entries_are_kept_sorted_by_part() {
        let mut e = Eco::new("ECO-1", "T");
        let d = Disposition::all(Dispose::UseAsIs);
        e.put_item(
            &Id::parse("zz00000000000", "item").unwrap(),
            Some(d),
            Some(Effectivity::Immediate),
        );
        e.put_item(
            &Id::parse("aa00000000000", "item").unwrap(),
            Some(d),
            Some(Effectivity::Immediate),
        );
        let ids: Vec<String> = e.affected.iter().map(|a| a.part().to_string()).collect();
        assert_eq!(ids, ["aa00000000000", "zz00000000000"]);
    }

    #[test]
    fn bad_ecos_say_where() {
        let cases: Vec<(&str, &str, Value)> = vec![
            ("/number", "number", json!(" x")),
            ("/title", "title", json!("")),
            ("/priority", "priority", json!("urgent")),
            ("/change_type", "change_type", json!("tweak")),
            (
                "/reason/category",
                "reason",
                json!({"category": "whim", "text": "x"}),
            ),
            (
                "/affected/0",
                "affected",
                json!([{"item": "k3v9q2m8x4c1p", "document": "0000000000009"}]),
            ),
            (
                "/affected/0/disposition/stock",
                "affected",
                json!([{"item": "k3v9q2m8x4c1p", "disposition": {"stock": "keep", "wip": "scrap", "field": "scrap"}}]),
            ),
            (
                "/affected/0/effectivity",
                "affected",
                json!([{"item": "k3v9q2m8x4c1p", "effectivity": {"date": "2026-13-01"}}]),
            ),
            (
                "/affected/1",
                "affected",
                json!([{"item": "k3v9q2m8x4c1p"}, {"item": "k3v9q2m8x4c1p"}]),
            ),
            ("/closes/0", "closes", json!(["12"])),
            ("/documents/0", "documents", json!(["not an id!"])),
            (
                "/resolution/status",
                "resolution",
                json!({"status": "approved", "text": "x"}),
            ),
        ];
        for (at, key, value) in cases {
            let mut v = full();
            v[key] = value;
            let e = Eco::read(&eid(), crate::canonical::to_string(&v).as_bytes()).unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].clone()),
                (Code::InvalidDocument, json!(at)),
                "{v}"
            );
            assert_eq!(e.details["eco"], "m8x4c1pk3v9q2");
            assert_eq!(e.details["path"], "changes/m8x4c1pk3v9q2.json");
        }
        let mut v = full();
        v["state"] = json!("approved");
        let e = Eco::read(&eid(), crate::canonical::to_string(&v).as_bytes()).unwrap_err();
        assert_eq!(
            e.details["pointer"], "/state",
            "states are worked out, never written"
        );
    }

    #[test]
    fn effectivities_and_issues_read_as_written() {
        for (text, eff) in [
            ("immediate", Effectivity::Immediate),
            ("date:2026-12-01", Effectivity::Date("2026-12-01".into())),
            ("serial:SN 1000", Effectivity::Serial("SN 1000".into())),
            ("lot:L23", Effectivity::Lot("L23".into())),
        ] {
            assert_eq!(Effectivity::parse_arg(text).unwrap(), eff);
            assert_eq!(Effectivity::from_json(&eff.to_json(), "/e").unwrap(), eff);
        }
        assert!(Effectivity::parse_arg("date:tomorrow").is_err());
        assert!(Effectivity::parse_arg("soon").is_err());
        for ok in ["#1", "acme/widgets#12", "a-b/c.d_e#9"] {
            assert!(issue_ok(ok), "{ok}");
        }
        for bad in ["", "#", "#0", "12", "acme#3", "acme/w#x", "/w#1"] {
            assert!(!issue_ok(bad), "{bad}");
        }
    }

    #[test]
    fn a_resolution_is_rejected_or_cancelled() {
        let mut v = full();
        v["resolution"] = json!({"status": "rejected", "text": "Not worth it"});
        let e = Eco::from_json(&v).unwrap();
        assert_eq!(e.resolution.as_ref().unwrap().status, Resolved::Rejected);
        assert_eq!(e.to_json(), v);
    }
}
