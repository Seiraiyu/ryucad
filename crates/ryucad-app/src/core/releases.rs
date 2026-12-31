//! The Releases tab: release records with where each became official and
//! its tag, the release checks' findings, and what a person does there,
//! each confirmed first: propose a part's next revision (a dry run shows
//! the label it takes and every reason it can't yet), make its latest
//! official revision obsolete, and sync the local tags. Each is the
//! request an agent sends: `release.list`, `release.check`,
//! `release.propose`, `release.obsolete` and `release.sync`.

use ryucad::error::Error;
use serde_json::Value;

/// A write the tab asks a person to confirm first.
#[derive(Clone, Debug, PartialEq)]
pub enum Confirm {
    /// Make `part`'s latest official revision `label` obsolete.
    Obsolete { part: String, label: String },
    /// Create and move the local tags.
    Sync,
}

/// What the tab knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReleaseTab {
    /// The write waiting for a person to confirm it (the Propose dialog is
    /// `proposal`).
    pub confirm: Option<Confirm>,
    /// The note typed into the open dialog.
    pub note: String,
    /// Bumped whenever the list is read again: the table's lines are kept
    /// by it.
    pub rev: u64,
    /// `release.list` for the whole project, once read.
    pub list: Option<Value>,
    /// The release checks' findings, once read.
    pub findings: Vec<Value>,
    /// The dry run of a proposal, while the Propose dialog is open: its
    /// part and `release.propose`'s answer.
    pub proposal: Option<(String, Value)>,
    /// A write is on its way.
    pub busy: bool,
    /// What the last write did, for people.
    pub done: Option<String>,
    /// Why the last request failed.
    pub error: Option<Error>,
}

/// A short commit for people.
pub fn short(c: &str) -> &str {
    &c[..c.len().min(10)]
}

impl ReleaseTab {
    /// `part`'s records, in label order as listed.
    pub fn records(&self, part: &str) -> Vec<&Value> {
        self.list
            .as_ref()
            .and_then(|l| l["records"].as_array())
            .into_iter()
            .flatten()
            .filter(|r| r["part"] == part)
            .collect()
    }

    /// The label `release.obsolete` would take for `part`: its latest
    /// official release, unless that is obsolete already or a record is
    /// still proposed.
    /// Else why it takes none.
    pub fn obsoletable(&self, part: &str) -> Result<String, &'static str> {
        let records = self.records(part);
        let none = "No revision is official yet";
        let latest = (records.iter().rev())
            .find(|r| r["kind"] == "release")
            .and_then(|r| r["label"].as_str())
            .ok_or(none)?;
        if records.iter().any(|r| r["status"] != "official") {
            return Err(match records.iter().any(|r| r["status"] == "official") {
                true => "A record isn't official yet",
                false => none,
            });
        }
        let gone = records
            .iter()
            .any(|r| r["kind"] == "obsolete" && r["label"] == latest);
        match gone {
            true => Err("Its latest official revision is obsolete already"),
            false => Ok(latest.to_owned()),
        }
    }

    /// The tags `release.sync` would write, over the whole project: each
    /// tag with `create` or `move`.
    pub fn to_sync(&self) -> Vec<(String, &'static str)> {
        self.list
            .as_ref()
            .and_then(|l| l["records"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let tag = &r["tag"];
                if tag["service"] == true {
                    return None;
                }
                let what = match tag["status"].as_str()? {
                    "missing" => "create",
                    "moved" => "move",
                    _ => return None,
                };
                Some((tag["name"].as_str()?.to_owned(), what))
            })
            .collect()
    }

    /// The findings about `part`.
    pub fn findings_of(&self, part: &str) -> Vec<&Value> {
        self.findings.iter().filter(|f| f["part"] == part).collect()
    }

    /// `approved by alice, bob` for `part`'s latest official release when
    /// its attestation verifies approved: for the Part section's state.
    pub fn approved_by(&self, part: &str) -> Option<String> {
        let latest = self
            .records(part)
            .into_iter()
            .rev()
            .find(|r| r["kind"] == "release" && r["status"] == "official")?;
        let a = &latest["approval"];
        (a["status"] == "approved").then(|| format!("approved by {}", logins(a)))
    }

    /// Whether the project is in a Git repository, as the list says.
    pub fn in_repository(&self) -> bool {
        self.list.as_ref().is_some_and(|l| l["repository"] == true)
    }
}

