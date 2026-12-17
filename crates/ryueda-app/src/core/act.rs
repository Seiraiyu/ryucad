//! Acting on a selection (ryueda 19.C, #1584): Delete (tracks, vias,
//! drawings, keepouts), Set width (tracks) and Set net class (a sheet's
//! nets) as the existing writes, one request per board and kind for a
//! delete, one per track or net otherwise. Stage 15's `batch` doesn't
//! exist yet: a chain of writes is that many undo steps, each guarded by
//! the board revision the last one answered.

use serde_json::{Value, json};
use std::collections::BTreeMap;

/// One write to send.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub method: &'static str,
    pub params: Value,
    /// The scope whose revision guards it: `board:<b>`, or a block.
    pub scope: String,
}

const DELETES: [(&str, &str, &str); 4] = [
    ("track", "board.track.delete", "tracks"),
    ("via", "board.via.delete", "vias"),
    ("drawing", "board.drawing.delete", "drawings"),
    ("keepout", "board.keepout.delete", "keepouts"),
];

/// A board reference `<board>:<kind>/<id>` split.
fn board_item(r: &str) -> Option<(&str, &str, &str)> {
    let (board, rest) = r.split_once(':')?;
    let (kind, id) = rest.split_once('/')?;
    Some((board, kind, id))
}

/// Delete's writes, by board then kind (tracks, vias, drawings,
/// keepouts), and the references it doesn't take.
pub fn deletes(selection: &[String]) -> (Vec<Write>, Vec<String>) {
    let mut by: BTreeMap<(&str, usize), Vec<&str>> = BTreeMap::new();
    let mut left = Vec::new();
    for r in selection {
        match board_item(r)
            .and_then(|(b, k, id)| DELETES.iter().position(|d| d.0 == k).map(|i| (b, i, id)))
        {
            Some((b, i, id)) => by.entry((b, i)).or_default().push(id),
            None => left.push(r.clone()),
        }
    }
    let writes = by
        .into_iter()
        .map(|((board, i), ids)| {
            let (_, method, key) = DELETES[i];
            Write {
                method,
                params: json!({"board": board, key: ids}),
                scope: format!("board:{board}"),
            }
        })
        .collect();
    (writes, left)
}

/// Set width's writes: one `board.track.edit` a selected track.
pub fn widths(selection: &[String], width: &str) -> Vec<Write> {
    selection
        .iter()
        .filter_map(|r| board_item(r).filter(|(_, k, _)| *k == "track"))
        .map(|(board, _, id)| Write {
            method: "board.track.edit",
            params: json!({"board": board, "track": id, "width": width}),
            scope: format!("board:{board}"),
        })
        .collect()
}

/// Set net class's writes: one `net.edit` a selected sheet net
/// (`kind_of` the window's kind of a reference); a board's nets are left
/// to their sheet.
pub fn classes(selection: &[String], class: &str, kind_of: &dyn Fn(&str) -> String) -> Vec<Write> {
    selection
        .iter()
        .filter(|r| !r.contains(':') && kind_of(r) == "net")
        .map(|r| Write {
            method: "net.edit",
            params: json!({"net": r, "class": class}),
            scope: r.split('/').next().unwrap_or_default().to_owned(),
        })
        .collect()
}

/// Writes sent one after another, each guarded by the revision of its
/// scope the last answer gave (or the window's, for the first of a
/// scope).
#[derive(Debug, Default)]
pub struct Chain {
    queue: std::collections::VecDeque<Write>,
    /// The scope of the write in flight.
    flying: Option<String>,
    last: BTreeMap<String, String>,
    pub done: usize,
    pub total: usize,
}

impl Chain {
    pub fn new(writes: Vec<Write>) -> Chain {
        Chain {
            total: writes.len(),
            queue: writes.into(),
            ..Chain::default()
        }
    }

