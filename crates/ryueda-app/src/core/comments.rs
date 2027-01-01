//! Comments, requests and assumptions in the window (ryueda 19.A): what
//! `comment.list` answers, kept current by `comment.changed`, the
//! Comments tile's filter, the pins drawn on the sheet and the board, and
//! the comment a person is writing. No egui here: the tile and the
//! canvases draw what this holds.

use ryu_app::panel::table::Counted;
use serde_json::{Value, json};

/// A comment's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Comment,
    Request,
    Assumption,
}

impl Type {
    pub fn parse(s: &str) -> Type {
        match s {
            "request" => Type::Request,
            "assumption" => Type::Assumption,
            _ => Type::Comment,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Type::Comment => "comment",
            Type::Request => "request",
            Type::Assumption => "assumption",
        }
    }

    /// The type as a heading names it.
    pub fn title(self) -> &'static str {
        match self {
            Type::Comment => "Comment",
            Type::Request => "Request",
            Type::Assumption => "Assumption",
        }
    }
}

/// Where a pin is drawn now, as `comment.list` placed it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pin {
    /// The reference it is pinned to now (a renumbered part's new one),
    /// `None` for an area.
    pub reference: Option<String>,
    /// A board's ID, or a sheet's block and sheet; none for what no sheet
    /// draws.
    pub board: Option<String>,
    pub block: Option<String>,
    pub sheet: Option<String>,
    /// In nanometres, its scene's frame.
    pub bbox: Option<[[i64; 2]; 2]>,
    pub area: bool,
    pub stands: bool,
    pub moved: bool,
    /// Why it no longer stands (`gone`, `board_gone`).
    pub why: Option<String>,
    /// An assumption's field.
    pub field: Option<String>,
}

impl Pin {
    fn of(v: &Value) -> Pin {
        let s = |k: &str| v[k].as_str().map(str::to_owned);
        Pin {
            reference: s("ref"),
            board: s("board"),
            block: s("block"),
            sheet: s("sheet"),
            bbox: serde_json::from_value(v["box"].clone()).ok(),
            area: v["area"] == true,
            stands: v["stands"] == true,
            moved: v["moved"] == true,
            why: s("why"),
            field: s("field"),
        }
    }

    /// Its centre, in nanometres.
    pub fn centre(&self) -> Option<[i64; 2]> {
        let [[x0, y0], [x1, y1]] = self.bbox?;
        Some([x0 + (x1 - x0) / 2, y0 + (y1 - y0) / 2])
    }

    /// What a chip names it: its reference (a board's without the
    /// board's ID before it), else the area's box in mm.
    pub fn label(&self) -> String {
        match (&self.reference, self.bbox) {
            (Some(r), _) => {
                let r = match &self.board {
                    Some(b) => r.strip_prefix(&format!("{b}:")).unwrap_or(r),
                    None => r,
                };
                match &self.field {
                    Some(f) => format!("{r} ({f})"),
                    None => r.to_owned(),
                }
            }
            (None, Some([[x0, y0], [x1, y1]])) => format!(
                "area {:.1},{:.1} – {:.1},{:.1} mm",
                x0 as f64 / 1e6,
                y0 as f64 / 1e6,
                x1 as f64 / 1e6,
                y1 as f64 / 1e6
            ),
            _ => "?".into(),
        }
    }
}

/// A reply in a thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub by: String,
    pub agent: bool,
    pub at: u64,
    pub text: String,
}

/// A comment as the window holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub id: String,
    /// Its number while open, from 1, oldest first: the numbers renders
    /// draw.
    pub number: Option<u64>,
    pub kind: Type,
    pub by: String,
    pub agent: bool,
    pub at: u64,
    pub text: String,
    pub confirm: Option<String>,
    pub status: String,
    pub claimed_by: Option<String>,
    /// How it was settled: who, and their note.
    pub settled: Option<(String, String)>,
    pub verdict: Option<String>,
    pub pins: Vec<Pin>,
    /// Replies, oldest first.
    pub replies: Vec<Reply>,
    /// A request's suggested write: its method.
    pub suggests: Option<String>,
    pub outdated: bool,
    pub moved: bool,
    pub stale: bool,
}

