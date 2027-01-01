//! The Changes tab (design 688, The compare view): `diff --layout` from
//! the compared revision to the working files, by block, `diff
//! --netlist` as its Electrical section, and `diff --boards` by board
//! (plan 14.B). Read from the daemon's answers, keyed by the same
//! references as the scenes.

use serde_json::Value;

/// One object's change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub verb: String,
    pub reference: String,
    pub name: Option<String>,
    pub lines: Vec<String>,
    /// The sheet its layout entry draws on.
    pub sheet: Option<String>,
    /// The block, or a board row's board ID.
    pub block: String,
    /// A board's object (plan 14.B), not a sheet's.
    pub board: bool,
}

/// An electrical change, with what Show frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Electrical {
    pub text: String,
    pub reference: Option<String>,
}

/// Where a row's Show goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Show {
    Working(String),
    Removed {
        block: String,
        sheet: String,
        reference: String,
    },
    /// A board's removed object: its ghost on the board, compared
    /// (plan 14.B).
    BoardGhost {
        board: String,
        reference: String,
    },
    Nowhere,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub rev: String,
    pub blocks: Vec<(String, Vec<Row>)>,
    pub electrical: Vec<Electrical>,
    /// Each board's objects (`diff --boards`), by its name (plan 14.B).
    pub boards: Vec<(String, Vec<Row>)>,
    got_layout: bool,
    got_netlist: bool,
    got_boards: bool,
    /// Whether the boards are asked for: the project has a board.
    pub wants_boards: bool,
}