    /// The next write, `known` the window's revision of its scope.
    pub fn next(&mut self, known: Option<&str>) -> Option<Write> {
        if self.flying.is_some() {
            return None;
        }
        let mut w = self.queue.pop_front()?;
        let rev = self.last.get(&w.scope).map(String::as_str).or(known);
        if let Some(r) = rev {
            w.params["expected_revision"] = json!(r);
        }
        self.flying = Some(w.scope.clone());
        Some(w)
    }

    /// The scope the next write is guarded by.
    pub fn next_scope(&self) -> Option<&str> {
        self.queue.front().map(|w| w.scope.as_str())
    }

    /// The write in flight answered: its scope's revision kept.
    pub fn answered(&mut self, v: &Value) {
        if let (Some(s), Some(r)) = (self.flying.take(), v["revision"].as_str()) {
            self.last.insert(s, r.to_owned());
        }
        self.done += 1;
    }

    /// The write in flight was refused: the rest aren't sent.
    pub fn refused(&mut self) {
        self.flying = None;
        self.queue.clear();
    }

    pub fn is_done(&self) -> bool {
        self.flying.is_none() && self.queue.is_empty()
    }
}

/// A value a selection action asks for before it writes (ryueda 19.C):
/// Set width's width, Set net class's class, as typed so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asking {
    Width(String),
    Class(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sel(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn delete_groups_by_board_and_kind_and_leaves_the_rest() {
        let (writes, left) = deletes(&sel(&[
            "b:track/t1",
            "b:via/v1",
            "b:track/t2",
            "b:R1/1",
            "c:keepout/k",
            "top/r1",
            "b:drawing/d",
        ]));
        let m: Vec<(&str, Value)> = writes
            .iter()
            .map(|w| (w.method, w.params.clone()))
            .collect();
        assert_eq!(
            m,
            [
                (
                    "board.track.delete",
                    json!({"board": "b", "tracks": ["t1", "t2"]})
                ),
                ("board.via.delete", json!({"board": "b", "vias": ["v1"]})),
                (
                    "board.drawing.delete",
                    json!({"board": "b", "drawings": ["d"]})
                ),
                (
                    "board.keepout.delete",
                    json!({"board": "c", "keepouts": ["k"]})
                ),
            ]
        );
        assert_eq!(left, ["b:R1/1", "top/r1"], "what Delete doesn't take");
    }

    #[test]
    fn set_width_is_one_write_a_track_and_set_class_one_a_sheet_net() {
        let w = widths(&sel(&["b:track/t1", "b:via/v1", "b:track/t2"]), "0.3mm");
        assert_eq!(w.len(), 2);
        assert_eq!(
            w[0].params,
            json!({"board": "b", "track": "t1", "width": "0.3mm"})
        );
        let nets = vec![
            "top/sda".to_owned(),
            "top/r1".to_owned(),
            "b:net:gnd".to_owned(),
        ];
        let kinds = |r: &str| {
            if r == "top/sda" {
                "net".to_owned()
            } else {
                "component".to_owned()
            }
        };
        let c = classes(&nets, "power", &kinds);
        assert_eq!(c.len(), 1);
        assert_eq!(
            (c[0].method, c[0].params.clone()),
            ("net.edit", json!({"net": "top/sda", "class": "power"}))
        );
    }

    #[test]
    fn a_chain_guards_each_write_by_the_revision_the_last_answered() {
        let mut ch = Chain::new(widths(&sel(&["b:track/t1", "b:track/t2"]), "0.3mm"));
        let first = ch.next(Some("r0")).unwrap();
        assert_eq!(first.params["expected_revision"], "r0");
        ch.answered(&json!({"revision": "r1"}));
        let second = ch.next(None).unwrap();
        assert_eq!(second.params["expected_revision"], "r1");
        ch.answered(&json!({"revision": "r2"}));
        assert!(ch.next(None).is_none());
        assert_eq!(ch.done, 2);
    }
}