impl Comment {
    fn of(v: &Value) -> Option<Comment> {
        let s = |x: &Value| x.as_str().map(str::to_owned);
        let mut replies: Vec<Reply> = v["replies"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, r)| Reply {
                by: s(&r["by"]["participant"]).unwrap_or_default(),
                agent: r["by"]["kind"] == "agent",
                at: r["at"].as_u64().unwrap_or_default(),
                text: s(&r["text"]).unwrap_or_default(),
            })
            .collect();
        replies.sort_by(|a, b| (a.at, &a.by, &a.text).cmp(&(b.at, &b.by, &b.text)));
        let state = &v["state"];
        let resolution = &state["resolution"];
        let pins: Vec<Pin> = v["at_now"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Pin::of)
            .collect();
        Some(Comment {
            id: s(&v["comment"])?,
            number: v["number"].as_u64(),
            kind: Type::parse(v["type"].as_str().unwrap_or_default()),
            by: s(&v["by"]["participant"]).unwrap_or_default(),
            agent: v["by"]["kind"] == "agent",
            at: v["at"].as_u64().unwrap_or_default(),
            text: s(&v["text"]).unwrap_or_default(),
            confirm: s(&v["confirm"]),
            status: s(&state["status"]).unwrap_or_else(|| "open".into()),
            claimed_by: s(&state["claimed_by"]),
            settled: resolution.is_object().then(|| {
                (
                    s(&resolution["by"]["participant"]).unwrap_or_default(),
                    s(&resolution["note"]).unwrap_or_default(),
                )
            }),
            verdict: s(&resolution["verdict"]),
            moved: v["moved"] == true || pins.iter().any(|p| p.moved),
            pins,
            replies,
            suggests: s(&v["suggest"]["method"]),
            outdated: v["outdated"].is_array(),
            stale: v["stale"].is_object(),
        })
    }

    pub fn is_open(&self) -> bool {
        self.status == "open" || self.status == "claimed"
    }

    /// Its heading: `#2 Request · open`, or the type and status when
    /// settled.
    pub fn heading(&self) -> String {
        let mut h = match self.number {
            Some(n) => format!("#{n} {}", self.kind.title()),
            None => self.kind.title().to_owned(),
        };
        h.push_str(" · ");
        h.push_str(&self.status);
        if let Some(who) = &self.claimed_by {
            h.push_str(&format!(" by {who}"));
        }
        h
    }

    /// The references its pins name now.
    pub fn refs(&self) -> Vec<String> {
        self.pins
            .iter()
            .filter_map(|p| p.reference.clone())
            .collect()
    }
}

/// What the Comments tile shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Settled ones too.
    pub all: bool,
    /// The window's person's only.
    pub mine: bool,
    pub kind: Option<Type>,
}

/// A pin as the sheet or board draws it: its comment's number and
/// whether it is an assumption, where, and an area's box.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub comment: String,
    pub number: u64,
    pub assumption: bool,
    pub author: String,
    /// In nanometres, the scene's frame.
    pub at: [i64; 2],
    pub area: Option<[[i64; 2]; 2]>,
    pub chosen: bool,
}

/// The comment a person is writing: its type, words, what would
/// confirm an assumption, and its pins (`comment.add`'s `pins`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub kind: Option<Type>,
    pub text: String,
    pub confirm: String,
    pub pins: Vec<Value>,
    /// The next drag on the sheet or board is the draft's area.
    pub arming: bool,
}

impl Draft {
    /// A draft of `kind` pinned to `refs`.
    pub fn on(kind: Type, refs: &[String]) -> Draft {
        Draft {
            kind: Some(kind),
            pins: refs.iter().map(|r| json!({"ref": r})).collect(),
            ..Draft::default()
        }
    }