/// A JSON value as a change line shows it: a string bare, else its JSON;
/// nothing as `none`.
fn shown(v: &Value) -> String {
    match v {
        Value::Null => "none".into(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

impl Changes {
    pub fn new(rev: &str) -> Changes {
        Changes {
            rev: rev.to_owned(),
            ..Changes::default()
        }
    }

    pub fn loaded(&self) -> bool {
        self.got_layout && self.got_netlist && (self.got_boards || !self.wants_boards)
    }

    /// The tab's groups: the blocks, then each board (plan 14.B), as its
    /// heading, whether it is a board and its rows.
    pub fn groups(&self) -> Vec<(String, bool, &[Row])> {
        let blocks = (self.blocks.iter()).map(|(b, r)| (b.clone(), false, &r[..]));
        let boards = (self.boards.iter()).map(|(b, r)| (format!("Board {b}"), true, &r[..]));
        blocks.chain(boards).collect()
    }

    /// `diff --boards`' answer (plan 14.B): per board, a row per object
    /// (moved, rotated and flipped as words, other members by pointer),
    /// then the occurrences it left unplaced and the placements orphaned.
    pub fn boards(&mut self, v: &Value) {
        self.boards.clear();
        let mm = |nm: i64| {
            let s = format!("{:.3}", nm as f64 / 1e6);
            let s = s.trim_end_matches('0').trim_end_matches('.').to_owned();
            if s == "-0" { "0".to_owned() } else { s }
        };
        for b in v["boards"].as_array().into_iter().flatten() {
            let id = b["board"].as_str().unwrap_or_default().to_owned();
            let name = b["name"].as_str().map_or_else(|| id.clone(), str::to_owned);
            let mut rows = Vec::new();
            for o in b["objects"].as_array().into_iter().flatten() {
                let mut lines = Vec::new();
                if let Some(by) = o["moved"]["by"].as_array() {
                    let n = |i: usize| by.get(i).and_then(Value::as_i64).unwrap_or(0);
                    lines.push(format!("moved by {} mm, {} mm", mm(n(0)), mm(n(1))));
                }
                if o.get("rotated").is_some() {
                    let d = |k: &str| o["rotated"][k].as_i64().unwrap_or(0) as f64 / 1000.0;
                    lines.push(format!("rotated {} → {} deg", d("from"), d("to")));
                }
                if o.get("flipped").is_some() {
                    lines.push(format!(
                        "flipped {} → {}",
                        shown(&o["flipped"]["from"]),
                        shown(&o["flipped"]["to"])
                    ));
                }
                for c in o["changes"].as_array().into_iter().flatten() {
                    lines.push(format!(
                        "{}: {} → {}",
                        c["at"].as_str().unwrap_or_default(),
                        shown(&c["from"]),
                        shown(&c["to"])
                    ));
                }
                let status = o["status"].as_str().unwrap_or_default();
                let only_moved = o.get("changes").is_none()
                    && (o.get("moved").is_some()
                        || o.get("rotated").is_some()
                        || o.get("flipped").is_some());
                rows.push(Row {
                    verb: if only_moved { "moved" } else { status }.to_owned(),
                    reference: o["ref"].as_str().unwrap_or_default().to_owned(),
                    name: o["kind"].as_str().map(str::to_owned),
                    lines,
                    sheet: None,
                    block: id.clone(),
                    board: true,
                });
            }
            for (key, verb) in [("unplaced", "unplaced"), ("orphaned", "orphaned")] {
                for u in b[key].as_array().into_iter().flatten() {
                    let (occ, label) = match u {
                        Value::String(o) => (o.clone(), o.clone()),
                        other => (shown(&other["occurrence"]), shown(&other["label"])),
                    };
                    rows.push(Row {
                        verb: verb.to_owned(),
                        reference: format!("{id}:{label}"),
                        name: Some(occ),
                        lines: Vec::new(),
                        sheet: None,
                        block: id.clone(),
                        board: true,
                    });
                }
            }
            if !rows.is_empty() {
                self.boards.push((name, rows));
            }
        }
        self.got_boards = true;
    }

    /// `diff --layout`'s answer.
    pub fn layout(&mut self, v: &Value) {
        self.blocks.clear();
        for b in v["blocks"].as_array().into_iter().flatten() {
            let block = b["block"].as_str().unwrap_or_default().to_owned();
            let mut rows: Vec<Row> = Vec::new();
            for key in ["components", "nets", "instances", "ports", "buses"] {
                for o in b[key].as_array().into_iter().flatten() {
                    let Some(reference) = o["ref"].as_str() else {
                        continue;
                    };
                    let mut lines = strings(&o["pins"]);
                    lines.extend(strings(&o["ports"]));
                    for c in o["changes"].as_array().into_iter().flatten() {
                        lines.push(format!(
                            "{}: {} → {}",
                            c["at"].as_str().unwrap_or_default().trim_start_matches('/'),
                            shown(&c["from"]),
                            shown(&c["to"])
                        ));
                    }
                    rows.push(Row {
                        board: false,
                        verb: o["status"].as_str().unwrap_or("changed").to_owned(),
                        reference: reference.to_owned(),
                        name: o["name"].as_str().map(str::to_owned),
                        lines,
                        sheet: None,
                        block: block.clone(),
                    });
                }
            }
            for c in b["layout"]["changes"].as_array().into_iter().flatten() {
                let Some(reference) = c["ref"].as_str() else {
                    continue;
                };
                let change = c["change"].as_str().unwrap_or_default();
                let sheet = c["sheet"].as_str().map(str::to_owned);
                let line = format!("{change} on {}", sheet.as_deref().unwrap_or("?"));
                match rows.iter_mut().find(|r| r.reference == reference) {
                    Some(r) => {
                        if !r.lines.contains(&line) && change != r.verb {
                            r.lines.push(line);
                        }
                        r.sheet = r.sheet.take().or(sheet);
                    }
                    None => rows.push(Row {
                        board: false,
                        verb: change.to_owned(),
                        reference: reference.to_owned(),
                        name: None,
                        lines: vec![line],
                        sheet,
                        block: block.clone(),
                    }),
                }
            }
            if !rows.is_empty() {
                self.blocks.push((block, rows));
            }
        }
        self.got_layout = true;
    }

    /// `diff --netlist`'s answer.
    pub fn netlist(&mut self, v: &Value) {
        self.electrical.clear();
        for d in v["netlist"].as_array().into_iter().flatten() {
            for o in d["occurrences"].as_array().into_iter().flatten() {
                let mut text = format!(
                    "{} {} {}",
                    o["status"].as_str().unwrap_or_default(),
                    o["refdes"].as_str().unwrap_or_default(),
                    o["value"].as_str().unwrap_or_default()
                )
                .trim_end()
                .to_owned();
                if let Some(c) = o["changes"].as_object() {
                    let parts: Vec<String> = c
                        .iter()
                        .map(|(k, x)| format!("{k}: {} → {}", shown(&x["from"]), shown(&x["to"])))
                        .collect();
                    text = format!("{text}: {}", parts.join(", "));
                }
                self.electrical.push(Electrical {
                    text,
                    reference: o["occurrence"].as_str().map(str::to_owned),
                });
            }
            for n in d["nets"].as_array().into_iter().flatten() {
                let mut parts = Vec::new();
                if let Some(r) = n["renamed"].as_object() {
                    parts.push(format!(
                        "renamed {} → {}",
                        shown(&r["from"]),
                        shown(&r["to"])
                    ));
                }
                for (k, word) in [("joined", "joined"), ("left", "left")] {
                    let list = strings(&n[k]);
                    if !list.is_empty() {
                        parts.push(format!("{word} {}", list.join(", ")));
                    }
                }
                let head = format!(
                    "{} net {}",
                    n["status"].as_str().unwrap_or_default(),
                    n["name"].as_str().unwrap_or_default()
                );
                self.electrical.push(Electrical {
                    text: if parts.is_empty() {
                        head
                    } else {
                        format!("{head}: {}", parts.join("; "))
                    },
                    reference: n["net"].as_str().map(str::to_owned),
                });
            }
            for (k, word) in [("appeared", "appeared"), ("gone", "gone")] {
                for f in d["erc"][k].as_array().into_iter().flatten() {
                    self.electrical.push(Electrical {
                        text: format!(
                            "ERC {word}: {} {}",
                            f["code"].as_str().unwrap_or_default(),
                            f["message"].as_str().unwrap_or_default()
                        ),
                        reference: None,
                    });
                }
            }
        }
        self.got_netlist = true;
    }

    /// Where a row's Show goes: a removed object to its ghost on the
    /// sheet its layout entry names, anything else to itself.
    pub fn show(row: &Row) -> Show {
        if row.board {
            return match row.verb.as_str() {
                "removed" => Show::BoardGhost {
                    board: row.block.clone(),
                    reference: row.reference.clone(),
                },
                "orphaned" => Show::Nowhere,
                _ => Show::Working(row.reference.clone()),
            };
        }
        match (row.verb.as_str(), &row.sheet) {
            ("removed", Some(s)) => Show::Removed {
                block: row.block.clone(),
                sheet: s.clone(),
                reference: row.reference.clone(),
            },
            ("removed", None) => Show::Nowhere,
            _ => Show::Working(row.reference.clone()),
        }
    }

    /// A reference's verb and change lines, for Properties.
    pub fn lines_of(&self, reference: &str) -> Vec<String> {
        self.blocks
            .iter()
            .chain(&self.boards)
            .flat_map(|(_, rows)| rows)
            .find(|r| r.reference == reference)
            .map(|r| {
                std::iter::once(r.verb.clone())
                    .chain(r.lines.iter().cloned())
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn layout() -> Value {
        json!({"from": {"rev": "HEAD", "commit": "c0"}, "blocks": [{
            "block": "breakout", "ref": "breakout", "status": "changed",
            "components": [
                {"id": "r1", "ref": "breakout/r1", "status": "changed", "name": "R1",
                 "changes": [{"at": "/value", "from": "4k7", "to": "10k"}]},
                {"id": "r3", "ref": "breakout/r3", "status": "added", "name": "R3",
                 "pins": ["pin 1: none → SDA"]},
                {"id": "c3", "ref": "breakout/c3", "status": "removed", "name": "C3"}
            ],
            "nets": [{"id": "scl", "ref": "breakout/scl", "status": "changed", "name": "I2C_SCL",
                      "changes": [{"at": "/name", "from": "SCL", "to": "I2C_SCL"}]}],
            "instances": [], "ports": [], "buses": [],
            "layout": {"status": "changed", "changes": [
                {"key": "placed/j1", "change": "moved", "sheet": "s1", "ref": "breakout/j1"},
                {"key": "placed/c3", "change": "removed", "sheet": "s1", "ref": "breakout/c3"}
            ]}
        }]})
    }

    fn netlist() -> Value {
        json!({"from": {"rev": "HEAD"}, "netlist": [{
            "design": "breakout", "status": "changed",
            "occurrences": [{"occurrence": "breakout/r3", "status": "added", "refdes": "R3", "value": "4k7"}],
            "nets": [{"net": "breakout/sda", "status": "changed", "name": "SDA", "joined": ["R3.1"]}],
            "erc": {"appeared": [{"id": "e1", "code": "erc_pull", "severity": "warning", "message": "two pull-ups"}], "gone": []}
        }]})
    }

    #[test]
    fn rows_read_from_the_layout_diff_and_show_where_they_are() {
        let mut c = Changes::new("HEAD");
        assert!(!c.loaded());
        c.layout(&layout());
        let rows = &c.blocks[0].1;
        assert_eq!(c.blocks[0].0, "breakout");
        let r1 = rows.iter().find(|r| r.reference == "breakout/r1").unwrap();
        assert_eq!(
            (r1.verb.as_str(), r1.lines.as_slice()),
            ("changed", &["value: 4k7 → 10k".to_owned()][..])
        );
        let r3 = rows.iter().find(|r| r.reference == "breakout/r3").unwrap();
        assert_eq!(r3.lines, ["pin 1: none → SDA"]);
        let j1 = rows.iter().find(|r| r.reference == "breakout/j1").unwrap();
        assert_eq!(
            (j1.verb.as_str(), j1.lines.as_slice()),
            ("moved", &["moved on s1".to_owned()][..])
        );
        let c3 = rows.iter().find(|r| r.reference == "breakout/c3").unwrap();
        assert_eq!(c3.sheet.as_deref(), Some("s1"));
        assert_eq!(Changes::show(&rows[0]), Show::Working("breakout/r1".into()));
        assert_eq!(
            Changes::show(c3),
            Show::Removed {
                block: "breakout".into(),
                sheet: "s1".into(),
                reference: "breakout/c3".into()
            }
        );
        assert_eq!(c.lines_of("breakout/r1"), ["changed", "value: 4k7 → 10k"]);
        assert!(c.lines_of("breakout/r9").is_empty());
        c.netlist(&netlist());
        assert!(c.loaded());
        let e: Vec<&str> = c.electrical.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(
            e,
            [
                "added R3 4k7",
                "changed net SDA: joined R3.1",
                "ERC appeared: erc_pull two pull-ups"
            ]
        );
        assert_eq!(c.electrical[0].reference.as_deref(), Some("breakout/r3"));
        assert_eq!(
            c.electrical[2].reference, None,
            "ERC findings in the diff carry no references"
        );
    }

    #[test]
    fn a_boards_diff_reads_as_rows_by_board() {
        let mut c = Changes::new("HEAD");
        c.wants_boards = true;
        assert!(!c.loaded());
        c.boards(
            &serde_json::json!({"boards": [{"board": "b", "name": "buck", "objects": [
            {"kind": "placement", "ref": "b:C7", "status": "changed",
             "moved": {"from": [0, 0], "to": [2000000, 0], "by": [2000000, 0]}},
            {"kind": "via", "ref": "b:via/v9", "status": "removed", "net": "gnd"},
            {"kind": "track", "ref": "b:track/t1", "status": "changed",
             "changes": [{"at": "/width_nm", "from": 250000, "to": 300000}]}
        ], "unplaced": [{"occurrence": "s1/r9", "label": "R9"}], "orphaned": ["s1/c3"]}]}),
        );
        let (name, rows) = &c.boards[0];
        assert_eq!(name, "buck");
        assert_eq!(rows[0].verb, "moved");
        assert_eq!(rows[0].lines, ["moved by 2 mm, 0 mm"]);
        assert_eq!(rows[2].verb, "changed");
        assert_eq!(rows[2].lines, ["/width_nm: 250000 → 300000"]);
        assert_eq!(rows[3].verb, "unplaced");
        assert_eq!(rows[3].reference, "b:R9");
        assert_eq!(rows[4].verb, "orphaned");
        assert_eq!(
            Changes::show(&rows[1]),
            Show::BoardGhost {
                board: "b".into(),
                reference: "b:via/v9".into()
            }
        );
        assert_eq!(Changes::show(&rows[0]), Show::Working("b:C7".into()));
        assert_eq!(Changes::show(&rows[4]), Show::Nowhere);
        assert_eq!(
            c.lines_of("b:track/t1"),
            ["changed", "/width_nm: 250000 → 300000"]
        );
        c.layout(&serde_json::json!({"blocks": []}));
        c.netlist(&serde_json::json!({"netlist": []}));
        assert!(c.loaded());
    }
}
