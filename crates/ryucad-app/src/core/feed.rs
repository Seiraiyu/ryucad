//! The activity feed (design 199): the session's activity log newest
//! first, grouped into runs of one participant's entries, each entry its
//! method in words and the features it touched. Pure: `ui::tiles::
//! activity` draws it.

use crate::core::toast::{features_of, verb};
use serde_json::Value;

/// Who made a run of entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    Agent {
        id: String,
        name: String,
    },
    Human {
        id: String,
        name: String,
    },
    /// Changes made outside ryucad.
    External,
}

impl Who {
    fn of(e: &Value) -> Who {
        if e["kind"] == "external" {
            return Who::External;
        }
        let p = &e["participant"];
        let id = p["id"].as_str().unwrap_or_default().to_owned();
        let name = p["name"].as_str().unwrap_or("someone").to_owned();
        match p["kind"].as_str() {
            Some("human") => Who::Human { id, name },
            _ => Who::Agent { id, name },
        }
    }

    /// The participant's ID, for a filter and a colour.
    pub fn id(&self) -> Option<&str> {
        match self {
            Who::Agent { id, .. } | Who::Human { id, .. } => Some(id),
            Who::External => None,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Who::Agent { name, .. } | Who::Human { name, .. } => name,
            Who::External => "outside ryucad",
        }
    }
}

/// One row of the feed.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub seq: u64,
    pub time_ms: u64,
    /// The method in words: `edited`, `changed on disk`.
    pub what: String,
    /// The features it touched, `<part>/<feature>`; else the files.
    pub chips: Vec<String>,
    /// Whether the chips are features (with Show) or files.
    pub features: bool,
    pub undo: bool,
    pub redo: bool,
    /// It was undone since.
    pub undone: bool,
}

/// One participant's entries in a row, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub who: Who,
    pub rows: Vec<Row>,
}

/// The feed of `entries` (oldest first, as the log keeps them), newest
/// first; `only` keeps one participant's (by ID), `external` for changes
/// from outside.
pub fn runs(entries: &[Value], only: Option<&str>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for e in entries.iter().rev() {
        let who = Who::of(e);
        let keep = match only {
            None => true,
            Some("external") => who == Who::External,
            Some(id) => who.id() == Some(id),
        };
        if !keep {
            continue;
        }
        let row = row(e);
        match out.last_mut() {
            Some(r) if r.who == who => r.rows.push(row),
            _ => out.push(Run {
                who,
                rows: vec![row],
            }),
        }
    }
    out
}

/// How many chips an entry shows; the rest are behind `+ N more`
/// (#1504).
pub const CHIPS: usize = 8;

impl Row {
    /// What it did, for its button: `edited bracket/base`.
    pub fn said(&self) -> String {
        match self.chips.as_slice() {
            [] => self.what.clone(),
            [one] => format!("{} {one}", self.what),
            [one, rest @ ..] => format!("{} {one} and {} more", self.what, rest.len()),
        }
    }

    /// The chips the entry shows, and how many more it has.
    pub fn shown_chips(&self) -> (&[String], usize) {
        let n = self.chips.len().min(CHIPS);
        (&self.chips[..n], self.chips.len() - n)
    }
}

/// One line of the feed as drawn: a run's header, or one of its entries
/// (run, row). Every line is one fixed height, so the tile draws only
/// those in view (#1504).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Who(usize),
    Entry(usize, usize),
}

/// The feed's lines, in order: each run's header, then its entries.
pub fn lines(runs: &[Run]) -> Vec<Line> {
    let mut out = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        out.push(Line::Who(i));
        out.extend((0..r.rows.len()).map(|j| Line::Entry(i, j)));
    }
    out
}

/// The feed worked out: its runs and lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    pub runs: Vec<Run>,
    pub lines: Vec<Line>,
}

impl Feed {
    pub fn of(entries: &[Value], only: Option<&str>) -> Feed {
        let runs = runs(entries, only);
        let lines = lines(&runs);
        Feed { runs, lines }
    }
}