    /// What `comment.add` is sent, or why it can't be yet.
    pub fn params(&self, view: Option<Value>) -> Result<Value, &'static str> {
        let kind = self.kind.unwrap_or(Type::Comment);
        if self.pins.is_empty() {
            return Err("pin it to the selection or an area first");
        }
        if self.text.trim().is_empty() {
            return Err("say what it is about");
        }
        if kind == Type::Assumption && self.confirm.trim().is_empty() {
            return Err("say what would confirm it");
        }
        let mut v = json!({"type": kind.word(), "text": self.text.trim(), "pins": self.pins});
        if kind == Type::Assumption {
            v["confirm"] = json!(self.confirm.trim());
        }
        if let Some(view) = view {
            v["view"] = view;
        }
        Ok(v)
    }

    /// The area dragged out on board `board` (nanometres).
    pub fn board_area(&mut self, board: &str, a: [i64; 2], b: [i64; 2]) {
        self.arming = false;
        self.pins
            .push(json!({"area": {"board": board, "box": boxed(a, b)}}));
    }

    /// The area dragged out on sheet `sheet` of `block` (nanometres).
    pub fn sheet_area(&mut self, block: &str, sheet: &str, a: [i64; 2], b: [i64; 2]) {
        self.arming = false;
        self.pins
            .push(json!({"area": {"block": block, "sheet": sheet, "box": boxed(a, b)}}));
    }
}

fn boxed(a: [i64; 2], b: [i64; 2]) -> [[i64; 2]; 2] {
    [
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    ]
}

/// What the window holds of comments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comments {
    pub list: Counted<Vec<Comment>>,
    pub open: u64,
    pub filter: Filter,
    /// The comment chosen in the tile: its pins are ringed.
    pub chosen: Option<String>,
    /// A comment being written.
    pub draft: Option<Draft>,
    /// The draft was just begun: its box takes the keyboard.
    pub typing: bool,
    /// Each comment's reply being written, by ID.
    pub replying: std::collections::BTreeMap<String, String>,
    /// Each comment's settling note being written, by ID.
    pub noting: std::collections::BTreeMap<String, String>,
}

