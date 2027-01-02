//! Boards drawn by hand for the copper and DRC tests: rectangular pads,
//! tracks, vias and holes where a test puts them, on a rectangular board.

use super::file::{CopperLayer, Track};
use super::shapes::{self, BoardShapes, HoleInfo, HoleOf, PadInfo, TrackInfo, ViaInfo};
use crate::id::Id;
use ryu_board::geom::{Contour, Edge, Pen, Point, Region, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::layout::HoleShape;

pub const MM: i64 = 1_000_000;
pub const UM: i64 = 1_000;

/// An axis-aligned rectangle `w` by `h` centred on `at`.
pub fn rect(at: Point, w: i64, h: i64) -> Shape {
    let (x0, y0, x1, y1) = (at.x - w / 2, at.y - h / 2, at.x + w / 2, at.y + h / 2);
    let p = [
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ];
    let c = Contour::new((0..4).map(|i| Edge::line(p[i], p[(i + 1) % 4])).collect()).unwrap();
    Shape::regions(Polarity::Positive, [Region::solid(c)])
}

/// A board `w` by `h` with its bottom left at the origin, board `b`.
pub fn board(w: i64, h: i64) -> BoardShapes {
    let outline = rect(Point::new(w / 2, h / 2), w, h);
    let mut edges = Shape::default();
    if let Piece::Region(r) = &outline.parts[0].piece {
        edges.parts.push(Part {
            polarity: Polarity::Positive,
            piece: Piece::Stroke(Stroke {
                path: r.outer.edges().to_vec(),
                pen: Pen::Round(0),
            }),
        });
    }
    BoardShapes {
        outline,
        edges,
        copper_layers: 2,
        ..BoardShapes::default()
    }
}

/// [`board`] `w` by `h` cut by parts' edge loops (ryueda 9.A): each cut
/// a rectangle `(x0, y0, x1, y1)`, the outline as `shapes::effective`
/// makes it.
pub fn cut_board(w: i64, h: i64, cuts: &[(i64, i64, i64, i64)]) -> BoardShapes {
    let file = super::file::Board {
        outlined_texts: false,
        mcad: None,
        name: "B".into(),
        design: id("d", "design"),
        preset: super::preset::DEFAULT.name.to_string(),
        outline: super::file::Contour::rect(w, h),
        cutouts: vec![],
        stackup: None,
    };
    let cuts: Vec<(String, Region)> = cuts
        .iter()
        .map(|&(x0, y0, x1, y1)| {
            let s = rect(Point::new((x0 + x1) / 2, (y0 + y1) / 2), x1 - x0, y1 - y0);
            let Piece::Region(r) = s.parts[0].piece.clone() else {
                unreachable!()
            };
            ("b:J1".to_owned(), r)
        })
        .collect();
    let e = shapes::effective(&file, &cuts);
    assert!(e.notices.is_empty(), "{:?}", e.notices);
    BoardShapes {
        outline: e.region,
        edges: e.edges,
        copper_layers: 2,
        ..BoardShapes::default()
    }
}

fn id(s: &str, what: &str) -> Id {
    Id::parse(s, what).unwrap()
}

impl BoardShapes {
    /// A surface pad on top, its mask opening the pad itself.
    pub fn smd(
        &mut self,
        occ: &str,
        pad: &str,
        at: (i64, i64),
        size: (i64, i64),
        net: Option<&str>,
    ) -> &mut Self {
        let copper = rect(Point::new(at.0, at.1), size.0, size.1);
        self.pads.push(PadInfo {
            joined: None,
            reference: format!("b:{occ}/{pad}"),
            occurrence: occ.into(),
            number: Some(pad.into()),
            pad: pad.into(),
            at: Point::new(at.0, at.1),
            rotation_mdeg: 0,
            size: [size.0, size.1],
            top: true,
            bottom: false,
            inner: false,
            net: net.map(Into::into),
            mask: [Some(std::sync::Arc::new(copper.clone())), None],
            openings: super::shapes::PadOpenings {
                mask: [
                    Some(super::opening::Change {
                        change_nm: 0,
                        source: format!("preset:{}", super::preset::DEFAULT.name),
                    }),
                    None,
                ],
                ..Default::default()
            },
            connect: None,
            thermal: None,
            layers: Vec::new(),
            unused: Default::default(),
            hole: None,
            testpoint: None,
            copper: std::sync::Arc::new(copper),
        });
        self.relayer();
        self
    }

    /// An SMD pad of its own size `size`, turned `rotation_mdeg` (quarter
    /// turns only) (ryueda 16.D).
    pub fn smd_turned(
        &mut self,
        occ: &str,
        pad: &str,
        at: (i64, i64),
        size: (i64, i64),
        rotation_mdeg: i64,
        net: Option<&str>,
    ) -> &mut Self {
        assert_eq!(rotation_mdeg % 90_000, 0, "quarter turns only");
        let placed = if rotation_mdeg.rem_euclid(180_000) == 90_000 {
            (size.1, size.0)
        } else {
            size
        };
        self.smd(occ, pad, at, placed, net);
        let p = self.pads.last_mut().unwrap();
        p.rotation_mdeg = rotation_mdeg;
        p.size = [size.0, size.1];
        self
    }

    /// A round SMD pad of diameter `d` (ryueda 16.D).
    pub fn round_smd(
        &mut self,
        occ: &str,
        pad: &str,
        at: (i64, i64),
        d: i64,
        net: Option<&str>,
    ) -> &mut Self {
        self.smd(occ, pad, at, (d, d), net);
        let disc = super::shapes::disc(Point::new(at.0, at.1), d);
        let p = self.pads.last_mut().unwrap();
        p.copper = std::sync::Arc::new(disc.clone());
        p.mask = [Some(std::sync::Arc::new(disc)), None];
        self.relayer();
        self
    }

    /// A square through pad on both sides with a plated round drill.
    pub fn through(
        &mut self,
        occ: &str,
        pad: &str,
        at: (i64, i64),
        side: i64,
        drill: i64,
        net: Option<&str>,
    ) -> &mut Self {
        let copper = rect(Point::new(at.0, at.1), side, side);
        self.pads.push(PadInfo {
            joined: None,
            reference: format!("b:{occ}/{pad}"),
            occurrence: occ.into(),
            number: Some(pad.into()),
            pad: pad.into(),
            at: Point::new(at.0, at.1),
            rotation_mdeg: 0,
            size: [side, side],
            top: true,
            bottom: true,
            inner: true,
            net: net.map(Into::into),
            mask: [
                Some(std::sync::Arc::new(copper.clone())),
                Some(std::sync::Arc::new(copper.clone())),
            ],
            openings: super::shapes::PadOpenings {
                mask: [
                    Some(super::opening::Change {
                        change_nm: 0,
                        source: format!("preset:{}", super::preset::DEFAULT.name),
                    }),
                    Some(super::opening::Change {
                        change_nm: 0,
                        source: format!("preset:{}", super::preset::DEFAULT.name),
                    }),
                ],
                ..Default::default()
            },
            connect: None,
            thermal: None,
            layers: Vec::new(),
            unused: Default::default(),
            hole: None,
            testpoint: None,
            copper: std::sync::Arc::new(copper),
        });
        self.relayer();
        self.holes.push(HoleInfo {
            backdrilled: None,
            owner: format!("b:{occ}/{pad}"),
            shape: HoleShape::Round {
                at: Point::new(at.0, at.1),
                d: drill,
            },
            plated: true,
            of: HoleOf::Pad {
                occ: occ.into(),
                pad: pad.into(),
            },
            span: (0, self.n() - 1),
        });
        self
    }

    pub fn track(
        &mut self,
        tid: &str,
        net: &str,
        layer: CopperLayer,
        width: i64,
        pts: &[(i64, i64)],
    ) -> &mut Self {
        let t = Track::straight(
            net.into(),
            layer,
            width,
            pts.iter().map(|p| [p.0, p.1]).collect(),
        );
        self.tracks.push(TrackInfo::new(
            id(tid, "track"),
            net.into(),
            layer,
            width,
            std::sync::Arc::new(shapes::track_shape(&t).expect("a test track has edges")),
            false,
        ));
        self
    }

    /// A round surface pad on top, `d` across (#1451's ties).
    pub fn round(
        &mut self,
        occ: &str,
        pad: &str,
        at: (i64, i64),
        d: i64,
        net: Option<&str>,
    ) -> &mut Self {
        let copper = shapes::disc(Point::new(at.0, at.1), d);
        self.pads.push(PadInfo {
            joined: None,
            reference: format!("b:{occ}/{pad}"),
            occurrence: occ.into(),
            number: Some(pad.into()),
            pad: pad.into(),
            at: Point::new(at.0, at.1),
            rotation_mdeg: 0,
            size: [d, d],
            top: true,
            bottom: false,
            inner: false,
            net: net.map(Into::into),
            mask: [Some(std::sync::Arc::new(copper.clone())), None],
            openings: super::shapes::PadOpenings {
                mask: [
                    Some(super::opening::Change {
                        change_nm: 0,
                        source: format!("preset:{}", super::preset::DEFAULT.name),
                    }),
                    None,
                ],
                ..Default::default()
            },
            connect: None,
            thermal: None,
            layers: Vec::new(),
            unused: Default::default(),
            hole: None,
            testpoint: None,
            copper: std::sync::Arc::new(copper),
        });
        self.relayer();
        self
    }

    /// A track of one arc, `[start, mid, to]`: from `start` through
    /// `mid` to `to`.
    pub fn arc_track(
        &mut self,
        tid: &str,
        net: &str,
        layer: CopperLayer,
        width: i64,
        arc: [(i64, i64); 3],
    ) -> &mut Self {
        let [start, mid, to] = arc.map(|p| [p.0, p.1]);
        self.contour_track(
            tid,
            net,
            layer,
            width,
            start,
            vec![super::file::Op::Arc { mid, to }],
        )
    }

    /// A track of lines and arcs from `start`.
    pub fn contour_track(
        &mut self,
        tid: &str,
        net: &str,
        layer: CopperLayer,
        width: i64,
        start: [i64; 2],
        edges: Vec<super::file::Op>,
    ) -> &mut Self {
        let t = Track {
            net: net.into(),
            layer,
            width_nm: width,
            points: Vec::new(),
            path: Some(super::file::Contour { start, edges }),
            locked: false,
        };
        self.tracks.push(TrackInfo::new(
            id(tid, "track"),
            net.into(),
            layer,
            width,
            std::sync::Arc::new(shapes::track_shape(&t).expect("a test track has edges")),
            false,
        ));
        self
    }

    pub fn via(
        &mut self,
        vid: &str,
        net: &str,
        at: (i64, i64),
        drill: i64,
        diameter: i64,
    ) -> &mut Self {
        let p = Point::new(at.0, at.1);
        self.vias.push(ViaInfo {
            id: id(vid, "via"),
            from: 0,
            to: self.n() - 1,
            net: net.into(),
            at: p,
            drill_nm: drill,
            diameter_nm: diameter,
            shape: std::sync::Arc::new(shapes::disc(p, diameter)),
            locked: false,
            layers: Vec::new(),
            diameters: Vec::new(),
            unused: Default::default(),
            mask: Default::default(),
        });
        self.relayer();
        self.holes.push(HoleInfo {
            backdrilled: None,
            owner: format!("b:via/{vid}"),
            shape: HoleShape::Round { at: p, d: drill },
            plated: true,
            of: HoleOf::Via(id(vid, "via")),
            span: (0, self.n() - 1),
        });
        self
    }

    /// A plated hole of no part (#1383): a ring `pad` wide on every
    /// layer, of net `net` or none, its mask the ring itself.
    pub fn plated_hole(
        &mut self,
        hid: &str,
        at: (i64, i64),
        drill: i64,
        pad: i64,
        net: Option<&str>,
    ) -> &mut Self {
        self.ringed(hid, at, drill, pad, net, false)
    }

    /// [`Self::plated_hole`] of no net, its ring under the mask
    /// (ryueda 25.B).
    pub fn tented_hole(&mut self, hid: &str, at: (i64, i64), drill: i64, pad: i64) -> &mut Self {
        self.ringed(hid, at, drill, pad, None, true)
    }

    fn ringed(
        &mut self,
        hid: &str,
        at: (i64, i64),
        drill: i64,
        pad: i64,
        net: Option<&str>,
        tented: bool,
    ) -> &mut Self {
        let h = super::file::Hole {
            at: [at.0, at.1],
            drill_nm: drill,
            plated: true,
            pad_nm: Some(pad),
            net: net.map(Into::into),
            unused: Default::default(),
            tented,
            mcad: None,
        };
        let n = self.n();
        let mask = super::opening::Change {
            change_nm: 0,
            source: format!("preset:{}", super::preset::DEFAULT.name),
        };
        let (hole, ring, layers) = shapes::board_hole("b", &id(hid, "hole"), &h, Some(&mask), n);
        self.holes.push(hole);
        self.pads.extend(ring);
        for (l, owner, s) in layers {
            self.layers.entry(l).or_default().push((owner, s));
        }
        self
    }

    pub fn hole(&mut self, hid: &str, at: (i64, i64), drill: i64) -> &mut Self {
        self.holes.push(HoleInfo {
            backdrilled: None,
            owner: format!("b:hole/{hid}"),
            shape: HoleShape::Round {
                at: Point::new(at.0, at.1),
                d: drill,
            },
            plated: false,
            of: HoleOf::Hole(id(hid, "hole")),
            span: (0, self.n() - 1),
        });
        self
    }

    /// The same board on `n` copper layers: through pads', holes' and
    /// vias' spans made whole again (call it before adding blind vias).
    pub fn layers(&mut self, n: usize) -> &mut Self {
        self.copper_layers = n;
        for h in &mut self.holes {
            h.span = (0, n - 1);
        }
        for v in &mut self.vias {
            v.from = 0;
            v.to = n - 1;
        }
        self.relayer();
        self
    }

    /// Each pad's and via's per-layer copper made again from its sides,
    /// span and diameter (ryueda 22.B), all of it there.
    pub fn relayer(&mut self) -> &mut Self {
        let n = self.n();
        for p in &mut self.pads {
            p.layers = (0..n)
                .map(|l| {
                    let on = if l == 0 {
                        p.top
                    } else if l + 1 == n {
                        p.bottom
                    } else {
                        p.inner
                    };
                    on.then(|| p.copper.clone())
                })
                .collect();
        }
        for v in &mut self.vias {
            let k = v.to + 1 - v.from;
            v.diameters = vec![v.diameter_nm; k];
            v.layers = vec![Some(v.shape.clone()); k];
        }
        self
    }

    /// A via over layers `span.0..=span.1`.
    pub fn blind(
        &mut self,
        vid: &str,
        net: &str,
        at: (i64, i64),
        drill: i64,
        diameter: i64,
        span: (usize, usize),
    ) -> &mut Self {
        self.via(vid, net, at, drill, diameter);
        let v = self.vias.last_mut().unwrap();
        v.from = span.0;
        v.to = span.1;
        self.holes.last_mut().unwrap().span = span;
        self.relayer();
        self
    }

    /// A rectangular courtyard `size` centred on `at`.
    pub fn courtyard(
        &mut self,
        occ: &str,
        at: (i64, i64),
        size: (i64, i64),
        open: bool,
    ) -> &mut Self {
        let shape = rect(Point::new(at.0, at.1), size.0, size.1);
        let r = shape.bounds().expect("a box");
        self.courtyards.push(super::shapes::CourtyardInfo {
            owner: format!("b:{occ}"),
            occurrence: occ.into(),
            shape,
            open,
            bottom: false,
            frame: vec![
                r.min,
                Point::new(r.max.x, r.min.y),
                r.max,
                Point::new(r.min.x, r.max.y),
            ],
            span: None,
        });
        self
    }

    /// A rectangular room from `(x0, y0)` to `(x1, y1)` holding the parts
    /// `parts` names, on both sides (ryueda 16.E).
    pub fn room(
        &mut self,
        id: &str,
        (x0, y0, x1, y1): (i64, i64, i64, i64),
        parts: serde_json::Value,
        strict: bool,
    ) -> &mut Self {
        let shape = rect(Point::new((x0 + x1) / 2, (y0 + y1) / 2), x1 - x0, y1 - y0);
        self.rooms.push(super::shapes::RoomInfo {
            reference: format!("b:room/{id}"),
            id: id.into(),
            shape,
            sides: Vec::new(),
            strict,
            parts: serde_json::from_value(parts).expect("a query"),
        });
        self
    }

    /// The last courtyard's part spans `[from, to]` above the board
    /// (ryueda 16.E).
    pub fn span(&mut self, from: i64, to: i64) -> &mut Self {
        self.courtyards.last_mut().expect("a courtyard").span = Some((from, to));
        self
    }

    /// A part's designator `refdes`, 1 mm high, centred on `at`, on
    /// `layer` (`silk.top` or `silk.bottom`).
    pub fn designator(&mut self, refdes: &str, at: (i64, i64), layer: &str) -> &mut Self {
        self.designator_turned(refdes, at, layer, 0)
    }

    /// The same, its field turned `rot` (the part unturned).
    pub fn designator_turned(
        &mut self,
        refdes: &str,
        at: (i64, i64),
        layer: &str,
        rot: i64,
    ) -> &mut Self {
        let shape =
            super::text::centred(refdes, [at.0, at.1], rot, [MM, MM], 150 * UM, false).unwrap();
        let bottom = layer == "silk.bottom";
        self.layers
            .entry(layer.to_owned())
            .or_default()
            .push((format!("b:{refdes}"), shape.clone().into()));
        self.designators.push(super::shapes::DesignatorInfo {
            owner: format!("b:{refdes}"),
            occurrence: refdes.into(),
            refdes: refdes.into(),
            layer: layer.into(),
            shape,
            reading_mdeg: super::shapes::reading(rot, 0, bottom),
            field_mdeg: rot,
            width_nm: MM,
            height_nm: MM,
            stroke_nm: 150 * UM,
            bottom,
            // The test designator stands for an unturned part at the
            // origin: its field place is its board place.
            field_at: [at.0, at.1],
            part_at: [0, 0],
            part_mdeg: 0,
        });
        self
    }

    /// Silk art `size` centred on `at` on `layer`, owned by `owner`
    /// (`b:R1`, or `b:drawing/<id>`).
    pub fn silk(
        &mut self,
        owner: &str,
        at: (i64, i64),
        size: (i64, i64),
        layer: &str,
    ) -> &mut Self {
        self.layers.entry(layer.to_owned()).or_default().push((
            owner.to_owned(),
            rect(Point::new(at.0, at.1), size.0, size.1).into(),
        ));
        self
    }

    /// A part's copper graphic (#1381): a filled rectangle `size` centred
    /// on `at` on copper layer `layer`, of occurrence `occ` (its label too).
    pub fn copper_graphic(
        &mut self,
        occ: &str,
        gid: &str,
        layer: usize,
        at: (i64, i64),
        size: (i64, i64),
    ) -> &mut Self {
        self.copper_graphics.push(shapes::CopperGraphicInfo {
            reference: format!("b:{occ}#graphic/{gid}"),
            of: shapes::GraphicOf::Part {
                occurrence: occ.into(),
                refdes: occ.into(),
                graphic: gid.into(),
            },
            layer,
            shape: rect(Point::new(at.0, at.1), size.0, size.1),
        });
        self
    }

    /// A board drawing on copper layer `layer` (ryueda 25.B): a filled
    /// rectangle `size` centred on `at`.
    pub fn copper_drawing(
        &mut self,
        id: &str,
        layer: usize,
        at: (i64, i64),
        size: (i64, i64),
    ) -> &mut Self {
        self.copper_graphics.push(shapes::CopperGraphicInfo {
            reference: format!("b:drawing/{id}"),
            of: shapes::GraphicOf::Drawing(crate::id::Id::parse(id, "drawing").unwrap()),
            layer,
            shape: rect(Point::new(at.0, at.1), size.0, size.1),
        });
        self
    }
}

impl BoardShapes {
    /// The last pad put, with copper on these outer sides and, with
    /// `drill`, an unplated hole through it (#2707's review): pads whose
    /// drill and copper don't say the same of them.
    pub fn last_on(&mut self, top: bool, bottom: bool, drill: Option<i64>) -> &mut Self {
        let p = self.pads.last_mut().expect("a pad");
        (p.top, p.bottom) = (top, bottom);
        let hole = drill.map(|d| HoleInfo {
            owner: p.reference.clone(),
            shape: HoleShape::Round { at: p.at, d },
            plated: false,
            of: HoleOf::Pad {
                occ: p.occurrence.clone(),
                pad: p.pad.clone(),
            },
            span: (0, 1),
            backdrilled: None,
        });
        self.holes.extend(hole);
        self.relayer();
        self
    }
}

/// The scopes that reach the copper graphic of the part `u1`, each by
/// something of the part's own (#2707).
pub fn scopes_of_u1() -> [serde_json::Value; 5] {
    [
        serde_json::json!({"part": "U1"}),
        serde_json::json!({"footprint": "lib:*"}),
        serde_json::json!({"category": "module"}),
        serde_json::json!({"region": "rf"}),
        serde_json::json!({"all": [{"kind": "graphic"}, {"part": "U1"}]}),
    ]
}

/// A built-in preset's rules with one more: `clearance_nm` for `scope`, on a
/// board `b` whose part `u1` has a designator, a footprint, a category and a
/// room.
pub fn rules_for_u1(scope: &serde_json::Value, clearance_nm: i64) -> super::rules::Rules {
    use super::{room, rules};
    let file = serde_json::json!({"scoped": {"x": {
        "priority": 1, "scope": scope, "set": {"clearance_nm": clearance_nm}
    }}});
    let mut r = rules::Rules::from_parts(
        std::sync::Arc::new(super::preset::ALL[0].clone()),
        Some(serde_json::from_value(file).unwrap()),
        Default::default(),
    );
    r.parts.insert(
        "u1".into(),
        rules::PartFacts {
            refdes: Some("U1".into()),
            footprint: Some("lib:logo".into()),
            category: Some("module".into()),
            classes: Vec::new(),
            pitch_nm: None,
        },
    );
    let rf = room::Rooms {
        inside: vec!["rf".into()],
        touching: vec!["rf".into()],
    };
    r.rooms = std::sync::Arc::new(room::Membership {
        known: true,
        by: [("b:u1".to_owned(), rf)].into(),
    });
    r
}
