//! Every setting a scoped rule can hold against every key its scope can
//! ask (ryueda 27.A, #2214).
//!
//! No count is written down. A board is checked with a rule scoped to
//! everything, to a scope, and to `not` that scope: what the last two
//! find is what the first does. A setting that ignores the scope's key
//! leaves findings out, and one that matches whatever the key says finds
//! them twice. The table says what each setting judges; [`Judged::knows`]
//! what such an object can be asked. A key nothing a setting judges can
//! answer finds nothing; where that key is a room or a pour, the scope
//! warning says so ([`ROOM_POUR`], held to the table here).

use rayon::prelude::*;
use ryueda::board::{
    drc,
    load::BoardFiles,
    room::Room,
    rules::{Honours, ROOM_POUR, RuleSet, RulesFile},
};
use ryueda::error::Code;
use ryueda::library::Loaded;
use ryueda::project::Project;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MM: i64 = 1_000_000;

/// The RP2040's fixture, with every track the search laid.
const RP2040: &str = "rp2040-searched-open";
/// The buck with a fault for each lint threshold neither board shows.
const SEEDED: &str = "seeded";

/// What a setting's rule is asked of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Judged {
    Track,
    Via,
    Pad,
    /// A net's copper on a layer, whatever draws it: a finding of it may
    /// name only the net.
    Copper,
    /// A pad's drill, which knows what its pad does.
    PadHole,
    /// A via's, which knows what its via does.
    ViaHole,
    /// A pour, its fill and its outline.
    Pour,
    /// A part's body.
    Part,
    /// A part's body with a net's copper under it, which knows both.
    Under,
    /// A part's silk, its designator's too.
    Silk,
    /// A whole net.
    Net,
}
use Judged::*;

/// Whether an object can answer a key: always, or only some do (a pad of
/// no net, a via's side, a hole in no part).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Knows {
    Yes,
    Some,
    No,
}

impl Judged {
    fn knows(self, key: &str) -> Knows {
        let copper = matches!(self, Track | Via | Pad | Pour | Copper | PadHole | ViaHole);
        let yes = |b: bool| if b { Knows::Yes } else { Knows::No };
        match key {
            "net" | "class" | "diff_pair" => match self {
                Pad | PadHole => Knows::Some,
                _ => yes(copper || matches!(self, Net | Under)),
            },
            "kind" => yes(copper || self == Silk),
            "layer" => yes(self != Net),
            "side" => match self {
                // An inner layer has no side.
                Track | Via | Pour | Copper | PadHole | ViaHole => Knows::Some,
                _ => yes(self != Net),
            },
            "part" | "footprint" | "category" | "part_class" => match self {
                Copper => Knows::Some,
                _ => yes(matches!(self, Pad | PadHole | Part | Under | Silk)),
            },
            "region" | "touching" => yes(self != Net),
            "in_pour" => yes(copper),
            "via_style" => match self {
                Copper => Knows::Some,
                _ => yes(matches!(self, Via | ViaHole)),
            },
            _ => unreachable!("a key of scopes()"),
        }
    }

    /// Whether a finding's reference names such an object.
    fn named(self, r: &str) -> bool {
        let (_, own) = r.split_once(':').unwrap_or(("", r));
        let board = [
            "track/", "via/", "pour/", "hole/", "drawing/", "room/", "keepout/",
        ];
        match self {
            Track => own.starts_with("track/"),
            Via => own.starts_with("via/") && !own.ends_with("#hole"),
            ViaHole => own.starts_with("via/") && own.ends_with("#hole"),
            PadHole => own.ends_with("#hole") && Pad.named(own.trim_end_matches("#hole")),
            Pad if own.ends_with("#hole") => false,
            Pad => own.contains('/') && !board.iter().any(|b| own.starts_with(b)),
            Part | Under | Silk => !own.contains('/'),
            Pour => own.starts_with("pour/"),
            Copper | Net => true,
        }
    }
}

// A pour's own findings aren't in the table: its fill keeps what a rule
// asks (#2216), so there are none to follow.

/// How a setting's rule meets a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// One object's rule: a finding is found by a scope or by its `not`.
    One,
    /// Either of two objects' rule: where one is in the scope and one out
    /// of it, both find the pair.
    Two,
}