impl Comments {
    /// `comment.list`'s answer read, the tile's state kept.
    pub fn read(&mut self, v: &Value) {
        self.list = v["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Comment::of)
            .collect();
        self.open = v["open"].as_u64().unwrap_or_default();
        if self
            .chosen
            .as_ref()
            .is_some_and(|c| !self.list.iter().any(|x| &x.id == c))
        {
            self.chosen = None;
        }
    }

    pub fn get(&self, id: &str) -> Option<&Comment> {
        self.list.iter().find(|c| c.id == id)
    }

    /// The tile's rows: open first then the rest (as listed), filtered;
    /// `me` is the window's person's participant name.
    pub fn rows(&self, me: &str) -> Vec<&Comment> {
        let f = &self.filter;
        self.list
            .iter()
            .filter(|c| f.all || c.is_open())
            .filter(|c| !f.mine || c.by == me)
            .filter(|c| f.kind.is_none_or(|k| k == c.kind))
            .collect()
    }

    fn markers(&self, on: impl Fn(&Pin) -> bool) -> Vec<Marker> {
        let mut out = Vec::new();
        for c in self.list.iter().filter(|c| c.is_open()) {
            let Some(n) = c.number else { continue };
            for p in c.pins.iter().filter(|p| p.stands && on(p)) {
                let Some(at) = p.centre() else { continue };
                out.push(Marker {
                    comment: c.id.clone(),
                    number: n,
                    assumption: c.kind == Type::Assumption,
                    author: c.by.clone(),
                    at,
                    area: p.area.then_some(p.bbox).flatten(),
                    chosen: self.chosen.as_deref() == Some(c.id.as_str()),
                });
            }
        }
        out
    }

    /// The open comments' pins on sheet `sheet` of `block`.
    pub fn on_sheet(&self, block: &str, sheet: &str) -> Vec<Marker> {
        self.markers(|p| {
            p.board.is_none()
                && p.block.as_deref() == Some(block)
                && p.sheet.as_deref() == Some(sheet)
        })
    }

    /// The open comments' pins on board `board`.
    pub fn on_board(&self, board: &str) -> Vec<Marker> {
        self.markers(|p| p.board.as_deref() == Some(board))
    }

    /// The open assumptions pinned to `reference`, for Properties: each
    /// one's words and what would confirm it.
    pub fn assumed(&self, reference: &str) -> Vec<(String, String, Option<String>)> {
        self.list
            .iter()
            .filter(|c| c.kind == Type::Assumption && c.is_open())
            .flat_map(|c| {
                c.pins
                    .iter()
                    .filter(|p| {
                        p.reference.as_deref().is_some_and(|r| {
                            r == reference || r.ends_with(&format!(":{reference}"))
                        })
                    })
                    .map(|p| {
                        (
                            c.text.clone(),
                            c.confirm.clone().unwrap_or_default(),
                            p.field.clone(),
                        )
                    })
            })
            .collect()
    }

    /// The open comments pinned to `reference`: their numbers and words,
    /// for Properties.
    pub fn on_reference(&self, reference: &str) -> Vec<(u64, String)> {
        self.list
            .iter()
            .filter(|c| c.is_open() && c.kind != Type::Assumption)
            .filter(|c| {
                c.pins.iter().any(|p| {
                    p.reference
                        .as_deref()
                        .is_some_and(|r| r == reference || r.ends_with(&format!(":{reference}")))
                })
            })
            .filter_map(|c| Some((c.number?, c.text.clone())))
            .collect()
    }
}

/// What a `comment.changed` note toasts for the window's person `me`:
/// someone else's reply on, or settling of, one of `me`'s comments, as
/// `(who, agent, text)`. `before` is the comment as the window held it.
pub fn toast_of(params: &Value, before: Option<&Comment>, me: &str) -> Option<(String, String)> {
    if params["change"] != "changed" || params["by"].as_str() != Some(me) {
        return None;
    }
    let last = params["last"].as_str()?;
    if last == me {
        return None;
    }
    let number = before.and_then(|c| c.number);
    let on = match number {
        Some(n) => format!("#{n}"),
        None => "your comment".to_owned(),
    };
    let status = params["status"].as_str().unwrap_or_default();
    let was_open = before.is_none_or(Comment::is_open);
    let text = match status {
        "resolved" if was_open => format!("resolved {on}"),
        "rejected" if was_open => format!("rejected {on}"),
        "claimed" if before.is_none_or(|c| c.status == "open") => format!("is working on {on}"),
        _ => format!("replied on {on}"),
    };
    Some((last.to_owned(), text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing() -> Value {
        json!({"open": 2, "comments": [
            {"comment": "c1", "number": 1, "type": "request",
             "by": {"participant": "ann (window 1)", "kind": "human"}, "at": 5, "text": "move C7",
             "state": {"status": "claimed", "claimed_by": "agent"},
             "replies": {"r2": {"by": {"participant": "agent", "kind": "agent"}, "at": 7, "text": "on it"},
                         "r1": {"by": {"participant": "ann (window 1)", "kind": "human"}, "at": 6, "text": "please"}},
             "at_now": [{"ref": "b:C7", "stands": true, "kind": "part", "board": "b", "side": "top",
                         "box": [[0, 0], [2000000, 1000000]], "moved": true}]},
            {"comment": "a1", "number": 2, "type": "assumption", "confirm": "the datasheet",
             "by": {"participant": "agent", "kind": "agent"}, "at": 6, "text": "R9 is 3k3",
             "state": {"status": "open"},
             "at_now": [{"ref": "buck/r9", "stands": true, "kind": "component", "block": "buck",
                         "sheet": "s1", "box": [[10000000, 10000000], [12000000, 14000000]], "field": "value"}]},
            {"comment": "c0", "type": "comment", "by": {"participant": "ann (window 1)", "kind": "human"},
             "at": 1, "text": "old", "state": {"status": "resolved",
             "resolution": {"by": {"participant": "agent", "kind": "agent"}, "at": 2, "note": "done"}},
             "outdated": [{"ref": "b:R1", "stands": false, "why": "gone"}],
             "at_now": [{"ref": "b:R1", "stands": false, "why": "gone"}]}
        ]})
    }

    #[test]
    fn a_listing_reads_into_rows_and_markers() {
        let mut c = Comments::default();
        c.read(&listing());
        assert_eq!(c.open, 2);
        let rows: Vec<&str> = c
            .rows("ann (window 1)")
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(rows, ["c1", "a1"]);
        c.filter.all = true;
        assert_eq!(c.rows("x").len(), 3);
        c.filter.mine = true;
        let mine: Vec<&str> = c
            .rows("ann (window 1)")
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(mine, ["c1", "c0"]);
        let c1 = c.get("c1").unwrap();
        assert_eq!(c1.pins[0].label(), "C7");
        assert_eq!(c.get("a1").unwrap().pins[0].label(), "buck/r9 (value)");
        assert_eq!(c1.heading(), "#1 Request · claimed by agent");
        assert_eq!(
            c1.replies
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>(),
            ["please", "on it"]
        );
        assert!(c1.moved && !c1.outdated);
        assert!(c.get("c0").unwrap().outdated);
        assert_eq!(
            c.get("c0").unwrap().settled,
            Some(("agent".into(), "done".into()))
        );
        let on = c.on_board("b");
        assert_eq!(on.len(), 1);
        assert_eq!((on[0].number, on[0].at), (1, [1000000, 500000]));
        let sheet = c.on_sheet("buck", "s1");
        assert_eq!((sheet[0].number, sheet[0].assumption), (2, true));
        assert!(c.on_sheet("buck", "s2").is_empty());
        assert_eq!(
            c.assumed("buck/r9"),
            [(
                "R9 is 3k3".into(),
                "the datasheet".into(),
                Some("value".into())
            )]
        );
        assert_eq!(c.on_reference("C7"), [(1, "move C7".into())]);
        // A chosen comment gone from the listing is unchosen.
        c.chosen = Some("gone".into());
        c.read(&listing());
        assert_eq!(c.chosen, None);
    }

    #[test]
    fn a_draft_says_what_it_lacks() {
        let mut d = Draft::default();
        assert_eq!(
            d.params(None),
            Err("pin it to the selection or an area first")
        );
        d.board_area("b", [5, 9], [1, 2]);
        assert_eq!(d.pins[0]["area"]["box"], json!([[1, 2], [5, 9]]));
        assert_eq!(d.params(None), Err("say what it is about"));
        d.text = "keep clear".into();
        assert_eq!(
            d.params(Some(json!({"board": {"id": "b"}}))).unwrap(),
            json!({"type": "comment", "text": "keep clear", "pins": d.pins,
                   "view": {"board": {"id": "b"}}})
        );
        let mut a = Draft::on(Type::Assumption, &["top/r1".to_owned()]);
        a.text = "1%".into();
        assert_eq!(a.params(None), Err("say what would confirm it"));
        a.confirm = "the BOM".into();
        assert_eq!(a.params(None).unwrap()["confirm"], "the BOM");
    }

    #[test]
    fn a_reply_or_settling_on_ones_own_comment_toasts() {
        let mut c = Comments::default();
        c.read(&listing());
        let me = "ann (window 1)";
        let before = c.get("c1");
        let note = |status: &str, last: &str| {
            json!({"comment": "c1", "change": "changed", "type": "request", "status": status,
                   "by": me, "last": last})
        };
        assert_eq!(
            toast_of(&note("claimed", "agent"), before, me),
            Some(("agent".into(), "replied on #1".into()))
        );
        assert_eq!(
            toast_of(&note("resolved", "agent"), before, me),
            Some(("agent".into(), "resolved #1".into()))
        );
        // One's own words, and others' comments, toast nothing.
        assert_eq!(toast_of(&note("claimed", me), before, me), None);
        let other = json!({"comment": "a1", "change": "changed", "by": "agent", "last": "bob"});
        assert_eq!(toast_of(&other, c.get("a1"), me), None);
        let added = json!({"comment": "c9", "change": "added", "by": me, "last": "agent"});
        assert_eq!(toast_of(&added, None, me), None);
    }
}