fn row(e: &Value) -> Row {
    let features: Vec<String> = features_of(e)
        .into_iter()
        .map(|(p, f)| format!("{p}/{f}"))
        .collect();
    let what = match e["kind"].as_str() {
        Some("external") => "changed on disk".to_owned(),
        Some("refs") => "moved release tags".to_owned(),
        _ => verb(e["method"].as_str().unwrap_or_default(), &e["kind"]),
    };
    let (chips, are_features) = if features.is_empty() {
        let files = e["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["path"].as_str().map(str::to_owned))
            .collect();
        (files, false)
    } else {
        (features, true)
    };
    Row {
        seq: e["seq"].as_u64().unwrap_or_default(),
        time_ms: e["time_ms"].as_u64().unwrap_or_default(),
        what,
        chips,
        features: are_features,
        undo: crate::core::activity::can_undo(e),
        redo: crate::core::activity::can_redo(e),
        undone: !e["undone_by"].is_null(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn e(seq: u64, who: (&str, &str, &str), method: &str, kind: &str, files: &[&str]) -> Value {
        let files: Vec<Value> = files.iter().map(|p| json!({"path": p})).collect();
        json!({"seq": seq, "time_ms": seq * 1000, "kind": kind, "method": method,
               "undone_by": null, "files": files,
               "participant": {"id": who.0, "kind": who.1, "name": who.2}})
    }

    #[test]
    fn entries_group_into_runs_newest_first() {
        let agent = ("p-1", "agent", "agent");
        let reviewer = ("p-2", "human", "reviewer");
        let log = [
            e(
                1,
                reviewer,
                "assembly.move",
                "change",
                &["parts/frame/features/pin.json"],
            ),
            e(
                2,
                agent,
                "param.set",
                "change",
                &["parts/bracket/parameters.json"],
            ),
            e(
                3,
                agent,
                "feature.add",
                "change",
                &["parts/bracket/features/c1.json"],
            ),
            e(
                4,
                agent,
                "feature.edit",
                "change",
                &["parts/bracket/features/f1.json"],
            ),
            json!({"seq": 5, "time_ms": 5000, "kind": "external",
                   "files": [{"path": "parts/bracket/features/e1.json"}]}),
        ];
        let runs = runs(&log, None);
        let shape: Vec<(&str, Vec<&str>)> = runs
            .iter()
            .map(|r| {
                (
                    r.who.name(),
                    r.rows.iter().map(|x| x.what.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("outside ryucad", vec!["changed on disk"]),
                ("agent", vec!["edited", "added", "set parameters"]),
                ("reviewer", vec!["moved"]),
            ]
        );
        let edited = &runs[1].rows[0];
        assert_eq!(
            (edited.chips.clone(), edited.features),
            (vec!["bracket/f1".to_owned()], true)
        );
        assert!(edited.undo && !edited.redo);
        let params = &runs[1].rows[2];
        assert_eq!(params.chips, ["parts/bracket/parameters.json"]);
        assert!(!params.features);
    }

    #[test]
    fn an_entry_shows_eight_chips_and_counts_the_rest() {
        let files: Vec<String> = (0..20)
            .map(|i| format!("parts/p/features/f{i}.json"))
            .collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let log = [
            e(1, ("p-1", "agent", "agent"), "batch", "change", &files),
            e(
                2,
                ("p-1", "agent", "agent"),
                "feature.edit",
                "change",
                &files[..3],
            ),
        ];
        let feed = Feed::of(&log, None);
        let (many, few) = (&feed.runs[0].rows[1], &feed.runs[0].rows[0]);
        assert_eq!(many.chips.len(), 20);
        let (chips, more) = many.shown_chips();
        assert_eq!((chips.len(), more), (CHIPS, 12));
        assert_eq!(chips, &many.chips[..8]);
        assert_eq!(few.shown_chips(), (&few.chips[..], 0));
    }

    #[test]
    fn the_feeds_lines_are_each_runs_header_then_its_entries() {
        let a = ("p-1", "agent", "agent");
        let b = ("p-2", "human", "reviewer");
        let log = [
            e(1, a, "feature.edit", "change", &[]),
            e(2, b, "feature.edit", "change", &[]),
            e(3, b, "feature.add", "change", &[]),
        ];
        let feed = Feed::of(&log, None);
        assert_eq!(
            feed.lines,
            [
                Line::Who(0),
                Line::Entry(0, 0),
                Line::Entry(0, 1),
                Line::Who(1),
                Line::Entry(1, 0),
            ]
        );
        assert!(Feed::of(&[], None).lines.is_empty());
    }

    #[test]
    fn a_filter_keeps_one_participant() {
        let log = [
            e(1, ("p-1", "agent", "agent"), "feature.edit", "change", &[]),
            e(
                2,
                ("p-2", "human", "reviewer"),
                "feature.edit",
                "change",
                &[],
            ),
            e(3, ("p-1", "agent", "agent"), "undo", "undo", &[]),
        ];
        let only = runs(&log, Some("p-1"));
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].rows.len(), 2);
        assert_eq!(only[0].rows[0].what, "undid");
        assert!(only[0].rows[0].redo);
        assert!(runs(&log, Some("external")).is_empty());
    }
}
