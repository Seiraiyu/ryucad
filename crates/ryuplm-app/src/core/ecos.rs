//! ECOs as the window reads them (design 1027, The window): `eco.list`'s
//! rows, `eco.show`'s card, `eco.check`'s coverage, `eco.impact`'s
//! parents and `item.history`'s ECOs. Plain structs, tested headless.

use serde_json::Value;

pub(crate) fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

/// Priorities worst first: the ECOs tab's priority order.
pub const PRIORITIES: [&str; 4] = ["critical", "high", "medium", "low"];
/// States in the ECOs tab's state order.
pub const STATES: [&str; 4] = ["open", "implemented", "rejected", "cancelled"];
/// The Navigator's groups: key, title, the states in it.
pub const GROUPS: [(&str, &str, &[&str]); 3] = [
    ("open", "Open", &["open"]),
    ("implemented", "Implemented", &["implemented"]),
    ("resolved", "Resolved", &["rejected", "cancelled"]),
];

fn rank(list: &[&str], s: &str) -> usize {
    list.iter().position(|x| *x == s).unwrap_or(list.len())
}

/// An ECO's `approval` in words, `None` when no rule applies: `needs
/// approval` for an open ECO its rules take, else its tag's verdict
/// (`approved`, `unapproved`, `invalid`, `revoked`, `unknown`, `tag
/// missing`).
pub fn approval_word(a: &Value) -> Option<String> {
    if a.is_null() {
        return None;
    }
    if a["required"] == true {
        return Some("needs approval".to_owned());
    }
    Some(match a["status"].as_str()? {
        "missing" => "tag missing".to_owned(),
        s => s.to_owned(),
    })
}

/// One of `eco.list`'s rows.
#[derive(Clone, Debug, PartialEq)]
pub struct EcoRow {
    pub id: String,
    pub number: String,
    pub title: String,
    pub priority: String,
    pub change_type: Option<String>,
    pub state: String,
    pub affected: usize,
    pub approval: Option<String>,
}

impl EcoRow {
    pub fn read(v: &Value) -> Option<EcoRow> {
        Some(EcoRow {
            id: text(&v["id"])?,
            number: text(&v["number"])?,
            title: text(&v["title"]).unwrap_or_default(),
            priority: text(&v["priority"]).unwrap_or_default(),
            change_type: text(&v["change_type"]),
            state: text(&v["state"]).unwrap_or_default(),
            affected: v["affected"].as_u64().unwrap_or(0) as usize,
            approval: approval_word(&v["approval"]),
        })
    }

    /// Its live reference.
    pub fn reference(&self) -> String {
        format!("eco/{}", self.id)
    }

    /// The Navigator group it is counted in.
    pub fn group(&self) -> &'static str {
        GROUPS
            .iter()
            .find(|g| g.2.contains(&self.state.as_str()))
            .map_or("open", |g| g.0)
    }
}

/// `eco.list`'s rows, in its order (number, then ID).
pub fn list(v: &Value) -> Vec<EcoRow> {
    v["ecos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(EcoRow::read)
        .collect()
}

/// How the ECOs tab sorts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Number,
    Priority,
    State,
}

/// `rows` in `group` (every one when `None`), sorted. The sort is
/// stable, so ties keep number order.
pub fn shown_rows(rows: &[EcoRow], group: Option<&str>, sort: Sort) -> Vec<EcoRow> {
    let mut out: Vec<EcoRow> = rows
        .iter()
        .filter(|r| group.is_none_or(|g| r.group() == g))
        .cloned()
        .collect();
    match sort {
        Sort::Number => {}
        Sort::Priority => out.sort_by_key(|r| rank(&PRIORITIES, &r.priority)),
        Sort::State => out.sort_by_key(|r| rank(&STATES, &r.state)),
    }
    out
}

/// Each Navigator group's key, title and count.
pub fn group_counts(rows: &[EcoRow]) -> Vec<(&'static str, &'static str, usize)> {
    GROUPS
        .iter()
        .map(|(k, t, _)| (*k, *t, rows.iter().filter(|r| r.group() == *k).count()))
        .collect()
}