enum Row {
    /// What it finds, a value a fixture breaks, what it judges
    /// and how. Other codes that come and go with the value (a pour's fill
    /// moves with the edge clearance) aren't this row's.
    Judged(Code, Value, &'static [Judged], By),
    /// No scoped rule may hold it: loading says so.
    Refused(Value),
    /// Not in this table, and why.
    Not(&'static str),
}

/// Every setting: a [`RuleSet`] field not named here doesn't build.
macro_rules! rows {
    ($($name:ident: $row:expr),* $(,)?) => {
        fn rows() -> Vec<(&'static str, Row)> {
            let RuleSet { $($name: _),* } = RuleSet::default();
            vec![$((stringify!($name), $row)),*]
        }
    };
}

/// What openings are made with and pours filled with (#2216): it follows
/// rooms, and no pour, since none is filled yet.
const OPENS: &str = "what openings are made with: live.rs tests it by room";
const FILLS: &str = "what a pour is filled with: live.rs tests it by room";
const DRAWN: &str = "what the router or a command draws with, judged by no check";

rows! {
    clearance_nm: Row::Judged(Code::DrcClearance, json!(MM), &[Track, Via, Pad], By::Two),
    track_width_nm: Row::Judged(Code::DrcTrackWidth, json!(3 * MM), &[Track], By::One),
    via: Row::Not(DRAWN),
    hole_clearance_nm: Row::Judged(Code::DrcHoleClearance, json!(3 * MM), &[Track, Via, Pad, PadHole, ViaHole], By::Two),
    edge_clearance_nm: Row::Judged(Code::DrcEdgeClearance, json!(3 * MM), &[Track, Via, Pad, PadHole, ViaHole], By::One),
    courtyard_clearance_nm: Row::Refused(json!(2 * MM)),
    pour: Row::Refused(json!({"clearance_nm": MM})),
    placement_grid_nm: Row::Refused(json!(MM)),
    pair: Row::Judged(Code::DrcPairUncoupled, json!({"uncoupled_max_nm": 1000}), &[Net], By::One),
    length: Row::Refused(json!({"max_nm": MM})),
    tune: Row::Not(DRAWN),
    layers: Row::Refused(json!({"top": {"track_width_nm": 3 * MM}})),
    impedance_tolerance_ppm: Row::Judged(Code::DrcImpedance, json!(1), &[Net], By::One),
    pi: Row::Refused(json!({})),
    fanout: Row::Refused(json!({})),
    clearance_by: Row::Judged(Code::DrcClearance, json!({"track/track": MM, "smd_pad/track": MM, "track/via": MM}),
        &[Track, Via, Pad],
        By::Two
    ),
    same_net: Row::Judged(Code::DrcSameNetSpacing, json!({"smd_pad/smd_pad": 3 * MM, "smd_pad/via": MM, "via/via": MM}),
        &[Pad, Via],
        By::Two
    ),
    via_in_pad: Row::Judged(Code::DrcViaInPad, json!("forbidden"), &[Pad], By::One),
    mask: Row::Not(OPENS),
    via_mask: Row::Not(OPENS),
    paste: Row::Not(OPENS),
    mask_sliver_min_nm: Row::Judged(Code::DrcMaskSliver, json!(2 * MM), &[Pad], By::Two),
    silk_to_mask_nm: Row::Judged(Code::SilkOverPad, json!(2 * MM), &[Silk], By::One),
    silk_to_via_nm: Row::Judged(Code::SilkOverVia, json!(3 * MM), &[Silk], By::One),
    silk_to_silk_nm: Row::Judged(Code::SilkOverlap, json!(3 * MM), &[Silk], By::Two),
    silk_to_edge_nm: Row::Judged(Code::SilkOffBoard, json!(5 * MM), &[Silk], By::One),
    silk_text: Row::Judged(Code::SilkTextSmall, json!({"height_min_nm": 5 * MM, "stroke_min_nm": MM}), &[Silk], By::One),
    designator_orientation: Row::Judged(Code::DesignatorUnreadable, json!("any"), &[Silk], By::One),
    connect: Row::Not(FILLS),
    plane_clearance_nm: Row::Not(FILLS),
    plane_neck_min_nm: Row::Judged(Code::PourNeck, json!(MM / 2), &[Pour], By::One),
    return_path: Row::Judged(Code::DrcReferenceSplit, json!("off"), &[Track], By::One),
    return_stitch_max_nm: Row::Judged(Code::DrcReferenceSplit, json!(50 * MM), &[Track], By::One),
    acute_angle_min_mdeg: Row::Judged(Code::CopperAcuteAngle, json!(170_000), &[Track], By::Two),
    copper_sliver_min_nm: Row::Judged(Code::CopperSliver, json!(MM / 2), &[Copper], By::Two),
    layer_pairs: Row::Judged(Code::DrcLayerPair, json!([["top", "in1"]]), &[Via], By::One),
    edge_clearance_by: Row::Judged(Code::DrcEdgeClearance, json!({"track": 4 * MM, "via": 4 * MM, "pad": 4 * MM, "hole": 4 * MM}),
        &[Track, Via, Pad, PadHole, ViaHole],
        By::One
    ),
    smd_to_corner_nm: Row::Judged(Code::SmdToCorner, json!(5 * MM), &[Pad], By::One),
    smd_neck: Row::Judged(Code::SmdNeck, json!({"width_max_ppm": 1000}), &[Pad], By::One),
    smd_entry: Row::Judged(Code::SmdEntry, json!({"sides": "ends", "corners": "forbid", "angle": "axis"}),
        &[Pad],
        By::One
    ),
    smd_to_plane_max_nm: Row::Judged(Code::SmdToPlane, json!(10_000), &[Pad], By::One),
    neck: Row::Not("asks nothing of a track unless its least width does; see `SEEDED_BY`"),
    component_spacing: Row::Judged(Code::DrcComponentSpacing, json!({"side_nm": 3 * MM, "end_nm": 3 * MM, "side_end_nm": 3 * MM}),
        &[Part],
        By::Two
    ),
    orientations: Row::Judged(Code::PlacementOrientation, json!([45_000]), &[Part], By::One),
    // The parts a scope takes are one group, so its `not` is another
    // group, not the rest of the findings.
    polarised_same: Row::Not("a scope makes the group it judges: rules.rs tests it"),
    sides: Row::Judged(Code::PlacementSide, json!(["bottom"]), &[Part], By::One),
    under_parts: Row::Judged(Code::DrcUnderPart, json!("allow"), &[Under], By::One),
    via_styles: Row::Judged(Code::DrcViaStyle, json!([{"id": "zz", "drill_nm": 900_000, "diameter_nm": 1_500_000}]),
        &[Via],
        By::One
    ),
    layers_allowed: Row::Judged(Code::RouteLayer, json!(["in1"]), &[Track], By::One),
    vias_max: Row::Judged(Code::RouteViaCount, json!(0), &[Net], By::One),
    corners: Row::Judged(Code::RouteCorner, json!({"style": "arc"}), &[Track], By::One),
    topology: Row::Judged(Code::RouteTopology, json!({"kind": "shortest"}), &[Net], By::One),
    stub_max_nm: Row::Judged(Code::RouteStub, json!(1), &[Net], By::One),
    exposed_max_nm: Row::Judged(Code::RouteExposed, json!(1), &[Net], By::One),
    parallel: Row::Judged(Code::RouteParallel, json!([{"gap_nm": 3 * MM, "length_max_nm": 1000}]), &[Net], By::Two),
    via_stub_max_nm: Row::Judged(Code::ViaStub, json!(1), &[Via], By::One),
    creepage_nm: Row::Judged(Code::DrcCreepage, json!(2 * MM), &[Copper], By::Two),
    layer_clearance_nm: Row::Judged(Code::DrcLayerClearance, json!(2 * MM), &[Copper], By::Two),
    routing_priority: Row::Not(DRAWN),
    // Its findings are those of the board's `testpoint` ([`beside`]).
    testpoint_pads: Row::Judged(Code::TestpointStyle, json!({"any": [{"kind": "smd_pad"}, {"kind": "via"}]}), &[Pad, Via], By::One),
    testpoint: Row::Judged(Code::TestpointStyle, json!({"size_min_nm": 9 * MM}), &[Pad], By::One),
    testpoint_required: Row::Judged(Code::TestpointMissing, json!("one"), &[Net], By::One),
    testpoint_max: Row::Judged(Code::TestpointExtra, json!(0), &[Net], By::One),
}

/// A narrow scope by each key.
fn scopes() -> Vec<(&'static str, Value)> {
    vec![
        ("net", json!({"net": "*GND*"})),
        ("class", json!({"class": "power"})),
        ("diff_pair", json!({"diff_pair": "*USB*"})),
        ("layer", json!({"layer": ["top"]})),
        ("side", json!({"side": "top"})),
        ("kind", json!({"kind": "track"})),
        ("part", json!({"part": "C*"})),
        ("footprint", json!({"footprint": "*0*"})),
        ("category", json!({"category": "capacitor"})),
        ("part_class", json!({"part_class": "caps"})),
        ("region", json!({"region": "left"})),
        ("touching", json!({"touching": "left"})),
        ("in_pour", json!({"in_pour": true})),
        ("via_style", json!({"via_style": "std"})),
    ]
}

/// The settings that ignore a key today: none. A cell broken, or one here
/// that is fixed, fails the test until this says so.
const IGNORED_TODAY: &[(&str, &[&str])] = &[];

struct Fixture {
    /// Where its files are, while it is checked.
    _dir: tempfile::TempDir,
    project: Project,
    board: BoardFiles,
    rules: Value,
}

fn loaded<T>(item: T) -> Loaded<T> {
    Loaded {
        item: Ok(item),
        faults: Vec::new(),
    }
}

const BUCK: &str = "boards/mi637mewmf";

/// [`SEEDED`]'s faults, in its files: every part 50 um off the grid; a
/// keepout on parts in each 0805, near the next one; pin 1 and the cathode
/// marked a little way off; a track into its pads aslant; and the 5 V rail
/// on one thin track.
fn seed(dir: &Path) {
    let edit = |path: PathBuf, f: &dyn Fn(&mut Value)| {
        let mut v = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        f(&mut v);
        std::fs::write(path, v.to_string()).unwrap();
    };
    let all = |of: &str| -> Vec<PathBuf> {
        (std::fs::read_dir(dir.join(BUCK).join(of)).unwrap())
            .map(|e| e.unwrap().path())
            .collect()
    };
    for path in all("placements") {
        edit(path, &|v| {
            v["at"][0] = json!(v["at"][0].as_i64().unwrap() + 50_000)
        });
    }
    let footprint = |n: &str| dir.join(format!("library/footprints/{n}.json"));
    edit(footprint("c_0805"), &|v| {
        let d = 100_000;
        v["keepouts"] = json!({"k": {"polygon": [[-d, -d], [d, -d], [d, d], [-d, d]],
            "keeps": ["placements"], "layers": ["copper.top"]}});
    });
    for (n, x, y) in [
        ("d_sma", -3_400_000, 0),
        ("hsop8_ep", -3_600_000, 1_905_000),
    ] {
        edit(footprint(n), &|v| {
            v["graphics"]["mark"] = json!({"type": "line", "layer": "silk.top",
                "start": [x, y - 200_000], "end": [x, y + 200_000], "width_nm": 120_000});
        });
    }
    for path in all("tracks") {
        edit(path, &|v| {
            if v["net"] == "n_r7_1" {
                v["points"][1][1] = json!(v["points"][1][1].as_i64().unwrap() + 100_000);
            }
        });
    }
    for path in all("pours") {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        if v["net"] == "rail:v5v" {
            std::fs::remove_file(path).unwrap();
        }
    }
    let track = json!({"format": 1, "kind": "ryueda.track", "layer": "top", "net": "rail:v5v",
        "points": [[5_350_000, 10_650_000], [6_365_000, 9_635_000], [11_400_000, 9_635_000]], "width_nm": 250_000});
    let path = dir.join(BUCK).join("tracks/thin.json");
    std::fs::write(path, track.to_string()).unwrap();
}

/// A committed board, with room `left` over its left half. The RP2040's
/// is given what it has none of: a second net's pour across half of its
/// ground plane, which tracks then cross with capacitors near, and
/// designators that read upside down.
fn fixture(name: &str) -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    copy(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/cli-fixtures")
            .join(if name == SEEDED { "buck-board" } else { name }),
        temp.path(),
    );
    let dir = temp.path().join("board");
    if name == SEEDED {
        seed(&dir);
    }
    if name == RP2040 {
        let board = dir.join("boards/vdosv2vn6l");
        let edges: Vec<Value> = [[26, 0], [26, 22], [0, 22], [0, 0]]
            .iter()
            .map(|[x, y]| json!({"type": "line", "to": [x * MM, y * MM]}))
            .collect();
        let pour = json!({"format": 1, "kind": "ryueda.pour", "layer": "in1", "net": "rail:v3v3",
            "priority": 5, "contour": {"start": [0, 0], "edges": edges}});
        std::fs::write(board.join("pours/half.json"), pour.to_string()).unwrap();
        for e in std::fs::read_dir(board.join("placements")).unwrap() {
            let path = e.unwrap().path();
            let mut v: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            v["fields"]["reference"] = json!({"rotation_mdeg": 180_000});
            std::fs::write(&path, v.to_string()).unwrap();
        }
    }
    let mut project = Project::load(&dir).unwrap();
    if name == SEEDED {
        // Its parts, off the grid, are an import's.
        let written: serde_json::Map<String, Value> =
            (std::fs::read_dir(dir.join(BUCK).join("placements")).unwrap())
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .map(|n| (format!("{BUCK}/placements/{n}"), json!("")))
                .collect();
        let record = json!({"source": "kicad", "files": {}, "options": {"layout": "keep"},
            "ryueda": "0", "written": written});
        project.imports.insert(
            ryueda::id::Id::parse("x", "import").unwrap(),
            loaded(serde_json::from_value(record).unwrap()),
        );
    }
    let mut board = project.boards.values().next().unwrap().clone();
    let outline = serde_json::to_value(&board.board.item.as_ref().unwrap().outline).unwrap();
    let xs: Vec<i64> = outline["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["to"][0].as_i64().unwrap())
        .collect();
    let (a, b) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
    let (x0, x1, y0, y1) = (a - 5 * MM, (a + b) / 2, -200 * MM, 200 * MM);
    let edges: Vec<Value> = [[x1, y0], [x1, y1], [x0, y1], [x0, y0]]
        .iter()
        .map(|to| json!({"type": "line", "to": to}))
        .collect();
    let room: Room = serde_json::from_value(json!({
        "parts": {"part": "none"},
        "contour": {"start": [x0, y0], "edges": edges},
    }))
    .unwrap();
    board
        .rooms
        .insert(ryueda::id::Id::parse("left", "room").unwrap(), loaded(room));
    let file = dir.join(format!("boards/{}/rules.json", board.id));
    let mut rules: Value =
        std::fs::read_to_string(file).map_or(json!({}), |t| serde_json::from_str(&t).unwrap());
    let r = rules.as_object_mut().unwrap();
    r.remove("format");
    r.remove("kind");
    rules["part_classes"] = json!({"caps": {"part": "C*"}});
    if name == SEEDED {
        rules["defaults"] = json!({
            "smd_entry": {"sides": "any", "corners": "allow", "angle": "any"},
            "pi": {"sources": ["C1/1"], "loads": ["U1/2=0.8A"]},
        });
    }
    rules["defaults"]["via_styles"] =
        json!([{"id": "std", "drill_nm": 300_000, "diameter_nm": 600_000}]);
    assert!(
        !project.faults().iter().any(|f| f.is_error()),
        "{name}: {:?}",
        project.faults()
    );
    Fixture {
        _dir: temp,
        project,
        board,
        rules,
    }
}

/// A finding by its code and references.
type Said = BTreeSet<(String, Vec<String>)>;

impl Fixture {
    /// What it finds under a rule, and with settings of the board's own.
    fn said(&self, scoped: Option<(&Value, &Value)>, beside: &Value) -> Said {
        let mut r = self.rules.clone();
        for (k, v) in beside.as_object().into_iter().flatten() {
            r["defaults"][k] = v.clone();
        }
        if let Some((scope, set)) = scoped {
            r["scoped"] = json!({"p": {"priority": 9, "scope": scope, "set": set}});
        }
        let file: RulesFile = serde_json::from_value(r).unwrap();
        let mut b = self.board.clone();
        b.rules = Some(loaded(file));
        let c = drc::check(&self.project, &b).unwrap();
        assert!(c.truncated.is_empty(), "{:?}", c.truncated);
        c.findings
            .into_iter()
            .map(|f| (format!("{:?}", f.code), f.refs))
            .collect()
    }
}

/// What is wrong with one setting under one key, if anything.
fn wrong(
    all: &Said,
    on: &Said,
    off: &Said,
    key: &str,
    judged: &[Judged],
    by: By,
) -> Option<String> {
    let both: Said = on.union(off).cloned().collect();
    if judged.iter().all(|j| j.knows(key) == Knows::No) {
        // Nothing to find.
        return (!on.is_empty()).then(|| format!("{} found where nothing knows {key}", on.len()));
    }
    // Every finding naming an object that surely knows the key.
    let missed = all
        .iter()
        .filter(|f| {
            f.1.iter().any(|r| {
                judged
                    .iter()
                    .any(|j| j.named(r) && j.knows(key) == Knows::Yes)
            })
        })
        .filter(|f| !both.contains(*f))
        .count();
    let more = both.difference(all).count();
    let twice = if by == By::One {
        on.intersection(off).count()
    } else {
        0
    };
    (missed + more + twice > 0).then(|| {
        format!(
            "of {} found, {missed} missed, {more} more, {twice} twice",
            all.len()
        )
    })
}

/// A setting, how many findings it had, the objects it judges that none
/// of them names, and each key it doesn't follow with what went wrong.
type Got = (
    &'static str,
    usize,
    Vec<Judged>,
    Vec<(&'static str, String)>,
);

/// Each setting follows each key its objects can answer, but those
/// [`IGNORED_TODAY`].
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: some 1,700 checks of two boards"
)]
fn every_setting_follows_every_scope_its_objects_know() {
    let boards = ["buck-board", RP2040].map(fixture);
    let base = boards.each_ref().map(|f| f.said(None, &Value::Null));
    let everything = json!({"everything": true});
    let table = rows();
    let got: Vec<Got> = table
        .par_iter()
        .filter_map(|(name, row)| {
            let Row::Judged(code, value, judged, by) = row else {
                return None;
            };
            let mut set = json!({ *name: value });
            // Not for the one that asks for test points: every net has them.
            if ["testpoint", "testpoint_max"].contains(name) {
                set["testpoint_pads"] = json!({"kind": "smd_pad"});
            }
            let beside = match *name {
                "testpoint_pads" => json!({"testpoint": {"size_min_nm": 9 * MM}}),
                _ => Value::Null,
            };
            // A chain's stubs are looked for on a chain.
            if *name == "stub_max_nm" {
                set["topology"] = json!({"kind": "daisy_chain"});
            }
            let mut bad: Vec<(&str, String)> = Vec::new();
            let mut found = 0;
            let mut unnamed = judged.to_vec();
            for (f, base) in boards.iter().zip(&base) {
                let own = beside.is_object().then(|| f.said(None, &beside));
                let base = own.as_ref().unwrap_or(base);
                // The RP2040's larger board only for what the buck's
                // doesn't show.
                if unnamed.is_empty() {
                    break;
                }
                let new = |scope: &Value| -> Said {
                    f.said(Some((scope, &set)), &beside)
                        .symmetric_difference(base)
                        .filter(|f| f.0 == format!("{code:?}"))
                        .filter(|f| {
                            judged.contains(&Pour) || !f.1.iter().any(|r| r.contains(":pour/"))
                        })
                        .filter(|f| f.1.iter().any(|r| judged.iter().any(|j| j.named(r))))
                        .cloned()
                        .collect()
                };
                let all = new(&everything);
                found += all.len();
                unnamed.retain(|j| !all.iter().any(|f| f.1.iter().any(|r| j.named(r))));
                if all.is_empty() {
                    continue;
                }
                for (key, scope) in scopes() {
                    let (on, off) = (new(&scope), new(&json!({"not": scope})));
                    if let Some(w) = wrong(&all, &on, &off, key, judged, *by)
                        && !bad.iter().any(|(k, _)| *k == key)
                    {
                        bad.push((key, w));
                    }
                }
            }
            Some((*name, found, unnamed, bad))
        })
        .collect();
    let mut faults = Vec::new();
    for (name, found, unnamed, bad) in &got {
        if *found == 0 {
            faults.push(format!(
                "{name} finds nothing on any board: it shows nothing"
            ));
        } else if !unnamed.is_empty() {
            faults.push(format!("{name}: no finding names a {unnamed:?}"));
        }
        let known = IGNORED_TODAY
            .iter()
            .find(|(n, _)| n == name)
            .map_or(&[][..], |(_, k)| k);
        for (key, w) in bad.iter().filter(|(k, _)| !known.contains(k)) {
            faults.push(format!("{name} by {key}: {w}"));
        }
        for key in known.iter().filter(|k| !bad.iter().any(|(b, _)| b == *k)) {
            faults.push(format!("{name} follows {key}: take it off IGNORED_TODAY"));
        }
    }
    if !faults.is_empty() {
        for (name, _, _, bad) in got.iter().filter(|g| !g.3.is_empty()) {
            let keys: Vec<&str> = bad.iter().map(|b| b.0).collect();
            println!("(\"{name}\", &{keys:?}),");
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The scope warning's table says of each setting what it judges can
/// answer: a room or a pour is followed where something it judges is in
/// one, but openings and a pour's fill are made before anything is in a
/// pour (#2216); and what no check judges is shown neither way.
#[test]
fn the_scope_warnings_rows_are_what_each_setting_judges() {
    // Those whose value a pour's fill is made with, too.
    let fills = [
        "edge_clearance_nm",
        "edge_clearance_by",
        "clearance_nm",
        "clearance_by",
        "connect",
        "plane_clearance_nm",
    ];
    let mut wrong = Vec::new();
    for (name, row) in rows() {
        let said = ROOM_POUR.iter().find(|(k, ..)| *k == name);
        let want = |key: &str| match &row {
            Row::Refused(_) => None,
            _ if fills.contains(&name) => Some(match key {
                "region" => Honours::Yes,
                _ => Honours::InPart,
            }),
            Row::Judged(_, _, judged, _) if judged.iter().any(|j| j.knows(key) != Knows::No) => {
                Some(Honours::Yes)
            }
            Row::Judged(..) => Some(Honours::Never),
            Row::Not(DRAWN) => Some(Honours::Unshown),
            // Each track is asked, with the rooms and pours it is in.
            Row::Not(_) if name == "neck" => Some(Honours::Yes),
            // The openings; and `polarised_same`, tested in rules.rs: parts,
            // in rooms and in no pour.
            Row::Not(_) => Some(match key {
                "region" => Honours::Yes,
                _ => Honours::Never,
            }),
        };
        let (room, pour) = (want("region"), want("in_pour"));
        if (room, pour) != (said.map(|s| s.1), said.map(|s| s.2)) {
            wrong.push(format!("{name}: {said:?}, not {room:?} and {pour:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A class's edge clearance is its holes' too, with no scoped rule, both
/// when it asks for more than the board and when it asks for less.
#[test]
fn a_classs_edge_clearance_is_its_holes_too() {
    let mut f = fixture("buck-board");
    let mut found = |rules: Value| {
        f.rules = rules;
        let said = f.said(None, &Value::Null);
        let edge = said.iter().filter(|x| x.0 == "DrcEdgeClearance");
        let (holes, copper): (Vec<_>, Vec<_>) = edge.partition(|x| x.1[0].ends_with("#hole"));
        (copper.len(), holes.len())
    };
    let power = |nm: i64| json!({"power": {"edge_clearance_nm": nm}});
    assert_eq!(found(json!({"classes": {"power": {}}})), (0, 0));
    // More than the board: each pad and via too near, and its hole.
    assert_eq!(found(json!({"classes": power(3 * MM)})), (23, 13));
    // Less than the board: only what is of no class is still too near.
    let less = json!({"defaults": {"edge_clearance_nm": 3 * MM}, "classes": power(MM / 2)});
    assert_eq!(found(less), (2, 1));
}

/// A setting no scoped rule may hold is refused when the file loads, and
/// what the table leaves out says why.
#[test]
fn a_setting_that_cant_be_scoped_is_refused() {
    for (name, row) in rows() {
        match row {
            Row::Refused(value) => {
                let d = tempfile::tempdir().unwrap();
                let from = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/data/cli-fixtures/buck-board");
                copy(&from, d.path());
                let p = Project::load(&d.path().join("board")).unwrap();
                let id = p.boards.keys().next().unwrap().clone();
                let set = json!({ name: value });
                let file = json!({"format": 3, "kind": "ryueda.board-rules", "scoped":
                    {"p": {"priority": 1, "scope": {"everything": true}, "set": set}}});
                std::fs::write(
                    d.path().join(format!("board/boards/{id}/rules.json")),
                    file.to_string(),
                )
                .unwrap();
                let p = Project::load(&d.path().join("board")).unwrap();
                let at = format!("/scoped/p/set/{name}");
                assert!(
                    p.faults()
                        .iter()
                        .any(|f| f.is_error() && format!("{f:?}").contains(&at)),
                    "{name}: {:?}",
                    p.faults()
                );
            }
            Row::Not(why) => assert!(!why.is_empty(), "{name}"),
            Row::Judged(..) => {}
        }
    }
}

fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

/// Every board rule's explanation says what it judges (ryueda 16.I), which
/// is what a scope on it may ask.
#[test]
fn every_explanation_says_what_its_rule_judges() {
    use ryueda::board::lint;
    let f = fixture("buck-board");
    let lints = lint::prefs(&f.project, &f.board);
    let mut whole = 0;
    for r in &lint::RULES {
        let v = lint::cmd::explain(&f.board, &lints, r.code(), None).unwrap();
        let by: Vec<&str> = (v["judged_by"].as_array().unwrap().iter())
            .map(|x| x.as_str().unwrap())
            .collect();
        assert!(!by.is_empty(), "{v}");
        assert_eq!(by == ["board"], r.of.is_empty(), "{v}");
        whole += usize::from(r.of.is_empty());
    }
    assert!(whole > 0 && whole < lint::RULES.len());
}

/// Board lint's scoped thresholds (ryueda 16.I): each threshold a scope may
/// set, at its ends and a unit either side of what its rule measured,
/// under every scope its subject can answer and that scope's `not`. What
/// is found is what the threshold set for the whole board finds of the
/// subjects in the scope, and the default of the rest, by the scope's own
/// answer of what each finding is about. Each threshold must split some
/// board's findings, or be named here.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: thousands of checks")]
fn every_lint_threshold_follows_its_scope() {
    use ryueda::board::lint::{self, scoped};
    use ryueda::query::Query;
    let boards = ["buck-board", RP2040, SEEDED].map(fixture);
    // What only the seeded board shows.
    const BY_SEED: [&str; 6] = [
        "pcb_off_grid.imported",
        "pcb_access_blocked.clear_nm",
        "pcb_offaxis_entry.off_max_mdeg",
        "pcb_width_for_current.rise_c",
        "pcb_width_for_current.margin_per_mille",
        "pcb_polarity_mark_missing.reach_nm",
    ];
    type Found = std::collections::BTreeMap<(String, Vec<String>), (i64, bool)>;
    // Lint's settings move no shape, so each board's are built once, and
    // only the lint rules run.
    let shapes: Vec<_> = (boards.iter())
        .map(|f| {
            let s = ryueda::board::shapes::build(&f.project, &f.board).unwrap();
            let conn = ryueda::board::connect::connect(f.board.id.as_ref(), &s);
            (Arc::new(s), Arc::new(conn))
        })
        .collect();
    // Which find what they do in a whole check.
    for (f, (s, conn)) in boards.iter().zip(&shapes) {
        let whole = drc::check_shapes(&f.project, &f.board, s.clone()).unwrap();
        let alone = drc::check_lint(&f.project, &f.board, s.clone(), conn.clone()).unwrap();
        assert!(!whole.lint.is_empty() && whole.lint == alone.lint);
    }
    // A rule's findings under `prefs`, for each of `qs` whether it holds
    // each one's subject: one check, however many are asked.
    let judge = |n: usize, prefs: &Value, code: &str, qs: &[Query]| -> Vec<Found> {
        let f = &boards[n];
        let mut b = f.board.clone();
        b.rules = Some(loaded(serde_json::from_value(f.rules.clone()).unwrap()));
        b.lint = Some(loaded(serde_json::from_value(prefs.clone()).unwrap()));
        let (s, conn) = shapes[n].clone();
        let c = drc::check_lint(&f.project, &b, s, conn).unwrap();
        let id = b.id.to_string();
        let of = scoped::Subjects::new(&c.rules, &c.shapes, &id);
        // A fill's necks are found only when lint is asked.
        let whole = (code == "pcb_plane_fragmented")
            .then(|| lint::lint(&c, &lint::prefs(&f.project, &b), &lint::Regions::of(&c)).findings);
        let found: Vec<&drc::Finding> = match &whole {
            Some(all) => all.iter().collect(),
            None => c.lint.iter().map(|x| &**x).collect(),
        };
        let found: Vec<_> = (found.into_iter())
            .filter(|x| lint::name(x.code) == code)
            .collect();
        qs.iter()
            .map(|q| {
                (found.iter())
                    .map(|x| {
                        let held = of.of(x, |s| q.matches(s));
                        let held = held.unwrap_or_else(|| panic!("{code}: {x:?} is about nothing"));
                        let m = x.details["measured"].as_i64().unwrap();
                        ((x.id.clone(), x.refs.clone()), (m, held))
                    })
                    .collect()
            })
            .collect()
    };
    // Every scope and its `not`, then everything.
    let asked: Vec<(&str, Value)> = (scopes().into_iter())
        .flat_map(|(key, q)| [(key, q.clone()), (key, json!({"not": q}))])
        .collect();
    let mut queries: Vec<Query> = (asked.iter())
        .map(|(_, q)| serde_json::from_value(q.clone()).unwrap())
        .collect();
    queries.push(Query::Everything(true));
    let everything = asked.len();
    let mut table: Vec<(&lint::BoardRule, &lint::Param)> = Vec::new();
    for r in &lint::RULES {
        table.extend((r.params.iter().filter(|p| scoped::scopable(r, p))).map(|p| (r, p)));
    }
    let got: Vec<(String, bool, Vec<String>)> = table
        .par_iter()
        .map(|(r, p)| {
            let (code, name) = (r.code(), format!("{}.{}", r.code(), p.name));
            // Whether some scope moved it and some other left it, or one
            // parted it.
            let (mut moved, mut left, mut bad) = (false, false, Vec::new());
            let seeded = BY_SEED.contains(&name.as_str());
            for n in if seeded { 2..3 } else { 0..2 } {
                let set = |v: i64| json!({"params": {code: {p.name: v}}});
                // `in_pour` and `via_style` are worked out only where a
                // rule or a preference asks: this one does, at a price
                // that is judged apart from what is found.
                let asks = |mut prefs: Value| {
                    for (k, q) in [json!({"in_pour": true}), json!({"via_style": "std"})]
                        .into_iter()
                        .enumerate()
                    {
                        prefs["scoped"][format!("ask{k}")] =
                            json!({"priority": 90 + k, "rule": code, "scope": q, "weight": 1});
                    }
                    prefs
                };
                let base = judge(n, &asks(json!({})), code, &queries);
                let low = judge(n, &asks(set(p.min)), code, &queries);
                let mut tried = vec![p.min, p.max];
                let mut seen: Vec<i64> = [&base, &low]
                    .iter()
                    .flat_map(|e| e[everything].values().map(|x| x.0))
                    .collect();
                seen.sort_unstable();
                if let Some(m) = seen.get(seen.len() / 2) {
                    tried.extend([m - 1, *m, m + 1]);
                }
                // What it measures is how many necks, not how wide.
                if p.name == "neck_min_nm" {
                    tried.extend([MM * 3 / 2, 3 * MM]);
                }
                tried.retain(|v| (p.min..=p.max).contains(v));
                tried.sort_unstable();
                tried.dedup();
                for v in tried {
                    let all = judge(n, &asks(set(v)), code, &queries);
                    for (k, (key, q)) in asked.iter().enumerate() {
                        let one = json!({"scoped": {"s": {"priority": 1, "rule": code, "scope": q,
                                                          "params": {p.name: v}}}});
                        let prefs: lint::Prefs = serde_json::from_value(one.clone()).unwrap();
                        if !prefs.check("lint.json").is_empty() {
                            continue;
                        }
                        let (all, plain) = (&all[k], &base[k]);
                        let is = &judge(n, &one, code, &queries[k..=k])[0];
                        let mut want: Found = (all.iter().filter(|x| x.1.1))
                            .chain(plain.iter().filter(|x| !x.1.1))
                            .map(|(k, x)| (k.clone(), *x))
                            .collect();
                        // Pours of one outline on two layers are said once
                        // while they have one pitch; a scope that parts
                        // them has each said by its own.
                        if name == "pcb_stitching_sparse.pitch_nm" {
                            for (id, x) in is {
                                let from = if x.1 { all } else { plain };
                                if from.values().any(|y| y.0 == x.0) {
                                    want.entry(id.clone()).or_insert(*x);
                                }
                            }
                        }
                        if all != plain {
                            moved |= is != plain;
                            left |= is != all;
                        }
                        if *is != want && bad.len() < 3 {
                            bad.push(format!(
                                "{name} = {v} by {key} {q}: {} found, not {}: {:?}",
                                is.len(),
                                want.len(),
                                (is.iter().filter(|x| want.get(x.0) != Some(x.1)))
                                    .chain(want.iter().filter(|x| is.get(x.0) != Some(x.1)))
                                    .take(3)
                                    .collect::<Vec<_>>()
                            ));
                        }
                    }
                }
            }
            (name, moved && left, bad)
        })
        .collect();
    let bad: Vec<&String> = got.iter().flat_map(|g| &g.2).collect();
    assert!(bad.is_empty(), "{bad:#?}");
    let unshown: Vec<&str> = (got.iter().filter(|g| !g.1))
        .map(|g| g.0.as_str())
        .collect();
    assert_eq!(
        unshown,
        Vec::<&str>::new(),
        "no scope moves it on any board"
    );
}

/// Board lint's prices by scope (ryueda 16.I Task 4): every rule at weight
/// 5, nothing where its subject is on the top, an error of room `left`.
/// Each finding costs what the scopes that hold its subject say, the score
/// and each region's are their sums, and a write's sums say the same as
/// `board lint` wherever a fill's necks aren't counted. Two boards share
/// the project's preferences, and each one's own come first.
#[test]
fn a_findings_price_follows_its_scope() {
    use ryueda::board::lint::{self, Layer, scoped};
    use ryueda::query::Query;
    let mut f = fixture("buck-board");
    let id = f.board.id.to_string();
    let weights: Value = (lint::RULES.iter().map(|r| (r.code().to_owned(), json!(5))))
        .collect::<serde_json::Map<_, _>>()
        .into();
    let mut prefs = json!({"weights": weights, "scoped": {}});
    let scopes = [json!({"side": "top"}), json!({"region": "left"})];
    for (n, r) in lint::RULES.iter().enumerate() {
        for (k, set) in [json!({"weight": 0}), json!({"severity": "error"})]
            .iter()
            .enumerate()
        {
            let mut one = json!({"priority": 2 * n + k + 1, "rule": r.code(), "scope": scopes[k]});
            one.as_object_mut()
                .unwrap()
                .extend(set.as_object().unwrap().clone());
            let alone: lint::Prefs = serde_json::from_value(json!({"scoped": {"s": one}})).unwrap();
            if alone.check("lint.json").is_empty() {
                prefs["scoped"][format!("s{n}-{k}")] = one;
            }
        }
    }
    f.board.lint = Some(loaded(serde_json::from_value(prefs.clone()).unwrap()));
    let c = drc::check(&f.project, &f.board).unwrap();
    let lints = lint::prefs(&f.project, &f.board);
    let regions = lint::Regions::of(&c);
    let l = lint::lint(&c, &lints, &regions);
    let of = scoped::Subjects::new(&c.rules, &c.shapes, &id);
    let holds = |code: &str, k: usize, x: &drc::Finding| {
        let n = lint::RULES.iter().position(|r| r.code() == code).unwrap();
        let q: Query = serde_json::from_value(scopes[k].clone()).unwrap();
        prefs["scoped"].get(format!("s{n}-{k}")).is_some()
            && of.of(x, |s| q.matches(s)).unwrap_or(false)
    };
    let mut kinds = BTreeSet::new();
    for x in &l.findings {
        let code = lint::name(x.code);
        let (free, error) = (holds(&code, 0, x), holds(&code, 1, x));
        let units = x.details["units"].as_i64().unwrap_or(1);
        assert_eq!(
            x.details["points"],
            json!(if free { 0 } else { 5 * units }),
            "{x:?}"
        );
        assert_eq!(x.severity == ryueda::fault::Severity::Error, error, "{x:?}");
        kinds.insert((free, error));
    }
    assert!(kinds.len() >= 3, "too few prices to tell apart: {kinds:?}");
    let points = |x: &drc::Finding| x.details["points"].as_i64().unwrap();
    assert_eq!(l.score.points, l.findings.iter().map(points).sum::<i64>());
    let (errors, _) = l.counts();
    assert_eq!(
        errors,
        l.findings
            .iter()
            .filter(|x| holds(&lint::name(x.code), 1, x))
            .count()
    );
    for r in &regions.regions {
        let own = l.clone().in_region(r, &c, &regions);
        assert_eq!(
            own.score.points,
            own.findings.iter().map(points).sum::<i64>(),
            "{}",
            r.id
        );
    }
    let sums = lint::Sums::of(&c, &lints);
    let plain = |all: Vec<drc::Finding>| -> std::collections::BTreeMap<String, String> {
        (all.into_iter())
            .filter(|x| x.code != Code::PcbPlaneFragmented)
            .map(|x| (x.id.clone(), format!("{x:?}")))
            .collect()
    };
    assert_eq!(plain(sums.findings()), plain(l.findings.clone()));
    // Weights and severities rebuild nothing: what was found is the same.
    f.board.lint = None;
    let bare = drc::check(&f.project, &f.board).unwrap();
    let ids = |c: &drc::BoardCheck| c.lint.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&bare), ids(&c));

    // The project's, under two boards: one says nothing, one its own.
    f.project.lint_board =
        serde_json::from_value(json!({"weights": {"pcb_decap_far": 7}})).unwrap();
    let mut other = f.board.clone();
    other.lint = Some(loaded(
        serde_json::from_value(json!({"weights": {"pcb_decap_far": 2}})).unwrap(),
    ));
    for (b, weight, layer) in [(&f.board, 7, Layer::Project), (&other, 2, Layer::Board)] {
        let lints = lint::prefs(&f.project, b);
        let offers = lints.weight("pcb_decap_far");
        assert_eq!(
            (offers.whole().value, &offers.whole().source),
            (weight, &scoped::Source::Of(layer))
        );
        let l = lint::lint(&bare, &lints, &regions);
        let far = l.findings.iter().filter(|x| x.code == Code::PcbDecapFar);
        for x in far {
            assert_eq!(points(x), weight * x.details["units"].as_i64().unwrap());
        }
    }
}

/// A kind's rule set field, by its key: the key itself, or the setting
/// it is a part of, with its unit.
fn field(key: &str) -> Option<&'static str> {
    let head = key.split('.').next().unwrap_or(key);
    rows().into_iter().map(|(n, _)| n).find(|n| {
        *n == head
            || ["_nm", "_mdeg", "_ppm"]
                .iter()
                .any(|u| n.strip_suffix(u) == Some(head))
    })
}

/// Kinds judged by no scoped rule of [`rows`]: what breaks each, laid over
/// a board's rules, and what it then finds (ryueda 16.J).
fn seeds() -> Vec<(&'static str, Value, Code)> {
    let d = |v: Value| json!({ "defaults": v });
    vec![
        (
            "clearance",
            d(json!({"clearance_nm": MM})),
            Code::DrcClearance,
        ),
        (
            "mask.expansion",
            d(json!({"mask": {"expansion_nm": MM / 2}})),
            Code::DrcMaskSliver,
        ),
        (
            "paste.margin",
            d(json!({"paste": {"margin_nm": MM}})),
            Code::DrcPasteOffPad,
        ),
        (
            "paste.ratio",
            d(json!({"paste": {"ratio_ppm": 400_000}})),
            Code::DrcPasteOffPad,
        ),
        (
            "courtyard_clearance",
            d(json!({"courtyard_clearance_nm": 3 * MM})),
            Code::DrcCourtyardOverlap,
        ),
        (
            "pair.skew_max",
            d(json!({"pair": {"skew_max_nm": 1}})),
            Code::DrcPairSkew,
        ),
    ]
}

/// Judged kinds a test of their own seeds, with the file it is in.
const SEEDED_BY: &[(&str, &str, &str)] = &[
    (
        "length.vias_match",
        "src/board/length.rs",
        "a_groups_nets_have_the_same_vias",
    ),
    (
        "neck",
        "src/board/drc.rs",
        "a_neck_is_judged_by_its_width_and_its_length",
    ),
    (
        "layer.track_width",
        "src/board/drc.rs",
        "a_layers_width_and_a_pairs_width_are_judged",
    ),
    (
        "pair.width",
        "src/board/drc.rs",
        "a_layers_width_and_a_pairs_width_are_judged",
    ),
    (
        "layer.pair.width",
        "src/board/drc.rs",
        "a_layers_width_and_a_pairs_width_are_judged",
    ),
    (
        "paste.none",
        "src/board/drc.rs",
        "paste_across_an_open_jumpers_gap_is_forbidden",
    ),
    (
        "connect.style",
        "src/board/pour.rs",
        "an_empty_fill_and_a_starved_pad_are_warnings",
    ),
    (
        "connect.spokes",
        "src/board/pour.rs",
        "a_starved_thermal_wants_wanted_spokes",
    ),
    (
        "connect.spoke",
        "src/board/pour.rs",
        "an_empty_fill_and_a_starved_pad_are_warnings",
    ),
    (
        "connect.gap",
        "src/board/pour.rs",
        "an_empty_fill_and_a_starved_pad_are_warnings",
    ),
    (
        "plane_clearance",
        "src/board/rules.rs",
        "a_plane_clears_vias_by_its_rule",
    ),
    (
        "pair.neck",
        "src/board/rulecmd.rs",
        "pair_neck_and_phase_apply",
    ),
    (
        "pair.phase_max",
        "src/board/length.rs",
        "a_pair_out_of_phase_mid_route_but_matched_at_its_ends_is_drc_pair_phase",
    ),
    (
        "match_groups",
        "src/board/length.rs",
        "a_match_group_spans_classes",
    ),
    (
        "length.delay_match",
        "src/board/length.rs",
        "a_net_over_its_delay_is_drc_delay",
    ),
    (
        "polarised_same",
        "src/board/place.rs",
        "polarised_parts_of_a_class_share_one_rotation",
    ),
    (
        "antennae",
        "tests/cli.rs",
        "a_stub_left_by_a_deleted_via_is_an_antenna",
    ),
    (
        "rooms",
        "src/board/room.rs",
        "a_rooms_part_outside_it_and_a_foreign_part_inside_are_errors",
    ),
    (
        "keepout_height",
        "tests/cli.rs",
        "a_height_keepout_judges_parts_by_their_footprints_height",
    ),
    (
        "channel.overshoot_max",
        "src/si/run.rs",
        "each_limit_is_its_finding_at_its_edge",
    ),
    (
        "channel.undershoot_max",
        "src/si/run.rs",
        "each_limit_is_its_finding_at_its_edge",
    ),
    (
        "channel.top_min",
        "src/si/run.rs",
        "each_limit_is_its_finding_at_its_edge",
    ),
    (
        "channel.base_max",
        "src/si/run.rs",
        "each_limit_is_its_finding_at_its_edge",
    ),
    (
        "channel.flight_max",
        "src/si/run.rs",
        "each_limit_is_its_finding_at_its_edge",
    ),
    (
        "channel.slope_min",
        "src/si/run.rs",
        "each_limit_is_its_finding_at_its_edge",
    ),
    (
        "length.max",
        "src/board/length.rs",
        "under_min_and_over_max",
    ),
    (
        "length.min",
        "src/board/length.rs",
        "under_min_and_over_max",
    ),
    (
        "length.match",
        "src/board/length.rs",
        "a_class_matched_to_a_millimetre",
    ),
    (
        "length.delay_max",
        "src/board/length.rs",
        "a_net_over_its_delay_is_drc_delay",
    ),
    (
        "length.delay_min",
        "src/board/length.rs",
        "a_net_over_its_delay_is_drc_delay",
    ),
    (
        "pair.gap",
        "src/board/pairs.rs",
        "a_gap_off_its_rule_by_more_than_the_grid_is_a_finding",
    ),
    (
        "layer.pair.gap",
        "src/board/pairs.rs",
        "a_layers_own_gap_is_judged_on_that_layer",
    ),
];

/// Every kind the catalogue says a check judges names the code it is
/// judged by, and a seeded board where breaking it is found (design 1360,
/// #1577): by [`every_setting_follows_every_scope_its_objects_know`]'s
/// table, by [`seeds`] here, or by a test of its own.
#[test]
fn every_kind_has_a_drc_code_and_a_seeded_fault() {
    use ryueda::board::kinds::{CATALOGUE, Judged as How};
    let boards = ["buck-board", RP2040].map(fixture);
    let base = boards.each_ref().map(|f| f.said(None, &Value::Null));
    let seeds = seeds();
    let table = rows();
    let mut faults: Vec<String> = CATALOGUE
        .iter()
        .filter(|k| !matches!(k.judged, How::Not))
        .filter_map(|k| {
            if k.codes.is_empty() {
                return Some(format!("{}: no code", k.key));
            }
            if seeds.iter().any(|s| s.0 == k.key) || SEEDED_BY.iter().any(|s| s.0 == k.key) {
                return None;
            }
            // Whole settings only: a part of one is seeded by its own.
            let row = table.iter().find(|(n, _)| Some(*n) == field(k.key));
            let shown = matches!(row, Some((_, Row::Judged(code, ..)))
                if k.codes.iter().any(|c| json!(code) == json!(c)));
            (!shown).then(|| format!("{}: nothing seeds it", k.key))
        })
        .collect();
    faults.extend(
        seeds
            .par_iter()
            .filter_map(|(key, over, code)| {
                let found = boards.iter().zip(&base).any(|(f, base)| {
                    let mut rules = f.rules.clone();
                    for level in ["defaults", "classes"] {
                        for (k, v) in over[level].as_object().into_iter().flatten() {
                            let at = &mut rules[level][k];
                            match v.as_object() {
                                Some(o) if at.is_object() => {
                                    for (k, v) in o {
                                        at[k] = v.clone();
                                    }
                                }
                                _ => *at = v.clone(),
                            }
                        }
                    }
                    let mut b = f.board.clone();
                    b.rules = Some(loaded(serde_json::from_value(rules).unwrap()));
                    let found = drc::check(&f.project, &b).unwrap().findings;
                    found
                        .into_iter()
                        .any(|f| f.code == *code && !base.contains(&(format!("{code:?}"), f.refs)))
                });
                (!found).then(|| format!("{key}: no {code:?} on any board"))
            })
            .collect::<Vec<_>>(),
    );
    for (key, file, test) in SEEDED_BY {
        let text =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        if !text.contains(&format!("fn {test}()")) {
            faults.push(format!("{key}: {file} has no test {test}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
