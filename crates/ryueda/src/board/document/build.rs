//! A board document built (design 1357): each sheet's frame and title
//! block, its views, and its annotations drawn from the board as read.
//! What can't be drawn (a view whose outline doesn't read, a reference
//! that doesn't resolve) is a finding, and the rest of the sheet builds.

use super::{AnnType, DocStandard, Document, Key, sheet, view};
use crate::board::shapes::BoardShapes;
use crate::error::{Code, Error};
use crate::fault::{Fault, Severity};
use ryu_draw::{Colour, Item, LineKind, P};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a document is built from: read once from the session, so a
/// build is a pure function of the document and these.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub board: String,
    pub document: String,
    pub design: String,
    pub file: crate::board::file::Board,
    pub shapes: Arc<BoardShapes>,
    /// Placed parts' origins by occurrence.
    pub placements: BTreeMap<String, [i64; 2]>,
    /// The project's standard.
    pub standard: DocStandard,
    /// The title block's revision and date; `build` fills the rest.
    pub title: crate::pdf::TitleBlock,
    pub stackup: crate::board::stackup::Stackup,
    pub impedance: Vec<super::tables::ImpRow>,
    /// The fabrication files `board export` writes, with their content.
    pub files: Vec<(String, String)>,
    /// The board's placed parts, in designator order (20.E).
    pub parts: Vec<super::parts::Part>,
    /// The board's BOM lines, DNP marked (20.E).
    pub bom: Vec<ryupdm::lines::Line>,
}

/// One sheet as built.
#[derive(Clone, Debug)]
pub struct SheetBuilt {
    pub key: Key,
    pub paper: P,
    pub area: [P; 2],
    pub keep_out: Vec<[P; 2]>,
    pub items: Vec<Item>,
    /// Each view's outline box.
    pub views: Vec<(Key, [P; 2])>,
    /// Each annotation's text and table boxes.
    pub boxes: Vec<(Key, [P; 2])>,
    /// Each dimension's lines (extension and dimension lines), for the
    /// lint's crossings (20.E).
    pub lines: Vec<(Key, [P; 2])>,
    /// The items each view and annotation drew, as ranges into `items`
    /// (ryueda 20.F: what the app picks and moves). A view has two, its
    /// drawing and its caption; the frame and title block have none.
    pub owners: Vec<(Key, std::ops::Range<usize>)>,
    /// Where each view and annotation stands as placed (ryueda 20.F):
    /// what a drag in the app moves.
    pub placed: Vec<(Key, Placed)>,
}

/// Where a view or annotation stands once laid out: what a drag moves
/// (ryueda 20.F). `at` in the frame its file holds it in (a view's, a
/// table's and a note's on the sheet; a dimension's from its view's
/// centre), in sheet millimetres; a linear or ordinate dimension's
/// `offset` along its `normal`. A datum stands on the board: nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Placed {
    pub at: Option<P>,
    pub offset: Option<f64>,
    pub normal: Option<P>,
}

fn mm2(p: [i64; 2]) -> P {
    [p[0] as f64 / 1e6, p[1] as f64 / 1e6]
}

impl SheetBuilt {
    /// Draws `drawn` as `key`'s: its items and their range.
    fn own(&mut self, key: Key, drawn: Vec<Item>) {
        let start = self.items.len();
        self.items.extend(drawn);
        self.owners.push((key, start..self.items.len()));
    }

    /// `key`'s item ranges.
    pub fn ranges_of(&self, key: Key) -> Vec<std::ops::Range<usize>> {
        self.owners
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, r)| r.clone())
            .collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Built {
    pub sheets: Vec<SheetBuilt>,
    pub findings: Vec<Fault>,
    /// Fields notes asked for that the document doesn't fill.
    pub missing_fields: std::collections::BTreeSet<String>,
}

/// What a failed view draws: its box and both diagonals, thin, in the
/// warning colour, its error under it.
pub const WARNING: Colour = Colour(0xc0, 0x40, 0x00);