/// A disposition in words: `stock use as is · wip rework · field scrap`.
fn disposition(v: &Value) -> Option<String> {
    v.is_object().then(|| {
        ["stock", "wip", "field"]
            .iter()
            .map(|k| format!("{k} {}", v[*k].as_str().unwrap_or("?").replace('_', " ")))
            .collect::<Vec<_>>()
            .join(" · ")
    })
}

/// An effectivity in words: `immediate`, `from 2026-12-01`, `serial
/// SN1`, `lot L1`.
fn effectivity(v: &Value) -> Option<String> {
    let (k, x) = v.as_object()?.iter().next()?;
    Some(match k.as_str() {
        "immediate" => "immediate".to_owned(),
        "date" => format!("from {}", crate::core::lists::shown(x)),
        k => format!("{k} {}", crate::core::lists::shown(x)),
    })
}

/// A row override: the row's key and its disposition in words.
#[derive(Clone, Debug, PartialEq)]
pub struct RowOverride {
    pub row: String,
    pub disposition: String,
    pub effectivity: Option<String>,
}

/// One of an ECO's affected parts, as `eco.show` names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub part: String,
    pub document: bool,
    pub number: Option<String>,
    pub name: Option<String>,
    /// The catalogue lacks it.
    pub missing: bool,
    pub disposition: Option<String>,
    pub effectivity: Option<String>,
    pub rows: Vec<RowOverride>,
    pub notes: Option<String>,
}

impl Entry {
    fn read(v: &Value) -> Option<Entry> {
        let (part, document) = match (text(&v["item"]), text(&v["document"])) {
            (Some(i), _) => (i, false),
            (None, Some(d)) => (d, true),
            _ => return None,
        };
        Some(Entry {
            part,
            document,
            number: text(&v["number"]),
            name: text(&v["name"]),
            missing: v["missing"] == true,
            disposition: disposition(&v["disposition"]),
            effectivity: effectivity(&v["effectivity"]),
            rows: v["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| RowOverride {
                    // #1322: the child and quantity `eco.show` names, else
                    // the row's key.
                    row: match (text(&r["child"]), text(&r["quantity"])) {
                        (Some(c), Some(q)) => format!("{c} × {q}"),
                        _ => text(&r["row"]).unwrap_or_default(),
                    },
                    disposition: disposition(&r["disposition"]).unwrap_or_default(),
                    effectivity: effectivity(&r["effectivity"]),
                })
                .collect(),
            notes: text(&v["notes"]),
        })
    }

    /// What its Show selects: an item this catalogue has. A document has
    /// no tile of its own.
    pub fn reference(&self) -> Option<String> {
        (!self.document && !self.missing).then(|| format!("item/{}", self.part))
    }

    /// Its number and name, or its ID when the catalogue lacks it.
    pub fn title(&self) -> String {
        match (&self.number, &self.name) {
            (Some(n), Some(m)) => format!("{n} {m}"),
            (Some(n), None) => n.clone(),
            _ => format!("{} (missing)", self.part),
        }
    }

    /// The lines under its title: disposition, effectivity, each row
    /// override, notes.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(self.disposition.clone());
        out.extend(self.effectivity.as_ref().map(|e| format!("effective {e}")));
        for r in &self.rows {
            let mut l = format!("row {}: {}", r.row, r.disposition);
            if let Some(e) = &r.effectivity {
                l.push_str(&format!(", effective {e}"));
            }
            out.push(l);
        }
        out.extend(self.notes.clone());
        out
    }
}

/// A release or obsolete record an implemented ECO made official.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub part: String,
    pub label: String,
    pub obsolete: bool,
}

fn made(v: &Value) -> Vec<Made> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(Made {
                part: text(&r["part"])?,
                label: text(&r["label"])?,
                obsolete: r["kind"] == "obsolete",
            })
        })
        .collect()
}

/// Where an implemented ECO arrived.
#[derive(Clone, Debug, PartialEq)]
pub struct Implemented {
    pub commit: String,
    pub date: Option<String>,
    pub releases: Vec<Made>,
}

