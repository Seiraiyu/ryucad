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
}