/// A note as a request takes it: none when nothing was typed.
pub fn note(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

/// One record as the tab lists it: `A release, official at 0123456789,
/// tag ok: first (Dana)`, or `B release, proposed`.
pub fn record_line(r: &Value) -> String {
    let mut s = format!(
        "{} {}",
        r["label"].as_str().unwrap_or("?"),
        r["kind"].as_str().unwrap_or("record")
    );
    match r["status"].as_str() {
        Some("official") => {
            s.push_str(&format!(
                ", official at {}",
                short(r["commit"].as_str().unwrap_or_default())
            ));
            if let Some(t) = r["tag"]["status"].as_str() {
                s.push_str(&format!(", tag {t}"));
            }
        }
        Some(other) => s.push_str(&format!(", {other}")),
        None => {}
    }
    if let Some(e) = r["error"]["message"].as_str() {
        s.push_str(&format!(": can't be read ({e})"));
    }
    if let Some(n) = r["note"].as_str() {
        s.push_str(&format!(": {n}"));
    }
    let by = &r["released_by"];
    if let Some(who) = by["name"].as_str().or(by["participant"].as_str()) {
        s.push_str(&format!(" ({who})"));
    }
    s
}

/// One record as the tab's table shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub label: String,
    /// `official`, `proposed`, or of an obsolete record `obsolete`, with
    /// what its tag lacks.
    pub state: String,
    pub official: bool,
    pub commit: String,
    pub note: String,
    /// Who released it.
    pub by: Option<String>,
    /// Why it can't be read.
    pub error: Option<String>,
}

pub fn shown(r: &Value) -> Shown {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let status = text(&r["status"]).unwrap_or_default();
    let mut state = match (&r["kind"], status.as_str()) {
        (k, "official") if k == "obsolete" => "obsolete".to_owned(),
        (k, s) if k == "obsolete" => format!("obsolete, {s}"),
        (_, s) => s.to_owned(),
    };
    if let Some(t) = r["tag"]["status"].as_str().filter(|t| *t != "ok") {
        state.push_str(&format!(", tag {t}"));
    }
    let by = &r["released_by"];
    Shown {
        label: text(&r["label"]).unwrap_or("?".to_owned()),
        state,
        official: r["kind"] != "obsolete" && status == "official",
        commit: text(&r["commit"]).unwrap_or_default(),
        note: text(&r["note"]).unwrap_or_default(),
        by: text(&by["name"]).or(text(&by["participant"])),
        error: text(&r["error"]["message"]),
    }
}