impl Implemented {
    /// `at 0123456789ab on 2026-01-01`.
    pub fn text(&self) -> String {
        let short = &self.commit[..self.commit.len().min(12)];
        match &self.date {
            Some(d) => format!("at {short} on {d}"),
            None => format!("at {short}"),
        }
    }
}

/// An ECO's approval: its status in words, its rules and who approved.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    pub status: String,
    /// `1 of alice, @acme/quality for high ECOs of *`.
    pub rules: Vec<String>,
    /// `alice via @acme/quality`, `bob (self)`.
    pub approvers: Vec<String>,
    /// The rules let the ECO's author approve it (`approvals.self`, #1323).
    pub self_allowed: bool,
}

impl Approval {
    fn read(v: &Value) -> Option<Approval> {
        let strings = |x: &Value| ryu_app::people::strings(x).join(", ");
        Some(Approval {
            status: approval_word(v)?,
            rules: v["rules"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    format!(
                        "{} of {} for {} ECOs of {}",
                        r["count"].as_u64().unwrap_or(1),
                        strings(&r["from"]),
                        strings(&r["priority"]),
                        strings(&r["parts"])
                    )
                })
                .collect(),
            approvers: v["approvers"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| {
                    let login = a["login"].as_str().unwrap_or("?");
                    match (a["via"].as_str(), a["self"] == true) {
                        (_, true) => format!("{login} (self)"),
                        (Some(via), false) => format!("{login} via {via}"),
                        (None, false) => login.to_owned(),
                    }
                })
                .collect(),
            self_allowed: v["self"] == true,
        })
    }
}

/// `eco.show`'s answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub number: String,
    pub title: String,
    pub description: Option<String>,
    pub priority: String,
    pub change_type: Option<String>,
    /// `defect: Cracks`.
    pub reason: Option<String>,
    pub state: String,
    /// `cancelled: Not needed`.
    pub resolution: Option<String>,
    pub affected: Vec<Entry>,
    /// Supporting documents' IDs.
    pub documents: Vec<String>,
    pub closes: Vec<String>,
    pub implemented: Option<Implemented>,
    pub approval: Option<Approval>,
    pub faults: Vec<crate::core::lists::Finding>,
}

impl Card {
    pub fn read(v: &Value) -> Option<Card> {
        let e = &v["eco"];
        let joined = |x: &Value, a: &str, b: &str| {
            text(&x[a]).map(|k| match text(&x[b]) {
                Some(t) => format!("{k}: {t}"),
                None => k,
            })
        };
        Some(Card {
            id: text(&e["id"])?,
            number: text(&e["number"])?,
            title: text(&e["title"]).unwrap_or_default(),
            description: text(&e["description"]),
            priority: text(&e["priority"]).unwrap_or_default(),
            change_type: text(&e["change_type"]),
            reason: joined(&e["reason"], "category", "text"),
            state: text(&v["state"]).unwrap_or_default(),
            resolution: joined(&e["resolution"], "status", "text"),
            affected: v["affected"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Entry::read)
                .collect(),
            documents: ryu_app::people::strings(&e["documents"]),
            closes: ryu_app::people::strings(&e["closes"]),
            implemented: v["implemented"].is_object().then(|| Implemented {
                commit: text(&v["implemented"]["commit"]).unwrap_or_default(),
                date: text(&v["implemented"]["date"]),
                releases: made(&v["implemented"]["releases"]),
            }),
            approval: Approval::read(&v["approval"]),
            faults: v["faults"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(crate::core::lists::Finding::read)
                .collect(),
        })
    }

    pub fn reference(&self) -> String {
        format!("eco/{}", self.id)
    }
}

/// One controlled change of `eco.check`, and which ECOs cover it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub part: String,
    pub document: bool,
    pub number: String,
    /// `file`, `bom`, `release`, `obsolete`, `deleted`.
    pub changes: Vec<String>,
    pub covered_by: Vec<String>,
    pub covered: bool,
}