fn crossed(at: P, half: P, standard: ryu_draw::Standard, why: &str) -> Vec<Item> {
    let mut s = standard.stroke(LineKind::Thin);
    s.colour = WARNING;
    let (lo, hi) = (
        [at[0] - half[0], at[1] - half[1]],
        [at[0] + half[0], at[1] + half[1]],
    );
    let line = |pts: &[P], closed: bool| Item::Path {
        path: ryu_draw::Path::polyline(pts, closed),
        stroke: Some(s.clone()),
        fill: None,
    };
    vec![
        line(&[lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]], true),
        line(&[lo, hi], false),
        line(&[[lo[0], hi[1]], [hi[0], lo[1]]], false),
        Item::Text {
            text: why.to_owned(),
            at: [at[0], lo[1] - 6.0],
            size: 2.5,
            angle: 0.0,
            anchor: ryu_draw::Anchor::Middle,
            colour: WARNING,
        },
    ]
}

fn view_failed(key: Key, why: &str) -> Fault {
    Fault {
        severity: Severity::Error,
        error: Error::new(
            Code::DrawingViewFailed,
            format!("view {key} can't be drawn: {why}"),
        )
        .with("view", key.to_string())
        .with("reason", "outline_unreadable"),
    }
}

/// `doc` built from `inp`.
pub fn build(doc: &Document, inp: &Inputs) -> Built {
    let doc = &super::layout::place(doc, inp);
    let standard = doc.standard(inp.standard).draw();
    let unit = doc.unit();
    let mut out = Built::default();
    let n = doc.sheets.len();
    let datums: BTreeMap<Key, [i64; 2]> = doc
        .annotations
        .iter()
        .filter(|(_, a)| a.kind == AnnType::Datum)
        .map(|(k, a)| (*k, a.origin.unwrap_or([0, 0])))
        .collect();
    let board = super::resolve::Board {
        id: &inp.board,
        file: &inp.file,
        shapes: &inp.shapes,
        placements: &inp.placements,
        datums,
    };
    let rows = super::tables::drill_rows(&inp.shapes);
    for (i, (sk, sheet)) in doc.sheets.iter().enumerate() {
        let mut title = inp.title.clone();
        title.title = doc.name.clone();
        title.number = doc
            .fields
            .get("number")
            .cloned()
            .unwrap_or_else(|| format!("{}-{}", inp.board, inp.document).to_uppercase());
        title.organisation = doc.fields.get("organisation").cloned().unwrap_or_default();
        title.design_block = format!("{} · {}", inp.design, inp.board);
        title.sheet = format!("{}/{n}", i + 1);
        let f = sheet::frame(sheet, standard, &title);
        let mut built = SheetBuilt {
            key: *sk,
            paper: f.paper,
            area: f.area,
            keep_out: f.keep_out.clone(),
            items: f.items,
            views: Vec::new(),
            boxes: Vec::new(),
            lines: Vec::new(),
            owners: Vec::new(),
            placed: Vec::new(),
        };
        let mut maps = BTreeMap::new();
        // Each drawn view as drawn (its scale its sheet's when it has
        // none), and the lowest its dimensions reach: its caption goes
        // under them.
        let mut shown: BTreeMap<Key, (super::View, [P; 2])> = BTreeMap::new();
        let mut low: BTreeMap<Key, f64> = BTreeMap::new();
        for (vk, v) in doc.views.iter().filter(|(_, v)| v.sheet == *sk) {
            // A view with no scale of its own takes its sheet's.
            let v = &super::View {
                scale: v.scale.or(sheet.scale),
                ..v.clone()
            };
            match view::Map::of(v, &inp.file) {
                Some(m) => {
                    let d = match &v.content {
                        super::Content::Fabrication => {
                            view::fabrication(&inp.file, &inp.shapes, &m, standard, &|h| {
                                super::tables::mark_of(&rows, &inp.shapes, h)
                            })
                        }
                        super::Content::Assembly => {
                            view::assembly(&inp.file, &inp.shapes, &inp.parts, v, &m, standard)
                        }
                        super::Content::Layers(names) => {
                            view::layers(&inp.file, &inp.shapes, names, &m, standard)
                        }
                    };
                    built.own(*vk, d.items);
                    built.views.push((*vk, d.bounds));
                    built.placed.push((
                        *vk,
                        Placed {
                            at: v.at.map(mm2),
                            ..Placed::default()
                        },
                    ));
                    shown.insert(*vk, (v.clone(), d.bounds));
                    maps.insert(*vk, m);
                }
                None => {
                    let at =
                        v.at.map_or([f.area[0][0] + 60.0, f.area[0][1] + 60.0], |a| {
                            [a[0] as f64 / 1e6, a[1] as f64 / 1e6]
                        });
                    built.own(
                        *vk,
                        crossed(
                            at,
                            [40.0, 30.0],
                            standard,
                            "the board's outline doesn't read",
                        ),
                    );
                    out.findings
                        .push(view_failed(*vk, "the board's outline doesn't read"));
                }
            }
        }
        let view_items = built.items.clone();
        let area = built.area;
        // The room a radial's text keeps clear of: the views' strokes,
        // copied in; no keep-out slice to borrow, so it is 'static.
        let room =
            move || ryu_draw::place::Clearance::new(view_items.iter(), Vec::new(), area, &[]);
        for (ak, a) in doc
            .annotations
            .iter()
            .filter(|(_, a)| doc.sheet_of(a) == Some(*sk))
        {
            match a.kind {
                AnnType::Linear | AnnType::Ordinate | AnnType::Radius | AnnType::Diameter => {
                    let Some(m) = a.view.and_then(|v| maps.get(&v)) else {
                        continue;
                    };
                    match super::dims::geometry(a, &board, m) {
                        Ok(g) => {
                            let normal = match &g {
                                super::dims::Geom::Linear { normal, .. } => Some(*normal),
                                super::dims::Geom::Ordinate { horizontal, .. } => {
                                    Some(if *horizontal { [0.0, 1.0] } else { [1.0, 0.0] })
                                }
                                super::dims::Geom::Radial { .. } => None,
                            };
                            built.placed.push((
                                *ak,
                                Placed {
                                    at: a.at.map(mm2),
                                    offset: normal.and(a.offset).map(|o| o as f64 / 1e6),
                                    normal,
                                },
                            ));
                            let p = a.precision.unwrap_or(doc.precision());
                            let d = super::dims::draw(a, &g, m, unit, p, standard, &room);
                            lowest(&mut low, a.view, &d);
                            built.boxes.extend(d.boxes.iter().map(|b| (*ak, *b)));
                            built.lines.extend(d.lines.iter().map(|l| (*ak, *l)));
                            built.own(*ak, d.items);
                        }
                        Err(e) => out.findings.push(super::dims::finding(&ak.to_string(), e)),
                    }
                }
                AnnType::Datum => {
                    let Some(m) = a.view.and_then(|v| maps.get(&v)) else {
                        continue;
                    };
                    let d = super::dims::datum(
                        m.p(a.origin.unwrap_or([0, 0])),
                        &ak.to_string(),
                        standard,
                    );
                    lowest(&mut low, a.view, &d);
                    built.boxes.extend(d.boxes.iter().map(|b| (*ak, *b)));
                    built.own(*ak, d.items);
                }
                AnnType::Table => {
                    let (Some(kind), Some(at)) = (a.table, a.at) else {
                        continue;
                    };
                    built.placed.push((
                        *ak,
                        Placed {
                            at: Some(mm2(at)),
                            ..Placed::default()
                        },
                    ));
                    let t = super::tables::table_of(kind, doc, inp);
                    let d = super::tables::draw(
                        kind,
                        &t,
                        [at[0] as f64 / 1e6, at[1] as f64 / 1e6],
                        standard,
                    );
                    built.boxes.extend(d.boxes.iter().map(|b| (*ak, *b)));
                    built.own(*ak, d.items);
                }
                AnnType::Note => {
                    let Some(at) = a.at else { continue };
                    built.placed.push((
                        *ak,
                        Placed {
                            at: Some(mm2(at)),
                            ..Placed::default()
                        },
                    ));
                    let text = match (&a.text, &a.template) {
                        (Some(t), _) => t.clone(),
                        (None, Some(name)) => match super::notes::template(name) {
                            Some(t) => t.to_owned(),
                            None => {
                                out.findings.push(super::dims::finding(
                                    &ak.to_string(),
                                    Error::new(
                                        Code::TemplateNotFound,
                                        format!("there is no note template {name}"),
                                    )
                                    .with("template", name.as_str()),
                                ));
                                continue;
                            }
                        },
                        (None, None) => continue,
                    };
                    let lines = super::notes::fill(
                        &text,
                        &doc.fields,
                        &super::notes::builtins(&inp.file.name, unit),
                    );
                    for l in &lines {
                        out.missing_fields.extend(l.missing.iter().cloned());
                    }
                    let tip = a
                        .leader
                        .as_deref()
                        .and_then(super::refs::Ref::parse)
                        .and_then(|r| super::resolve::resolve(&board, &r).ok())
                        .zip(a.view.and_then(|v| maps.get(&v)))
                        .map(|(f, m)| m.p(f.point()));
                    let d = super::notes::draw(
                        &lines,
                        [at[0] as f64 / 1e6, at[1] as f64 / 1e6],
                        tip,
                        standard,
                    );
                    built.boxes.extend(d.boxes.iter().map(|b| (*ak, *b)));
                    built.own(*ak, d.items);
                }
            }
        }
        for (vk, (v, bounds)) in &shown {
            let under = low.get(vk).copied().unwrap_or(bounds[0][1]);
            built.own(*vk, view::caption(v, *bounds, under, standard));
        }
        out.sheets.push(built);
    }
    out
}