/// The approvers' logins, joined.
fn logins(a: &Value) -> String {
    a["approvers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["login"].as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A record's approval as the tab shows it, under rules: `Approved by
/// alice, bob`, `Unapproved`, `Attestation invalid`, `Key revoked`,
/// `Attestation too new`, `Not fetched`, `Tag moved`, or for a proposal
/// `Needs 1 of alice, bob, carol`.
pub fn approval_line(r: &Value) -> Option<String> {
    let a = r.get("approval")?;
    if a["required"] == true {
        return Some(format!("Needs {}", rules_text(a).join("; ")));
    }
    Some(match a["status"].as_str()? {
        "approved" => format!("Approved by {}", logins(a)),
        "unapproved" => "Unapproved".to_owned(),
        "invalid" => "Attestation invalid".to_owned(),
        "revoked" => "Key revoked".to_owned(),
        "unknown" => "Attestation too new".to_owned(),
        "missing" => "Not fetched".to_owned(),
        "moved" => "Tag moved".to_owned(),
        other => other.to_owned(),
    })
}

/// Each rule of an approval as people read it: `1 of alice, bob`.
fn rules_text(a: &Value) -> Vec<String> {
    a["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|rule| {
            let from: Vec<&str> = rule["from"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!("{} of {}", rule["count"], from.join(", "))
        })
        .collect()
}

/// What hovering a record's approval shows: each approver and when, the
/// proposer and the key; or why the attestation is invalid, with the
/// rules it was judged by and where they were read (#448).
pub fn approval_hover(r: &Value) -> Option<String> {
    let a = r.get("approval")?;
    if let Some(c) = a["clause"].as_str() {
        let mut lines = vec![c.to_owned()];
        let rules = rules_text(a);
        if !rules.is_empty() {
            lines.push(format!("rules: {}", rules.join("; ")));
        }
        if let Some(at) = a["rules_at"].as_str() {
            lines.push(format!("rules at {}", &at[..at.len().min(12)]));
        }
        return Some(lines.join("\n"));
    }
    let mut lines: Vec<String> = a["approvers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| {
            let via: Vec<&str> = x["via"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let via = if via.is_empty() {
                String::new()
            } else {
                format!(" via {}", via.join(", "))
            };
            format!(
                "{}{via} at {}",
                x["login"].as_str().unwrap_or("?"),
                x["at"].as_str().unwrap_or("?")
            )
        })
        .collect();
    if let Some(day) = a["revoked"].as_str() {
        lines.push(format!("revoked on {day}"));
    }
    if let Some(f) = a["format"].as_u64() {
        lines.push(format!("format {f}: upgrade ryucad to judge it"));
    }
    if let Some(p) = a["proposed_by"]["login"].as_str() {
        lines.push(format!("proposed by {p}"));
    }
    if let Some(k) = a["key"].as_str() {
        lines.push(format!("key {k}"));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// What a `release.sync` answer did, for people.
pub fn synced(v: &Value) -> String {
    let n = |k: &str| v[k].as_array().map_or(0, Vec::len);
    let mut s = format!("tags: {} created, {} moved", n("created"), n("moved"));
    if n("orphaned") > 0 {
        s.push_str(&format!(", {} with no release (left alone)", n("orphaned")));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> Value {
        json!({"repository": true, "records": [
            {"part": "p", "label": "A", "kind": "release", "status": "official",
             "commit": "0123456789abcdef", "tag": {"name": "ryupdm/p/A", "status": "missing"},
             "note": "first", "released_by": {"name": "Dana", "participant": "Dana (window 1)"}},
            {"part": "p", "label": "B", "kind": "release", "status": "official",
             "commit": "fedcba9876543210",
             "tag": {"name": "ryupdm/p/B", "status": "moved", "points_at": "aaaa"},
             "released_by": {"participant": "agent"}},
            {"part": "q", "label": "A", "kind": "release", "status": "proposed",
             "released_by": {"participant": "agent"}},
        ]})
    }

    #[test]
    fn records_are_listed_per_part_with_their_status() {
        let t = ReleaseTab {
            list: Some(list()),
            ..ReleaseTab::default()
        };
        let lines: Vec<String> = t.records("p").into_iter().map(record_line).collect();
        assert_eq!(
            lines,
            [
                "A release, official at 0123456789, tag missing: first (Dana)",
                "B release, official at fedcba9876, tag moved (agent)"
            ]
        );
        assert_eq!(
            record_line(t.records("q")[0]),
            "A release, proposed (agent)"
        );
        assert!(t.in_repository());
    }

    #[test]
    fn only_the_latest_official_release_goes_obsolete() {
        let mut t = ReleaseTab {
            list: Some(list()),
            ..ReleaseTab::default()
        };
        assert_eq!(t.obsoletable("p").as_deref(), Ok("B"));
        // A proposal pending: nothing to make obsolete yet.
        assert_eq!(t.obsoletable("q"), Err("No revision is official yet"));
        t.list.as_mut().unwrap()["records"]
            .as_array_mut()
            .unwrap()
            .push(json!({"part": "p", "label": "B", "kind": "obsolete", "status": "official"}));
        assert!(t.obsoletable("p").is_err());
    }

    #[test]
    fn sync_would_create_and_move_tags() {
        let t = ReleaseTab {
            list: Some(list()),
            ..ReleaseTab::default()
        };
        assert_eq!(
            t.to_sync(),
            [
                ("ryupdm/p/A".to_owned(), "create"),
                ("ryupdm/p/B".to_owned(), "move")
            ]
        );
        assert_eq!(
            synced(&json!({"created": [{}], "moved": [], "orphaned": ["ryupdm/x/A"]})),
            "tags: 1 created, 0 moved, 1 with no release (left alone)"
        );
    }

    fn ruled() -> Value {
        json!({"repository": true, "records": [
            {"part": "p", "label": "A", "kind": "release", "status": "official",
             "commit": "0123456789abcdef",
             "tag": {"name": "ryupdm/p/A", "status": "ok", "service": true},
             "approval": {"status": "approved", "outcome": "approved", "key": "3f9a0c1d2e4b5a69",
                          "approvers": [{"login": "alice", "id": 1, "at": "2026-11-02T09:14:03Z"},
                                        {"login": "bob", "id": 3, "at": "2026-11-02T10:00:00Z"}],
                          "proposed_by": {"login": "dana", "id": 2}, "rules": []},
             "released_by": {"participant": "agent"}},
            {"part": "p", "label": "B", "kind": "release", "status": "official",
             "commit": "fedcba9876543210",
             "tag": {"name": "ryupdm/p/B", "status": "missing", "service": true},
             "approval": {"status": "missing", "rules": []},
             "released_by": {"participant": "agent"}},
            {"part": "p", "label": "C", "kind": "release", "status": "proposed",
             "approval": {"required": true, "rules": [
                 {"count": 1, "from": ["alice", "bob", "carol"], "parts": ["*"]}]},
             "released_by": {"participant": "agent"}},
            {"part": "q", "label": "A", "kind": "release", "status": "official",
             "commit": "aaaa", "tag": {"name": "ryupdm/q/A", "status": "ok", "service": true},
             "approval": {"status": "unapproved", "outcome": "unapproved", "approvers": [],
                          "proposed_by": {"login": "dana", "id": 2}, "key": "k", "rules": []}},
            {"part": "q", "label": "B", "kind": "release", "status": "official",
             "commit": "bbbb", "tag": {"name": "ryupdm/q/B", "status": "ok", "service": true},
             "approval": {"status": "invalid", "clause": "lightweight",
                          "rules": [{"parts": ["q"], "count": 1, "from": ["alice", "bob"]}],
                          "rules_at": "0123456789abcdef0123"}},
        ]})
    }

    #[test]
    fn a_team_approval_and_a_revoked_key_say_so() {
        let team = json!({"approval": {"status": "approved", "key": "k",
            "approvers": [{"login": "quinn", "id": 4, "at": "2026-11-12T09:00:00Z",
                           "via": ["@acme/quality"]}],
            "proposed_by": {"login": "dana", "id": 2}, "rules": []}});
        assert_eq!(approval_line(&team).unwrap(), "Approved by quinn");
        assert_eq!(
            approval_hover(&team).unwrap(),
            "quinn via @acme/quality at 2026-11-12T09:00:00Z\nproposed by dana\nkey k"
        );
        let revoked = json!({"approval": {"status": "revoked", "key": "k",
                                          "revoked": "2026-11-10", "rules": []}});
        assert_eq!(approval_line(&revoked).unwrap(), "Key revoked");
        assert_eq!(
            approval_hover(&revoked).unwrap(),
            "revoked on 2026-11-10\nkey k"
        );
        let newer =
            json!({"approval": {"status": "unknown", "key": "k", "format": 3, "rules": []}});
        assert_eq!(approval_line(&newer).unwrap(), "Attestation too new");
        assert_eq!(
            approval_hover(&newer).unwrap(),
            "format 3: upgrade ryucad to judge it\nkey k"
        );
    }

    #[test]
    fn records_under_rules_say_their_approval() {
        let t = ReleaseTab {
            list: Some(ruled()),
            ..ReleaseTab::default()
        };
        let lines: Vec<Option<String>> = t
            .records("p")
            .into_iter()
            .chain(t.records("q"))
            .map(approval_line)
            .collect();
        assert_eq!(
            lines,
            [
                Some("Approved by alice, bob".to_owned()),
                Some("Not fetched".to_owned()),
                Some("Needs 1 of alice, bob, carol".to_owned()),
                Some("Unapproved".to_owned()),
                Some("Attestation invalid".to_owned()),
            ]
        );
        assert_eq!(
            approval_hover(t.records("p")[0]).unwrap(),
            "alice at 2026-11-02T09:14:03Z\nbob at 2026-11-02T10:00:00Z\nproposed by dana\nkey 3f9a0c1d2e4b5a69"
        );
        assert_eq!(
            approval_hover(t.records("q")[1]).unwrap(),
            "lightweight\nrules: 1 of alice, bob\nrules at 0123456789ab"
        );
        // Records without rules say nothing.
        let plain = ReleaseTab {
            list: Some(list()),
            ..ReleaseTab::default()
        };
        assert_eq!(approval_line(plain.records("p")[0]), None);
        // The service's tags are never synced from here.
        assert_eq!(t.to_sync(), []);
        // The Part section's line: the latest official release's approvers.
        // p's latest official release is B, not fetched: nothing to say.
        assert_eq!(t.approved_by("p"), None);
        let mut only_a = ruled();
        only_a["records"].as_array_mut().unwrap().remove(1);
        let t = ReleaseTab {
            list: Some(only_a),
            ..ReleaseTab::default()
        };
        assert_eq!(
            t.approved_by("p").as_deref(),
            Some("approved by alice, bob")
        );
        assert_eq!(plain.approved_by("p"), None);
    }
}