/// `eco.check`'s answer: the change's coverage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coverage {
    pub required: bool,
    /// Why nothing was judged (no base).
    pub why: Option<String>,
    pub changes: Vec<Change>,
    pub uncovered: usize,
    pub faults: Vec<crate::core::lists::Finding>,
}

impl Coverage {
    pub fn read(v: &Value) -> Coverage {
        Coverage {
            required: v["required"] == true,
            why: text(&v["why"]),
            changes: v["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    Some(Change {
                        part: text(&c["part"])?,
                        document: c["kind"] == "document",
                        number: text(&c["number"]).unwrap_or_default(),
                        changes: ryu_app::people::strings(&c["changes"]),
                        covered_by: ryu_app::people::strings(&c["covered_by"]),
                        covered: c["covered"] == true,
                    })
                })
                .collect(),
            uncovered: v["uncovered"].as_u64().unwrap_or(0) as usize,
            faults: v["faults"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(crate::core::lists::Finding::read)
                .collect(),
        }
    }

    /// The changes ECO `id` covers.
    pub fn covered_by<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Change> {
        self.changes
            .iter()
            .filter(move |c| c.covered_by.iter().any(|e| e == id))
    }

    /// Coverage findings about ECO `id` (`eco_affected_unchanged`,
    /// `eco_row_unknown`).
    pub fn faults_of<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Iterator<Item = &'a crate::core::lists::Finding> {
        self.faults
            .iter()
            .filter(move |f| f.eco.as_deref() == Some(id))
    }
}

/// One affected part's parents (`eco.impact`).
#[derive(Clone, Debug, PartialEq)]
pub struct Impact {
    pub part: String,
    pub number: String,
    pub parents: Vec<crate::core::lists::Used>,
}

/// `eco.impact`'s affected parts, each with its parents: working, then
/// released, as `bom.where_used` gives them.
pub fn impact(v: &Value) -> Vec<Impact> {
    v["affected"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some(Impact {
                part: text(&a["part"])?,
                number: text(&a["number"]).unwrap_or_default(),
                parents: crate::core::lists::where_used(a),
            })
        })
        .collect()
}

/// An ECO in an item's History.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRow {
    pub eco: String,
    pub number: String,
    pub title: String,
    /// `implemented`, `open`, `rejected`, `cancelled`.
    pub state: String,
    pub date: Option<String>,
    /// The item's own labels it made official.
    pub labels: Vec<String>,
    /// Other parts' records made official in the same commit.
    pub others: usize,
}

impl HistoryRow {
    pub fn reference(&self) -> String {
        format!("eco/{}", self.eco)
    }

    /// `ECO-00002 Thinner · 2026-02-01 · released C +1 more`, or
    /// `ECO-00003 Paint · open`.
    pub fn text(&self) -> String {
        let mut t = format!("{} {}", self.number, self.title);
        if self.state != "implemented" {
            t.push_str(&format!(" · {}", self.state));
            return t;
        }
        if let Some(d) = &self.date {
            t.push_str(&format!(" · {d}"));
        }
        if !self.labels.is_empty() {
            t.push_str(&format!(" · released {}", self.labels.join(", ")));
        }
        if self.others > 0 {
            t.push_str(&format!(" +{} more", self.others));
        }
        t
    }
}