/// `low[view]` lowered to the lowest of what `d` drew.
fn lowest(low: &mut BTreeMap<Key, f64>, view: Option<Key>, d: &ryu_draw::dim::Drawn) {
    let Some(v) = view else { return };
    let y = d
        .boxes
        .iter()
        .map(|b| b[0][1])
        .chain(d.lines.iter().flat_map(|l| [l[0][1], l[1][1]]))
        .fold(f64::INFINITY, f64::min);
    let e = low.entry(v).or_insert(f64::INFINITY);
    *e = e.min(y);
}

/// What `document` on `board` is built from, read from the session.
pub fn inputs(
    session: &mut crate::session::Session,
    board: &crate::id::Id,
    document: &crate::id::Id,
) -> crate::error::Result<Inputs> {
    let impedance = match session.board_check(board) {
        Ok(c) => super::tables::impedance_rows(
            &c.rules.target_of,
            &c.rules.pair_of,
            &c.rules.solved,
            &crate::board::stackup::names(c.shapes.n()),
        ),
        Err(_) => Vec::new(),
    };
    let shapes = session.board_shapes(board)?;
    // The design flattened once for the parts, their marks and the BOM.
    let (parts, bom) = {
        let p = session.project();
        let b = crate::board::cmd::find(p, board.as_str())?;
        let design = b.board.item.as_ref().map_err(Clone::clone)?.design.clone();
        let (n, occs) = crate::board::occ::occurrences(p, &design)?;
        let mut parts = super::parts::of_occurrences(p, board, &occs)?;
        super::marks::fill_from(&mut parts, &shapes, &design, &n);
        (parts, crate::board::assembly::bom_lines(session, p, &n))
    };
    let (revision, date) = super::title::of(session, board);
    let p = session.project();
    let b = crate::board::cmd::find(p, board.as_str())?;
    let file = b.board.item.as_ref().map_err(Clone::clone)?.clone();
    let placements = b
        .placements
        .iter()
        .filter_map(|(occ, l)| l.item.as_ref().ok().map(|pl| (occ.clone(), pl.at)))
        .collect();
    let stem = crate::board::file_stem(&file.name, board, &crate::board::other_stems(p, board));
    // The files table names the layers: never their geometry (ryueda
    // 20.E, 27 s on a 10,000-part board).
    let layers = crate::board::fab::layer_names(shapes.n());
    let drills = crate::board::fab::drills(&shapes);
    let files = super::tables::files_of(
        &stem,
        &layers
            .iter()
            .map(|(f, e)| (f.as_str(), e.as_str()))
            .collect::<Vec<_>>(),
        &drills.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(),
    );
    Ok(Inputs {
        board: board.to_string(),
        document: document.to_string(),
        design: file.design.to_string(),
        standard: super::project_standard(p),
        stackup: crate::board::stackup::of(&p.presets, &file),
        impedance,
        files,
        file,
        shapes,
        placements,
        parts,
        bom,
        title: crate::pdf::TitleBlock {
            revision,
            date,
            ..Default::default()
        },
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::document::{DOCUMENT_KIND, Document, FORMAT};

    #[test]
    fn inputs_name_the_layers_without_building_them() {
        let (_dir, p, id) = crate::board::shapes::tests::placed_on_disk(&[]);
        let mut s = crate::session::Session::open(&p.root).unwrap();
        let shapes = s.board_shapes(&id).unwrap();
        let names = crate::board::fab::layer_names(shapes.n());
        let built = crate::board::fab::layers(id.as_str(), &shapes).unwrap();
        assert_eq!(
            names,
            built
                .iter()
                .map(|l| (l.function.clone(), l.ext.clone()))
                .collect::<Vec<_>>()
        );
        let before = crate::board::fab::BUILT.with(std::cell::Cell::get);
        let doc = crate::id::Id::parse("fab", "document").unwrap();
        let inp = super::inputs(&mut s, &id, &doc).unwrap();
        assert!(!inp.files.is_empty());
        assert_eq!(
            crate::board::fab::BUILT.with(std::cell::Cell::get),
            before,
            "inputs built a Gerber layer"
        );
    }

    /// The resolve fixture as a build's inputs.
    pub(crate) fn inputs() -> Inputs {
        let (file, shapes) = crate::board::document::resolve::tests::fixture();
        let stackup = crate::board::stackup::of(&Default::default(), &file);
        Inputs {
            stackup,
            impedance: Vec::new(),
            files: Vec::new(),
            parts: Vec::new(),
            bom: Vec::new(),
            board: "b".into(),
            document: "fab".into(),
            design: "d".into(),
            file,
            shapes: std::sync::Arc::new(shapes),
            placements: Default::default(),
            standard: DocStandard::Asme,
            title: crate::pdf::TitleBlock::default(),
        }
    }

    pub(crate) fn doc(text: &str) -> Document {
        crate::doc::read(text.as_bytes(), "x.json", DOCUMENT_KIND, FORMAT).unwrap()
    }

    pub(crate) const PLACED: &str = r#"{"kind":"ryueda.board-document","format":1,"name":"Fab","type":"fabrication",
      "sheets":{"s1":{"size":"ansi_b","scale":"2:1"}},
      "views":{"v1":{"sheet":"s1","at":[150000000,140000000],"content":"fabrication"}},
      "annotations":{"d1":{"type":"linear","view":"v1","a":"outline","extent":"x","offset":-20000000},
                     "d2":{"type":"diameter","view":"v1","of":"hole/nope"}}}"#;

    #[test]
    fn a_sheet_builds_its_frame_view_and_dimensions_and_names_what_failed() {
        let b = build(&doc(PLACED), &inputs());
        assert_eq!(b.sheets.len(), 1);
        let s = &b.sheets[0];
        assert_eq!(s.paper, [431.8, 279.4]);
        assert_eq!(s.views.len(), 1);
        assert_eq!(s.views[0].1, [[110.0, 110.0], [190.0, 170.0]]);
        assert!(
            s.items
                .iter()
                .any(|i| matches!(i, Item::Text { text, .. } if text == "40.00"))
        );
        assert_eq!(b.findings.len(), 1);
        assert_eq!(b.findings[0].error.code, Code::DrawingReferenceUnresolved);
        assert_eq!(b.findings[0].error.details["annotation"], "d2");
        // The caption stands below the dimension under the view.
        let low = s
            .boxes
            .iter()
            .filter(|(k, _)| k.to_string() == "d1")
            .map(|(_, b)| b[0][1])
            .fold(f64::INFINITY, f64::min);
        let caption = s
            .items
            .iter()
            .find_map(|i| match i {
                Item::Text { text, at, .. } if text == "FABRICATION VIEW" => Some(at[1]),
                _ => None,
            })
            .unwrap();
        assert!(caption < low, "caption {caption} over d1 {low}");
        // The same document builds the same items twice.
        assert_eq!(build(&doc(PLACED), &inputs()).sheets[0].items, s.items);
    }

    #[test]
    fn each_item_has_its_owner_and_each_view_and_dimension_its_place() {
        let b = build(&doc(PLACED), &inputs());
        let s = &b.sheets[0];
        let key = |t: &str| Key::parse(t, super::super::LETTERS).unwrap();
        // The view owns its curves and caption, d1 its line and "40.00".
        let v1 = s.ranges_of(key("v1"));
        let d1 = s.ranges_of(key("d1"));
        assert!(!v1.is_empty() && !d1.is_empty());
        let in_d1 = |i: usize| d1.iter().any(|r| r.contains(&i));
        let forty = s
            .items
            .iter()
            .position(|i| matches!(i, Item::Text { text, .. } if text == "40.00"))
            .unwrap();
        assert!(in_d1(forty), "40.00 is d1's");
        // No item has two owners; the frame and title block have none.
        let mut owned = vec![0; s.items.len()];
        for (_, r) in &s.owners {
            for i in r.clone() {
                owned[i] += 1;
            }
        }
        assert!(owned.iter().all(|&n| n <= 1));
        assert!(owned.contains(&0), "the frame is no one's");
        // Where they stand: the view's at in mm, d1's offset along its normal.
        let placed = |k: &str| s.placed.iter().find(|(p, _)| *p == key(k)).map(|(_, p)| *p);
        assert_eq!(placed("v1").unwrap().at, Some([150.0, 140.0]));
        let d = placed("d1").unwrap();
        assert_eq!(d.offset, Some(-20.0));
        let n = d.normal.unwrap();
        assert!((ryu_math::hypot(n[0], n[1]) - 1.0).abs() < 1e-12);
        assert_eq!(placed("d2"), None, "d2 didn't resolve, so isn't drawn");
    }

    #[test]
    fn an_assembly_view_builds_its_parts() {
        let text = PLACED
            .replace("\"type\":\"fabrication\"", "\"type\":\"assembly\"")
            .replace("\"content\":\"fabrication\"", "\"content\":\"assembly\"");
        let mut i = inputs();
        i.parts = vec![crate::board::document::parts::Part {
            occurrence: "s1/u1".into(),
            label: "U1".into(),
            value: None,
            bottom: false,
            at: [20_000_000, 15_000_000],
            rotation_mdeg: 0,
            dnp: false,
            owner: "b:U1".into(),
            marks: Default::default(),
        }];
        let b = build(&doc(&text), &i);
        let has = |t: &str| {
            b.sheets[0]
                .items
                .iter()
                .any(|it| matches!(it, Item::Text { text, .. } if text == t))
        };
        assert!(has("U1"));
        assert!(has("ASSEMBLY VIEW"));
        assert!(!has("FABRICATION VIEW"));
    }

    #[test]
    fn a_view_whose_outline_doesnt_read_is_crossed_and_the_rest_builds() {
        let mut i = inputs();
        i.file.outline.edges.clear();
        let b = build(&doc(PLACED), &i);
        assert_eq!(b.findings[0].error.code, Code::DrawingViewFailed);
        assert_eq!(b.findings[0].error.details["view"], "v1");
        assert!(!b.sheets[0].items.is_empty());
    }
}
