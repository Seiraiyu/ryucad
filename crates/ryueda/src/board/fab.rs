//! A board's fabrication layers and drills as `ryu-gerber`'s input
//! (design 732): copper per side with each pad's, track's and via's X2
//! attributes, and footprints' copper graphics as `NonConductor` (#1381),
//! mask, paste and silk per side, the profile, and plated and
//! unplated drills. Gerber writes no region with a hole, so one (a custom
//! pad's opening) is cut into pieces without one first.

use super::file::CopperLayer;
use super::shapes::{BoardShapes, HoleOf};
use crate::error::{Code, Error, Result};
use ryu_board::geom::{Contour, Edge, Point, Rect, Region};
use ryu_board::shape::{Part, Piece, polygon};
use ryu_copper::layout::HoleShape;
use ryu_copper::poly::{self, FillRule, Rings};
use ryu_gerber::excellon::{Drill, Drills, Hole};
use ryu_gerber::gerber::{Item, Layer};

/// One Gerber file of the package.
pub struct LayerFile {
    /// Its name's function part: `copper-top`, `copper-in1`.
    pub function: String,
    /// Its Protel extension: `gtl`, `g2`.
    pub ext: String,
    pub layer: Layer,
}

/// A two-layer package's Gerber layers in order: (function, extension,
/// the board's layer, X2's `.FileFunction`, negative). A board of more
/// copper layers has its inner ones after `copper-top`, and its bottom
/// copper numbered `L<n>`.
pub const LAYERS: [(&str, &str, &str, &str, bool); 9] = [
    ("copper-top", "gtl", "copper.top", "Copper,L1,Top", false),
    (
        "copper-bottom",
        "gbl",
        "copper.bottom",
        "Copper,L2,Bot",
        false,
    ),
    ("mask-top", "gts", "mask.top", "Soldermask,Top", true),
    ("mask-bottom", "gbs", "mask.bottom", "Soldermask,Bot", true),
    ("paste-top", "gtp", "paste.top", "Paste,Top", false),
    ("paste-bottom", "gbp", "paste.bottom", "Paste,Bot", false),
    ("silk-top", "gto", "silk.top", "Legend,Top", false),
    ("silk-bottom", "gbo", "silk.bottom", "Legend,Bot", false),
    ("profile", "gm1", "outline", "Profile,NP", false),
];

/// A copper layer's items: each pad on it (`.P`, `.N`, `.C`), then its
/// tracks and the vias whose span holds it (`.N`), its pours, then its
/// footprints' copper graphics (`NonConductor`, `.C`; #1381).
pub(crate) fn copper(board: &str, s: &BoardShapes, l: usize) -> Vec<Item> {
    let n = s.n();
    let prefix = format!("{board}:");
    let mut out = Vec::new();
    for pd in s.pads.iter() {
        // Its copper on this layer, none where it was left out (ryueda
        // 22.B); `through` names the pad's kind, not this layer's copper.
        let Some(shape) = pd.copper_on(l, n) else {
            continue;
        };
        // A plated hole's ring (#1383): a washer of no part.
        if pd.hole.is_some() {
            out.push(Item {
                shape: shape.clone(),
                function: Some("WasherPad".into()),
                net: pd.net.clone(),
                ..Item::default()
            });
            continue;
        }
        let local = pd.reference.strip_prefix(&prefix).unwrap_or(&pd.reference);
        let refdes = local
            .rsplit_once('/')
            .map(|(r, _)| r.to_owned())
            .unwrap_or_else(|| local.to_owned());
        let through = pd.top && pd.bottom;
        out.push(Item {
            shape: shape.clone(),
            function: Some(
                if through {
                    "ComponentPad"
                } else {
                    "SMDPad,CuDef"
                }
                .to_owned(),
            ),
            net: pd.net.clone(),
            pad: Some((
                refdes.clone(),
                pd.number.clone().unwrap_or_else(|| pd.pad.clone()),
            )),
            component: Some(refdes),
        });
    }
    for t in s.tracks.iter().filter(|t| t.layer.index(n) == Some(l)) {
        out.push(Item {
            shape: (*t.shape).clone(),
            function: Some("Conductor".into()),
            net: Some(t.net.clone()),
            ..Item::default()
        });
    }
    for v in s.vias.iter() {
        let Some(shape) = v.copper_on(l, n) else {
            continue;
        };
        out.push(Item {
            shape: shape.clone(),
            function: Some("ViaPad".into()),
            net: Some(v.net.clone()),
            ..Item::default()
        });
    }
    for f in s.pours.iter().filter(|f| f.layer == l) {
        for r in &f.regions {
            out.push(Item {
                shape: (**r).clone(),
                function: Some("Conductor".into()),
                net: Some(f.net.clone()),
                ..Item::default()
            });
        }
    }
    // Copper graphics (#1381): logos, antennas, net-tie copper, copper that
    // claims no net, as KiCad writes them, with their part; a board
    // drawing (ryueda 25.B) has none.
    for g in s.copper_graphics.iter().filter(|g| g.layer == l) {
        out.push(Item {
            shape: g.shape.clone(),
            function: Some("NonConductor".into()),
            component: match &g.of {
                super::shapes::GraphicOf::Part { refdes, .. } => Some(refdes.clone()),
                super::shapes::GraphicOf::Drawing(_) => None,
            },
            ..Item::default()
        });
    }
    out
}

