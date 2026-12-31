//! The session's activity log as the window knows it: every change, who
//! made it and the files it touched, kept up to date from
//! `activity.appended`. Entries stay as the daemon reports them.

use crate::core::feed::Feed;
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;

/// How many entries the window asks for when it opens.
pub const LOADED: usize = 200;

#[derive(Debug, Default)]
pub struct Activity {
    /// Oldest first.
    pub entries: Vec<Value>,
    /// Bumped whenever an entry arrives or changes.
    pub generation: u64,
    /// The project's Git history (`history.log`), once asked for.
    pub history: Option<Value>,
    /// Bumped whenever it is read again.
    pub history_rev: u64,
    /// When it was last asked for, whether an answer is on its way, and
    /// whether it was wanted again meanwhile.
    pub(crate) history_at: Option<Instant>,
    pub(crate) history_waiting: bool,
    pub(crate) history_again: bool,
    /// The activity feed's filter: one participant's ID, `external`, or
    /// everyone.
    pub feed_only: Option<String>,
    /// The feed as last worked out, with the generation and filter it
    /// was worked out at (#1504).
    feed: Option<(u64, Option<String>, Arc<Feed>)>,
    /// How many times the feed was worked out (tests read it).
    pub feed_builds: u64,
}

/// Whether `undo` applies to an entry: a change or a redo not undone yet.
pub fn can_undo(e: &Value) -> bool {
    e["undone_by"].is_null() && matches!(e["kind"].as_str(), Some("change" | "redo"))
}

/// Whether `redo` applies to an entry: an undo not redone yet.
pub fn can_redo(e: &Value) -> bool {
    e["undone_by"].is_null() && e["kind"] == "undo"
}

impl Activity {
    /// Replaces the entries with an `activity.log` answer.
    pub fn reset(&mut self, entries: &Value) {
        self.entries = entries.as_array().cloned().unwrap_or_default();
        self.generation += 1;
    }

    /// Takes an `activity.appended` entry. An undo or redo marks the entry
    /// it reverted, as the daemon does.
    pub fn appended(&mut self, entry: &Value) {
        if let Some(target) = entry["target"].as_u64()
            && let Some(t) = self.entries.iter_mut().find(|e| e["seq"] == target)
        {
            t["undone_by"] = entry["seq"].clone();
        }
        self.entries.push(entry.clone());
        // The daemon keeps 1000; so does the window.
        let over = self
            .entries
            .len()
            .saturating_sub(ryucad::activity::MAX_ENTRIES);
        self.entries.drain(..over);
        self.generation += 1;
    }

    /// The feed of the entries under the filter, worked out again only
    /// when an entry arrived or changed or the filter moved (#1504).
    /// Debug builds work it out again on a hit and check it.
    pub fn feed(&mut self) -> Arc<Feed> {
        let only = self.feed_only.as_deref();
        if let Some((g, o, feed)) = &self.feed
            && *g == self.generation
            && o.as_deref() == only
        {
            if cfg!(debug_assertions) {
                assert_eq!(
                    **feed,
                    Feed::of(&self.entries, only),
                    "the activity feed kept is stale at generation {g}"
                );
            }
            return feed.clone();
        }
        let feed = Arc::new(Feed::of(&self.entries, only));
        self.feed_builds += 1;
        self.feed = Some((self.generation, self.feed_only.clone(), feed.clone()));
        feed
    }

    pub fn get(&self, seq: u64) -> Option<&Value> {
        self.entries.iter().find(|e| e["seq"] == seq)
    }

    /// What an entry did, for its row: the method and the parts and
    /// features it touched, and for an undo or redo, what it reverted.
    pub fn describe(&self, e: &Value) -> String {
        let reverted = |verb: &str| match e["target"].as_u64().and_then(|t| self.get(t)) {
            Some(t) => format!("{verb} of {}", self.describe(t)),
            None => format!("{verb} of an earlier change"),
        };
        match e["kind"].as_str() {
            Some("undo") => reverted("undo"),
            Some("redo") => reverted("redo"),
            Some("external") => format!("files changed: {}", touched(e)),
            // Git refs, not files: release.sync's tags.
            Some("refs") => format!(
                "{}: local release tags",
                e["method"].as_str().unwrap_or("release.sync")
            ),
            // A branch switch: the files Git changed; never undone.
            Some("switch") => {
                let from = e["params"]["from"].as_str().unwrap_or("a detached head");
                let to = e["params"]["to"].as_str().unwrap_or("?");
                match touched(e) {
                    t if t.is_empty() => format!("switch {from} → {to}"),
                    t => format!("switch {from} → {to}: {t}"),
                }
            }
            _ => {
                let method = e["method"].as_str().unwrap_or_default();
                match touched(e) {
                    t if t.is_empty() => method.to_owned(),
                    t => format!("{method} {t}"),
                }
            }
        }
    }
}