/// `item.history`: the implemented ECOs newest first, then the others.
pub fn history(v: &Value) -> Vec<HistoryRow> {
    let item = text(&v["item"]).unwrap_or_default();
    let row = |r: &Value, state: String| -> Option<HistoryRow> {
        let made = made(&r["releases"]);
        let (own, others): (Vec<&Made>, Vec<&Made>) = made.iter().partition(|m| m.part == item);
        Some(HistoryRow {
            eco: text(&r["eco"])?,
            number: text(&r["number"]).unwrap_or_default(),
            title: text(&r["title"]).unwrap_or_default(),
            state,
            date: text(&r["date"]),
            labels: own
                .iter()
                .map(|m| {
                    if m.obsolete {
                        format!("{} obsolete", m.label)
                    } else {
                        m.label.clone()
                    }
                })
                .collect(),
            others: others.len(),
        })
    };
    let implemented = v["implemented"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| row(r, "implemented".to_owned()));
    let open = v["open"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| row(r, text(&r["state"]).unwrap_or_else(|| "open".to_owned())));
    implemented.chain(open).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listed() -> Value {
        json!({"schema": 1, "count": 4, "ecos": [
            {"id": "e000000000001", "number": "ECO-00001", "title": "Thicker bracket",
             "priority": "low", "state": "implemented", "affected": 2,
             "approval": {"status": "approved", "rules": [], "rules_at": "c"}},
            {"id": "e000000000002", "number": "ECO-00002", "title": "Cheaper screw",
             "priority": "critical", "change_type": "cost_reduction", "state": "open", "affected": 1,
             "approval": {"required": true, "rules": [], "record": "r", "self": false}},
            {"id": "e000000000003", "number": "ECO-00003", "title": "Dropped",
             "priority": "high", "state": "rejected", "affected": 0},
            {"id": "e000000000004", "number": "ECO-00004", "title": "New finish",
             "priority": "critical", "state": "open", "affected": 3},
        ]})
    }

    #[test]
    fn rows_read_with_their_approval_in_words() {
        let r = list(&listed());
        assert_eq!(r.len(), 4);
        assert_eq!(r[0].number, "ECO-00001");
        assert_eq!(r[0].approval.as_deref(), Some("approved"));
        assert_eq!(r[1].approval.as_deref(), Some("needs approval"));
        assert_eq!(r[1].change_type.as_deref(), Some("cost_reduction"));
        assert_eq!(r[2].approval, None, "no rule applies");
        assert_eq!(r[0].reference(), "eco/e000000000001");
        assert_eq!(r[3].affected, 3);
    }

    #[test]
    fn groups_count_and_filter_and_sorts_keep_number_order() {
        let r = list(&listed());
        assert_eq!(
            group_counts(&r),
            [
                ("open", "Open", 2),
                ("implemented", "Implemented", 1),
                ("resolved", "Resolved", 1)
            ]
        );
        let n = |v: Vec<EcoRow>| v.into_iter().map(|r| r.number).collect::<Vec<_>>();
        assert_eq!(
            n(shown_rows(&r, Some("open"), Sort::Number)),
            ["ECO-00002", "ECO-00004"]
        );
        assert_eq!(
            n(shown_rows(&r, Some("resolved"), Sort::Number)),
            ["ECO-00003"]
        );
        assert_eq!(
            n(shown_rows(&r, None, Sort::Priority)),
            ["ECO-00002", "ECO-00004", "ECO-00003", "ECO-00001"],
            "critical first, ties in number order"
        );
        assert_eq!(
            n(shown_rows(&r, None, Sort::State)),
            ["ECO-00002", "ECO-00004", "ECO-00001", "ECO-00003"]
        );
    }

    #[test]
    fn an_approval_in_words() {
        assert_eq!(approval_word(&Value::Null), None);
        assert_eq!(
            approval_word(&json!({"status": "missing"})).as_deref(),
            Some("tag missing")
        );
        assert_eq!(
            approval_word(&json!({"status": "unapproved"})).as_deref(),
            Some("unapproved")
        );
    }
    #[test]
    fn an_eco_s_card_reads_every_section() {
        let v = json!({"schema": 1, "path": "changes/e000000000001.json", "revision": "r",
            "state": "implemented",
            "implemented": {"commit": "0123456789abcdef0123", "date": "2026-01-01",
                "releases": [{"part": "0000000000001", "label": "B", "kind": "release"},
                             {"part": "0000000000002", "label": "A", "kind": "obsolete"}]},
            "eco": {"id": "e000000000001", "number": "ECO-00001", "title": "Thicker bracket",
                "description": "3 mm", "priority": "high", "change_type": "corrective",
                "reason": {"category": "defect", "text": "Cracks"},
                "documents": ["d000000000001"], "closes": ["#12"]},
            "affected": [
                {"item": "0000000000001", "number": "BRK-1", "name": "Bracket",
                 "disposition": {"stock": "use_as_is", "wip": "rework", "field": "scrap"},
                 "effectivity": {"date": "2026-12-01"},
                 "rows": [{"row": "own:8x2m4c1pk3v9q", "disposition": {"stock": "scrap", "wip": "scrap", "field": "use_as_is"}}],
                 "notes": "Old stock scrapped"},
                {"document": "d000000000002", "number": "DOC-1", "name": "Drawing"},
                {"item": "0000000000009", "missing": true},
            ],
            "faults": [{"severity": "warning", "code": "eco_row_unknown", "message": "m",
                        "details": {"eco": "e000000000001", "item": "0000000000001"}}],
            "approval": {"status": "approved", "rules_at": "c",
                "rules": [{"parts": ["*"], "count": 1, "from": ["alice"], "priority": ["high"]}],
                "approvers": [{"login": "alice", "id": 1, "at": "t", "via": "@acme/quality"},
                              {"login": "bob", "id": 2, "at": "t", "self": true}]}});
        let c = Card::read(&v).unwrap();
        assert_eq!(
            (c.number.as_str(), c.state.as_str()),
            ("ECO-00001", "implemented")
        );
        assert_eq!(c.reason.as_deref(), Some("defect: Cracks"));
        assert_eq!(c.change_type.as_deref(), Some("corrective"));
        assert_eq!(c.documents, ["d000000000001"]);
        assert_eq!(c.closes, ["#12"]);
        let e = &c.affected[0];
        assert_eq!(e.title(), "BRK-1 Bracket");
        assert_eq!(e.reference().as_deref(), Some("item/0000000000001"));
        assert_eq!(
            e.lines(),
            [
                "stock use as is · wip rework · field scrap",
                "effective from 2026-12-01",
                "row own:8x2m4c1pk3v9q: stock scrap · wip scrap · field use as is",
                "Old stock scrapped",
            ]
        );
        assert_eq!(c.affected[1].reference(), None, "a document has no Show");
        assert!(c.affected[1].document);
        assert_eq!(c.affected[2].title(), "0000000000009 (missing)");
        assert_eq!(c.affected[2].reference(), None);
        let i = c.implemented.as_ref().unwrap();
        assert_eq!(i.text(), "at 0123456789ab on 2026-01-01");
        assert_eq!(i.releases.len(), 2);
        let a = c.approval.as_ref().unwrap();
        assert_eq!(a.status, "approved");
        assert_eq!(a.rules, ["1 of alice for high ECOs of *"]);
        assert_eq!(a.approvers, ["alice via @acme/quality", "bob (self)"]);
        assert!(!a.self_allowed, "the rules don't say self");
        // #1322: a row the answer names by its child reads as that child
        // and its quantity, not its key.
        let named = Entry::read(&json!({"item": "0000000000001", "number": "KIT-1",
            "disposition": {"stock": "scrap", "wip": "scrap", "field": "use_as_is"},
            "rows": [{"row": "own:8x2m4c1pk3v9q", "child": "SCR-1", "quantity": "4",
                      "disposition": {"stock": "scrap", "wip": "scrap", "field": "use_as_is"}}]}))
        .unwrap();
        assert_eq!(
            named.lines()[1],
            "row SCR-1 × 4: stock scrap · wip scrap · field use as is"
        );
        // #1323: rules that let the author approve their own ECO say so.
        let open = json!({"required": true, "self": true, "record": "r",
            "rules": [{"parts": ["*"], "count": 1, "from": ["dana"], "priority": ["critical"]}]});
        let o = Approval::read(&open).unwrap();
        assert!(o.self_allowed);
        assert_eq!(o.rules, ["1 of dana for critical ECOs of *"]);
        assert_eq!(c.faults[0].code, "eco_row_unknown");
        assert_eq!(c.reference(), "eco/e000000000001");
    }

    #[test]
    fn an_open_eco_s_card_says_it_needs_approval() {
        let v = json!({"state": "open",
            "eco": {"id": "e000000000002", "number": "ECO-00002", "title": "T", "priority": "low",
                    "resolution": {"status": "cancelled", "text": "Not needed"}},
            "affected": [], "faults": [],
            "approval": {"required": true, "rules": [], "record": "r", "self": true}});
        let c = Card::read(&v).unwrap();
        assert_eq!(c.resolution.as_deref(), Some("cancelled: Not needed"));
        assert_eq!(c.approval.as_ref().unwrap().status, "needs approval");
        assert!(c.implemented.is_none() && c.affected.is_empty());
    }
    #[test]
    fn coverage_says_what_each_eco_covers() {
        let v = json!({"schema": 1, "required": true, "base": {"rev": "main", "commit": "c"},
            "ecos": ["e000000000001"],
            "changes": [
                {"part": "0000000000001", "kind": "item", "number": "BRK-1", "changes": ["file"],
                 "rows": [], "covered_by": ["e000000000001"], "covered": true},
                {"part": "0000000000002", "kind": "item", "number": "BRK-2", "changes": ["file", "bom"],
                 "rows": ["own:x"], "covered_by": [], "covered": false}],
            "uncovered": 1,
            "faults": [{"severity": "warning", "code": "eco_affected_unchanged", "message": "m",
                        "details": {"eco": "e000000000001", "part": "0000000000003"}}]});
        let c = Coverage::read(&v);
        assert_eq!(c.uncovered, 1);
        let mine: Vec<&str> = c
            .covered_by("e000000000001")
            .map(|x| x.number.as_str())
            .collect();
        assert_eq!(mine, ["BRK-1"]);
        assert_eq!(c.faults_of("e000000000001").count(), 1);
        assert_eq!(c.faults_of("e000000000002").count(), 0);
        let none = Coverage::read(
            &json!({"required": false, "base": null, "why": "no release branch",
            "ecos": [], "changes": [], "uncovered": 0, "faults": []}),
        );
        assert_eq!(none.why.as_deref(), Some("no release branch"));
    }

    #[test]
    fn impact_reads_each_affected_part_s_parents() {
        let v = json!({"schema": 1, "eco": "e000000000001", "number": "ECO-00001", "parents": 1,
            "affected": [
                {"part": "0000000000001", "kind": "item", "number": "BRK-1",
                 "working": [{"item": "0000000000005", "number": "ASM-1", "via": "own:l", "quantity": "2",
                              "catalogue": "p", "released": true}],
                 "released": [], "problems": []},
                {"part": "0000000000009", "missing": true}]});
        let i = impact(&v);
        assert_eq!(i.len(), 2);
        assert_eq!(i[0].number, "BRK-1");
        assert_eq!(i[0].parents[0].number, "ASM-1");
        assert!(i[1].parents.is_empty());
    }

    #[test]
    fn an_item_s_history_is_implemented_newest_first_then_open() {
        let v = json!({"schema": 1, "item": "0000000000001", "number": "BRK-1",
            "implemented": [
                {"eco": "e000000000002", "number": "ECO-00002", "title": "Thinner", "priority": "low",
                 "commit": "c2", "date": "2026-02-01",
                 "releases": [{"part": "0000000000001", "label": "C", "kind": "release"},
                              {"part": "0000000000005", "label": "B", "kind": "release"}]},
                {"eco": "e000000000001", "number": "ECO-00001", "title": "Thicker", "priority": "high",
                 "commit": "c1", "date": "2026-01-01", "releases": []}],
            "open": [{"eco": "e000000000003", "number": "ECO-00003", "title": "Paint", "priority": "low",
                      "state": "open"}]});
        let h = history(&v);
        let t: Vec<String> = h.iter().map(HistoryRow::text).collect();
        assert_eq!(
            t,
            [
                "ECO-00002 Thinner · 2026-02-01 · released C +1 more",
                "ECO-00001 Thicker · 2026-01-01",
                "ECO-00003 Paint · open",
            ]
        );
        assert_eq!(h[0].reference(), "eco/e000000000002");
    }
}