/// A layer drawn as it is, with no attributes.
pub(crate) fn plain(s: &BoardShapes, name: &str) -> Vec<Item> {
    s.layers
        .get(name)
        .map(|v| {
            v.iter()
                .map(|(_, shape)| Item {
                    shape: (**shape).clone(),
                    ..Item::default()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A region with holes as pieces without one: the region cut along a
/// vertical line through each hole (a hole meets every vertical line
/// strictly between its least and greatest x, so each of its pieces
/// opens onto a cut) into strips (`ryu_copper::poly::clip`, crossings
/// rounded to the nanometre). Straight edges only: ryueda's holed
/// regions are custom pads' openings, which `ryu_copper::poly` makes as
/// polygons. `None` for arcs, a hole under 2 nm wide, or a strip that
/// still holds a hole.
pub fn fracture(r: &Region) -> Option<Vec<Region>> {
    let ring = |c: &Contour| -> Option<Vec<Point>> {
        c.edges()
            .iter()
            .map(|e| match e {
                Edge::Segment(s) => Some(s.a),
                Edge::Arc(_) => None,
            })
            .collect()
    };
    let mut rings = vec![ring(&r.outer)?];
    let mut cuts = Vec::new();
    for h in &r.holes {
        let pts = ring(h)?;
        let lo = pts.iter().map(|p| p.x).min()?;
        let hi = pts.iter().map(|p| p.x).max()?;
        if hi - lo < 2 {
            return None;
        }
        cuts.push(lo + (hi - lo) / 2);
        rings.push(pts);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let all = Rings::new(rings, 0);
    let b = r.bounds();
    let mut xs = vec![b.min.x - 1];
    xs.extend(cuts);
    xs.push(b.max.x + 1);
    let mut out = Vec::new();
    for w in xs.windows(2) {
        let strip = Rect::new(Point::new(w[0], b.min.y - 1), Point::new(w[1], b.max.y + 1));
        let cut = poly::simplify(&poly::clip(&all, strip), FillRule::NonZero);
        for pg in cut.polygons {
            if !pg.holes.is_empty() {
                return None;
            }
            out.push(Region::solid(polygon(&pg.outer).ok()?));
        }
    }
    Some(out)
}

/// The item with every holed region replaced by its pieces.
fn hole_free(mut item: Item, layer: &str) -> Result<Item> {
    let holed = |p: &Part| matches!(&p.piece, Piece::Region(r) if !r.holes.is_empty());
    if !item.shape.parts.iter().any(holed) {
        return Ok(item);
    }
    let mut parts = Vec::with_capacity(item.shape.parts.len());
    for p in std::mem::take(&mut item.shape.parts) {
        match &p.piece {
            Piece::Region(r) if !r.holes.is_empty() => {
                let pieces = fracture(r).ok_or_else(|| {
                    Error::new(
                        Code::Internal,
                        format!("a region with curved holes on {layer} can't be written to Gerber"),
                    )
                    .with("layer", layer)
                })?;
                parts.extend(pieces.into_iter().map(|r| Part {
                    polarity: p.polarity,
                    piece: Piece::Region(r),
                }));
            }
            _ => parts.push(p),
        }
    }
    item.shape.parts = parts;
    Ok(item)
}

/// A package layer's row: function, extension, copper index, [`LAYERS`]
/// name, X2 file function, negative.
type Row = (String, String, Option<usize>, String, String, bool);

#[cfg(test)]
thread_local! {
    /// How many times [`layers`] built geometry on this thread (ryueda
    /// 20.E: a document's inputs never should).
    pub(crate) static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The package's Gerber layers' functions and extensions on `n` copper
/// layers, in [`layers`]' order, without building any of them (ryueda
/// 20.E: a document's files table names them).
pub fn layer_names(n: usize) -> Vec<(String, String)> {
    table(n).into_iter().map(|r| (r.0, r.1)).collect()
}

/// The package's Gerber layers: every copper layer in stack order, then
/// [`LAYERS`]' others; every one, even when empty, so a package always
/// has the full set.
pub fn layers(board: &str, s: &BoardShapes) -> Result<Vec<LayerFile>> {
    #[cfg(test)]
    BUILT.with(|b| b.set(b.get() + 1));
    table(s.n())
        .into_iter()
        .map(|(function, ext, copper_at, name, x2, negative)| {
            let items = match (copper_at, name.as_str()) {
                (Some(l), _) => copper(board, s, l),
                (None, "outline") => vec![Item {
                    shape: super::render::outline_drawn(s),
                    function: Some("Profile".into()),
                    ..Item::default()
                }],
                (None, other) => plain(s, other),
            };
            let items = items
                .into_iter()
                .map(|i| hole_free(i, &function))
                .collect::<Result<Vec<_>>>()?;
            Ok(LayerFile {
                function,
                ext,
                layer: Layer {
                    function: x2,
                    negative,
                    items,
                },
            })
        })
        .collect()
}

/// [`layers`]' rows on `n` copper layers.
fn table(n: usize) -> Vec<Row> {
    let mut table: Vec<Row> = Vec::new();
    for l in 0..n {
        let (function, ext, x2) = match CopperLayer::at(l, n) {
            CopperLayer::Top => (
                "copper-top".to_owned(),
                "gtl".to_owned(),
                "Copper,L1,Top".to_owned(),
            ),
            CopperLayer::Bottom => (
                "copper-bottom".to_owned(),
                "gbl".to_owned(),
                format!("Copper,L{n},Bot"),
            ),
            CopperLayer::Inner(k) => (
                format!("copper-in{k}"),
                format!("g{}", l + 1),
                format!("Copper,L{},Inr", l + 1),
            ),
        };
        table.push((function, ext, Some(l), String::new(), x2, false));
    }
    for &(function, ext, name, x2, negative) in &LAYERS[2..] {
        table.push((
            function.into(),
            ext.into(),
            None,
            name.into(),
            x2.into(),
            negative,
        ));
    }
    table
}

/// The drill files by name (`pth`, `pth-l1-l2`, `backdrill-l3-l4`,
/// `npth`): the plated holes through the board first, one file per other
/// via span in use next (`Blind` when it reaches an outer layer, else
/// `Buried`), one per back-drilled span then (ryueda 16.F: non-plated,
/// blind, only when some via holds one), the unplated holes last; each
/// with its holes' functions. The first and last are there even when
/// empty.
pub fn drills(s: &BoardShapes) -> Vec<(String, Drills)> {
    let n = s.n();
    let whole = (0, n - 1);
    let outer = |span: (usize, usize)| span.0 == 0 || span.1 == n - 1;
    let kind = |span: (usize, usize)| if outer(span) { "Blind" } else { "Buried" };
    let mut through = Vec::new();
    let mut spans: std::collections::BTreeMap<(usize, usize), Vec<Hole>> =
        std::collections::BTreeMap::new();
    let mut unplated = Vec::new();
    let mut back: std::collections::BTreeMap<(usize, usize), Vec<Hole>> =
        std::collections::BTreeMap::new();
    for h in &s.holes {
        // ryueda 16.F: a back-drill is a non-plated blind drill of its
        // own over the span it strips.
        if let (Some((span, d)), HoleShape::Round { at, .. }) = (h.backdrilled, &h.shape) {
            back.entry(span).or_default().push(Hole {
                drill: Drill::Round { at: *at, d },
                function: Some("BackDrill".to_owned()),
            });
        }
        let drill = match &h.shape {
            HoleShape::Round { at, d } => Drill::Round { at: *at, d: *d },
            HoleShape::Slot { a, b, d } => Drill::Slot {
                a: *a,
                b: *b,
                d: *d,
            },
        };
        let part = h.plated && h.span != whole;
        let function = match (&h.of, h.plated) {
            (HoleOf::Via(_), _) if part => format!("Plated,{},ViaDrill", kind(h.span)),
            (HoleOf::Via(_), _) => "Plated,PTH,ViaDrill".to_owned(),
            (HoleOf::Pad { .. }, true) => "Plated,PTH,ComponentDrill".to_owned(),
            (HoleOf::Pad { .. }, false) => "NonPlated,NPTH,ComponentDrill".to_owned(),
            (HoleOf::Hole(_), true) => "Plated,PTH,MechanicalDrill".to_owned(),
            (HoleOf::Hole(_), false) => "NonPlated,NPTH,MechanicalDrill".to_owned(),
        };
        let hole = Hole {
            drill,
            function: Some(function),
        };
        if !h.plated {
            unplated.push(hole);
        } else if part {
            spans.entry(h.span).or_default().push(hole);
        } else {
            through.push(hole);
        }
    }
    let mut out = vec![(
        "pth".to_owned(),
        Drills {
            function: format!("Plated,1,{n},PTH"),
            holes: through,
        },
    )];
    for ((a, b), holes) in spans {
        out.push((
            format!("pth-l{}-l{}", a + 1, b + 1),
            Drills {
                function: format!("Plated,{},{},{}", a + 1, b + 1, kind((a, b))),
                holes,
            },
        ));
    }
    for ((a, b), holes) in back {
        out.push((
            format!("backdrill-l{}-l{}", a + 1, b + 1),
            Drills {
                function: format!("NonPlated,{},{},Blind,Drill", a + 1, b + 1),
                holes,
            },
        ));
    }
    out.push((
        "npth".to_owned(),
        Drills {
            function: format!("NonPlated,1,{n},NPTH"),
            holes: unplated,
        },
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_and_renders_draw_a_parts_notch() {
        use crate::board::testing::{MM, cut_board};
        let s = cut_board(20 * MM, 10 * MM, &[(9 * MM, 9 * MM, 11 * MM, 11 * MM)]);
        let profile = layers("b", &s)
            .unwrap()
            .into_iter()
            .find(|l| l.function == "profile")
            .unwrap();
        let edges: usize = profile
            .layer
            .items
            .iter()
            .flat_map(|i| &i.shape.parts)
            .map(|p| match &p.piece {
                ryu_board::shape::Piece::Stroke(st) => st.path.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(edges, 8, "the board's rectangle with a notch in its top");
    }
    use crate::board::shapes::{build, tests::a_net, tests::placed_with};

    fn routed() -> BoardShapes {
        let (_d, p0, _) = crate::board::shapes::tests::placed();
        let net = a_net(&p0);
        let extra = vec![
            (
                "boards/b/tracks/t1.json".to_owned(),
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"bottom","net":"{net}","points":[[1000000,1000000],[9000000,1000000]],"width_nm":250000}}"#
                ),
            ),
            (
                "boards/b/vias/v1.json".to_owned(),
                format!(
                    r#"{{"at":[9000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{net}"}}"#
                ),
            ),
            (
                "boards/b/holes/h1.json".to_owned(),
                r#"{"at":[40000000,40000000],"drill_nm":3200000,"format":1,"kind":"ryueda.hole"}"#
                    .to_owned(),
            ),
        ];
        let (_dir, p, id) = placed_with(&extra);
        build(&p, &p.boards[&id]).unwrap()
    }

    #[test]
    fn each_layer_flashes_its_own_size_and_none_where_left_out() {
        use crate::board::testing::{MM, UM, board};
        use ryu_board::shape::Shape;
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("v0", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM);
        let at = s.vias[0].at;
        s.vias[0].diameters[1] = 450 * UM;
        s.vias[0].layers[1] = Some(std::sync::Arc::new(crate::board::shapes::disc(
            at,
            450 * UM,
        )));
        s.vias[0].layers[2] = None;
        let vias = |l: usize| -> Vec<Shape> {
            copper("b", &s, l)
                .into_iter()
                .filter(|i| i.function.as_deref() == Some("ViaPad"))
                .map(|i| i.shape)
                .collect()
        };
        assert_eq!(vias(0), vec![crate::board::shapes::disc(at, 600 * UM)]);
        assert_eq!(vias(1), vec![crate::board::shapes::disc(at, 450 * UM)]);
        assert!(vias(2).is_empty());
    }

    #[test]
    fn copper_carries_pads_tracks_and_vias_with_their_attributes() {
        let s = routed();
        let files = layers("b", &s).unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.function.as_str()).collect();
        assert_eq!(
            names,
            [
                "copper-top",
                "copper-bottom",
                "mask-top",
                "mask-bottom",
                "paste-top",
                "paste-bottom",
                "silk-top",
                "silk-bottom",
                "profile"
            ]
        );
        let top = &files[0].layer;
        assert_eq!(top.function, "Copper,L1,Top");
        let pads_on_top = s.pads.iter().filter(|p| p.top).count();
        assert_eq!(top.items.len(), pads_on_top + s.vias.len());
        assert!(
            top.items
                .iter()
                .take(pads_on_top)
                .all(|i| i.pad.is_some() && i.component.is_some())
        );
        let bottom = &files[1].layer;
        assert!(
            bottom
                .items
                .iter()
                .any(|i| i.function.as_deref() == Some("Conductor"))
        );
        assert!(
            bottom
                .items
                .iter()
                .any(|i| i.function.as_deref() == Some("ViaPad"))
        );
        assert!(files[2].layer.negative && !files[0].layer.negative);
        assert_eq!(files[8].layer.items[0].function.as_deref(), Some("Profile"));
        // Every layer writes.
        let sw = ryu_gerber::Software {
            vendor: "v".into(),
            application: "a".into(),
            version: "0".into(),
        };
        for f in &files {
            ryu_gerber::gerber::write(&f.layer, &sw)
                .unwrap_or_else(|e| panic!("{}: {e}", f.function));
        }
    }

    #[test]
    fn an_arc_track_is_written_with_g02_or_g03() {
        let (_d, p0, _) = crate::board::shapes::tests::placed();
        let net = a_net(&p0);
        let extra = vec![(
            "boards/b/tracks/t1.json".to_owned(),
            format!(
                r#"{{"format":2,"kind":"ryueda.track","layer":"top","net":"{net}","path":{{"start":[1000000,1000000],"edges":[{{"type":"arc","mid":[2000000,2000000],"to":[3000000,1000000]}}]}},"width_nm":250000}}"#
            ),
        )];
        let (_dir, p, id) = placed_with(&extra);
        let s = build(&p, &p.boards[&id]).unwrap();
        let files = layers("b", &s).unwrap();
        let sw = ryu_gerber::Software {
            vendor: "v".into(),
            application: "a".into(),
            version: "0".into(),
        };
        let text = ryu_gerber::gerber::write(&files[0].layer, &sw).unwrap();
        assert!(text.contains("G02*") || text.contains("G03*"), "{text}");
        assert!(text.contains("%TA.AperFunction,Conductor*%"), "{text}");
    }

    #[test]
    fn a_pours_fill_is_conductor_regions_of_its_net_without_holes() {
        let (_d, p0, id) = placed_with(&[]);
        let net = crate::board::shapes::tests::a_net(&p0);
        let pour = crate::board::pour::Pour::whole(&net, CopperLayer::Top);
        let text = crate::doc::to_string(&pour, crate::board::file::POUR_KIND, 1);
        let (_d, p, _) = placed_with(&[("boards/b/pours/p1.json".into(), text)]);
        let s = build(&p, &p.boards[&id]).unwrap();
        assert!(
            s.pours[0].regions.iter().any(|r| r
                .parts
                .iter()
                .any(|x| matches!(&x.piece, Piece::Region(r) if !r.holes.is_empty()))),
            "the plane has holes round other nets' pads"
        );
        let files = layers("b", &s).unwrap();
        let top = &files[0].layer;
        let fills: Vec<&Item> = top
            .items
            .iter()
            .filter(|i| {
                i.function.as_deref() == Some("Conductor") && i.net.as_deref() == Some(net.as_str())
            })
            .collect();
        assert!(!fills.is_empty());
        for i in &top.items {
            assert!(
                i.shape
                    .parts
                    .iter()
                    .all(|x| !matches!(&x.piece, Piece::Region(r) if !r.holes.is_empty()))
            );
        }
        let sw = ryu_gerber::Software {
            vendor: "v".into(),
            application: "a".into(),
            version: "0".into(),
        };
        let g = ryu_gerber::gerber::write(top, &sw).unwrap();
        assert!(g.contains("G36*"));
        assert!(g.contains(&format!("%TO.N,{net}*%")));
        assert!(g.contains("%TA.AperFunction,Conductor*%"));
    }

    #[test]
    fn four_layers_give_four_copper_files_and_a_drill_file_per_span() {
        use crate::board::testing::{MM, UM, board};
        let mut s = board(20 * MM, 10 * MM);
        s.through(
            "j1",
            "1",
            (10 * MM, 5 * MM),
            1700 * UM,
            1000 * UM,
            Some("a"),
        )
        .layers(4)
        .track(
            "t1",
            "a",
            CopperLayer::Inner(2),
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        )
        .via("v0", "a", (15 * MM, 5 * MM), 300 * UM, 600 * UM)
        .hole("h1", (18 * MM, 8 * MM), 3200 * UM);
        s.layers(4);
        s.blind("v1", "a", (2 * MM, 5 * MM), 300 * UM, 600 * UM, (0, 1))
            .blind("v2", "a", (4 * MM, 5 * MM), 300 * UM, 600 * UM, (1, 2));
        let files = layers("b", &s).unwrap();
        let named: Vec<(&str, &str, &str)> = files
            .iter()
            .map(|f| {
                (
                    f.function.as_str(),
                    f.ext.as_str(),
                    f.layer.function.as_str(),
                )
            })
            .collect();
        assert_eq!(
            &named[..4],
            [
                ("copper-top", "gtl", "Copper,L1,Top"),
                ("copper-in1", "g2", "Copper,L2,Inr"),
                ("copper-in2", "g3", "Copper,L3,Inr"),
                ("copper-bottom", "gbl", "Copper,L4,Bot"),
            ]
        );
        assert_eq!(files.len(), 11);
        assert_eq!(files[10].function, "profile");
        // in2 holds the through pad, the track, the through via and the buried one.
        assert_eq!(files[2].layer.items.len(), 4);
        assert_eq!(
            files[3].layer.items.len(),
            2,
            "bottom: the pad and the through via"
        );
        let d = drills(&s);
        let got: Vec<(&str, &str, usize)> = d
            .iter()
            .map(|(n, x)| (n.as_str(), x.function.as_str(), x.holes.len()))
            .collect();
        assert_eq!(
            got,
            [
                ("pth", "Plated,1,4,PTH", 2),
                ("pth-l1-l2", "Plated,1,2,Blind", 1),
                ("pth-l2-l3", "Plated,2,3,Buried", 1),
                ("npth", "NonPlated,1,4,NPTH", 1),
            ]
        );
    }

    /// ryueda 16.F: a back-drilled via gives a non-plated blind drill
    /// file over its stripped span, at the back-drill's diameter; none
    /// without one.
    #[test]
    fn a_backdrill_gives_its_own_drill_file() {
        use crate::board::testing::{MM, UM, board};
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .via("v", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM);
        let names =
            |s: &BoardShapes| -> Vec<String> { drills(s).into_iter().map(|x| x.0).collect() };
        assert_eq!(names(&s), ["pth", "npth"]);
        s.holes[0].backdrilled = Some(((2, 3), 500 * UM));
        let d = drills(&s);
        let (name, f) = &d[1];
        assert_eq!(name, "backdrill-l3-l4");
        assert_eq!(f.function, "NonPlated,3,4,Blind,Drill");
        assert_eq!(f.holes.len(), 1);
        assert_eq!(f.holes[0].drill.diameter(), 500 * UM);
        assert_eq!(f.holes[0].function.as_deref(), Some("BackDrill"));
        let text = ryu_gerber::excellon::write(
            f,
            &ryu_gerber::Software {
                vendor: "v".into(),
                application: "a".into(),
                version: "1".into(),
            },
            ryu_gerber::excellon::SlotForm::G85,
        )
        .unwrap();
        assert!(
            text.contains("TF.FileFunction,NonPlated,3,4,Blind,Drill"),
            "{text}"
        );
    }

    #[test]
    fn two_layers_give_the_files_they_always_did() {
        let s = routed();
        let files = layers("b", &s).unwrap();
        let named: Vec<(&str, &str, &str)> = files
            .iter()
            .map(|f| {
                (
                    f.function.as_str(),
                    f.ext.as_str(),
                    f.layer.function.as_str(),
                )
            })
            .collect();
        let was: Vec<(&str, &str, &str)> =
            LAYERS.iter().map(|&(f, e, _, x, _)| (f, e, x)).collect();
        assert_eq!(named, was);
        let d = drills(&s);
        assert_eq!(
            d.iter()
                .map(|(n, x)| (n.as_str(), x.function.as_str()))
                .collect::<Vec<_>>(),
            [("pth", "Plated,1,2,PTH"), ("npth", "NonPlated,1,2,NPTH")]
        );
    }

    #[test]
    fn a_footprints_copper_graphic_is_non_conductor_copper_on_its_layer() {
        let (_d, mut p, id) = crate::board::shapes::tests::placed();
        // A 0.2 mm square between the 0402's pads (their inner edges 0.24 mm
        // from its origin): clear of both.
        crate::board::shapes::tests::with_graphic(
            &mut p,
            "copper.top",
            serde_json::json!({"type": "rect", "start": [-100_000, -100_000], "end": [100_000, 100_000], "width_nm": 0, "fill": true}),
        );
        let s = crate::board::shapes::build(&p, &p.boards[&id]).unwrap();
        let placed: std::collections::BTreeSet<&str> =
            s.pads.iter().map(|x| x.occurrence.as_str()).collect();
        assert_eq!(s.copper_graphics.len(), placed.len());
        let files = layers("b", &s).unwrap();
        let top = &files[0].layer;
        let logos: Vec<&Item> = top
            .items
            .iter()
            .filter(|i| i.function.as_deref() == Some("NonConductor"))
            .collect();
        assert_eq!(logos.len(), placed.len());
        assert!(
            logos
                .iter()
                .all(|i| i.net.is_none() && i.pad.is_none() && i.component.is_some())
        );
        assert!(
            files[1]
                .layer
                .items
                .iter()
                .all(|i| i.function.as_deref() != Some("NonConductor")),
            "top copper only"
        );
        let sw = ryu_gerber::Software {
            vendor: "v".into(),
            application: "a".into(),
            version: "0".into(),
        };
        let g = ryu_gerber::gerber::write(top, &sw).unwrap();
        assert!(g.contains("%TA.AperFunction,NonConductor*%"), "{g}");
    }

    /// ryueda 25.B: a board drawing's copper is of no net and no part.
    #[test]
    fn a_copper_drawing_is_non_conductor_copper_of_no_part() {
        let mut s = routed();
        let before = copper("b", &s, 0).len();
        s.copper_drawing("d1", 0, (5_000_000, 5_000_000), (200_000, 200_000));
        let items = copper("b", &s, 0);
        assert_eq!(items.len(), before + 1);
        let i = items.last().unwrap();
        assert_eq!(i.function.as_deref(), Some("NonConductor"));
        assert!(i.net.is_none() && i.pad.is_none() && i.component.is_none());
    }

    #[test]
    fn drills_split_by_plating_with_their_functions() {
        let s = routed();
        let d = drills(&s);
        assert_eq!(d.len(), 2);
        let (plated, unplated) = (&d[0].1, &d[1].1);
        assert_eq!(plated.function, "Plated,1,2,PTH");
        assert_eq!(unplated.function, "NonPlated,1,2,NPTH");
        assert!(
            plated
                .holes
                .iter()
                .any(|h| h.function.as_deref() == Some("Plated,PTH,ViaDrill"))
        );
        assert_eq!(
            unplated
                .holes
                .iter()
                .filter(|h| h.function.as_deref() == Some("NonPlated,NPTH,MechanicalDrill"))
                .count(),
            1
        );
        assert_eq!(plated.holes.len() + unplated.holes.len(), s.holes.len());
    }

    #[test]
    fn a_region_with_a_hole_is_cut_into_pieces_without_one() {
        let sq = |x0: i64, y0: i64, x1: i64, y1: i64| {
            ryu_board::shape::polygon(&[
                Point::new(x0, y0),
                Point::new(x1, y0),
                Point::new(x1, y1),
                Point::new(x0, y1),
            ])
            .unwrap()
        };
        let r = Region {
            outer: sq(0, 0, 1000, 1000),
            holes: vec![sq(300, 300, 700, 700).reversed()],
        };
        let pieces = fracture(&r).unwrap();
        assert!(pieces.len() >= 2);
        assert!(pieces.iter().all(|p| p.holes.is_empty()));
        let area: i128 = pieces
            .iter()
            .map(|p| p.outer.polygon_area2().unwrap().abs())
            .sum();
        assert_eq!(area, 2 * (1000 * 1000 - 400 * 400));
        // Arcs aren't cut.
        let ring = Region::ring(
            ryu_board::shape::circle(Point::new(0, 0), 1000).unwrap(),
            ryu_board::shape::circle(Point::new(0, 0), 500).unwrap(),
        );
        assert!(fracture(&ring).is_none());
    }
}