/// The parts and features (`part/feature`) whose files an entry touched,
/// and any other file by its path.
fn touched(e: &Value) -> String {
    let mut names: Vec<String> = Vec::new();
    for f in e["files"].as_array().into_iter().flatten() {
        let Some(path) = f["path"].as_str() else {
            continue;
        };
        let parts: Vec<&str> = path.split('/').collect();
        let name = match parts.as_slice() {
            ["parts", part, "features", file] => {
                format!("{part}/{}", file.strip_suffix(".json").unwrap_or(file))
            }
            ["parts", part, ..] => (*part).to_owned(),
            _ => path.to_owned(),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    const SHOWN: usize = 3;
    let more = names.len().saturating_sub(SHOWN);
    names.truncate(SHOWN);
    let mut out = names.join(", ");
    if more > 0 {
        out.push_str(&format!(" and {more} more"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_feed_is_kept_until_an_entry_arrives_or_the_filter_moves() {
        let entry = |seq: u64, id: &str| {
            json!({"seq": seq, "time_ms": seq, "kind": "change", "method": "feature.edit",
                   "undone_by": null, "files": [],
                   "participant": {"id": id, "kind": "agent", "name": id}})
        };
        let mut a = Activity::default();
        a.reset(&json!([entry(1, "p-1")]));
        let kept = a.feed();
        assert!(Arc::ptr_eq(&kept, &a.feed()));
        assert_eq!(a.feed_builds, 1);
        a.appended(&entry(2, "p-2"));
        assert_eq!(a.feed().runs.len(), 2);
        a.feed_only = Some("p-2".into());
        assert_eq!(a.feed().runs.len(), 1);
        a.feed();
        assert_eq!(a.feed_builds, 3);
    }

    #[test]
    fn a_switch_says_from_where_to_where_and_is_never_undone() {
        let mut a = Activity::default();
        a.reset(&json!([
            {"seq": 1, "kind": "switch", "method": "branch.switch", "undone_by": null,
             "params": {"from": "main", "to": "arm"},
             "files": [{"path": "parts/p/features/b.json", "change": "modified"}]},
            {"seq": 2, "kind": "switch", "method": "branch.switch", "undone_by": null,
             "params": {"from": null, "to": "main"}, "files": []},
        ]));
        let d: Vec<String> = a.entries.iter().map(|e| a.describe(e)).collect();
        assert_eq!(
            d,
            ["switch main → arm: p/b", "switch a detached head → main"]
        );
        assert!(!can_undo(&a.entries[0]));
    }

    #[test]
    fn undos_mark_what_they_undid() {
        let mut a = Activity::default();
        a.reset(&json!([{"seq": 1, "kind": "change", "undone_by": null}]));
        assert!(can_undo(&a.entries[0]));
        a.appended(&json!({"seq": 2, "kind": "undo", "target": 1, "undone_by": null}));
        assert!(!can_undo(a.get(1).unwrap()));
        assert!(can_redo(a.get(2).unwrap()));
        a.appended(&json!({"seq": 3, "kind": "redo", "target": 2, "undone_by": null}));
        assert!(!can_redo(a.get(2).unwrap()));
        assert!(can_undo(a.get(3).unwrap()));
        assert!(!can_undo(
            &json!({"seq": 4, "kind": "external", "undone_by": null})
        ));
        assert_eq!(a.generation, 3);
    }

    #[test]
    fn rows_say_what_they_touched() {
        let mut a = Activity::default();
        a.reset(&json!([
            {"seq": 7, "kind": "change", "method": "feature.edit",
             "params": {"part": "p", "feature": "boss"},
             "files": [{"path": "parts/p/features/boss.json", "change": "modified"}]},
            {"seq": 8, "kind": "change", "method": "doctor.repair", "params": {},
             "files": [{"path": "parts/q/part.json", "change": "created"},
                       {"path": "parts/q/features/a.json", "change": "modified"}]},
            {"seq": 9, "kind": "external", "method": null,
             "files": [{"path": "ryucad.json", "change": "modified"}]},
            {"seq": 10, "kind": "undo", "target": 7, "files": []},
            {"seq": 11, "kind": "undo", "target": 2, "files": []},
            {"seq": 12, "kind": "refs", "method": "release.sync", "files": []},
        ]));
        let d: Vec<String> = a.entries.iter().map(|e| a.describe(e)).collect();
        assert_eq!(
            d,
            [
                "feature.edit p/boss",
                "doctor.repair q, q/a",
                "files changed: ryucad.json",
                "undo of feature.edit p/boss",
                "undo of an earlier change",
                "release.sync: local release tags",
            ]
        );
    }
}
